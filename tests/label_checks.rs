// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! A label is checked wherever it is written, for as long as the variable it
//! is on lives (`src/diagnostics.rs` for what is written out, `src/infer.rs`
//! for what flows).

use code::diagnostics::{check_handlers, check_with, Contracts};
use code::span::Origin;

/// `(line, message)` of everything `code check` says of `source`.
fn said(source: &str) -> Vec<(usize, String)> {
    said_with(source, None)
}

/// The same, as in a project whose modules are known.
fn said_with(source: &str, contracts: Option<&Contracts>) -> Vec<(usize, String)> {
    let mut program = code::parser::parse(&code::lexer::tokenize(source).unwrap()).unwrap();
    program.origin = Some(Origin {
        file: "main.code".into(),
        source: source.into(),
    });
    let found = match contracts {
        Some(contracts) => check_with(&program, contracts),
        None => check_handlers(&program),
    };
    found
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
        "'p.x' is missing",
    );
}

#[test]
fn a_part_is_checked_against_its_own_label() {
    one(
        &format!("{POINT}p.y = \"two\"\n"),
        3,
        "'p.y' expects Number",
    );
    one(
        &format!("{POINT}p.z = 3\n"),
        3,
        "'p' is Point, which has no field 'z'",
    );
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
    let get = "S { t ∈ Any } =>\n    return Sized { value = 3 }\nsend S { t = 1 } to this get { value ∈ String }\n";
    one(get, 2, "the label on field 'value' says a String");
}

