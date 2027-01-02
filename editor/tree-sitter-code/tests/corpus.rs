// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! The grammar reads what Code reads, over every program in `tests/`.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use tree_sitter::{Parser, Query, QueryCursor, StreamingIterator, Tree};

fn read(source: &str) -> Tree {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_code::LANGUAGE.into())
        .unwrap();
    parser.parse(source, None).unwrap()
}

/// Whether Code itself reads it: what `tokenize` and `parse` say, before a
/// name is looked up or a link followed.
fn code_reads(source: &str) -> Result<(), String> {
    let lexed = code::lexer::tokenize(source).map_err(|error| error.msg)?;
    code::parser::parse(&lexed)
        .map(|_| ())
        .map_err(|error| error.msg)
}

fn programs() -> Vec<(String, String)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests");
    let mut programs: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "code"))
        .map(|path| {
            let name = path.file_stem().unwrap().to_str().unwrap().to_string();
            (name, fs::read_to_string(path).unwrap())
        })
        .collect();
    programs.sort();
    assert!(programs.len() > 300, "the fixtures have moved");
    programs
}

/// What Code refuses while reading for what is said, and not for how it is
/// written: in no grammar's reach.
fn is_about_meaning(message: &str) -> bool {
    [
        "outside of a loop",
        "outside of a handler body",
        "is listed twice",
        "is bound twice",
        "is given twice",
        "is one of the six value kinds",
        "is one of the language's own types",
        "is a word of the language",
        // A `[` after a name in a text, with no more than text behind it.
        "a text reads one element",
        "is one of the built-in types",
        "is not a type",
        "is a type, and 'is' asks for a class",
        "a Number cannot hold",
        "'length' means the length",
        "is larger than a Number can hold",
        "levels deep",
        // A character nobody sees, wherever in the file it is.
        "a file cannot hold",
        "`--` is not a comment",
        // The last part of a handler is for `Exception` alone.
        "is only allowed at the top level of a file",
    ]
    .iter()
    .any(|part| message.contains(part))
}

/// Where the grammar and Code disagree on `source`.
fn disagree(source: &str) -> Option<String> {
    let reads = !read(source).root_node().has_error();
    match (code_reads(source), reads) {
        (Ok(()), false) => Some("Code reads it, the grammar does not".to_string()),
        (Err(message), true) if !is_about_meaning(&message) => {
            Some(format!("only Code refuses it: {message}"))
        }
        _ => None,
    }
}

#[test]
fn it_reads_what_code_reads() {
    let wrong: Vec<_> = programs()
        .iter()
        .filter_map(|(name, source)| Some(format!("{name}: {}", disagree(source)?)))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The same with one token gone, or one there twice: how a program looks
/// while it is being typed, and what it means that it is not one.
#[test]
fn it_refuses_what_code_refuses() {
    let mut wrong = Vec::new();
    for (name, source) in programs() {
        let Ok(lexed) = code::lexer::tokenize(&source) else {
            continue;
        };
        let chars: Vec<char> = source.chars().collect();
        let count = lexed.starts.len();
        for at in (0..count).step_by(1 + count / TRIED) {
            let (start, end) = (lexed.starts[at] as usize, lexed.ends[at] as usize);
            for (until, from, change) in [(start, end, "without"), (end, start, "with twice")] {
                if from == start && chars.get(start) == Some(&',') {
                    // Code reads two commas between statements as one.
                    continue;
                }
                let changed: String = chars[..until].iter().chain(&chars[from..]).collect();
                if let Some(how) = disagree(&changed) {
                    let line = chars[..start].iter().filter(|c| **c == '\n').count() + 1;
                    let token: String = chars[start..end].iter().collect();
                    wrong.push(format!("{name}:{line} {change} {token:?}: {how}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
}

/// How many tokens of each program are tried.
const TRIED: usize = 12;

/// What the words of `source` are coloured as: of the patterns that match
/// one, the last, as the editors do it.
fn colours(query: &str, source: &str) -> Vec<(String, String)> {
    let query = Query::new(&tree_sitter_code::LANGUAGE.into(), query).unwrap();
    let tree = read(source);
    let mut cursor = QueryCursor::new();
    let mut found: BTreeMap<(usize, usize), (usize, u32)> = BTreeMap::new();
    let mut captures = cursor.captures(&query, tree.root_node(), source.as_bytes());
    while let Some((matched, at)) = captures.next() {
        let capture = matched.captures[*at];
        let node = capture.node;
        let last = found
            .entry((node.start_byte(), node.end_byte()))
            .or_default();
        *last = (*last).max((matched.pattern_index + 1, capture.index));
    }
    let names = query.capture_names();
    let named = |((start, end), (_, name)): (&(usize, usize), &(usize, u32))| {
        let word = source[*start..*end].to_string();
        (word, names[*name as usize].to_string())
    };
    found.iter().map(named).collect()
}

const COLOURED: &str = "\
link \"console.so\" as out
type Person = { name ∈ String, … }
Greet { who ∈ Person as person } =>
    send Print { value = \"$person.name\\n\" } to out
    assert person ∉ Exception
    return Greeted { n = 1 }
";

#[test]
fn it_colours_what_a_word_is() {
    let colours = colours(tree_sitter_code::HIGHLIGHTS_QUERY, COLOURED);
    for (word, colour) in [
        ("link", "keyword"),
        ("\"console.so\"", "string"),
        ("type", "keyword"),
        ("Person", "type"),
        ("name", "property"),
        ("∈", "operator"),
        ("…", "operator"),
        ("Greet", "function"),
        ("person", "variable"),
        ("Print", "function"),
        ("$person.name", "variable.special"),
        ("\\n", "string.escape"),
        ("out", "module"),
        ("Greeted", "type"),
        ("1", "number"),
        ("∉", "operator"),
        ("Exception", "type"),
    ] {
        let of_word: Vec<_> = colours.iter().filter(|(w, _)| w == word).collect();
        assert!(!of_word.is_empty(), "{word} has no colour");
        assert!(of_word.iter().all(|(_, c)| c == colour), "{of_word:?}");
    }
}

/// Zed takes its queries from its extension's own folder.
#[test]
fn zed_has_the_same_queries() {
    let zed = include_str!("../../zed/languages/code/highlights.scm");
    assert_eq!(zed, tree_sitter_code::HIGHLIGHTS_QUERY);
}

/// Helix has other names for the same colours, so its queries are a second
/// file: every word one of them colours, the other does.
#[test]
fn helix_colours_the_same_words() {
    let helix = include_str!("../../helix/highlights.scm");
    for source in programs().iter().map(|(_, source)| source.as_str()) {
        let words = |query| colours(query, source).into_iter().map(|(word, _)| word);
        assert!(words(helix).eq(words(tree_sitter_code::HIGHLIGHTS_QUERY)));
    }
}
