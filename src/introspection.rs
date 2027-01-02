// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
use crate::ast::{Body, Expr, Program, Stmt};
use crate::span::Origin;

/// The statically discoverable shape of one source handler.
///
/// This is intentionally smaller than a type system. It reports the names an
/// agent needs in order to construct the input particle, while leaving runtime
/// dispatch and the language's permissive message semantics unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "install", derive(serde::Serialize, serde::Deserialize))]
pub struct HandlerDescription {
    pub name: String,
    /// The comment right above it, without its bars: what it is for, in its
    /// author's words.
    #[cfg_attr(
        feature = "install",
        serde(default, skip_serializing_if = "String::is_empty")
    )]
    pub comment: String,
    pub fields: Vec<FieldDescription>,
    /// Whether it reads fields beyond `fields`, whatever they are called —
    /// one that passes a particle on, say. Only a module's contract says so.
    #[cfg_attr(
        feature = "install",
        serde(default, skip_serializing_if = "std::ops::Not::not")
    )]
    pub other_fields: bool,
    /// Each class it answers, with its fields. An `Exception` is every
    /// handler's to answer, and is not listed.
    #[cfg_attr(
        feature = "install",
        serde(default, skip_serializing_if = "Vec::is_empty")
    )]
    pub answers: Vec<AnswerDescription>,
    /// Whether it answers classes beyond `answers`: one that hands on what
    /// somebody else said, or a source handler that returns what no `return`
    /// of it writes out.
    #[cfg_attr(
        feature = "install",
        serde(default, skip_serializing_if = "std::ops::Not::not")
    )]
    pub other_answers: bool,
}

/// One class a handler answers. A field's type says whether it may be left
/// out: when it takes null. A source handler's have no type here.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "install", derive(serde::Serialize, serde::Deserialize))]
pub struct AnswerDescription {
    pub name: String,
    pub fields: Vec<FieldDescription>,
    /// Whether it has fields beyond `fields`, whatever they are called.
    #[cfg_attr(
        feature = "install",
        serde(default, skip_serializing_if = "std::ops::Not::not")
    )]
    pub other_fields: bool,
}

/// One field in a handler's input particle.
///
/// `wire_name` is the field the sender puts in the particle. `binding_name` is
/// the name the handler body reads after an optional `as` rename. Native module
/// contracts may omit the binding name because there is no source body whose
/// local naming can be observed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "install", derive(serde::Serialize, serde::Deserialize))]
pub struct FieldDescription {
    pub wire_name: String,
    #[cfg_attr(
        feature = "install",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub binding_name: Option<String>,
    #[cfg_attr(
        feature = "install",
        serde(rename = "type", default, skip_serializing_if = "Option::is_none")
    )]
    pub type_name: Option<String>,
}

/// A link of a module written in Code that a program may use something else
/// for (`use mine for its`), and the classes the module sends there.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "install", derive(serde::Serialize, serde::Deserialize))]
pub struct LinkDescription {
    pub name: String,
    pub sends: Vec<String>,
}

/// The capability data shown for one module. `None` means the module did not
/// declare that capability; an empty collection means it explicitly declared
/// that it has none. That distinction prevents an agent from mistaking absent
/// metadata for a safety guarantee.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleCapabilityDescription {
    pub effects: Option<Vec<String>>,
    pub configuration: Option<ConfigurationDescription>,
    pub timeouts: Option<Vec<TimeoutDescription>>,
    pub handler_contracts: Option<Vec<HandlerDescription>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigurationDescription {
    pub handler: String,
    pub fields: Option<Vec<FieldDescription>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeoutDescription {
    pub handler: String,
    pub milliseconds: u64,
}

/// A module in the catalog. Source modules get contracts from their handler
/// declarations. Native modules get only the names and metadata explicitly
/// supplied by their manifest; missing native metadata stays empty/unknown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleDescription {
    pub name: String,
    pub kind: ModuleKind,
    pub handlers: Vec<String>,
    pub capabilities: ModuleCapabilityDescription,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleKind {
    Source,
    Native,
}

impl ModuleKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Native => "native",
        }
    }
}

/// Collects source handlers in deterministic source order.
///
/// Resolved `.code` modules appear as `Stmt::Import` bodies, so walking those
/// bodies makes the catalog cover the same source tree that the loader gives
/// to both execution backends. Native modules are deliberately absent here:
/// their handler contracts are not present in the AST and must come from
/// machine-readable module metadata rather than guesses.
pub fn describe_handlers(program: &Program) -> Vec<HandlerDescription> {
    let mut handlers = Vec::new();
    let comments = Comments::of(&program.starts, program.origin.as_ref());
    collect_handlers(&program.statements, &comments, &mut handlers);
    handlers
}

