// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! `code doc`: a project's handlers, or a module's, as a page.
//!
//! It says what `code handlers` says, for a person: every handler in source
//! order, the fields it takes with their types, what it answers, and the
//! comment above it. Nothing is guessed, and nothing in the page depends on
//! when or where it was made: the same source gives the same bytes.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::ast::{Expr, Program, Stmt};
use crate::introspection::{describe_handlers, FieldDescription, HandlerDescription};
use crate::span::Origin;

pub struct Page {
    pub title: String,
    /// Under the title: a module's version, or nothing.
    pub note: String,
    pub parts: Vec<Part>,
    /// The native modules a project links, and what each takes.
    pub modules: Vec<(String, Vec<String>)>,
}

/// One file of a project, or all of a module.
pub struct Part {
    pub title: String,
    pub types: Vec<Entry<String>>,
    pub handlers: Vec<Entry<HandlerDescription>>,
}

/// One thing, with the comment above it.
pub struct Entry<T> {
    pub item: T,
    pub comment: String,
}

/// The comment lines right above `at` (a char offset), without their bars.
pub fn comment_above(source: &[char], at: usize) -> String {
    let start_of = |at: usize| {
        let newline = source[..at].iter().rposition(|c| *c == '\n');
        newline.map_or(0, |newline| newline + 1)
    };
    let mut line = start_of(at.min(source.len()));
    let mut found = Vec::new();
    while line > 0 {
        let above = start_of(line - 1);
        let text: String = source[above..line - 1].iter().collect();
        let Some(comment) = text.trim().strip_prefix('|') else {
            break;
        };
        found.push(comment.strip_prefix(' ').unwrap_or(comment).to_string());
        line = above;
    }
    found.reverse();
    found.join("\n")
}

/// The page of a resolved program: a part for each file that has something to
/// say, the program's own first and then each it links, in source order.
pub fn of_program(program: &Program, title: &str, home: &Path) -> Page {
    let mut parts = Vec::new();
    let mut seen = HashSet::new();
    if let Some(origin) = &program.origin {
        of_file(
            &program.statements,
            &program.starts,
            origin,
            home,
            &mut seen,
            &mut parts,
        );
    }
    Page {
        title: title.to_string(),
        note: String::new(),
        parts,
        modules: Vec::new(),
    }
}

fn of_file(
    statements: &[Stmt],
    starts: &[u32],
    origin: &Origin,
    home: &Path,
    seen: &mut HashSet<String>,
    parts: &mut Vec<Part>,
) {
    // A file two others link is one file.
    if !seen.insert(origin.file.clone()) {
        return;
    }
    let source: Vec<char> = origin.source.chars().collect();
    let mut part = Part {
        title: shown(&origin.file, home),
        types: Vec::new(),
        handlers: Vec::new(),
    };
    let mut linked = Vec::new();
    for (at, statement) in statements.iter().enumerate() {
        let comment = || comment_above(&source, starts.get(at).copied().unwrap_or(0) as usize);
        match statement {
            Stmt::TypeDef { name, label } => part.types.push(Entry {
                item: format!("type {name} = {}", label.spelling()),
                comment: comment(),
            }),
            Stmt::HandlerDef { body, .. } => {
                let alone = Program {
                    statements: vec![statement.clone()],
                    type_names: Vec::new(),
                    starts: vec![0],
                    origin: None,
                };
                let mut handler = describe_handlers(&alone).remove(0);
                handler.result_fields = handler
                    .result_class
                    .as_ref()
                    .map(|_| answered(body))
                    .filter(|fields| !fields.is_empty());
                part.handlers.push(Entry {
                    item: handler,
                    comment: comment(),
                });
            }
            Stmt::Import { body, origin, .. } => linked.push((body, origin)),
            _ => {}
        }
    }
    if !part.types.is_empty() || !part.handlers.is_empty() {
        parts.push(part);
    }
    for (body, origin) in linked {
        of_file(&body.statements, &body.starts, origin, home, seen, parts);
    }
}

/// `file` as somebody in the project names it.
fn shown(file: &str, home: &Path) -> String {
    let home = crate::paths::canonical(home).unwrap_or_else(|_| home.to_path_buf());
    let path = crate::paths::canonical(Path::new(file)).unwrap_or_else(|_| file.into());
    let inside = path.strip_prefix(&home).map(|path| path.display());
    inside
        .map_or_else(|_| file.to_string(), |path| path.to_string())
        .replace('\\', "/")
}

