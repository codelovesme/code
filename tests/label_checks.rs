//! A label is checked wherever it is written, for as long as the variable it
//! is on lives (`src/diagnostics.rs` for what is written out, `src/infer.rs`
//! for what flows).

use code::diagnostics::check_handlers;
use code::span::Origin;

/// `(line, message)` of everything `code check` says of `source`.
fn said(source: &str) -> Vec<(usize, String)> {
    let mut program = code::parser::parse(&code::lexer::tokenize(source).unwrap()).unwrap();
    program.origin = Some(Origin {
        file: "main.code".into(),
        source: source.into(),
    });
    check_handlers(&program)
        .into_iter()
        .map(|d| {
            let before = source.chars().take(d.span.unwrap().start as usize);
            (1 + before.filter(|c| *c == '\n').count(), d.message)
        })
        .collect()
}

#[track_caller]
fn one(source: &str, line: usize, words: &str) {
    let found = said(source);
    assert_eq!(found.len(), 1, "{source}\n{found:?}");
    assert_eq!(found[0].0, line, "{found:?}");
    assert!(found[0].1.contains(words), "{found:?}");
}

const POINT: &str = "type Point = { x ∈ Number, y ∈ Number }\np ∈ Point = { x = 1, y = 2 }\n";

#[test]
fn a_labelled_variable_is_checked_at_every_assignment() {
    one(
        "port ∈ Number = 1\nport = \"a\"\n",
        2,
        "'port' expects Number",
    );
    one("n ∈ Number = 0\nn += \"x\"\n", 2, "'n' expects Number");
    one(
        "c ∈ \"red\" ∪ \"green\" = \"red\"\nc = \"blue\"\n",
        2,
        "\"blue\"",
    );
    one(
        "xs ∈ Array of Number = [1]\nxs += \"a\"\n",
        2,
        "an element of 'xs'",
    );
    one(
        "xs ∈ Array of Number = [1]\nys = [true]\nxs = ys\n",
        3,
        "the label on 'xs'",
    );
    one(
        "M { step ∈ Number } =>\n    step = \"far\"\n    return Ok {}\n",
        2,
        "'step' expects",
    );
    one(
        "n ∈ Number = 0\nif true\n    n = \"x\"\n",
        3,
        "'n' expects Number",
    );
    one("v ∈ Number ∪ String = 1\nv = true\n", 2, "Number ∪ String");
}

#[test]
fn a_union_and_a_set_of_values_are_held_to() {
    let id = "type Id = Number ∪ String\nid ∈ Id = 7\nid = \"seven\"\n";
    assert_eq!(said(id), []);
    one(&format!("{id}id = true\n"), 4, "'id' expects Id");
    one(&format!("{id}id = [1, 2]\n"), 4, "'id' expects Id");
    let color = "type Color = \"red\" ∪ \"green\"\nc ∈ Color = \"red\"\nc = \"green\"\n";
    assert_eq!(said(color), []);
    one(&format!("{color}c = \"purple\"\n"), 4, "\"purple\"");
    one(&format!("{color}c = 5\n"), 4, "'c' expects Color");
    one(
        &format!("{POINT}p = {{ name = \"ada\" }}\n"),
        3,
        "'p.name' is not in its label",
    );
}

#[test]
fn a_part_is_checked_against_its_own_label() {
    one(
        &format!("{POINT}p.y = \"two\"\n"),
        3,
        "'p.y' expects Number",
    );
    one(&format!("{POINT}p.z = 3\n"), 3, "'p.z' is not in its label");
    one(
        &format!("{POINT}p = \"not a point\"\n"),
        3,
        "'p' expects Point",
    );
    one(
        "m ∈ Object of Number = {}\nm.a = \"x\"\n",
        2,
        "expects Number",
    );
    one(
        "ps ∈ Array of { x ∈ Number } = [{ x = 1 }]\nps[0].x = \"a\"\n",
        2,
        "expects Number",
    );
}

#[test]
fn a_label_on_a_field_or_in_a_get_is_looked_at() {
    one("r = { url ∈ String = 5 }\n", 1, "'url' expects String");
    one(
        "r = [{ in = { url ∈ String = 5 } }]\n",
        1,
        "'url' expects String",
    );
    one(
        "G =>\n    return Hi { text ∈ String = 5 }\n",
        2,
        "'text' expects String",
    );
    let get = "S { t } =>\n    return Sized { value = 3 }\nemit S { t = 1 } to this get { value ∈ String }\n";
    one(get, 2, "the label on field 'value' says a String");
}

#[test]
fn a_label_on_an_answer_says_what_the_handler_answers() {
    let find = |label: &str| {
        format!("Find {{ key }} =>\n    if key = 1, return Found {{ value{label} = 1 }}\n    if key = 2, return Found {{ value = \"text\" }}\n    return Missing\n")
    };
    assert_eq!(said(&find("")).len(), 1);
    assert_eq!(said(&find(" ∈ Number ∪ String")), []);
    assert_eq!(said(&find(" ∈ Any")), []);
}

#[test]
fn a_text_joins_a_list_and_does_not_make_it_a_text() {
    assert_eq!(
        said("xs ∈ Array of String = []\nxs += \"a\"\nxs = \"b\" + xs\n"),
        []
    );
}

#[test]
fn a_mistake_is_said_once() {
    let source = "Move { fish ∈ { x ∈ Number } } =>\n    return Moved {}\n\nemit Move { fish = { x = \"left\" } } to this\n";
    one(source, 4, "'fish.x' expects Number");
}

/// It is a check, not a rule of the language: such a program runs, and holds
/// what it was given.
#[test]
fn a_program_that_breaks_its_label_still_runs() {
    let source = "port ∈ Number = 1\nport = \"a\"\ncopy = port\nassert copy = \"a\"\n";
    assert_eq!(said(source).len(), 1);
    let program = code::parser::parse(&code::lexer::tokenize(source).unwrap()).unwrap();
    assert_eq!(code::verify::verify_defined(&program), Ok(()));
}
