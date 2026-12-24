// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! The second half of `code check --write-types`: adds `∪ Null` to a label
//! that some value leaves out (#199, #244).
//!
//! Before v3 null fitted every label and a field left out was null, so a label
//! never had to say that its field is optional. Which ones are shows in the
//! program itself, where a literal leaves one out or gives null, and in what
//! the fixtures saw arrive (`CODE_OBSERVE`). Each such place names a label:
//! this finds it in the text and adds the two words.
//!
//! One round fixes what one check finds, and a check stops at the first thing
//! wrong with a value, so the command goes round until nothing is added.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use crate::ast::{Field, Label, Program, Span, Stmt};
use crate::diagnostics::{check_program, Lacking, Place, Step};
use crate::lexer::{Lexed, Token};
use crate::span::Origin;
use crate::types::Types;
use crate::write_types::{absolute, owned};

/// What was added, per file.
pub fn loosen(
    program: &Program,
    project: &Path,
    observed: &HashMap<(String, String), Label>,
) -> Result<BTreeMap<String, usize>, String> {
    let mut wanted: Vec<(Lacking, Option<(Span, &Origin)>)> = Vec::new();
    let diagnostics = check_program(program);
    for diagnostic in &diagnostics {
        if let Some(lacking) = &diagnostic.lacking {
            let here = diagnostic.span.zip(diagnostic.origin.as_ref());
            wanted.push((lacking.clone(), here));
        }
    }
    let mut files = Vec::new();
    let mut handlers = HashMap::new();
    gather(
        program.origin.as_ref(),
        &program.statements,
        &mut files,
        &mut handlers,
    );
    let types = Types::of(program);
    let mut found = BTreeSet::new();
    for ((class, field), seen) in observed {
        let label = handlers.get(class.as_str()).and_then(|(fields, _)| {
            let field = fields.iter().find(|f| f.field == *field)?;
            field.annotation.as_ref()
        });
        if let Some(label) = label {
            let place = Place::Field(class.clone(), field.clone());
            lacks(&types, label, seen, &place, &[], &mut found);
        }
    }
    wanted.extend(found.into_iter().map(|lacking| (lacking, None)));

    let mut inserts: BTreeMap<PathBuf, (&Origin, Inserts)> = BTreeMap::new();
    let read: HashMap<&str, Lexed> = files
        .iter()
        .filter_map(|origin| {
            let lexed = crate::lexer::tokenize(&origin.source).ok()?;
            Some((&*origin.file, lexed))
        })
        .collect();
    for (lacking, here) in &wanted {
        // The file each place is in, and the token its label starts at.
        let spot = match &lacking.place {
            Place::Type(name) => files.iter().find_map(|origin| {
                let tokens = &read.get(&*origin.file)?.tokens;
                let at = tokens.windows(3).position(|t| {
                    matches!(&t[0], Token::Ident(word) if word == "type")
                        && matches!(&t[1], Token::Ident(word) if *word == *name)
                        && matches!(t[2], Token::Equals)
                })?;
                Some((*origin, at + 3))
            }),
            Place::Field(class, field) => {
                handlers.get(class.as_str()).and_then(|(fields, origin)| {
                    let origin = (*origin)?;
                    let field = fields.iter().find(|f| f.field == *field)?;
                    let at = labelled_at(read.get(&*origin.file)?, field.span?.start)?;
                    Some((origin, at))
                })
            }
            Place::Here => here.and_then(|(span, origin)| {
                let origin = files.iter().find(|o| o.file == origin.file)?;
                let at = labelled_at(read.get(&*origin.file)?, span.start)?;
                Some((*origin, at))
            }),
        };
        let Some((origin, at)) = spot else {
            continue;
        };
        let path = absolute(&origin.file);
        if !owned(&path, project) {
            continue;
        }
        if let Some(edits) = Text(&read[&*origin.file]).spot(at, &lacking.steps, false) {
            let (_, file) = inserts
                .entry(path)
                .or_insert_with(|| (origin, BTreeSet::new()));
            file.extend(edits);
        }
    }

    let mut written = BTreeMap::new();
    for (path, (origin, edits)) in inserts {
        let mut text: Vec<char> = origin.source.chars().collect();
        let count = edits.iter().filter(|(_, new)| *new != "(").count();
        for (at, new) in edits.into_iter().rev() {
            text.splice(at..at, new.chars());
        }
        let text: String = text.into_iter().collect();
        crate::lexer::tokenize(&text)
            .and_then(|lexed| crate::parser::parse(&lexed))
            .map_err(|e| {
                format!(
                    "{}: the rewritten file would not parse ({}) — not written",
                    path.display(),
                    e.msg
                )
            })?;
        std::fs::write(&path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        written.insert(path.display().to_string(), count);
    }
    Ok(written)
}

/// What goes in where, by the char it goes before.
type Inserts = BTreeSet<(usize, &'static str)>;

type Handlers<'a> = HashMap<&'a str, (&'a [Field], Option<&'a Origin>)>;

fn gather<'a>(
    origin: Option<&'a Origin>,
    statements: &'a [Stmt],
    files: &mut Vec<&'a Origin>,
    handlers: &mut Handlers<'a>,
) {
    files.extend(origin);
    for statement in statements {
        match statement {
            Stmt::HandlerDef {
                class_name, fields, ..
            } => {
                handlers.entry(class_name).or_insert((fields, origin));
            }
            Stmt::Import { body, origin, .. } => gather(Some(origin), body, files, handlers),
            _ => {}
        }
    }
}

/// Every label in `label` that was seen to be given null, or not given, and
/// does not admit it.
fn lacks(
    types: &Types,
    label: &Label,
    seen: &Label,
    place: &Place,
    steps: &[Step],
    found: &mut BTreeSet<Lacking>,
) {
    let (seen, null) = seen.clone().without_null();
    if null && !types.admits_null(label) {
        found.insert(Lacking {
            place: place.clone(),
            steps: steps.to_vec(),
        });
    }
    let Some(seen) = seen else {
        return;
    };
    let deeper = |step: Step| {
        let mut steps = steps.to_vec();
        steps.push(step);
        steps
    };
    match (label, &seen) {
        (Label::Named(name), _) => {
            // A type is its own place, and is looked into once per value.
            if let Some(def) = types.get(name) {
                lacks(types, def, &seen, &Place::Type(name.clone()), &[], found);
            }
        }
        (Label::Union(members), _) => {
            // The one member that is the kind of thing that was seen.
            let mut like = members
                .iter()
                .filter(|m| types.kind_of(m).is_some() && types.kind_of(m) == types.kind_of(&seen));
            if let (Some(one), None) = (like.next(), like.next()) {
                lacks(types, one, &seen, place, steps, found);
            }
        }
        (Label::Fields(fields) | Label::Open(fields), Label::Fields(given)) => {
            for (name, field) in fields.iter().filter(|(name, _)| name != "_class") {
                let null = Label::Named("Null".to_string());
                let of = given.iter().find(|(key, _)| key == name);
                let of = of.map_or(&null, |(_, label)| label);
                let steps = deeper(Step::Field(name.clone()));
                lacks(types, field, of, place, &steps, found);
            }
        }
        (Label::ArrayOf(a), Label::ArrayOf(b)) | (Label::ObjectOf(a), Label::ObjectOf(b)) => {
            lacks(types, a, b, place, &deeper(Step::Element), found);
        }
        _ => {}
    }
}

/// The token a label starts at, for a name declared at `start`: `name ∈ …`.
fn labelled_at(lexed: &Lexed, start: u32) -> Option<usize> {
    let name = lexed.starts.iter().position(|at| *at == start)?;
    matches!(lexed.tokens.get(name + 1), Some(Token::In)).then_some(name + 2)
}

struct Text<'a>(&'a Lexed);

