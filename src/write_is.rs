// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! `code check --write-is`: rewrites a program written before `is` asked for a
//! class (#240), when `∈` answered both questions.
//!
//! A name after `∈` that is no type was the class of that name. The tests
//! become `is` and `is not`; in a label, where only a type may stand, the
//! class is written out as the type it is: `{ _class ∈ "Name", … }`. What is
//! a type is the whole program's to say, so this goes by the loaded program
//! and not by the text of one file. Every answer stays what it was.
//!
//! Only the project's own files are written, as with `--write-types`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::ast::{Program, Stmt, TypeName};
use crate::span::Origin;
use crate::types::Types;
use crate::write_types::{absolute, owned};

/// How many places were rewritten, per file.
pub fn write_is(program: &Program, project: &Path) -> Result<BTreeMap<String, usize>, String> {
    let types = Types::of(program);
    let mut files: BTreeMap<PathBuf, (&Origin, Vec<&TypeName>)> = BTreeMap::new();
    collect(
        program.origin.as_ref(),
        &program.type_names,
        &program.statements,
        &types,
        project,
        &mut files,
    );
    let mut written = BTreeMap::new();
    for (path, (origin, names)) in files {
        let mut text: Vec<char> = origin.source.chars().collect();
        let count = names.len();
        // From the end, so the places before stay where they are.
        for TypeName { name, span, sign } in names.into_iter().rev() {
            let (span, new) = match sign {
                Some(sign) if sign.negated => (&sign.span, "is not".to_string()),
                Some(sign) => (&sign.span, "is".to_string()),
                None => (span, format!("{{ _class ∈ \"{name}\", … }}")),
            };
            text.splice(span.start as usize..span.end as usize, new.chars());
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

/// The names to rewrite in each of the project's files, in the order they are
/// written. A file linked twice is read twice and written once.
fn collect<'a>(
    origin: Option<&'a Origin>,
    names: &'a [TypeName],
    statements: &'a [Stmt],
    types: &Types,
    project: &Path,
    files: &mut BTreeMap<PathBuf, (&'a Origin, Vec<&'a TypeName>)>,
) {
    if let Some(origin) = origin {
        let path = absolute(&origin.file);
        let wrong: Vec<_> = names.iter().filter(|n| !types.is_type(&n.name)).collect();
        if !wrong.is_empty() && owned(&path, project) {
            files.entry(path).or_insert((origin, wrong));
        }
    }
    for statement in statements {
        if let Stmt::Import { body, origin, .. } = statement {
            collect(Some(origin), &body.type_names, body, types, project, files);
        }
    }
}