#[test]
fn a_label_on_an_answer_says_what_the_handler_answers() {
    let find = |label: &str| {
        format!("Find {{ key ∈ String }} =>\n    if key = 1, return Found {{ value{label} = 1 }}\n    if key = 2, return Found {{ value = \"text\" }}\n    return Missing\n")
    };
    // What a handler can answer is all of it from the start.
    assert_eq!(said(&find("")), []);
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
    let source = "Move { fish ∈ { x ∈ Number } } =>\n    return Moved {}\n\nsend Move { fish = { x = \"left\" } } to this\n";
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

/// A type that names its fields has no other, wherever the label that says so
/// is reached from.
#[test]
fn a_closed_type_is_kept_to_when_it_is_read() {
    let no = |rest: &str, line, words: &str| one(&format!("{POINT}{rest}"), line, words);
    no(
        "a = p.zz\n",
        3,
        "'p' is Point, which has no field 'zz' — add 'zz' to the type, or end the type with `…`",
    );
    no("a = \"at $p.z\"\n", 3, "no field 'z'");
    no("a = p[\"z\"]\n", 3, "no field 'z'");
    no("if p.z = null\n    a = 1\n", 3, "no field 'z'");
    no("assert p.z = null\n", 3, "no field 'z'");
    no("Look =>\n    a = p.z\n    return Ok\n", 4, "no field 'z'");
    no(
        "l ∈ { start ∈ Point } = { start = p }\na = l.start.z\n",
        4,
        "'l.start' is Point",
    );
    no(
        "Walk { ps ∈ Array of Point } =>\n    loop q over ps\n        a = q.z\n    return Ok\n",
        5,
        "'q' is Point",
    );
    no(
        "Look { at ∈ Point ∪ Null } =>\n    a = at.z\n    return Ok\n",
        4,
        "'at' is Point",
    );
    // A near name is offered, and one with every letter changed is not near.
    one(
        "u ∈ { colour ∈ String } = { colour = \"red\" }\na = u.color\n",
        2,
        "(try 'colour')",
    );
}

#[test]
fn an_open_type_and_no_type_may_be_asked_for_anything() {
    for fine in [
        "o ∈ { x ∈ Number, … } = { x = 1 }\na = o.z\no.z = 3\n",
        "plain = { x = 1 }\na = plain.z\nplain.z = 3\n",
        "o ∈ Object of Number = { x = 1 }\na = o.z\no.z = 3\n",
        "o ∈ Particle = Dot { x = 1 }\na = o.z\n",
        "o ∈ { x ∈ Number } ∪ { z ∈ Number } = { x = 1 }\na = o.z\n",
        "o ∈ { x ∈ Number } = Dot { x = 1 }\na = o._class\n",
    ] {
        assert_eq!(said(fine), [], "{fine}");
    }
    // A copy with no label is still what it is a copy of.
    one(
        "type P = { x ∈ Number }\np ∈ P = { x = 1 }\nq = p\na = q.z\n",
        4,
        "'q' never has a field 'z'",
    );
}

/// A value that the question would catch does not reach the handler, so what
/// is written under it never runs.
#[test]
fn a_question_that_a_label_has_answered_is_pointed_out() {
    let door = |label: &str, asked: &str| {
        format!("Door {{ token ∈ {label} }} =>\n    if {asked}, return Refused\n    return Heard\n")
    };
    one(&door("String", "token = null"), 2, "is never Null here");
    one(
        &door("{ a ∈ Number }", "token ≠ null"),
        2,
        "never Null here",
    );
    one(&door("String", "token ∉ String"), 2, "always a string here");
    for (label, asked) in [
        ("String ∪ Null", "token = null"),
        ("String ∪ Null", "token ∈ String"),
        ("String ∪ Number", "token ∈ String"),
        ("Any", "token ∉ String"),
        ("String", "token = \"\""),
    ] {
        let fine = door(label, asked);
        assert_eq!(said(&fine), [], "{fine}");
    }
    assert_eq!(
        said("Door { token ∈ Any } =>\n    if token = null, return Refused\n    return Heard\n"),
        []
    );
}

#[test]
fn a_field_that_is_never_there_is_pointed_out() {
    one("o = { name = \"a\" }\nx = o.nmae\n", 2, "(try 'name')");
    one(
        "o = { name = \"a\" }\nx = o[\"size\"]\n",
        2,
        "'o' never has a field 'size'",
    );
    one(
        "xs = [{ a = 1 }, { b = 2 }]\nloop x over xs\n    y = x.c\n",
        3,
        "'x' never has",
    );
    // An answer whose every `return` is in the file, read whole or in parts.
    let half = "Half { n ∈ Number } =>\n    if n = 0\n        return Exception { message = \"none\" }\n    \
                return Two { left = n / 2, right = n / 2 }\n\n";
    one(
        &format!("{half}send Half {{ n = 1 }} to this get {{ left, rihgt }}\n"),
        6,
        "what 'Half' answers never has a field 'rihgt' (try 'right')",
    );
    one(
        &format!("{half}send Half {{ n = 1 }} to this get r\nx = r.lfet\n"),
        7,
        "(try 'left')",
    );
}

#[test]
fn a_field_that_may_be_there_is_not_pointed_out() {
    for fine in [
        // Of one value it may be, what a failure answers, and its class.
        "xs = [{ a = 1 }, { b = 2 }]\nloop x over xs\n    y = x.a\n",
        "H =>\n    return Ok\n\nsend H to this get r\nif r ∈ Exception, x = r.message\ny = r._class\n",
        // Written later, by name or by a key.
        "o = { a = 1 }\nx = o.b\no.b = 2\n",
        "o = {}\nk = \"b\"\no[k] = 2\nx = o.b\n",
        "o = { a = 1 }\nSet =>\n    o.b = 2\n    return Ok\nx = o.b\n",
        // Given something nobody here wrote out.
        "M { o ∈ Object } =>\n    x = o.b\n    return Ok\n",
        "M { o ∈ Object } =>\n    p = { a = 1 }\n    p = o\n    x = p.b\n    return Ok\n",
        "Give { o ∈ Object } =>\n    return o\n\nsend Give { o = Ok } to this get r\nx = r.b\n",
    ] {
        assert_eq!(said(fine), [], "{fine}");
    }
}

#[test]
fn a_class_one_letter_off_is_pointed_out() {
    let divide = "Divide { a ∈ Number, b ∈ Number } =>\n    return Quotient { value = a / b }\n\n\
                  send Divide { a = 1, b = 2 } to this get r\n";
    one(
        &format!("{divide}x = r ∈ Quotiant\n"),
        5,
        "(try 'Quotient')",
    );
    one(
        &format!("{divide}if r ∉ Exeption, r = r\n"),
        5,
        "(try 'Exception')",
    );
    for fine in ["Quotient", "Exception"] {
        assert_eq!(said(&format!("{divide}x = r ∈ {fine}\n")), [], "{fine}");
    }
    // What the handler never answers is told of, whatever it is near.
    for never in ["ChatMessage", "Quotients", "Divide", "Divided"] {
        one(
            &format!("{divide}x = r ∈ {never}\n"),
            5,
            &format!("'r' is never {never} here"),
        );
    }
    // Of a value nobody knows, only a slip is.
    let unknown = "Divide { a ∈ Any } =>\n    x = a ∈ ";
    assert_eq!(said(&format!("{unknown}ChatMessage\n    return Ok\n")), []);
    one(
        &format!("{unknown}Exeption\n    return Ok\n"),
        2,
        "(try 'Exception')",
    );
    // One letter off from a type is an error.
    one(
        "type Color = \"red\" ∪ \"blue\"\nc = \"red\"\nx = c ∈ Colour\n",
        3,
        "no type and no particle is named 'Colour' (try 'Color')",
    );
}

#[test]
fn an_operation_that_cannot_succeed_is_refused_in_the_words_of_the_run() {
    let work = |line: &str| {
        format!(
            "Work {{ m ∈ Number, k ∈ Any }} =>\n    s = \"ada\"\n    n = 5\n    b = true\n    \
             o = {{ x = 1 }}\n    {line}\n    return Done\n"
        )
    };
    for (line, words) in [
        ("x = s * 2", "cannot apply '*' to a string and a number"),
        ("x = m - s", "cannot apply '-' to a number and a string"),
        ("x = s < \"b\"", "cannot apply '<' to a string and a string"),
        ("x = b + 1", "cannot apply '+' to a boolean and a number"),
        ("x = o + s", "cannot apply '+' to an object and a string"),
        ("n += b", "cannot apply '+' to a number and a boolean"),
        ("x = -s", "cannot negate a string"),
        ("x = not n", "'not' requires a boolean, found a number"),
        ("x = b and n", "'and' requires booleans, found a number"),
        ("x = s or b", "'or' requires booleans, found a string"),
        (
            "x = n.field",
            "cannot read field 'field' of a number — '.' requires an object",
        ),
        ("x = b[0]", "cannot index a boolean — '[]' requires"),
        (
            "x = o[0, 1]",
            "cannot take a range of an object — '[from, to]' requires",
        ),
        ("if m, return Done", "if requires a boolean, found a number"),
        ("assert s", "assert requires a boolean, found a string"),
        (
            "loop item over 5, z = item",
            "loop requires an array or object, found a number",
        ),
    ] {
        one(&work(line), 6, words);
    }
    for fine in [
        // It is null for now.
        "x = null\n    y = x + 1",
        "xs = [1]\n    y = xs[0] * 2",
        // Both joined and taken apart as the language says.
        "x = s + n + b",
        "x = [1] + o + s",
        "x = o + { y = 2 }",
        "x = s[0] + s[0, 1]",
        "x = n + \"$k\"",
        // Never reached with a value it cannot take.
        "x ∈ Any = k\n    if k ∈ String, x = k",
        "x = k ∈ Object and k.size = 1",
    ] {
        assert_eq!(said(&work(fine)), [], "{fine}");
    }
}

/// What a part deep in a value should be is that part's own type, also past a
/// map (`on`) and an element of several types.
#[test]
fn a_part_is_told_its_own_type() {
    let found = said(
        "type Element = { tag ∈ String, on ∈ Object of (String ∪ Number) ∪ Null, \
         children ∈ Array of (String ∪ Element) ∪ Null, … }\n\n\
         Show { node ∈ Element } =>\n    return Done\n\nWork { k ∈ Any } =>\n    \
         send Show { node = { tag = \"a\", on = { click = k } } } to this\n    \
         send Show { node = { tag = \"a\", children = [{ tag = \"b\", on = { click = k } }] } } to this\n    \
         return Done\n",
    );
    for part in ["on.click", "children[…].on.click"] {
        let told = format!("'Show.node.{part}' expects String ∪ Number — ");
        assert!(
            found.iter().any(|one| one.1.contains(&told)),
            "{part}: {found:?}"
        );
    }
}

/// An object nobody knows more of is in `{ size ∈ Any, … }`: a field it does
/// not have reads as null. One with a type of its own is asked about.
#[test]
fn an_object_is_one_whose_parts_may_be_anything() {
    let program = |size: &str| {
        said(&format!(
            "Take {{ it ∈ {{ size ∈ {size}, … }} }} =>\n    return Done\n\n\
             Work {{ o ∈ Object }} =>\n    send Take {{ it = o }} to this\n    return Done\n"
        ))
    };
    assert_eq!(program("Any"), []);
    assert_eq!(program("Number").len(), 1);
}

/// "Take what is not null into a list of its own": the list that was made so
/// has none in it.
#[test]
fn a_list_of_what_is_not_null_has_no_null_in_it() {
    let program = |keep: &str| {
        said(&format!(
            "Take {{ all ∈ Array of Number }} =>\n    return Done\n\n\
             Work {{ some ∈ Array of (Number ∪ Null) }} =>\n    all = []\n    \
             loop one over some\n        {keep}all += [one]\n    \
             send Take {{ all = all }} to this\n    return Done\n"
        ))
    };
    assert_eq!(program("if one ≠ null, "), []);
    assert_eq!(program("").len(), 1);
}

/// Anything where one way was taken and a string where the other was is
/// anything: a name given it is told of, and none "starts as Any".
#[test]
fn anything_from_one_way_is_anything_after_both() {
    let found = said(
        "kept = \"\"\n\nWork { k ∈ Any, s ∈ String } =>\n    named = \"x\"\n    \
         if s = \"\", named = k\n    kept = named\n    kept = k\n    return Done\n",
    );
    let starts = "may be anything here, and 'kept' starts as String";
    for name in ["named", "k"] {
        let told = format!("'{name}' {starts}");
        assert!(
            found.iter().any(|one| one.1.contains(&told)),
            "{name}: {found:?}"
        );
    }
}

/// Every handler answers with a particle, also one found only as the program
/// runs: at an address, or for a class nobody knows before. Its fields may be
/// anything.
#[test]
fn an_answer_nobody_described_is_some_particle() {
    let modules = Contracts::new();
    for emit in [
        "send asked to this get got",
        "link path as there\n    send Hello to there get got",
        "link path as there\n    send asked to there get got",
    ] {
        let handler = format!(
            "a = 1\nWork {{ asked ∈ Particle, path ∈ String }} =>\n    {emit}\n    \
             if got.count > 3, return Many\n    return Few\n"
        );
        let line = 4 + emit.matches('\n').count();
        let said = |source: &str| said_with(source, Some(&modules));
        for (condition, words) in [
            (
                "got.count > 3",
                "'got.count' may be anything here, and '>' takes Number",
            ),
            ("got = null", "'got' is never Null here"),
        ] {
            let found = said(&handler.replace("got.count > 3", condition));
            assert_eq!(found.len(), 1, "{emit}\n{found:?}");
            assert_eq!(found[0].0, line, "{found:?}");
            assert!(found[0].1.contains(words), "{found:?}");
        }
        let asks = "got ∈ Many and got.count ∈ Number";
        assert_eq!(said(&handler.replace("got.count > 3", asks)), [], "{emit}");
    }
}

/// One field nobody can say the type of leaves the rest of the answer known.
#[test]
fn one_field_not_known_leaves_the_rest_of_an_answer() {
    let handler = "\
answers = {}
Ask { url ∈ String } =>
    said = answers[url]
    if said = null, return Answer { ok = false, status = 0, text = \"\" }
    return Answer { ok = true, status = said.status, text = said.text }
";
    one(
        &format!("{handler}send Ask {{ url = \"/\" }} to this get r\nassert r.okay\n"),
        7,
        "'r' never has a field 'okay'",
    );
    one(
        &format!("{handler}send Ask {{ url = \"/\" }} to this get r\nassert r.ok * 2 = 2\n"),
        7,
        "'*'",
    );
}

/// What a question says of a map is said of each field known of it, and the
/// other way round.
#[test]
fn a_question_about_a_map_is_about_each_of_its_fields() {
    let row = "\
type Element = { on ∈ Object of (String ∪ Particle) ∪ Null, … }
Row { click ∈ Any } =>
    return Node { value = { tag = \"a\", on = { click = click } } }
Take { row ∈ Element } =>
    return Done
send Row { click = \"x\" } to this get r
";
    let take = "send Take { row = r.value } to this\n";
    one(
        &format!("{row}{take}"),
        7,
        "'r.value.on.click' may be anything here",
    );
    let asked = format!("{row}assert r.value ∈ Element\n{take}");
    assert_eq!(said(&asked), []);
    let of = "\
Kept { of ∈ Object of Number } =>
    assert of ∈ { size ∈ Number, … }
    return Size { value = of.size + 1 }
";
    assert_eq!(said(of), []);
    // A field a map does not have reads as null all the same.
    one(
        &of.replace("size ∈ Number, …", "size ∈ Number ∪ Null, …"),
        3,
        "'of.size'",
    );
}

/// What may be anything is asked about before it is used (`k ∈ Any`), and so
/// is what may be of a type its place does not take.
#[test]
fn what_may_be_anything_is_asked_about_first() {
    for (line, words) in [
        (
            "x = k * 2",
            "'k' may be anything here, and '*' takes Number",
        ),
        (
            "x = k.field",
            "'k' may be anything here, and `.field` needs an object",
        ),
        (
            "if k, return Done",
            "'k' may be anything here, and `if` needs a boolean",
        ),
        (
            "x = o.size + 1",
            "'o.size' may be anything here, and '+' takes",
        ),
        (
            "x = 1\n    x = k",
            "'k' may be anything here, and 'x' starts as Number",
        ),
        (
            "send Take { it = k } to this",
            "'k' may be anything here, and 'Take.it' expects Number",
        ),
        (
            "send Take { it = u } to this",
            "'u' is Number ∪ String here, and 'Take.it' expects Number",
        ),
        (
            "x = u * 2",
            "'u' ∈ Number ∪ String may be a string here, and '*' takes Number",
        ),
        ("x = s as Number", "'s' is never Number"),
    ] {
        let line_of = 9 + line.matches('\n').count();
        one(&anything(line), line_of, words);
    }
    for fine in [
        "if k ∈ Number, x = k * 2",
        "if k ∉ Number, return Done\n    x = k * 2",
        "assert k ∈ Number\n    x = k * 2",
        "x = (k as Number) * 2",
        "x ∈ Number = k as Number",
        // A label asks as well, there.
        "x ∈ Number = k\n    y = x * 2",
        "x ∈ Array of Number = [k]",
        "x = k as { size ∈ Number }\n    y = x.size + 1",
        "loop one over k as Array of Number, x = one + 1",
        "if k ∈ Array of { n ∈ Number }\n        loop one over k, x = one.n + 1",
        "x = k ∈ Number and k > 1",
        "if u ∈ String, return Done\n    send Take { it = u } to this",
        // Handed on, spelled, held or compared as it is.
        "x ∈ Any = k",
        "x = \"$k\"",
        "x = [k]",
        "x = { size = k }",
        "x = k = 1",
        "return k",
        // Told once, and asked for everything under it.
        "x = k as Any",
    ] {
        assert_eq!(said(&anything(fine)), [], "{fine}");
    }
}

/// `line` as the ninth of a program, in a handler that takes these.
fn anything(line: &str) -> String {
    format!(
        "Take {{ it ∈ Number }} =>\n    return Ok\n\n\n\n\n\n\
         Work {{ k ∈ Any, o ∈ Object, u ∈ Number ∪ String, s ∈ String }} =>\n    {line}\n    return Done\n"
    )
}

const FISHES: &str = "fishes = [{ x = 0 }, { x = 1 }]\nout = []\n";

#[test]
fn a_change_to_a_copy_nobody_reads_is_pointed_out() {
    one(
        &format!("{FISHES}loop fish over fishes\n    fish.x = 99\n"),
        4,
        "write `loop i, fish over fishes` and `fishes[i].x = …`",
    );
    one(
        &format!("{FISHES}loop i, fish over fishes\n    fish.x += 1\n"),
        4,
        "write `fishes[i].x = …`",
    );
    one(
        "Grow { fish ∈ Object } =>\n    fish.x = 500\n    return Grown\n",
        2,
        "return the changed value",
    );
    // Read before it, and not after.
    one(
        &format!("{FISHES}loop fish over fishes\n    out += fish\n    fish.x = 1\n"),
        5,
        "only the copy in 'fish' changes",
    );
}

#[test]
fn a_change_that_is_read_on_some_path_is_not_pointed_out() {
    for body in [
        "    fish.x = 1\n    out += fish\n",
        "    fish.x = 1\n    if out = [], out += fish.x\n",
        "    if out = []\n        fish.x = 1\n    out += fish\n",
        "    fish.x = 1\n    out += \"at $fish\"\n",
        "    fish.x = 1\n    send Exit { code = fish.x } to core\n",
        // Later is also the next time round a loop inside.
        "    loop n over [1, 2]\n        out += fish.x\n        fish.x = n\n",
    ] {
        let source = format!("{FISHES}loop fish over fishes\n{body}");
        assert_eq!(said(&source), [], "{source}");
    }
    assert_eq!(
        said("Grow { fish ∈ Object } =>\n    fish.x = 500\n    return Grown { fish = fish }\n"),
        []
    );
}

const TAKE: &str = "Point { x ∈ Number, y ∈ Number } =>\n    return Got { x = x }\n\n";
const MAKE: &str = "Make {} =>\n    return Point { x = 1 }\n\nsend Make {} to this get p\n";
const PT: &str = "type Pt = { _class ∈ \"Point\", x ∈ Number, y ∈ Number }\n";

#[test]
fn a_field_a_value_never_has_is_missed_wherever_the_value_was_written() {
    for (source, line, words) in [
        (format!("{PT}{MAKE}q ∈ Pt = p\n"), 6, "'p.y' is missing"),
        (format!("{TAKE}{MAKE}send p to this get q\n"), 8, "'p' does not give it"),
        (format!("{TAKE}{MAKE}q = p\nr = q\nsend r to this\n"), 10, "'r' does not give it"),
        (format!("{TAKE}Go {{}} =>\n    p = Point {{ x = 1 }}\n    send p to this\n    return Ok\n"), 6, "'p' does not give it"),
        (format!("{PT}{MAKE}q ∈ Pt = Point {{ x = 1, y = 2 }}\nq = p\n"), 7, "'p.y' is missing"),
        (format!("{PT}Draw {{ all ∈ Array of Pt }} =>\n    return Ok\n\n{MAKE}send Draw {{ all = [p] }} to this\n"), 9, "'p.y' is missing"),
        (format!("{TAKE}loop p over [Point {{ x = 1 }}, Point {{ x = 2 }}]\n    send p to this\n"), 5, "'p' does not give it"),
        (format!("{PT}Draw {{ at ∈ Pt }} =>\n    return Ok\n\n{MAKE}send Draw {{ at = p }} to this\n"), 9, "'p.y' is missing"),
        (format!("{PT}Draw {{ at ∈ Pt }} =>\n    return Ok\n\n{MAKE}d = Draw {{ at = p }}\nsend d to this\n"), 10, "'p.y' is missing"),
        (format!("{PT}{MAKE}h ∈ {{ at ∈ Pt }} = {{ at = Point {{ x = 1, y = 2 }} }}\nh.at = p\n"), 7, "'p.y' is missing"),
        (format!("{TAKE}Make {{ n ∈ Number }} =>\n    if n = 1, return Point {{ x = 1 }}\n    return Point {{ x = 1, y = 1 }}\n\nsend Make {{ n = 1 }} to this get p\nsend p to this\n"), 9, "'p.y' ∈ Number ∪ Null may be null here"),
        (format!("{PT}type Sq = {{ _class ∈ \"Square\", side ∈ Number }}\n{MAKE}q ∈ Sq ∪ Pt = p\n"), 7, "'p.y' is missing"),
        (format!("{TAKE}p = Point {{ x = 1 }}\nsend p to this\n"), 5, "'p' does not give it"),
    ] {
        one(&source, line, words);
    }
}

#[test]
fn a_field_that_may_be_there_is_left_to_the_run() {
    for source in [
        format!("{PT}Draw {{ all ∈ Array of Pt }} =>\n    return Ok\n\nxs = []\nif 1 = 2, xs += Point {{ x = 1 }}\nsend Draw {{ all = xs }} to this\n"),
        format!("{TAKE}p = Point {{ x = 1 }}\np.y = 2\nsend p to this\n"),
        format!("{TAKE}p = Point {{ x = 1, y = 2 }}\nsend p to this\n"),
        format!("type Bad = {{ _class ∈ \"Exception\", message ∈ String, … }}\n{PT}{MAKE}failed = p ∈ Exception\nq ∈ Pt ∪ Bad = p\n"),
        format!("{PT}Make {{ n ∈ Number }} =>\n    r = null\n    if n = 1, r = Point {{ x = 1 }}\n    return Holds {{ r = r }}\n\nsend Make {{ n = 2 }} to this get h\nq ∈ Pt ∪ Null = h.r\n"),
        format!("{TAKE}p = Point {{ x = 1 }}\np = p + {{ y = 2 }}\nsend p to this\n"),
        format!("{PT}p = null\nq ∈ Pt ∪ Null = p\n"),
        format!("Take {{ o ∈ Object }} =>\n    return Ok\n\n{MAKE}send Take {{ o = p }} to this\n"),
        format!("Point {{ x ∈ Number, y ∈ Number ∪ Null }} =>\n    return Got {{ x = x }}\n\n{MAKE}send p to this\n"),
        format!("{TAKE}Make {{ n ∈ Number }} =>\n    if n = 1, return Point {{ x = 1 }}\n    return Other {{}}\n\nOther {{}} =>\n    return Ok\n\nsend Make {{ n = 2 }} to this get p\nsend p to this\n"),
        format!("Point {{ x ∈ Number, y ∈ Any }} =>\n    return Got {{ x = x }}\n\n{MAKE}send p to this\n"),
    ] {
        assert_eq!(said(&source), [], "{source}");
    }
    // An `if` that asks for the field is told that it is never there, and
    // what is under it is not refused.
    one(
        &format!("{TAKE}{MAKE}if p.y ≠ null, send p to this\n"),
        8,
        "never has a field 'y'",
    );
}

#[test]
fn a_field_a_handler_does_not_name_is_refused() {
    let more = "takes no field 'z' — add it to the handler's fields, or end them with `…`";
    for (source, line, words) in [
        (
            format!("{TAKE}send Point {{ x = 1, y = 2, z = 3 }} to this\n"),
            4,
            more,
        ),
        (
            format!("{TAKE}p = Point {{ x = 1, y = 2, z = 3 }}\nsend p to this\n"),
            5,
            more,
        ),
        (
            "Go {} =>\n    return Ok\n\nsend Go { z = 1 } to this\n".to_string(),
            4,
            more,
        ),
        (
            "Go =>\n    return Ok\n\nsend Go { z = 1 } to this\n".to_string(),
            4,
            more,
        ),
        (
            "Say { value ∈ Any } =>\n    return Ok\n\nsend Say { vlaue = 1 } to this\n".to_string(),
            4,
            "(try 'value')",
        ),
        // Once, as the field that is missing.
        (
            "Say { value ∈ Number } =>\n    return Ok\n\nsend Say { vlaue = 1 } to this\n"
                .to_string(),
            4,
            "the send gives 'vlaue'",
        ),
        (
            "Trace { ms ∈ Number } =>\n    return Ok\n".to_string(),
            1,
            "is given 'root' too",
        ),
    ] {
        one(&source, line, words);
    }
}

#[test]
fn an_open_handler_and_a_field_that_may_not_be_there_are_let_through() {
    for source in [
        "Go { x ∈ Number, … } =>\n    return Ok\n\nsend Go { x = 1, z = 1 } to this\n".to_string(),
        "Go { … } =>\n    return Ok\n\np = Go { z = 1 }\nsend p to this\n".to_string(),
        "Trace { ms ∈ Number, … } =>\n    return Ok\n".to_string(),
        format!("{TAKE}Make {{ n ∈ Number }} =>\n    if n = 1, return Point {{ x = 1, y = 1, z = 1 }}\n    return Point {{ x = 1, y = 1 }}\n\nsend Make {{ n = 2 }} to this get p\nsend p to this\n"),
    ] {
        assert_eq!(said(&source), [], "{source}");
    }
}

/// A name whose label admits null is asked about before it is used where null
/// cannot be.
/// What only some answers have is asked for by asking which answer it is.
#[test]
fn a_field_of_one_answer_is_reached_by_asking_which_it_is() {
    let either = "Make { n ∈ Number } =>\n    if n = 1, return Circle { r = 1 }\n    \
                  return Square { side = 1 }\n\nsend Make { n = 1 } to this get made\n";
    one(
        &format!("{either}wide = made.r * 2\n"),
        6,
        "ask which 'made' is first: `if made ∈ Circle, …`, or `assert made ∈ Circle`",
    );
    let asked = format!("{either}assert made ∈ Circle\nwide = made.r * 2\n");
    assert_eq!(said(&asked), []);
}

/// A label on a name is asked as it is given a value: from there the name is
/// what the label says, whatever was known of the value.
#[test]
fn a_label_says_more_than_what_it_was_given() {
    for given in ["o ∈ Object", "o ∈ Any", "o ∈ { all ∈ Any }"] {
        for label in ["{ all ∈ Array, … }", "{ all ∈ Array of Number }"] {
            let source = format!(
                "Take {{ {given} }} =>\n    r ∈ {label} = o\n    return Got {{ first = r.all[0] }}\n"
            );
            assert_eq!(said(&source), [], "{source}");
        }
    }
}

#[test]
fn a_value_that_may_be_null_is_asked_about_first() {
    let point =
        "type Pt = { x ∈ Number, y ∈ Number ∪ Null }\n\nPut { m ∈ Number } =>\n    return Ok\n\n";
    let body = |lines: &str| {
        format!("{point}Use {{ n ∈ Number ∪ Null, p ∈ Pt ∪ Null, b ∈ Boolean ∪ Null, s ∈ String ∪ Null, xs ∈ Array of Number, q ∈ Array of Number ∪ Null, ns ∈ Array of (Number ∪ Null), k ∈ Any }} =>\n    {lines}\n    return Ok\n")
    };
    for (lines, line, words) in [
        (
            "x = n + 1",
            7,
            "'n' ∈ Number ∪ Null may be null here, and '+' takes no null",
        ),
        ("x = \"a\" + s", 7, "'s' ∈ String ∪ Null may be null here"),
        ("x = n < 3", 7, "'<' takes no null"),
        ("x = -n", 7, "'n'"),
        ("x = not b", 7, "'not' needs a boolean"),
        ("if b, return Ok", 7, "`if` needs a boolean"),
        ("x = k = 1 and b", 7, "'and' needs booleans"),
        ("x = p.x", 7, "`.x` needs an object"),
        ("x = xs[n]", 7, "null is no index"),
        ("m ∈ Number = n", 7, "'m' expects Number"),
        ("send Put { m = n } to this", 7, "'Put.m' expects Number"),
        (
            "if p = null, return Ok\n    x = p.y * 2",
            8,
            "'p.y' ∈ Number ∪ Null",
        ),
        ("if n = null, x = 1\n    x = n + 1", 8, "'n'"),
        ("if n ≠ null or k = 1, x = n * 2", 7, "'n'"),
        (
            "if n = null, return Ok\n    n = null\n    x = n + 1",
            9,
            "'n'",
        ),
        (
            "loop x over xs\n        if n = null, continue\n        n = null\n    x = n + 1",
            10,
            "'n'",
        ),
        ("loop x over q, k = x", 7, "`loop … over` needs a list"),
        ("loop x over ns, k = x + 1", 7, "'x' ∈ Number ∪ Null"),
        // What joins a list, and a value handed on whole.
        (
            "m ∈ Array of Number = []\n    m += [n]",
            8,
            "'m[…]' expects Number",
        ),
        (
            "m ∈ Array of Number = [1]\n    m[0] = n",
            8,
            "'m[0]' expects Number",
        ),
        ("m ∈ Array of Number = ns", 7, "'ns' may have null in it"),
        (
            "if p = null, return Ok\n    m ∈ { x ∈ Number, y ∈ Number } = p",
            8,
            "'p.y' ∈ Number ∪ Null may be null here, and 'm.y' expects Number",
        ),
        // An assert answers for what follows it, until the name is given anew.
        (
            "assert n ≠ null\n    n = xs[0]\n    n = null\n    x = n + 1",
            10,
            "'n'",
        ),
        (
            "m ∈ Number = n\n    assert n ≠ null",
            7,
            "`assert n ≠ null`",
        ),
        ("if k = 1, assert n ≠ null\n    m ∈ Number = n", 8, "'n'"),
        (
            "assert p ≠ null\n    m ∈ Number = p.y",
            8,
            "'p.y' ∈ Number ∪ Null",
        ),
        // Told once: past the first, it was no null.
        ("x = n + 1\n    x = n + 2", 7, "'n'"),
    ] {
        one(&body(lines), line, words);
    }
    for lines in [
        "if n = null, return Ok\n    x = n + 1",
        "if n ≠ null, x = n + 1",
        "if n ≠ null and n > 3, x = n",
        "if n = null or n > 3, return Ok\n    x = n + 1",
        "if not (n ∈ Number), return Ok\n    x = n + 1",
        "if p = null or p.y = null, return Ok\n    x = p.y + p.x",
        "if n = 3, x = n + 1",
        "if n = null, n = 0\n    x = n + 1",
        "assert n ≠ null\n    x = n + 1",
        "assert n ≠ null\n    m ∈ Number = n",
        "assert n ≠ null\n    n = 2\n    m ∈ Number = n",
        "assert n ≠ null and s ≠ null\n    m ∈ Number = n\n    x = \"a\" + s",
        "assert n ≠ null\n    send Put { m = n } to this",
        "assert n ≠ null\n    m ∈ Array of Number = [n]",
        "assert p ≠ null\n    assert p.y ≠ null\n    m ∈ Number = p.y",
        "assert p ≠ null and p.y ≠ null\n    m ∈ { x ∈ Number, y ∈ Number } = p",
        "loop x over ns\n        assert x ≠ null\n        m ∈ Number = x",
        "n = 1\n    x = n + 1",
        "if b = true, x = 1",
        "x = \"a$s\"",
        "x = [1] + n",
        "x = n = null",
        "loop x over xs\n        if n = null, n = x\n        n += x",
        "loop\n        if n ≠ null, break\n        n = 1\n    x = n + 1",
        "loop x over xs\n        if n = null, continue\n        x = n + 1",
        "o = { n = n }",
        // Where null may be, it goes on unasked.
        "m ∈ Number ∪ Null = n",
        "m ∈ Any = n",
        "m = [n]",
        "m ∈ Pt ∪ Null = p",
        "m ∈ Array of (Number ∪ Null) = ns",
        "if p = null or p.y = null, return Ok\n    m ∈ { x ∈ Number, y ∈ Number } = p",
        "m ∈ Array of Number = []\n    loop x over ns\n        if x ≠ null, m += [x]",
        // Null past the end is nobody's promise.
        "x = xs[5] + 1",
    ] {
        assert_eq!(said(&body(lines)), [], "{lines}");
    }
}

/// It is refused, not only told of, wherever the program is run from.
#[test]
fn a_program_that_uses_a_null_it_named_does_not_start() {
    let source = "Use { n ∈ Number ∪ Null } =>\n    return Ok { m = n + 1 }\n\nsend Use { n = 1 } to this get r\n";
    let mut program = code::parser::parse(&code::lexer::tokenize(source).unwrap()).unwrap();
    program.origin = Some(Origin {
        file: "main.code".into(),
        source: source.into(),
    });
    let refused = code::diagnostics::refuse_errors(&program);
    assert!(refused.unwrap_err().to_string().contains("[unasked-null]"));
}

/// Two types that hold each other are looked at only so far down.
#[test]
fn types_that_hold_each_other_come_to_an_end() {
    let found = said(
        "type A = { v ∈ Number ∪ Null, next ∈ B } ∪ Null\ntype B = { v ∈ Number, next ∈ A } ∪ Null\n\nPut { b ∈ B } =>\n    return Ok\n\nUse { a ∈ A } =>\n    send Put { b = a } to this\n    return Ok\n",
    );
    assert!(found[0].1.contains("'a.v' ∈ Number ∪ Null"), "{found:?}");
}

/// `{ _class = "Dot", … }` is a Dot where a label asks for one, whatever its
/// other fields are.
#[test]
fn a_class_written_by_hand_fits_the_label_that_names_it() {
    let dot = "type Dot = { _class ∈ \"Dot\" ∪ \"Spot\", x ∈ Number }\n\nUse { n ∈ Number, s ∈ String } =>\n";
    for class in ["\"Dot\"", "\"Spot\"", "s as \"Dot\" ∪ \"Spot\""] {
        let source = format!("{dot}    d ∈ Dot = {{ _class = {class}, x = n }}\n    return d\n");
        assert_eq!(said(&source), [], "{source}");
    }
    one(
        &format!("{dot}    d ∈ Dot = {{ _class = \"Line\", x = n }}\n    return d\n"),
        4,
        "'d._class' expects \"Dot\" ∪ \"Spot\"",
    );
}

/// A field with no label may hold anything, as a handler's may.
#[test]
fn a_field_of_a_type_may_have_no_label() {
    let point = "type P = { x, y ∈ Number }\n";
    for value in ["{ x = 1, y = 2 }", "{ x = null, y = 2 }", "{ y = 2 }"] {
        assert_eq!(said(&format!("{point}p ∈ P = {value}\n")), []);
    }
    one(
        &format!("{point}p ∈ P = {{ x = 1 }}\n"),
        2,
        "'p.y' is missing",
    );
    one(
        &format!("{point}p ∈ P = {{ x = 1, y = 2, z = 3 }}\n"),
        2,
        "'p.z'",
    );
}

/// A question of several types leaves of each what it asked for.
#[test]
fn a_question_of_several_types_is_heard_in_each() {
    let work = |label: &str, asks: &str| {
        said(&format!(
            "Keep {{ rows ∈ Array of {{ id ∈ Number, … }} ∪ Null }} =>\n    return Kept\n\n\
             Go {{ rows ∈ {label} }} =>\n    assert rows ∈ {asks}\n    \
             send Keep {{ rows = rows }} to this\n    return Done\n"
        ))
    };
    for label in [
        "Any",
        "Array ∪ Null",
        "Array",
        "Array ∪ Object ∪ Null",
        "Array of Object ∪ Null",
        "Array of ({ name ∈ String, id ∈ Any } ∪ Null)",
    ] {
        let asked = work(label, "Null ∪ Array of { id ∈ Number, … }");
        assert_eq!(asked, [], "{label}");
        let less = work(label, "Null ∪ Array of { id ∈ Any, … }");
        assert_eq!(less.len(), 1, "{label}: {less:?}");
    }
}

/// What was asked of a part is known where the whole goes, as it is or joined
/// to another, until the part or the whole is given something else.
#[test]
fn a_question_about_a_part_goes_with_the_whole() {
    let work = |body: &str| {
        said(&format!(
            "type Job = {{ id ∈ String, eta ∈ Any, of ∈ {{ n ∈ Any }} }}\n\n\
             Save {{ job ∈ {{ id ∈ String, eta ∈ Number ∪ Null, of ∈ {{ n ∈ Number }}, … }} }} =>\n    \
             return Saved\n\nGo {{ job ∈ Job }} =>\n    {body}\n    return Done\n"
        ))
    };
    let both = "assert job.eta ∈ Number ∪ Null\n    assert job.of.n ∈ Number";
    for given in [
        "send Save { job = job } to this",
        "send Save { job = job + { state = \"x\" } } to this",
        "next = job + { state = \"x\" }\n    send Save { job = next } to this",
    ] {
        assert_eq!(work(&format!("{both}\n    {given}")), [], "{given}");
        let one = work(&format!("assert job.eta ∈ Number ∪ Null\n    {given}"));
        assert!(
            one[0].1.contains("'Save.job.of.n' expects Number"),
            "{one:?}"
        );
        let again = work(&format!("{both}\n    job.eta = job.id\n    {given}"));
        assert!(!again.is_empty(), "{given}");
    }
}

#[test]
fn core_has_three_handlers_and_no_other() {
    for body in ["Timestamp", "TimezoneOffset", "Linked", "Timestamp {}"] {
        assert_eq!(said(&format!("send {body} to core get r\n")), [], "{body}");
    }
    for (body, wanted) in [
        (
            "Timestmap",
            "core has no handler named 'Timestmap' (try 'Timestamp')",
        ),
        (
            "Length { value = [1] }",
            "core has no handler named 'Length' — `arrays` and `strings` have it",
        ),
        ("Draw", "core has no handler named 'Draw'"),
    ] {
        let found = said(&format!("send {body} to core get r\n"));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].1.contains(wanted), "{found:?}");
    }
    // A class nobody wrote out is not known before the run.
    assert_eq!(
        said("P { a ∈ Number } =>\n    send a to core get r\n    return Ok\n"),
        []
    );
}