/// The fields of every `return Class { … }` in a handler, which are all of
/// one class when the handler is said to answer one.
fn answered(body: &[Stmt]) -> Vec<FieldDescription> {
    fn walk(body: &[Stmt], found: &mut Vec<FieldDescription>) {
        for statement in body {
            match statement {
                Stmt::Return {
                    value: Expr::Object(fields),
                    ..
                } => {
                    let names = fields.iter().filter_map(|(key, _)| key.as_literal());
                    for name in names.filter(|name| *name != "_class") {
                        if !found.iter().any(|field| field.wire_name == name) {
                            found.push(FieldDescription {
                                wire_name: name.to_string(),
                                binding_name: None,
                                type_name: None,
                            });
                        }
                    }
                }
                Stmt::If { body, .. } | Stmt::Loop { body, .. } => walk(body, found),
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    walk(body, &mut found);
    found
}

/// The page of a published module, from its `module.json`.
#[cfg(feature = "install")]
pub fn of_module(manifest: &crate::module_install::Manifest) -> Result<Page, String> {
    let name = &manifest.name;
    let capabilities = manifest.capabilities.as_ref();
    let handlers = capabilities
        .and_then(|capabilities| capabilities.handler_contracts.clone())
        .ok_or_else(|| format!("the manifest of '{name}' does not say what its handlers take"))?;
    let handlers = handlers.into_iter().map(|handler| Entry {
        comment: match manifest.setup.as_ref() == Some(&handler.name) {
            true => "Sent first: the others answer after it.".to_string(),
            false => String::new(),
        },
        item: handler,
    });
    Ok(Page {
        title: name.clone(),
        note: format!("Version {}", manifest.version),
        parts: vec![Part {
            title: String::new(),
            types: Vec::new(),
            handlers: handlers.collect(),
        }],
        modules: Vec::new(),
    })
}

fn escaped(text: &str) -> String {
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    text.replace('>', "&gt;").replace('"', "&quot;")
}

/// A comment as paragraphs, an empty line between two of them, with what is
/// in backticks as code. A paragraph that is indented keeps its lines.
fn prose(comment: &str) -> String {
    let mut out = String::new();
    let mut lines: Vec<&str> = Vec::new();
    for line in comment.lines().chain([""]) {
        if !line.trim().is_empty() {
            lines.push(line);
            continue;
        }
        if lines.is_empty() {
            continue;
        }
        if lines.iter().all(|line| line.starts_with("  ")) {
            out.push_str(&format!("<pre>{}</pre>\n", escaped(&lines.join("\n"))));
        } else {
            let text = escaped(&lines.join("\n"));
            let pieces: Vec<&str> = text.split('`').collect();
            let mut said = String::new();
            for (at, piece) in pieces.iter().enumerate() {
                // An odd backtick out is a backtick.
                match at % 2 == 1 && at + 1 < pieces.len() {
                    true => said.push_str(&format!("<code>{piece}</code>")),
                    false if at % 2 == 1 => said.push_str(&format!("`{piece}")),
                    false => said.push_str(piece),
                }
            }
            out.push_str(&format!("<p>{said}</p>\n"));
        }
        lines.clear();
    }
    out
}

fn particle(class: &str, fields: &[FieldDescription], more: bool) -> String {
    let mut said: Vec<String> = fields
        .iter()
        .map(|field| match &field.type_name {
            Some(label) => format!("{} ∈ {label}", field.wire_name),
            None => field.wire_name.clone(),
        })
        .collect();
    if more {
        said.push("…".to_string());
    }
    match said.is_empty() {
        true => class.to_string(),
        false => format!("{class} {{ {} }}", said.join(", ")),
    }
}

/// The inside of the page: everything but the document around it.
pub fn fragment(page: &Page) -> String {
    let mut out = format!("<h1>{}</h1>\n", escaped(&page.title));
    if !page.note.is_empty() {
        out.push_str(&format!(
            "<p class=\"doc-note\">{}</p>\n",
            escaped(&page.note)
        ));
    }
    // A class may be handled in several files, and is a place in each.
    let mut times: HashMap<&str, usize> = HashMap::new();
    let mut places = Vec::new();
    for part in &page.parts {
        for handler in &part.handlers {
            let name = handler.item.name.as_str();
            let nth = times.entry(name).or_default();
            *nth += 1;
            places.push(match nth {
                1 => name.to_string(),
                nth => format!("{name}-{nth}"),
            });
        }
    }
    if places.is_empty() {
        out.push_str("<p>There are no handlers here.</p>\n");
    } else {
        // By file, when there is more than one.
        let files = page.parts.iter().filter(|part| !part.handlers.is_empty());
        let several = files.clone().count() > 1;
        let mut places = places.iter();
        for part in files {
            if several {
                out.push_str(&format!(
                    "<p class=\"doc-file\">{}</p>\n",
                    escaped(&part.title)
                ));
            }
            out.push_str("<ul class=\"doc-contents\">\n");
            for handler in &part.handlers {
                let place = escaped(places.next().expect("one for each handler"));
                let name = escaped(&handler.item.name);
                out.push_str(&format!("<li><a href=\"#{place}\">{name}</a></li>\n"));
            }
            out.push_str("</ul>\n");
        }
    }
    let mut places = places.iter();
    for part in &page.parts {
        if !part.title.is_empty() {
            out.push_str(&format!("<h2>{}</h2>\n", escaped(&part.title)));
        }
        // Straight under the title when there is no file between.
        let level = if part.title.is_empty() { "h2" } else { "h3" };
        for entry in &part.types {
            out.push_str(&format!("<pre>{}</pre>\n", escaped(&entry.item)));
            out.push_str(&prose(&entry.comment));
        }
        for entry in &part.handlers {
            let handler = &entry.item;
            let place = escaped(places.next().expect("one for each handler"));
            let name = escaped(&handler.name);
            out.push_str(&format!(
                "<section id=\"{place}\">\n<{level}>{name}</{level}>\n"
            ));
            let takes = particle(&handler.name, &handler.fields, handler.other_fields);
            out.push_str(&format!("<pre>{}</pre>\n", escaped(&takes)));
            out.push_str(&prose(&entry.comment));
            if let Some(class) = &handler.result_class {
                let fields = handler.result_fields.as_deref().unwrap_or(&[]);
                let answer = escaped(&particle(class, fields, false));
                out.push_str(&format!("<p>Answers <code>{answer}</code></p>\n"));
            }
            out.push_str("</section>\n");
        }
    }
    if !page.modules.is_empty() {
        out.push_str("<h2>Linked modules</h2>\n<ul>\n");
        for (name, handlers) in &page.modules {
            let handlers: Vec<_> = handlers
                .iter()
                .map(|handler| format!("<code>{}</code>", escaped(handler)))
                .collect();
            let takes = match handlers.is_empty() {
                true => String::new(),
                false => format!(": {}", handlers.join(", ")),
            };
            out.push_str(&format!(
                "<li><strong>{}</strong>{takes}</li>\n",
                escaped(name)
            ));
        }
        out.push_str("</ul>\n");
    }
    out
}

const STYLE: &str = "\
:root { color-scheme: light dark; }
body { max-width: 46rem; margin: 2rem auto; padding: 0 1rem; line-height: 1.55;
  font-family: system-ui, sans-serif; }
pre, code { font-family: ui-monospace, monospace; font-size: 0.92em; }
pre { white-space: pre-wrap; overflow-wrap: anywhere; padding: 0.6rem 0.8rem; border-radius: 6px;
  background: color-mix(in srgb, currentColor 8%, transparent); }
h2 { margin-top: 2.5rem; border-bottom: 1px solid color-mix(in srgb, currentColor 20%, transparent); }
.doc-contents { columns: 12rem; padding-left: 1.2rem; }
.doc-note { opacity: 0.7; }
.doc-file { margin: 1rem 0 0.2rem; font-weight: 600; }
";

/// The page as a file of its own, with nothing to fetch.
pub fn document(page: &Page) -> String {
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>{}</title>\n<style>\n{STYLE}</style>\n</head>\n<body>\n{}</body>\n</html>\n",
        escaped(&page.title),
        fragment(page)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comment_is_the_lines_right_above() {
        let source: Vec<char> = "a = 1 | not this\n| One.\n|\n|  Two.\nGo =>"
            .chars()
            .collect();
        assert_eq!(comment_above(&source, source.len() - 5), "One.\n\n Two.");
        assert_eq!(comment_above(&source, 0), "");
    }

    #[test]
    fn a_comment_is_read_as_prose() {
        assert_eq!(
            prose("One `a < b`\nmore.\n\n  kept\n  as is\n\nan odd ` here"),
            "<p>One <code>a &lt; b</code>\nmore.</p>\n<pre>  kept\n  as is</pre>\n\
             <p>an odd ` here</p>\n"
        );
    }
}