/// Describes the source modules represented by a resolved program. Each module
/// keeps its own direct handlers while `describe_handlers` remains the flat,
/// backwards-compatible source-order catalog used by existing callers.
pub fn describe_source_modules(program: &Program) -> Vec<ModuleDescription> {
    let mut modules = Vec::new();
    let name = program
        .origin
        .as_ref()
        .map(|origin| origin.file.clone())
        .unwrap_or_else(|| "<entry>".to_string());
    let comments = Comments::of(&program.starts, program.origin.as_ref());
    collect_source_module(&name, &program.statements, &comments, &mut modules);
    modules
}

/// Returns native links in deterministic source order. The loader keeps native
/// imports inside the source module body that declared them, so walking imports
/// here mirrors handler discovery without inspecting or opening native bytes.
pub fn native_links(program: &Program) -> Vec<(String, String)> {
    let mut links = Vec::new();
    collect_native_links(&program.statements, &mut links);
    links
}

fn collect_native_links(statements: &[Stmt], links: &mut Vec<(String, String)>) {
    for statement in statements {
        match statement {
            Stmt::ImportNative {
                alias,
                path,
                opens: true,
                ..
            } => links.push((alias.clone(), path.clone())),
            Stmt::Import { body, .. } => collect_native_links(body, links),
            _ => {}
        }
    }
}

fn collect_source_module(
    name: &str,
    statements: &[Stmt],
    comments: &Comments,
    modules: &mut Vec<ModuleDescription>,
) {
    let handlers = direct_handlers(statements, comments);
    modules.push(ModuleDescription {
        name: name.to_string(),
        kind: ModuleKind::Source,
        handlers: handlers
            .iter()
            .map(|handler| handler.name.clone())
            .collect(),
        capabilities: ModuleCapabilityDescription {
            effects: None,
            configuration: None,
            timeouts: None,
            handler_contracts: Some(handlers),
        },
    });
    for statement in statements {
        if let Stmt::Import { body, origin, .. } = statement {
            let comments = Comments::of_linked(body, origin);
            collect_source_module(&origin.file, body, &comments, modules);
        }
    }
}

fn direct_handlers(statements: &[Stmt], comments: &Comments) -> Vec<HandlerDescription> {
    let each = statements.iter().enumerate();
    each.filter_map(|(at, statement)| described(statement, comments.above(at)))
        .collect()
}

fn collect_handlers(
    statements: &[Stmt],
    comments: &Comments,
    handlers: &mut Vec<HandlerDescription>,
) {
    for (at, statement) in statements.iter().enumerate() {
        match statement {
            Stmt::Import { body, origin, .. } => {
                collect_handlers(body, &Comments::of_linked(body, origin), handlers)
            }
            other => handlers.extend(described(other, comments.above(at))),
        }
    }
}

/// The comments of one file, by the statement each stands above.
#[derive(Default)]
pub(crate) struct Comments<'a> {
    source: Vec<char>,
    starts: &'a [u32],
}

impl<'a> Comments<'a> {
    /// Of the file whose statements start at `starts`.
    pub(crate) fn of(starts: &'a [u32], origin: Option<&Origin>) -> Self {
        let source = origin.map_or_else(Vec::new, |origin| origin.source.chars().collect());
        Self { source, starts }
    }

    pub(crate) fn of_linked(body: &'a Body, origin: &Origin) -> Self {
        Self::of(&body.starts, Some(origin))
    }

