// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! `code check --write-types`: writes what the program shows (`shows.rs`) as
//! the label of every handler field that has none, and in the place of the
//! `Any`, `Array` and `Object` of the labels there are.
//!
//! A handler's field list says what arrives, to the last field its body reads.
//! What nothing in the program decides is `Any`, for a person to say, and so
//! is what a module's answer holds that its contract cannot say.
//!
//! Only the project's own files are written: a file outside the directory
//! the program was found in, or under `.code/` (installed
//! modules), is someone else's.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use crate::ast::{Label, Program};
use crate::loosen::{labelled_at, type_at, Text};
use crate::shows::{shown, Shown, Spot};
use crate::span::Origin;
use crate::types::Types;

/// What one run did.
#[derive(Default)]
pub struct Report {
    /// Labels written, per file.
    pub written: BTreeMap<String, usize>,
    /// Fields labelled `Any`, since nothing in the program says what they hold:
    /// `file:line Handler.field`.
    pub undecided: Vec<String>,
    /// What a module's answer holds that its contract cannot say, and what the
    /// program uses it as: `file:line stored.value ∈ { … }`.
    pub outside: Vec<String>,
}

/// A label longer than this is written over several lines.
const INLINE: usize = 60;

/// What the fixtures saw arrive (`CODE_OBSERVE`): one merged label per
/// handler class and field.
pub fn read_observed(text: &str) -> HashMap<(String, String), Label> {
    let mut seen: HashMap<(String, String), Label> = HashMap::new();
    for line in text.lines() {
        let mut parts = line.splitn(3, '\t');
        let (Some(class), Some(field), Some(label)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let Ok(label) = crate::parser::parse_label(label) else {
            continue;
        };
        let key = (class.to_string(), field.to_string());
        let merged = match seen.remove(&key) {
            Some(earlier) => earlier.merge(label),
            None => label,
        };
        seen.insert(key, merged);
    }
    seen
}

/// Writes what the program shows (`shows.rs`) of every handler field without a
/// label, and of every part of a label that says little: `Any`, `Array`,
/// `Object`. `observed` is what the fixtures saw arrive.
pub fn write_types(
    program: &Program,
    project: &Path,
    observed: &HashMap<(String, String), Label>,
) -> Result<Report, String> {
    let mut report = Report::default();
    // Per file: its text and the edits to make in it.
    let mut files: BTreeMap<PathBuf, (Origin, Vec<Shown>)> = BTreeMap::new();
    let types = Types::of(program);
    let contracts = crate::diagnostics::contracts_of(program);
    let (shown, outside) = shown(program, &types, &contracts, observed);
    for one in shown {
        let path = absolute(&one.origin.file);
        if !owned(&path, project) {
            continue;
        }
        if let (Spot::Name(span), false, Some((_, label))) =
            (&one.spot, one.labelled, one.parts.first())
        {
            let line = line_of(&one.origin.source, span.start as usize);
            let field = format!("{}:{line} {}", one.origin.file, one.named);
            let any = matches!(label, Label::Named(name) if name == "Any");
            if any && !report.undecided.contains(&field) {
                report.undecided.push(field);
            }
        }
        let origin = one.origin.clone();
        let file = files.entry(path).or_insert_with(|| (origin, Vec::new()));
        file.1.push(one);
    }
    for one in outside {
        if !owned(&absolute(&one.origin.file), project) {
            continue;
        }
        let line = one
            .span
            .map_or(0, |span| line_of(&one.origin.source, span.start as usize));
        let said = format!("{}:{line} {} ∈ {}", one.origin.file, one.place, one.label);
        if !report.outside.contains(&said) {
            report.outside.push(said);
        }
    }
    for (path, (origin, shown)) in files {
        let source = &origin.source;
        let (count, relabelled) = labelled(source, &shown)?;
        if count == 0 {
            continue;
        }
        // Only the headers it labels change: the rest of the file stays as
        // its author laid it out, so the diff is the labels and nothing else.
        // It must still read, or nothing is written.
        let reads = crate::lexer::tokenize(&relabelled)
            .and_then(|lexed| crate::parser::parse(&lexed).map(|_| ()));
        if let Err(e) = reads {
            return Err(format!(
                "{}: the labelled file would not parse ({}) — nothing written",
                path.display(),
                e.msg
            ));
        }
        std::fs::write(&path, relabelled)
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        report.written.insert(path.display().to_string(), count);
    }
    Ok(report)
}

/// An object nobody saw a field of is an `Object`: `{}` would say that it
/// has none.
fn settled(label: Label) -> Label {
    // Only ever seen to be null: it may turn out to be anything.
    let part = |label: Label| match label.clone().without_null() {
        (None, _) => Label::Named("Any".to_string()),
        _ => settled(label),
    };
    match label {
        Label::Fields(fields) if fields.is_empty() => Label::Named("Object".to_string()),
        Label::Fields(fields) => {
            let fields = fields.into_iter().map(|(name, label)| (name, part(label)));
            Label::Fields(fields.collect())
        }
        Label::Open(fields) => {
            let fields = fields.into_iter().map(|(name, label)| (name, part(label)));
            Label::Open(fields.collect())
        }
        Label::ArrayOf(element) => Label::ArrayOf(Box::new(part(*element))),
        Label::ObjectOf(value) => Label::ObjectOf(Box::new(part(*value))),
        Label::Union(members) => Label::Union(members.into_iter().map(settled).collect()),
        other => other,
    }
}

/// `source` with what the program shows written after each name that has no
/// label, and in the place of each word of a label that says little, and how
/// many there were.
fn labelled(source: &str, shown: &[Shown]) -> Result<(usize, String), String> {
    let lexed = crate::lexer::tokenize(source).map_err(|e| e.msg)?;
    let mut chars: Vec<char> = source.chars().collect();
    let mut words: BTreeMap<usize, (usize, String)> = BTreeMap::new();
    for one in shown {
        let at = match &one.spot {
            Spot::New(_) => continue,
            Spot::Name(span) if !one.labelled => {
                let name = lexed.starts.iter().position(|at| *at == span.start);
                let (Some(name), Some((_, label))) = (name, one.parts.first()) else {
                    continue;
                };
                let end = lexed.ends[name] as usize;
                let label = pretty(&settled(label.clone()), 1);
                words.insert(end, (end, format!(" ∈ {label}")));
                continue;
            }
            Spot::Name(span) => labelled_at(&lexed, span.start),
            Spot::Type(name) => type_at(&lexed, name),
        };
        let Some(at) = at else {
            continue;
        };
        for (steps, label) in &one.parts {
            let Some((word, single)) = Text(&lexed).word(at, steps, false) else {
                continue;
            };
            let start = lexed.starts[word] as usize;
            let line = chars[..start].iter().rposition(|c| *c == '\n');
            let line = &chars[line.map_or(0, |at| at + 1)..];
            let depth = line.iter().take_while(|c| **c == ' ').count() / 4;
            let label = settled(label.clone());
            let text = pretty(&label, depth);
            let text = match (&label, single) {
                (Label::Union(_), true) => format!("({text})"),
                _ => text,
            };
            words.insert(start, (lexed.ends[word] as usize, text));
        }
    }
    let count = words.len();
    for (start, (end, text)) in words.into_iter().rev() {
        chars.splice(start..end, text.chars());
    }
    let text: String = chars.into_iter().collect();
    Ok((count, with_types(&text, shown)))
}

/// `source` with the types there are to be in it, which the labels name.
fn with_types(source: &str, shown: &[Shown]) -> String {
    let mut types = String::new();
    for one in shown {
        if let (Spot::New(name), Some((_, label))) = (&one.spot, one.parts.first()) {
            let label = pretty(&settled(label.clone()), 0);
            types.push_str(&format!("\ntype {name} = {label}\n"));
        }
    }
    let mut chars: Vec<char> = source.chars().collect();
    if !types.is_empty() {
        let at = types_go(&chars);
        if at == 0 {
            types = format!("{}\n", types.trim_start());
        }
        chars.splice(at..at, types.chars());
    }
    chars.into_iter().collect()
}

/// Where new types go in a file: under its links, or under what it says of
/// itself at its top.
fn types_go(chars: &[char]) -> usize {
    let text: String = chars.iter().collect();
    let mut at = 0;
    let (mut under, mut prose, mut gone) = (None, None, false);
    for line in text.split_inclusive('\n') {
        gone |= !line.starts_with('|');
        if !gone {
            prose = Some(at + line.chars().count());
        }
        at += line.chars().count();
        if line.starts_with("link ") {
            under = Some(at);
        }
    }
    under.or(prose).unwrap_or(0)
}

pub(crate) fn absolute(file: &str) -> PathBuf {
    let path = PathBuf::from(file);
    let path = if path.is_absolute() {
        path
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    crate::paths::canonical(&path).unwrap_or(path)
}

pub(crate) fn owned(path: &Path, project: &Path) -> bool {
    let project = crate::paths::canonical(project).unwrap_or_else(|_| project.to_path_buf());
    path.starts_with(&project) && !path.components().any(|c| c.as_os_str() == ".code")
}

fn line_of(source: &str, at: usize) -> usize {
    source.chars().take(at).filter(|c| *c == '\n').count() + 1
}

/// A label over several lines, nested objects indented under their field.
fn pretty(label: &Label, depth: usize) -> String {
    let spelled = label.spelling();
    if spelled.chars().count() <= INLINE {
        return spelled;
    }
    match label {
        Label::Fields(fields) | Label::Open(fields) => {
            let indent = "    ".repeat(depth + 1);
            let mut out = String::from("{");
            for (name, field) in fields {
                out.push('\n');
                out.push_str(&indent);
                out.push_str(&crate::ast::field_name(name));
                out.push_str(" ∈ ");
                out.push_str(&pretty(field, depth + 1));
            }
            if matches!(label, Label::Open(_)) {
                out.push('\n');
                out.push_str(&indent);
                out.push('…');
            }
            out.push('\n');
            out.push_str(&"    ".repeat(depth));
            out.push('}');
            out
        }
        Label::Union(members) => {
            let members = members.iter().map(|one| pretty(one, depth));
            members.collect::<Vec<_>>().join(" ∪ ")
        }
        Label::ArrayOf(inner) | Label::ObjectOf(inner) => {
            let of = match label {
                Label::ArrayOf(_) => "Array of",
                _ => "Object of",
            };
            match pretty(inner, depth) {
                inner if spelled.starts_with(&format!("{of} (")) => format!("{of} ({inner})"),
                inner => format!("{of} {inner}"),
            }
        }
        Label::Named(_) | Label::Value(_) => spelled,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lexer, parser};

    fn written(source: &str) -> String {
        written_seeing(source, "")
    }

    fn written_seeing(source: &str, observed: &str) -> String {
        let program = parser::parse(&lexer::tokenize(source).unwrap()).unwrap();
        let (none, known) = (Default::default(), read_observed(observed));
        let types = Types::of(&program);
        let origin = Origin {
            file: "main.code".to_string(),
            source: source.into(),
        };
        let program = Program {
            origin: Some(origin),
            ..program
        };
        let (shown, _) = shown(&program, &types, &none, &known);
        let text = labelled(source, &shown).unwrap().1;
        crate::format::format(&text).expect("still parses")
    }

    #[test]
    fn writes_what_is_sent_into_the_field_list() {
        let out = written(
            "Move { fish, by ∈ Number } =>\n    return Moved { x = fish.x + by }\n\nsend Move { fish = { x = 1, y = 2 }, by = 1 } to this\n",
        );
        // What the body reads of it, and `…` for what else there is.
        assert!(
            out.starts_with("Move { fish ∈ { x ∈ Number, … }, by ∈ Number } =>"),
            "{out}"
        );
    }

    #[test]
    fn a_label_that_says_little_says_more() {
        let out = written(
            "Sum { rows ∈ Array, name ∈ Any } =>\n    total = 0\n    loop row over rows\n        total += row.price * 2\n    return Total { value = total, name = name }\n\nsend Sum { rows = [{ price = 3 }], name = \"a\" } to this\n",
        );
        assert!(
            out.starts_with("Sum { rows ∈ Array of { price ∈ Number, … }, name ∈ String } =>"),
            "{out}"
        );
    }

    /// What is known of a type goes on through an object joined to another,
    /// but for the fields the other one writes over.
    #[test]
    fn an_object_joined_to_another_is_followed() {
        let out = written(
            "type Job = { made ∈ Any, left ∈ Any, name ∈ Any, … }\n\nSave { job ∈ { made ∈ Number ∪ Null, left ∈ Number, name ∈ String, … } } =>\n    return Saved\n\nFollow { job ∈ Job } =>\n    send Save { job = job + { left = 5 } } to this\n    return Done\n",
        );
        let first = "type Job = { made ∈ Number ∪ Null, left ∈ Any, name ∈ String, … }";
        assert!(out.starts_with(first), "{out}");
    }

    /// A heading refuses what its label does not take, so it says no more than
    /// the program makes sure of.
    #[test]
    fn a_label_says_no_more_than_is_sure() {
        let go = |body: &str, sent: &str| {
            let out = written(&format!(
                "Go {{ x, xs, kind }} =>\n{body}    return Done\n\n{sent}\n"
            ));
            out.lines().next().unwrap().to_string()
        };
        let any = "Go { x ∈ Any, xs ∈ Any, kind ∈ Any } =>";
        // Under an `if`, past one that may have left, in a loop that may go
        // round no time, compared, or asked: it may be something else.
        for body in [
            "    if kind = \"n\", y = x + 1 - 1\n",
            "    if kind = 1, return Done\n    y = x - 1\n",
            "    loop i over [1]\n        y = x - 1\n",
            "    y = kind = \"n\" and x > 1\n",
            "    if x ∈ String, return Done\n",
            "    if kind = 1, send Take { n = x } to this\n",
        ] {
            let taken = "Take { n ∈ Number } =>\n    return Done\n";
            assert_eq!(go(body, taken), any, "{body}");
        }
        let sure = |x: &str| any.replacen("x ∈ Any", &format!("x ∈ {x}"), 1);
        assert_eq!(go("    y = x - 1\n", ""), sure("Number"));
        assert_eq!(go("    assert x ∈ String\n", ""), sure("String"));
        assert_eq!(
            go(
                "    send Take { n = x } to this\n",
                "Take { n ∈ Number } =>\n    return Done"
            ),
            sure("Number")
        );
        // What the program itself sends is known, but for a handler a page or
        // a timer sends to as well.
        let sent = "send Go { x = 1, xs = [1], kind = \"a\" } to this";
        let known = "Go { x ∈ Number, xs ∈ Array, kind ∈ String } =>";
        assert_eq!(go("", sent), known);
        assert_eq!(go("", &format!("{sent}\nclick = \"Go\"")), any);
        assert_eq!(go("", &format!("{sent}\nlater = Go {{ x = 2 }}")), any);
        // Each element has what is read of it whenever there is one.
        let each = any.replacen("xs ∈ Any", "xs ∈ Array of Number", 1);
        assert_eq!(go("    loop one over xs\n        y = one - 1\n", ""), each);
    }

    #[test]
    fn a_long_object_has_a_type_of_its_own() {
        let out = written(
            "Draw { scene, title as heading } =>\n    loop shape over scene.shapes\n        size = shape.x * shape.y\n        said = shape.colour + shape.op\n    wide = scene.width - scene.height\n    return Drawn {}\n\nsend Draw { scene = { shapes = [{ op = \"dot\", x = 1, y = 2, colour = \"red\" }], width = 10, height = 20 }, title = \"t\" } to this\n",
        );
        assert!(
            out.contains("Draw { scene ∈ Scene, title ∈ String as heading } =>"),
            "{out}"
        );
        assert!(out.contains("type Scene = {"), "{out}");
        assert!(out.contains("shapes ∈ Array of "), "{out}");
    }

    #[test]
    fn a_field_nothing_is_sent_to_may_be_anything() {
        let out = written("Hello { name } =>\n    return Hi {}\n");
        assert!(out.starts_with("Hello { name ∈ Any } =>"), "{out}");
    }

    #[test]
    fn a_failure_has_the_fields_the_language_gives_it() {
        let out = written(
            "Try {} =>\n    return Done\n    Exception { message, … } =>\n        return Said { value = message }\n\nException { message, source, _request_id, … } =>\n    return Done\n",
        );
        assert!(
            out.contains("    Exception { message ∈ String, … } =>"),
            "{out}"
        );
        assert!(
            out.contains(
                "Exception { message ∈ String, source ∈ String ∪ Null, _request_id ∈ Any, … } =>"
            ),
            "{out}"
        );
    }

    #[test]
    fn a_name_that_is_not_a_word_is_quoted() {
        let out = written(
            "Tag { attrs } =>\n    return Tagged { size = attrs[\"aria-size\"] * 2 }\n\nsend Tag { attrs = { \"aria-size\" = 1 } } to this\n",
        );
        assert!(
            out.starts_with("Tag { attrs ∈ { \"aria-size\" ∈ Number, … } } =>"),
            "{out}"
        );
    }

    #[test]
    fn what_the_fixtures_saw_is_one_label_a_field() {
        let observed = read_observed(
            "Log\tmessage\tString\nLog\tmessage\tString\nLog\tlevel\tNumber\nLog\tlevel\tString\n",
        );
        assert_eq!(
            observed[&("Log".to_string(), "message".to_string())].spelling(),
            "String"
        );
        assert_eq!(
            observed[&("Log".to_string(), "level".to_string())].spelling(),
            "Any"
        );
        let out = written_seeing(
            "Log { message } =>\n    return Done\n",
            "Log\tmessage\tString",
        );
        assert!(out.starts_with("Log { message ∈ String } =>"), "{out}");
    }

    #[test]
    fn kinds_that_clash_are_all_said() {
        let out = written(
            "Show { value } =>\n    return Shown {}\n\nsend Show { value = 1 } to this\nsend Show { value = \"one\" } to this\n",
        );
        assert!(
            out.starts_with("Show { value ∈ Number ∪ String } =>"),
            "{out}"
        );
    }
}