impl Text<'_> {
    /// The token after the one part of a label that starts at `at`.
    fn part_end(&self, at: usize) -> Option<usize> {
        let tokens = &self.0.tokens;
        match tokens.get(at)? {
            open @ (Token::LBrace | Token::LParen) => {
                let brace = matches!(open, Token::LBrace);
                let mut depth = 0;
                for (i, token) in tokens.iter().enumerate().skip(at) {
                    match token {
                        Token::LBrace if brace => depth += 1,
                        Token::LParen if !brace => depth += 1,
                        Token::RBrace if brace => depth -= 1,
                        Token::RParen if !brace => depth -= 1,
                        _ => {}
                    }
                    if depth == 0 {
                        return Some(i + 1);
                    }
                }
                None
            }
            Token::Ident(_) => match tokens.get(at + 1) {
                Some(Token::Ident(word)) if word == "of" => self.part_end(at + 2),
                _ => Some(at + 1),
            },
            Token::Minus => Some(at + 2),
            _ => Some(at + 1),
        }
    }

    /// Where each part of the label at `at` starts: one, or every member of a
    /// union.
    fn parts(&self, at: usize, single: bool) -> Option<Vec<usize>> {
        let mut parts = vec![at];
        let mut end = self.part_end(at)?;
        while !single && matches!(self.0.tokens.get(end), Some(Token::Union)) {
            let mut next = end + 1;
            while matches!(self.0.tokens.get(next), Some(Token::Newline)) {
                next += 1;
            }
            parts.push(next);
            end = self.part_end(next)?;
        }
        Some(parts)
    }

    /// What to insert so the label at `steps` inside the one at `at` admits
    /// null. `single` is a label of one part: what follows `Array of`.
    fn spot(&self, at: usize, steps: &[Step], single: bool) -> Option<Vec<(usize, &'static str)>> {
        let (starts, ends) = (&self.0.starts, &self.0.ends);
        let parts = self.parts(at, single)?;
        let Some((step, rest)) = steps.split_first() else {
            if single && matches!(self.0.tokens.get(at), Some(Token::LParen)) {
                return self.spot(at + 1, steps, false);
            }
            let end = ends[self.part_end(*parts.last()?)? - 1] as usize;
            return Some(match single {
                true => vec![(starts[at] as usize, "("), (end, " ∪ Null)")],
                false => vec![(end, " ∪ Null")],
            });
        };
        parts.into_iter().find_map(|part| {
            let tokens = &self.0.tokens;
            match (tokens.get(part)?, step) {
                (Token::LParen, _) => self.spot(part + 1, steps, false),
                (Token::Ident(_), Step::Element)
                    if matches!(tokens.get(part + 1), Some(Token::Ident(word)) if word == "of") =>
                {
                    self.spot(part + 2, rest, true)
                }
                (Token::LBrace, Step::Field(name)) => {
                    let end = self.part_end(part)?;
                    let mut i = part + 1;
                    while i < end {
                        let labelled = matches!(tokens.get(i + 1), Some(Token::In));
                        match &tokens[i] {
                            Token::Ident(word) | Token::Str(word) if labelled => {
                                if word == name {
                                    return self.spot(i + 2, rest, false);
                                }
                                i = *self.parts(i + 2, false)?.last()?;
                                i = self.part_end(i)?;
                            }
                            _ => i += 1,
                        }
                    }
                    None
                }
                _ => None,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(path: &[&str]) -> Vec<Step> {
        path.iter()
            .map(|step| match *step {
                "[]" => Step::Element,
                name => Step::Field(name.to_string()),
            })
            .collect()
    }

    fn loosened(label: &str, path: &[&str]) -> String {
        let lexed = crate::lexer::tokenize(label).unwrap();
        let mut edits = Text(&lexed).spot(0, &steps(path), false).expect("a spot");
        edits.sort();
        let mut text: Vec<char> = label.chars().collect();
        for (at, new) in edits.into_iter().rev() {
            text.splice(at..at, new.chars());
        }
        let text: String = text.into_iter().collect();
        crate::parser::parse_label(&text).expect("still a label");
        text
    }

    #[test]
    fn a_label_is_loosened_where_the_value_lacked_it() {
        assert_eq!(loosened("Number", &[]), "Number ∪ Null");
        assert_eq!(
            loosened(
                "{ tag ∈ String, on ∈ Object of (String ∪ Particle), … }",
                &["on"]
            ),
            "{ tag ∈ String, on ∈ Object of (String ∪ Particle) ∪ Null, … }"
        );
        assert_eq!(
            loosened("Array of { x ∈ Number, y ∈ Number }", &["[]", "y"]),
            "Array of { x ∈ Number, y ∈ Number ∪ Null }"
        );
        assert_eq!(
            loosened("Array of Number", &["[]"]),
            "Array of (Number ∪ Null)"
        );
        assert_eq!(
            loosened("Array of (Number ∪ String)", &["[]"]),
            "Array of (Number ∪ String ∪ Null)"
        );
        assert_eq!(
            loosened("String ∪ { a ∈ { b ∈ Boolean } }", &["a", "b"]),
            "String ∪ { a ∈ { b ∈ Boolean ∪ Null } }"
        );
    }

    #[test]
    fn what_was_seen_says_which_labels_lack_null() {
        let source =
            "type Row = { id ∈ Number, note ∈ String }\n\nShow { rows ∈ Array of Row, title ∈ \
                      String ∪ Null } =>\n    return Ok\n";
        let program = crate::parser::parse(&crate::lexer::tokenize(source).unwrap()).unwrap();
        let types = Types::of(&program);
        let Stmt::HandlerDef { fields, .. } = &program.statements[1] else {
            panic!("a handler");
        };
        let mut found = BTreeSet::new();
        let place = Place::Field("Show".into(), "rows".into());
        let seen = crate::parser::parse_label("Array of { id ∈ Number }").unwrap();
        let label = fields[0].annotation.as_ref().unwrap();
        lacks(&types, label, &seen, &place, &[], &mut found);
        let wanted = Lacking {
            place: Place::Type("Row".into()),
            steps: steps(&["note"]),
        };
        assert_eq!(found.into_iter().collect::<Vec<_>>(), [wanted]);
    }
}