    /// The comment lines right above statement `at`, without their bars.
    pub(crate) fn above(&self, at: usize) -> String {
        let start = self.starts.get(at);
        start.map_or_else(String::new, |at| comment_above(&self.source, *at as usize))
    }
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

/// What `statement` says it takes and answers, when it is a handler, and the
/// `comment` above it.
pub(crate) fn described(statement: &Stmt, comment: String) -> Option<HandlerDescription> {
    let Stmt::HandlerDef {
        class_name,
        fields,
        open,
        body,
    } = statement
    else {
        return None;
    };
    let mut handler = HandlerDescription {
        name: class_name.clone(),
        comment,
        fields: fields
            .iter()
            .map(|field| FieldDescription {
                wire_name: field.field.clone(),
                binding_name: Some(field.name.clone()),
                type_name: field.annotation.as_ref().map(|label| label.spelling()),
            })
            .collect(),
        other_fields: *open,
        answers: Vec::new(),
        other_answers: false,
    };
    returned(body, &mut handler);
    Some(handler)
}

/// The particles written out in the `return`s of `statements`, as answers of
/// `handler`: each class once, with the fields any of them has.
fn returned(statements: &[Stmt], handler: &mut HandlerDescription) {
    for statement in statements {
        match statement {
            Stmt::Return { value, .. } => {
                let Some((class, fields)) = written_out(value) else {
                    handler.other_answers = true;
                    continue;
                };
                if class == "Exception" {
                    continue;
                }
                let answers = &mut handler.answers;
                let at = answers.iter().position(|answer| answer.name == class);
                let at = at.unwrap_or_else(|| {
                    answers.push(AnswerDescription {
                        name: class.to_string(),
                        fields: Vec::new(),
                        other_fields: false,
                    });
                    answers.len() - 1
                });
                for name in fields {
                    if !answers[at].fields.iter().any(|f| f.wire_name == name) {
                        answers[at].fields.push(FieldDescription {
                            wire_name: name.to_string(),
                            binding_name: None,
                            type_name: None,
                        });
                    }
                }
            }
            Stmt::If { body, .. } | Stmt::Loop { body, .. } | Stmt::OnFailure { body, .. } => {
                returned(body, handler)
            }
            _ => {}
        }
    }
}

/// The class of a particle written in place, and the names of its fields.
fn written_out(expr: &Expr) -> Option<(&str, Vec<&str>)> {
    let Expr::Object(fields) = expr else {
        return None;
    };
    let class = fields
        .iter()
        .find_map(|(key, value)| match (key.as_literal(), value) {
            (Some("_class"), Expr::Str(name)) => Some(name.as_str()),
            _ => None,
        })?;
    let names = fields.iter().filter_map(|(key, _)| key.as_literal());
    Some((class, names.filter(|name| *name != "_class").collect()))
}

/// Every module name a program emits to (`send … to <name>`, not `core`,
/// `this` or `base`), sorted, each once — what a host has to furnish before
/// the program can run. A name may also be an ordinary binding holding an
/// address from a `link` that ran inside a handler; this cannot tell, and
/// reports it too. `code_abi.h` item 14's loaded programs use it to refuse,
/// before anything runs, a program asking for a module nobody offers.
pub fn module_targets(program: &Program) -> Vec<String> {
    fn walk(statements: &[Stmt], found: &mut std::collections::BTreeSet<String>) {
        for statement in statements {
            match statement {
                Stmt::Send {
                    target: crate::ast::EmitTarget::Module(name),
                    ..
                }
                | Stmt::Emit {
                    target: Some(crate::ast::EmitTarget::Module(name)),
                    ..
                } => {
                    found.insert(name.clone());
                }
                Stmt::If { body, .. }
                | Stmt::Loop { body, .. }
                | Stmt::Import { body, .. }
                | Stmt::OnFailure { body, .. }
                | Stmt::HandlerDef { body, .. } => walk(body, found),
                _ => {}
            }
        }
    }
    let mut found = std::collections::BTreeSet::new();
    walk(&program.statements, &mut found);
    found.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lexer, parser};

    #[test]
    fn describes_wire_names_and_body_aliases() {
        let source = "Greet { who ∈ String as person } =>\n    return Greeting {}\n";
        let lexed = lexer::tokenize(source).expect("tokenize source");
        let program = parser::parse(&lexed).expect("parse source");

        assert_eq!(
            describe_handlers(&program),
            vec![HandlerDescription {
                name: "Greet".to_string(),
                comment: String::new(),
                fields: vec![FieldDescription {
                    wire_name: "who".to_string(),
                    binding_name: Some("person".to_string()),
                    type_name: Some("String".to_string()),
                }],
                other_fields: false,
                answers: vec![AnswerDescription {
                    name: "Greeting".to_string(),
                    fields: Vec::new(),
                    other_fields: false,
                }],
                other_answers: false,
            }]
        );
    }

    #[test]
    fn a_comment_is_the_lines_right_above() {
        let source: Vec<char> = "a = 1 | not this\n| One.\n|\n|  Two.\nGo =>"
            .chars()
            .collect();
        assert_eq!(comment_above(&source, source.len() - 5), "One.\n\n Two.");
        assert_eq!(comment_above(&source, 0), "");
    }

    #[test]
    fn describes_every_answer_that_is_written_out() {
        let source = "One {} =>\n    answer = First {}\n    return answer\n\nTwo { n ∈ Number } =>\n    if n = 1, return First { a = 1 }\n    if n = 2, return First { b = 1 }\n    if n = 3, return Exception { message = \"three\" }\n    return Second\n";
        let lexed = lexer::tokenize(source).expect("tokenize source");
        let program = parser::parse(&lexed).expect("parse source");
        let told: Vec<_> = describe_handlers(&program)
            .into_iter()
            .map(|handler| {
                let answers = handler.answers.into_iter().map(|answer| {
                    let fields = answer.fields.into_iter().map(|field| field.wire_name);
                    (answer.name, fields.collect::<Vec<_>>().join(" "))
                });
                (answers.collect::<Vec<_>>(), handler.other_answers)
            })
            .collect();
        let two = [("First", "a b"), ("Second", "")];
        let two = two.map(|(class, fields)| (class.to_string(), fields.to_string()));
        assert_eq!(told, [(vec![], true), (two.to_vec(), false)]);
    }
}
