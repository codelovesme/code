use std::collections::{BTreeSet, HashMap};

use crate::ast::{
    BinOp, EmitResult, EmitTarget, Expr, Field, FieldKey, Label, LabelValue, Program, Span, Stmt,
    UnOp, ValueKind,
};
use crate::introspection::HandlerDescription;
use crate::lexer::{tokenize, Token};
use crate::span::Origin;
use crate::types::Types;

/// Severity used by the machine-readable checker report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

/// One diagnostic produced by `code check`.
///
/// The optional context fields are deliberately structured rather than folded
/// into the message. Agents can use the stable code and fields without
/// parsing prose. `span` preserves the source range when this diagnostic came
/// from a parsed program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: &'static str,
    pub severity: Severity,
    pub message: String,
    pub handler: Option<String>,
    pub particle: Option<String>,
    pub target: Option<String>,
    pub field: Option<String>,
    pub expected: Option<String>,
    pub actual: Option<String>,
    pub suggestion: Option<String>,
    /// The source range responsible for this diagnostic, when the checker was
    /// given a parsed source program.
    pub span: Option<Span>,
    /// The source origin for `span`; linked imports carry their own origin.
    pub origin: Option<Origin>,
    /// Where the label that `span` breaks is written, when that is another
    /// place: a handler's field, in the file that declares it.
    pub declared_at: Option<(Span, Origin)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum StaticType {
    Kind(ValueKind),
    Class(String),
}

impl StaticType {
    fn name(&self) -> String {
        match self {
            Self::Kind(kind) => kind.name().to_string(),
            Self::Class(class_name) => class_name.clone(),
        }
    }
}

struct CheckContext<'a> {
    origin: Option<&'a Origin>,
    diagnostics: &'a mut Vec<Diagnostic>,
    defs: &'a Types,
}

/// Whether a value of type `actual` is of the kind `expected`. Every particle
/// is an Object.
fn is_kind(expected: ValueKind, actual: &StaticType) -> bool {
    match actual {
        StaticType::Kind(actual) => expected == *actual,
        StaticType::Class(_) => expected == ValueKind::Object,
    }
}

/// Checks statically knowable local handler calls and gradual annotations
/// without changing runtime dispatch. An open message vocabulary remains
/// valid at runtime; this command is the explicit development-time check that
/// lets an AI catch a likely typo before running the program.
///
/// `to this` is checked against the program-wide handler table, the one both
/// backends dispatch against: a linked module's top level is a top level, so
/// its handlers join that table (`interpreter::register_handlers`,
/// `codegen::declare_handlers`), and a call from any file — the entry, a
/// linked module, a module it links — reaches a handler in any other. Only
/// handlers cross files; top-level bindings stay each file's own. The table
/// is collected from the whole resolved program before any body is walked,
/// which also permits forward references. Dynamic particle expressions are
/// left alone because their class is not knowable here.
///
/// An emit to a linked native module is checked against the module's
/// contract, which is not in the program: `check_with` is handed them. Here
/// nothing is known about any module, and nothing is said about one.
pub fn check_handlers(program: &Program) -> Vec<Diagnostic> {
    check(program, None)
}

/// `check_handlers`, and every emit to a module against its contract. A
/// linked module `contracts` has nothing for is not checked, and one warning
/// names them all.
pub fn check_with(program: &Program, contracts: &Contracts) -> Vec<Diagnostic> {
    check(program, Some(contracts))
}

/// What is known of the linked native modules, by the path each was resolved
/// to (`Stmt::ImportNative`).
pub type Contracts = HashMap<String, ModuleContract>;

/// What one module says it takes and answers (`capabilities` in its
/// manifest).
#[derive(Debug, Clone)]
pub struct ModuleContract {
    pub name: String,
    /// `None` when its manifest carries no contract.
    pub handlers: Option<Vec<HandlerDescription>>,
    /// Classes beyond `handlers` are taken too, whatever they are called.
    pub other_classes: bool,
}

/// What every failed emit answers, whatever class the handler promises: a
/// `get { … }` may always ask for these.
const EXCEPTION_FIELDS: &[&str] = &["source", "message", "innerException", "at", "handler"];

fn check(program: &Program, contracts: Option<&Contracts>) -> Vec<Diagnostic> {
    // What the program is refused for whether it is checked or not. Broken
    // `type`s first: everything after is read through them.
    let (refused, labels) = crate::verify::refusals_and_labels(program);
    let (mut diagnostics, refused): (Vec<_>, Vec<_>) = refused
        .into_iter()
        .partition(|d| d.code == "type-definition");
    let defs = Types::of(program);
    let mut known = Known {
        handlers: HashMap::new(),
        contracts,
        natives: HashMap::new(),
        unknown: BTreeSet::new(),
    };
    collect_handlers(
        &program.statements,
        program.origin.as_ref(),
        &mut known.handlers,
    );
    check_file(
        &program.statements,
        &mut known,
        program.origin.as_ref(),
        &mut diagnostics,
        &defs,
    );
    // Kinds fixed by first assignment (ticket 122). A statement whose value
    // already breaks a label says so as a type mismatch, at the statement or
    // at the field in it; the same conflict is not said twice.
    let broken: Vec<(Span, Option<Origin>)> = diagnostics
        .iter()
        .filter(|d| d.code == "type-mismatch")
        .filter_map(|d| Some((d.span?, d.origin.clone())))
        .collect();
    let said = |d: &Diagnostic| {
        d.span.is_some_and(|all| {
            broken.iter().any(|(at, origin)| {
                all.start <= at.start && at.end <= all.end && *origin == d.origin
            })
        })
    };
    diagnostics.extend(
        refused
            .into_iter()
            .chain(labels)
            .filter(|d| !matches!(d.code, "type-change" | "type-mismatch") || !said(d)),
    );
    if !known.unknown.is_empty() {
        let names: Vec<String> = known.unknown.into_iter().collect();
        diagnostics.push(Diagnostic {
            code: "unchecked-module",
            severity: Severity::Warning,
            message: format!(
                "what is sent to {} was not checked: the module comes with no contract",
                names.join(", ")
            ),
            handler: None,
            particle: None,
            target: None,
            field: None,
            expected: None,
            actual: None,
            suggestion: None,
            span: None,
            origin: None,
            declared_at: None,
        });
    }
    diagnostics
}

/// What there is to say about a loaded program: its own handlers, and every
/// emit to a module against the contract installed with it. What `code
/// check` reports, and `code run` and `code build` ask first.
pub fn check_program(program: &Program) -> Vec<Diagnostic> {
    #[cfg(feature = "install")]
    {
        let entry = program.origin.as_ref().map_or("", |o| o.file.as_str());
        let mut contracts = Contracts::new();
        for (_, path) in crate::introspection::native_links(program) {
            // A manifest that cannot be read is a contract nobody has: the
            // module is reported as not checked.
            let metadata = crate::module_install::native_metadata_for(
                std::path::Path::new(entry),
                std::path::Path::new(&path),
            );
            if let Ok(Some(metadata)) = metadata {
                contracts.insert(path, metadata.contract());
            }
        }
        check_with(program, &contracts)
    }
    #[cfg(not(feature = "install"))]
    check_handlers(program)
}

/// Refuses a program with an error that can be proven before it runs: what
/// `code run` and `code build` ask before doing either. The same errors, in
/// the same places, as `code check` reports, worded like any other error
/// since a person is reading. Its stable code ends the message.
///
/// Several errors come as one text, each after the first with an `error: ` of
/// its own; whoever prints it puts the first one there, as for every error.
pub fn refuse_errors(program: &Program) -> Result<(), String> {
    let mut found = check_program(program);
    found.retain(|diagnostic| diagnostic.severity == Severity::Error);
    // As they stand in the source, the program's own file first.
    let own = program.origin.as_ref().map(|origin| &origin.file);
    found.sort_by_key(|diagnostic| {
        let file = diagnostic.origin.as_ref().map(|o| &o.file).or(own).cloned();
        (file.as_ref() != own, file, diagnostic.span.map(|s| s.start))
    });
    let errors: Vec<String> = found
        .iter()
        .map(|diagnostic| {
            let message = format!("{} [{}]", diagnostic.message, diagnostic.code);
            match diagnostic.origin.as_ref().or(program.origin.as_ref()) {
                Some(origin) => crate::span::render(
                    &origin.source,
                    &origin.file,
                    diagnostic.span.map(|span| span.start),
                    &message,
                ),
                None => message,
            }
        })
        .collect();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n\nerror: "))
    }
}

pub fn has_errors(diagnostics: &[Diagnostic]) -> bool {
    diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == Severity::Error)
}

/// The program-wide `to this` table: each class's fields, and the origin of
/// the file that declares them — a field's span is a place in that file, not
/// in the caller's.
type Handlers<'a> = HashMap<String, (&'a [Field], Option<&'a Origin>)>;

/// What an emit is checked against.
struct Known<'a> {
    handlers: Handlers<'a>,
    contracts: Option<&'a Contracts>,
    /// The native modules the file being read links, by alias.
    natives: HashMap<&'a str, &'a str>,
    /// The modules sent something with no contract to check it against.
    unknown: BTreeSet<String>,
}

/// Every handler in the resolved program, through every `Stmt::Import`
/// body, the way the backends register them. A class defined twice is refused
/// (`verify.rs`); the first definition's fields are the ones checked against.
fn collect_handlers<'a>(
    statements: &'a [Stmt],
    origin: Option<&'a Origin>,
    handlers: &mut Handlers<'a>,
) {
    for statement in statements {
        match statement {
            Stmt::HandlerDef {
                class_name, fields, ..
            } => {
                handlers
                    .entry(class_name.clone())
                    .or_insert((fields.as_slice(), origin));
            }
            Stmt::Import {
                body,
                origin: imported_origin,
                ..
            } => collect_handlers(body, Some(imported_origin), handlers),
            _ => {}
        }
    }
}

fn check_file<'a>(
    statements: &'a [Stmt],
    known: &mut Known<'a>,
    origin: Option<&Origin>,
    diagnostics: &mut Vec<Diagnostic>,
    defs: &Types,
) {
    // A file's own world for bindings: nothing from the file that linked it.
    let mut names = Names::default();
    let natives = statements
        .iter()
        .filter_map(|statement| match statement {
            Stmt::ImportNative { alias, path, .. } => Some((alias.as_str(), path.as_str())),
            _ => None,
        })
        .collect();
    let linking = std::mem::replace(&mut known.natives, natives);
    check_statements(
        statements,
        known,
        None,
        &mut names,
        origin,
        diagnostics,
        defs,
    );
    known.natives = linking;
}

/// What is known of the names in scope: the type of the value each was last
/// given, and the label each was given for good.
#[derive(Clone, Default)]
struct Names {
    types: HashMap<String, StaticType>,
    labels: HashMap<String, Label>,
}

fn check_statements<'a>(
    statements: &'a [Stmt],
    known: &mut Known<'a>,
    current_handler: Option<&str>,
    names: &mut Names,
    origin: Option<&Origin>,
    diagnostics: &mut Vec<Diagnostic>,
    defs: &Types,
) {
    for statement in statements {
        {
            let (value, span) = match statement {
                Stmt::Assign { value, span, .. } | Stmt::Return { value, span } => {
                    (Some(value), *span)
                }
                Stmt::Emit { particle, span, .. } => (Some(particle), *span),
                Stmt::Assert(value) | Stmt::Unlink(value) => (Some(value), None),
                Stmt::If { condition, .. } => (Some(condition), None),
                Stmt::Loop { over, .. } => (over.as_ref().map(|over| &over.iterable), None),
                _ => (None, None),
            };
            if let Some(value) = value {
                let mut context = CheckContext {
                    origin,
                    diagnostics,
                    defs,
                };
                check_written_labels(value, &names.types, current_handler, &mut context, span);
            }
        }
        match statement {
            Stmt::HandlerDef {
                class_name,
                fields,
                body,
            } => {
                let mut inside = Names::default();
                for field in fields {
                    if let Some(label) = &field.annotation {
                        inside.labels.insert(field.name.clone(), label.clone());
                    }
                    if let Some(known) = field
                        .annotation
                        .as_ref()
                        .and_then(|label| static_type_from_annotation(label, defs))
                    {
                        inside.types.insert(field.name.clone(), known);
                    }
                }
                check_statements(
                    body,
                    known,
                    Some(class_name),
                    &mut inside,
                    origin,
                    diagnostics,
                    defs,
                );
            }
            Stmt::Import {
                body,
                origin: imported_origin,
                ..
            } => check_file(body, known, Some(imported_origin), diagnostics, defs),
            Stmt::If { body, .. } | Stmt::Loop { body, .. } => {
                let mut nested = names.clone();
                check_statements(
                    body,
                    known,
                    current_handler,
                    &mut nested,
                    origin,
                    diagnostics,
                    defs,
                );
            }
            Stmt::Assign {
                name,
                annotation,
                value,
                span,
            } => {
                let mut context = CheckContext {
                    origin,
                    diagnostics,
                    defs,
                };
                if let Some(label) = annotation {
                    names.labels.insert(name.clone(), label.clone());
                }
                if let Some(label) = names.labels.get(name) {
                    // The label is what the variable holds from here on,
                    // whatever is given to it.
                    check_given(
                        (name, label),
                        value,
                        &names.types,
                        current_handler,
                        &mut context,
                        *span,
                    );
                    match static_type_from_annotation(label, defs) {
                        Some(known) => names.types.insert(name.clone(), known),
                        None => names.types.remove(name),
                    };
                } else if let Some(value_type) = static_type(value, &names.types) {
                    names.types.insert(name.clone(), value_type);
                } else {
                    names.types.remove(name);
                }
            }
            Stmt::Emit {
                particle,
                target,
                result,
                span,
            } => {
                let mut context = CheckContext {
                    origin,
                    diagnostics,
                    defs,
                };
                match target {
                    EmitTarget::This => check_emit(
                        particle,
                        &known.handlers,
                        current_handler,
                        &names.types,
                        &mut context,
                        *span,
                    ),
                    EmitTarget::Module(alias) => check_module_emit(
                        (particle, alias, result.as_ref()),
                        known,
                        current_handler,
                        &names.types,
                        &mut context,
                        *span,
                    ),
                    _ => {}
                }
            }
            Stmt::Return { value, span } => {
                let mut context = CheckContext {
                    origin,
                    diagnostics,
                    defs,
                };
                check_return(value, current_handler, &names.types, &mut context, *span)
            }
            _ => {}
        }
    }
}

/// `value` given to a variable that has a label: all of it, or the part a
/// `name.part = …` writes, against that part's label.
fn check_given(
    (name, label): (&str, &Label),
    value: &Expr,
    types: &HashMap<String, StaticType>,
    current_handler: Option<&str>,
    context: &mut CheckContext<'_>,
    span: Option<Span>,
) {
    let Expr::SetAt { path, value, .. } = value else {
        let named = Some(name);
        check_value_against_annotation(label, value, types, current_handler, context, named, span);
        return;
    };
    let defs = context.defs;
    let mut spelled = name.to_string();
    let mut at = defs.resolve(label);
    for key in path {
        let next = match (at, key) {
            (Label::Fields(fields) | Label::Open(fields), Expr::Str(part)) => {
                spelled.push('.');
                spelled.push_str(part);
                let found = fields.iter().find(|(field, _)| field == part);
                if found.is_none() && part != "_class" && matches!(at, Label::Fields(_)) {
                    let expected = at.spelling();
                    let message = unnamed_field(&format!("field '{spelled}'"), &expected);
                    let actual = static_type(value, types).map(|kind| kind.name());
                    context.diagnostics.push(Diagnostic {
                        code: "type-mismatch",
                        severity: Severity::Error,
                        message,
                        handler: current_handler.map(str::to_owned),
                        particle: None,
                        target: None,
                        field: Some(spelled),
                        expected: Some(expected),
                        actual,
                        suggestion: None,
                        span,
                        origin: context.origin.cloned(),
                        declared_at: None,
                    });
                    return;
                }
                found.map(|(_, label)| label)
            }
            (Label::ObjectOf(values), _) => {
                spelled.push_str("[…]");
                Some(&**values)
            }
            (Label::ArrayOf(element), key) if !matches!(key, Expr::Str(_)) => {
                spelled.push_str("[…]");
                Some(&**element)
            }
            _ => None,
        };
        let Some(next) = next else {
            return;
        };
        at = defs.resolve(next);
    }
    let named = Some(spelled.as_str());
    check_value_against_annotation(at, value, types, current_handler, context, named, span);
}

/// The labels written on the fields of the object literals in `expr`, each
/// against the value beside it.
fn check_written_labels(
    expr: &Expr,
    types: &HashMap<String, StaticType>,
    current_handler: Option<&str>,
    context: &mut CheckContext<'_>,
    span: Option<Span>,
) {
    let mut inside = |expr: &Expr| {
        check_written_labels(expr, types, current_handler, context, span);
    };
    match expr {
        Expr::Object(literal) => {
            for (key, value) in literal {
                if let FieldKey::Computed(name) = key {
                    inside(name);
                }
                inside(value);
            }
            for (at, label) in &literal.labels {
                let (key, value) = &literal[*at];
                let name = key.as_literal();
                let at = match name {
                    Some(name) => field_span(context.origin, span, name),
                    None => span,
                };
                check_value_against_annotation(
                    label,
                    value,
                    types,
                    current_handler,
                    context,
                    name,
                    at,
                );
            }
        }
        Expr::Array(items) | Expr::Interpolated(items) => items.iter().for_each(inside),
        Expr::Field(of, _) | Expr::LengthOf(of) | Expr::Unary(_, of) | Expr::Is(of, _) => {
            inside(of)
        }
        Expr::Index(left, right) | Expr::Binary(left, _, right) => {
            inside(left);
            inside(right);
        }
        Expr::Slice { value, from, to } => {
            inside(value);
            inside(from);
            inside(to);
        }
        Expr::SetAt { base, path, value } => {
            inside(base);
            path.iter().for_each(&mut inside);
            inside(value);
        }
        Expr::Number(_) | Expr::Str(_) | Expr::Bool(_) | Expr::Null | Expr::Ident(_) => {}
    }
}

/// An emit to a native module linked in this file, against its contract. A
/// particle built elsewhere is left alone, as one sent to `this` is; so is a
/// target that is a variable (`link` inside a handler).
fn check_module_emit(
    (particle, alias, result): (&Expr, &str, Option<&EmitResult>),
    known: &mut Known<'_>,
    current_handler: Option<&str>,
    types: &HashMap<String, StaticType>,
    context: &mut CheckContext<'_>,
    span: Option<Span>,
) {
    let (Some(contracts), Some(path)) = (known.contracts, known.natives.get(alias)) else {
        return;
    };
    let contract = contracts.get(*path);
    let handlers = contract.and_then(|c| c.handlers.as_ref());
    let (Some(contract), Some(handlers)) = (contract, handlers) else {
        // Its own name, or the file's when no manifest was found at all.
        let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
        let name = contract.map_or(file.split('.').next().unwrap_or(file), |c| &c.name);
        known.unknown.insert(name.to_string());
        return;
    };
    let Some(class_name) = static_particle_class(particle) else {
        return;
    };
    let module = &contract.name;
    let report = |code, message, field: Option<&str>, expected, suggestion, at| Diagnostic {
        code,
        severity: Severity::Error,
        message,
        handler: current_handler.map(str::to_owned),
        particle: Some(class_name.to_owned()),
        target: Some(alias.to_string()),
        field: field.map(str::to_owned),
        expected,
        actual: field.map(str::to_owned),
        suggestion,
        span: at,
        origin: context.origin.cloned(),
        declared_at: None,
    };
    let or_try = |suggestion: &Option<String>| match suggestion {
        Some(name) => format!(" (try '{name}')"),
        None => String::new(),
    };
    let Some(handler) = handlers.iter().find(|h| h.name == class_name) else {
        if !contract.other_classes {
            let names = handlers.iter().map(|h| h.name.as_str());
            let suggestion = closest_name(class_name, names);
            let message = format!(
                "module '{module}' has no handler named '{class_name}'{}",
                or_try(&suggestion)
            );
            let found = report("unknown-handler", message, None, None, suggestion, span);
            context.diagnostics.push(found);
        }
        return;
    };

    let listed = |names: &[&str]| Some(names.join(", "));
    let declared: Vec<&str> = handler
        .fields
        .iter()
        .map(|field| field.wire_name.as_str())
        .collect();
    let mut found = Vec::new();
    let mut labelled = Vec::new();
    for (name, value) in static_object_fields(particle).unwrap_or_default() {
        if name == "_class" {
            continue;
        }
        match handler.fields.iter().find(|field| field.wire_name == name) {
            Some(field) => {
                // A label this compiler cannot read says nothing: the
                // contract may be a newer one's.
                let label = field.type_name.as_deref();
                if let Some(Ok(label)) = label.map(crate::parser::parse_label) {
                    labelled.push((label, value, name));
                }
            }
            None if handler.other_fields => {}
            None => {
                let suggestion = closest_name(name, declared.iter().copied())
                    // One field and one name for it: that is the one meant.
                    .or_else(|| match declared.as_slice() {
                        [only] => Some(only.to_string()),
                        _ => None,
                    });
                // Nothing like it: what there is, instead.
                let hint = match &suggestion {
                    None if !declared.is_empty() => format!(" (it takes {})", declared.join(", ")),
                    _ => or_try(&suggestion),
                };
                let message =
                    format!("'{class_name}' of module '{module}' has no field '{name}'{hint}");
                let expected = listed(&declared);
                let field = Some(name);
                found.push(report(
                    "unknown-field",
                    message,
                    field,
                    expected,
                    suggestion,
                    field_span(context.origin, span, name),
                ));
            }
        }
    }
    if let (Some(EmitResult::Fields(asked)), Some(class), Some(answered)) =
        (result, &handler.result_class, &handler.result_fields)
    {
        let answered: Vec<&str> = answered.iter().map(|f| f.wire_name.as_str()).collect();
        for field in asked {
            let name = field.field.as_str();
            if name == "_class" || answered.contains(&name) || EXCEPTION_FIELDS.contains(&name) {
                continue;
            }
            let suggestion =
                closest_name(name, answered.iter().copied()).or_else(|| {
                    match answered.as_slice() {
                        [only] => Some(only.to_string()),
                        _ => None,
                    }
                });
            let message = format!(
                "'{class}', the answer to '{class_name}' of module '{module}', has no field \
                 '{name}'{}",
                or_try(&suggestion)
            );
            let expected = listed(&answered);
            let at = field.span.or(span);
            found.push(report(
                "unknown-field",
                message,
                Some(name),
                expected,
                suggestion,
                at,
            ));
        }
    }
    context.diagnostics.extend(found);
    for (label, value, name) in labelled {
        let before = context.diagnostics.len();
        let named = Some(name);
        let at = field_span(context.origin, span, name);
        check_value_against_annotation(&label, value, types, current_handler, context, named, at);
        for mismatch in &mut context.diagnostics[before..] {
            mismatch.message = format!("'{class_name}' of module '{module}': {}", mismatch.message);
            mismatch.particle = Some(class_name.to_owned());
            mismatch.target = Some(alias.to_string());
        }
    }
}

fn check_emit(
    particle: &Expr,
    handlers: &Handlers<'_>,
    current_handler: Option<&str>,
    types: &HashMap<String, StaticType>,
    context: &mut CheckContext<'_>,
    span: Option<Span>,
) {
    if let Some(actual_name) = static_non_particle_type(particle, types) {
        context.diagnostics.push(Diagnostic {
            code: "non-particle",
            severity: Severity::Error,
            message: format!(
                "emit requires a particle, but the statically known value is {actual_name}"
            ),
            handler: current_handler.map(str::to_owned),
            particle: None,
            target: Some("this".to_string()),
            field: None,
            expected: Some("particle".to_string()),
            actual: Some(actual_name),
            suggestion: None,
            span,
            origin: context.origin.cloned(),
            declared_at: None,
        });
        return;
    }
    let Some(class_name) = static_particle_class(particle) else {
        return;
    };
    let Some(&(fields, declared_in)) = handlers.get(class_name) else {
        let suggestion = closest_name(class_name, handlers.keys().map(String::as_str));
        context.diagnostics.push(Diagnostic {
            code: "unknown-handler",
            severity: Severity::Error,
            message: match &suggestion {
                Some(name) => format!(
                    "no handler named '{class_name}' is defined for `to this` (try '{name}')"
                ),
                None => format!("no handler named '{class_name}' is defined for `to this`"),
            },
            handler: current_handler.map(str::to_owned),
            particle: Some(class_name.to_owned()),
            target: Some("this".to_string()),
            field: None,
            expected: None,
            actual: None,
            suggestion,
            span,
            origin: context.origin.cloned(),
            declared_at: None,
        });
        return;
    };

    let Some(object_fields) = static_object_fields(particle) else {
        return;
    };
    let declared: HashMap<&str, &Field> = fields
        .iter()
        .map(|field| (field.field.as_str(), field))
        .collect();

    for &(field_name, value) in &object_fields {
        if field_name == "_class" {
            continue;
        }
        let Some(field) = declared.get(field_name) else {
            let suggestion = closest_name(field_name, declared.keys().copied());
            let expected = fields
                .iter()
                .map(|field| field.field.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            context.diagnostics.push(Diagnostic {
                code: "unknown-field",
                severity: Severity::Error,
                message: match &suggestion {
                    Some(name) => format!(
                        "handler '{class_name}' does not declare field '{field_name}' (try '{name}')"
                    ),
                    None => format!(
                        "handler '{class_name}' does not declare field '{field_name}'"
                    ),
                },
                handler: current_handler.map(str::to_owned),
                particle: Some(class_name.to_owned()),
                target: Some("this".to_string()),
                field: Some(field_name.to_owned()),
                expected: Some(expected),
                actual: Some(field_name.to_owned()),
                suggestion,
                span: field_span(context.origin, span, field_name),
                origin: context.origin.cloned(),
                declared_at: None,
            });
            continue;
        };
        if let Some(annotation) = &field.annotation {
            let before = context.diagnostics.len();
            let at = field_span(context.origin, span, field_name);
            check_value_against_annotation(
                annotation,
                value,
                types,
                current_handler,
                context,
                Some(field_name),
                at,
            );
            for mismatch in &mut context.diagnostics[before..] {
                mismatch.declared_at = field.span.zip(declared_in.cloned());
            }
        }
    }

    // A field the emit leaves out arrives as null, and null fits every label
    // (ticket 122) — so a labelled field is not a required one. With every
    // field labelled to the leaf, requiring them would turn every optional
    // field in the apps into an error.
}

/// Where an emit's particle gives `name`, from the name to the end of its
/// value: read again from the emit's own text, since the tree keeps no place
/// for a field. The whole emit when it is not found.
fn field_span(origin: Option<&Origin>, emit: Option<Span>, name: &str) -> Option<Span> {
    let whole = emit?;
    let given = || {
        let length = whole.end.checked_sub(whole.start)? as usize;
        let source = origin?.source.chars();
        let text: String = source.skip(whole.start as usize).take(length).collect();
        let lexed = tokenize(&text).ok()?;
        let mut depth = 0;
        let mut start = None;
        for (i, token) in lexed.tokens.iter().enumerate() {
            let closes = matches!(token, Token::RBrace | Token::RBracket | Token::RParen);
            let parts = matches!(token, Token::Comma | Token::Newline);
            if let (Some(from), 1, true) = (start, depth, closes || parts) {
                let to = lexed.ends[i - 1];
                return Some(Span::new(whole.start + from, whole.start + to));
            }
            match token {
                Token::LBrace | Token::LBracket | Token::LParen => depth += 1,
                _ if closes => {
                    depth -= 1;
                    if depth == 0 {
                        return None;
                    }
                }
                Token::Ident(word)
                    if depth == 1
                        && start.is_none()
                        && word == name
                        && matches!(lexed.tokens.get(i + 1), Some(Token::Equals | Token::In)) =>
                {
                    start = Some(lexed.starts[i]);
                }
                _ => {}
            }
        }
        None
    };
    given().or(emit)
}

fn check_return(
    value: &Expr,
    current_handler: Option<&str>,
    types: &HashMap<String, StaticType>,
    context: &mut CheckContext<'_>,
    span: Option<Span>,
) {
    let Some(actual_name) = static_non_particle_type(value, types) else {
        return;
    };
    context.diagnostics.push(Diagnostic {
        code: "non-particle",
        severity: Severity::Error,
        message: format!(
            "handler return requires a particle, but the statically known value is {actual_name}"
        ),
        handler: current_handler.map(str::to_owned),
        particle: None,
        target: None,
        field: None,
        expected: Some("particle".to_string()),
        actual: Some(actual_name),
        suggestion: None,
        span,
        origin: context.origin.cloned(),
        declared_at: None,
    });
}

fn check_value_against_annotation(
    annotation: &Label,
    value: &Expr,
    types: &HashMap<String, StaticType>,
    current_handler: Option<&str>,
    context: &mut CheckContext<'_>,
    field: Option<&str>,
    span: Option<Span>,
) {
    let Some(mismatch) = label_mismatch(annotation, value, types, context.defs, 0) else {
        return;
    };
    // Where inside the value it went wrong, as a path from the field or
    // binding the label is on: `fish.x`, `shapes[2].op`.
    let at = match (field, mismatch.path.is_empty()) {
        (Some(field), _) => format!("field '{field}{}'", mismatch.path),
        (None, true) => "value for the annotated binding".to_string(),
        (None, false) => format!("'{}' of the annotated binding", &mismatch.path[1..]),
    };
    let expected = mismatch.expected;
    let actual_name = mismatch.actual;
    let message = if mismatch.unnamed {
        unnamed_field(&at, &expected)
    } else {
        format!("{at} expects {expected}, but the statically known value is {actual_name}")
    };
    context.diagnostics.push(Diagnostic {
        code: "type-mismatch",
        severity: Severity::Error,
        message,
        handler: current_handler.map(str::to_owned),
        particle: None,
        target: None,
        field: field.map(str::to_owned),
        expected: Some(expected),
        actual: Some(actual_name),
        suggestion: None,
        span,
        origin: context.origin.cloned(),
        declared_at: None,
    });
}

fn unnamed_field(at: &str, expected: &str) -> String {
    format!("{at} is not in its label {expected} — a label names every field, to the last one")
}

/// Where a statically known value does not fit a label, and how.
struct Mismatch {
    path: String,
    expected: String,
    actual: String,
    /// A field the label does not name at all, rather than one of the wrong
    /// kind; `expected` is then the label it is missing from.
    unnamed: bool,
}

/// Checks `value` against `label` as far as it is known here: a literal is
/// walked into — every field of an object literal, every element of a list
/// literal — anything else only by its type. null fits every label (ticket
/// 122), and `Any` fits everything. A `type`'s name stands for its label
/// (`defs`); `depth` stops a type that is only itself (`type A = B`,
/// `type B = A`) from being followed for ever.
fn label_mismatch(
    label: &Label,
    value: &Expr,
    types: &HashMap<String, StaticType>,
    defs: &Types,
    depth: usize,
) -> Option<Mismatch> {
    if depth > 64 {
        return None;
    }
    let actual = static_type(value, types)?;
    if matches!(actual, StaticType::Kind(ValueKind::Null)) {
        return None;
    }
    let wrong = |expected: String| {
        Some(Mismatch {
            path: String::new(),
            expected,
            actual: actual.name(),
            unnamed: false,
        })
    };
    let inside = |path: String, found: Mismatch| Mismatch {
        path: format!("{path}{}", found.path),
        ..found
    };
    let fits = |label: &Label, value: &Expr| label_mismatch(label, value, types, defs, depth + 1);
    // Against a set of written values, the value itself says more than its
    // type: `"purple"`, not String.
    let written = || {
        match value {
            Expr::Str(text) => Some(LabelValue::Str(text.clone())),
            Expr::Number(n) => Some(LabelValue::Number(*n)),
            Expr::Bool(b) => Some(LabelValue::Bool(*b)),
            _ => None,
        }
        .map(|v| Label::Value(v).spelling())
    };
    match label {
        Label::Named(name) if name == "Any" => None,
        Label::Named(name) => {
            if let Some(def) = defs.get(name) {
                return fits(def, value).map(|found| Mismatch {
                    // Said in the type's own name when the whole value is
                    // the wrong one; the inner label when a part is.
                    expected: if found.path.is_empty() && !found.unnamed {
                        name.clone()
                    } else {
                        found.expected
                    },
                    ..found
                });
            }
            // A name that is no type is refused where it is written
            // (`verify.rs`); there is nothing to check a value against.
            let kind = ValueKind::parse(name)?;
            if is_kind(kind, &actual) {
                None
            } else {
                wrong(name.clone())
            }
        }
        Label::Fields(fields) | Label::Open(fields) => {
            if !is_kind(ValueKind::Object, &actual) {
                return wrong(label.spelling());
            }
            let Expr::Object(literal) = value else {
                return None;
            };
            // A label naming `_class` is about particles; an object literal
            // without one is not one.
            let has_class = literal
                .iter()
                .any(|(key, _)| matches!(key, FieldKey::Literal(name) if name == "_class"));
            if !has_class && fields.iter().any(|(field, _)| field == "_class") {
                return Some(Mismatch {
                    path: String::new(),
                    expected: label.spelling(),
                    actual: "an object with no `_class`".to_string(),
                    unnamed: false,
                });
            }
            for (key, field_value) in literal {
                let FieldKey::Literal(name) = key else {
                    continue;
                };
                match fields.iter().find(|(field, _)| field == name) {
                    Some((_, field_label)) => {
                        if let Some(found) = fits(field_label, field_value) {
                            return Some(inside(format!(".{name}"), found));
                        }
                    }
                    // A particle's class is not one of the fields a closed
                    // label lists, and an open label allows any other.
                    None if name == "_class" || matches!(label, Label::Open(_)) => {}
                    None => {
                        return Some(Mismatch {
                            path: format!(".{name}"),
                            expected: label.spelling(),
                            actual: "a field".to_string(),
                            unnamed: true,
                        })
                    }
                }
            }
            None
        }
        Label::ArrayOf(element) => {
            if !is_kind(ValueKind::Array, &actual) {
                return wrong(label.spelling());
            }
            let Expr::Array(items) = value else {
                return None;
            };
            items.iter().enumerate().find_map(|(i, item)| {
                fits(element, item).map(|found| inside(format!("[{i}]"), found))
            })
        }
        Label::ObjectOf(element) => {
            if !is_kind(ValueKind::Object, &actual) {
                return wrong(label.spelling());
            }
            let Expr::Object(literal) = value else {
                return None;
            };
            literal.iter().find_map(|(key, item)| {
                let name = match key {
                    FieldKey::Literal(name) => format!(".{name}"),
                    FieldKey::Computed(_) => "[…]".to_string(),
                };
                fits(element, item).map(|found| inside(name, found))
            })
        }
        Label::Union(members) => {
            let mut misses = Vec::new();
            for member in members {
                // A member the value fits ends the search: it is in the union.
                misses.push(fits(member, value)?);
            }
            // A member the value's type matched and a part of it did not is
            // the one to point into; otherwise the whole union is missed.
            misses
                .into_iter()
                .find(|found| !found.path.is_empty())
                .or_else(|| {
                    Some(Mismatch {
                        actual: written().unwrap_or_else(|| actual.name()),
                        ..wrong(label.spelling())?
                    })
                })
        }
        Label::Value(expected) => {
            let matches_kind = is_kind(expected.kind(), &actual);
            let same = match (expected, value) {
                (LabelValue::Str(a), Expr::Str(b)) => a == b,
                (LabelValue::Number(a), Expr::Number(b)) => a == b,
                (LabelValue::Bool(a), Expr::Bool(b)) => a == b,
                // Not written down here: its type is all that is known.
                _ => matches_kind,
            };
            if same {
                None
            } else {
                Some(Mismatch {
                    actual: written().unwrap_or_else(|| actual.name()),
                    ..wrong(label.spelling())?
                })
            }
        }
    }
}

/// What a label lets the checker assume about a value — nothing for `Any`,
/// or for a union of several types. One that names the class of a particle
/// (`{ _class ∈ "Reply", … }`) says which.
fn static_type_from_annotation(annotation: &Label, defs: &Types) -> Option<StaticType> {
    if let Label::Fields(fields) | Label::Open(fields) = defs.resolve(annotation) {
        let class = fields.iter().find(|(name, _)| name == "_class");
        if let Some((_, Label::Value(LabelValue::Str(class)))) = class {
            return Some(StaticType::Class(class.clone()));
        }
    }
    defs.kind_of(annotation).map(StaticType::Kind)
}

fn static_non_particle_type(expr: &Expr, types: &HashMap<String, StaticType>) -> Option<String> {
    if matches!(expr, Expr::Unary(_, _)) {
        return match static_type(expr, types)? {
            StaticType::Class(_) => None,
            StaticType::Kind(kind) => Some(kind.name().to_string()),
        };
    }
    if matches!(
        expr,
        Expr::Ident(_)
            | Expr::Field(_, _)
            | Expr::Index(_, _)
            | Expr::Slice { .. }
            | Expr::SetAt { .. }
    ) {
        return None;
    }
    if expr_contains_dynamic_value(expr) {
        return None;
    }
    let actual = static_type(expr, types)?;
    match actual {
        StaticType::Class(_) => None,
        StaticType::Kind(ValueKind::Object) => {
            let Expr::Object(fields) = expr else {
                return None;
            };
            let definitely_not_a_particle = fields.iter().all(|(key, value)| match key {
                FieldKey::Literal(name) if name == "_class" => matches!(
                    value,
                    Expr::Number(_) | Expr::Bool(_) | Expr::Null | Expr::Array(_) | Expr::Object(_)
                ),
                FieldKey::Literal(_) => true,
                FieldKey::Computed(_) => false,
            });
            definitely_not_a_particle.then(|| "Object".to_string())
        }
        StaticType::Kind(kind) => Some(kind.name().to_string()),
    }
}

fn expr_contains_dynamic_value(expr: &Expr) -> bool {
    match expr {
        Expr::Ident(_)
        | Expr::Field(_, _)
        | Expr::Index(_, _)
        | Expr::Slice { .. }
        | Expr::SetAt { .. } => true,
        Expr::Array(_) | Expr::Object(_) => false,
        Expr::Number(_) | Expr::Str(_) | Expr::Interpolated(_) | Expr::Bool(_) | Expr::Null => {
            false
        }
        Expr::LengthOf(value) | Expr::Unary(_, value) => expr_contains_dynamic_value(value),
        Expr::Binary(left, _, right) => {
            expr_contains_dynamic_value(left) || expr_contains_dynamic_value(right)
        }
        Expr::Is(value, _) => expr_contains_dynamic_value(value),
    }
}

fn static_type(expr: &Expr, types: &HashMap<String, StaticType>) -> Option<StaticType> {
    match expr {
        Expr::Number(_) => Some(StaticType::Kind(ValueKind::Number)),
        Expr::Str(_) | Expr::Interpolated(_) => Some(StaticType::Kind(ValueKind::String)),
        Expr::Bool(_) => Some(StaticType::Kind(ValueKind::Boolean)),
        Expr::Null => Some(StaticType::Kind(ValueKind::Null)),
        Expr::Ident(name) => types.get(name).cloned(),
        Expr::Array(_) => Some(StaticType::Kind(ValueKind::Array)),
        Expr::Object(fields) => match static_particle_class(expr) {
            Some(class_name) => Some(StaticType::Class(class_name.to_string())),
            None => {
                let _ = fields;
                Some(StaticType::Kind(ValueKind::Object))
            }
        },
        Expr::Field(_, _) | Expr::Index(_, _) | Expr::Slice { .. } => None,
        // Setting a part keeps the kind — an array stays an array — and the
        // class, unless the part set is the class itself.
        Expr::SetAt { base, path, .. } => match static_type(base, types)? {
            StaticType::Class(_)
                if path
                    .iter()
                    .any(|key| !matches!(key, Expr::Str(k) if k != "_class")) =>
            {
                Some(StaticType::Kind(ValueKind::Object))
            }
            known => Some(known),
        },
        Expr::LengthOf(_) => Some(StaticType::Kind(ValueKind::Number)),
        Expr::Binary(left, op, right) => static_binary_type(left, *op, right, types),
        Expr::Unary(op, value) => static_unary_type(*op, value, types),
        Expr::Is(_, _) => Some(StaticType::Kind(ValueKind::Boolean)),
    }
}

fn static_unary_type(
    op: UnOp,
    value: &Expr,
    types: &HashMap<String, StaticType>,
) -> Option<StaticType> {
    match (op, static_type(value, types)?) {
        (UnOp::Neg, StaticType::Kind(ValueKind::Number)) => {
            Some(StaticType::Kind(ValueKind::Number))
        }
        (UnOp::Not, StaticType::Kind(ValueKind::Boolean)) => {
            Some(StaticType::Kind(ValueKind::Boolean))
        }
        _ => None,
    }
}

fn static_binary_type(
    left: &Expr,
    op: BinOp,
    right: &Expr,
    types: &HashMap<String, StaticType>,
) -> Option<StaticType> {
    match op {
        BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge => {
            Some(StaticType::Kind(ValueKind::Boolean))
        }
        BinOp::And | BinOp::Or => match (static_type(left, types), static_type(right, types)) {
            (
                Some(StaticType::Kind(ValueKind::Boolean)),
                Some(StaticType::Kind(ValueKind::Boolean)),
            ) => Some(StaticType::Kind(ValueKind::Boolean)),
            _ => None,
        },
        BinOp::Sub | BinOp::Mul | BinOp::Div => {
            match (static_type(left, types), static_type(right, types)) {
                (
                    Some(StaticType::Kind(ValueKind::Number)),
                    Some(StaticType::Kind(ValueKind::Number)),
                ) => Some(StaticType::Kind(ValueKind::Number)),
                _ => None,
            }
        }
        BinOp::Add => match (static_type(left, types), static_type(right, types)) {
            // Anything added to a list is one more element, a text too.
            (Some(StaticType::Kind(ValueKind::Array)), _)
            | (_, Some(StaticType::Kind(ValueKind::Array))) => {
                Some(StaticType::Kind(ValueKind::Array))
            }
            // A text with something unknown may be such a list.
            (Some(StaticType::Kind(ValueKind::String)), Some(_))
            | (Some(_), Some(StaticType::Kind(ValueKind::String))) => {
                Some(StaticType::Kind(ValueKind::String))
            }
            (
                Some(StaticType::Kind(ValueKind::Number)),
                Some(StaticType::Kind(ValueKind::Number)),
            ) => Some(StaticType::Kind(ValueKind::Number)),
            (
                Some(StaticType::Kind(ValueKind::Object)),
                Some(StaticType::Kind(ValueKind::Object)),
            ) => Some(StaticType::Kind(ValueKind::Object)),
            _ => None,
        },
    }
}

fn static_particle_class(expr: &Expr) -> Option<&str> {
    let Expr::Object(fields) = expr else {
        return None;
    };
    fields.iter().find_map(|(key, value)| {
        if !matches!(key, FieldKey::Literal(name) if name == "_class") {
            return None;
        }
        match value {
            Expr::Str(class_name) => Some(class_name.as_str()),
            _ => None,
        }
    })
}

fn static_object_fields(expr: &Expr) -> Option<Vec<(&str, &Expr)>> {
    let Expr::Object(fields) = expr else {
        return None;
    };
    Some(
        fields
            .iter()
            .filter_map(|(key, value)| match key {
                FieldKey::Literal(name) => Some((name.as_str(), value)),
                FieldKey::Computed(_) => None,
            })
            .collect(),
    )
}

pub(crate) fn closest_name<'a, I>(needle: &str, candidates: I) -> Option<String>
where
    I: IntoIterator<Item = &'a str>,
{
    candidates
        .into_iter()
        .filter_map(|candidate| {
            let distance = edit_distance(needle, candidate);
            let limit = (needle.chars().count() / 3).max(2);
            (distance <= limit).then_some((distance, candidate))
        })
        .min_by(|(left_distance, left_name), (right_distance, right_name)| {
            left_distance
                .cmp(right_distance)
                .then_with(|| left_name.cmp(right_name))
        })
        .map(|(_, candidate)| candidate.to_string())
}

fn edit_distance(left: &str, right: &str) -> usize {
    let right: Vec<char> = right.chars().collect();
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    for (left_index, left_char) in left.chars().enumerate() {
        let mut current = vec![left_index + 1];
        for (right_index, right_char) in right.iter().enumerate() {
            let cost = usize::from(left_char != *right_char);
            current.push(
                (current[right_index] + 1)
                    .min(previous[right_index + 1] + 1)
                    .min(previous[right_index] + cost),
            );
        }
        previous = current;
    }
    previous[right.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lexer, parser};

    fn parse(source: &str) -> Program {
        let lexed = lexer::tokenize(source).expect("tokenize source");
        parser::parse(&lexed).expect("parse source")
    }

    #[test]
    fn catches_a_static_local_handler_typo() {
        let program = parse("Known {} =>\n    return Ack {}\n\nemit Unknown {} to this\n");
        let diagnostics = check_handlers(&program);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "unknown-handler");
        assert_eq!(diagnostics[0].particle.as_deref(), Some("Unknown"));
    }

    #[test]
    fn leaves_dynamic_particles_for_runtime_dispatch() {
        let program =
            parse("Known {} =>\n    return Ack {}\n\nparticle = Known {}\nemit particle to this\n");
        assert!(check_handlers(&program).is_empty());
    }

    /// Labels say what is inside, to the last field (ticket 122): a wrong
    /// leaf is found and named by its path.
    #[test]
    fn checks_nested_labels_to_the_leaf() {
        let source = "Move { fish ∈ { x ∈ Number, y ∈ Number }, by ∈ Number } =>\n    return Ack {}\n\nemit Move { fish = { x = 1, y = \"two\" }, by = 3 } to this\n";
        let diagnostics = check_handlers(&parse(source));
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert_eq!(diagnostics[0].code, "type-mismatch");
        assert_eq!(diagnostics[0].expected.as_deref(), Some("Number"));
        assert_eq!(diagnostics[0].actual.as_deref(), Some("String"));
        assert!(
            diagnostics[0].message.contains("field 'fish.y'"),
            "{}",
            diagnostics[0].message
        );
    }

    #[test]
    fn checks_list_elements_and_map_values() {
        let source = "shapes ∈ Array of { op ∈ String, x ∈ Number } = [{ op = \"dot\", x = 1 }, { op = 2, x = 3 }]\ncounts ∈ Object of Number = { a = 1, b = \"x\" }\ngrid ∈ Array of Array of Number = [[1, 2], [3, true]]\n";
        let diagnostics = check_handlers(&parse(source));
        let messages: Vec<&str> = diagnostics.iter().map(|d| d.message.as_str()).collect();
        assert_eq!(diagnostics.len(), 3, "{messages:?}");
        assert!(messages[0].contains("'shapes[1].op'"), "{}", messages[0]);
        assert!(messages[1].contains("'counts.b'"), "{}", messages[1]);
        assert!(messages[2].contains("'grid[1][1]'"), "{}", messages[2]);
    }

    #[test]
    fn null_fits_every_label_and_any_fits_everything() {
        let source = "count ∈ Number = null\nfish ∈ { x ∈ Number, y ∈ Number } = { x = null, y = 2 }\nreading ∈ Any = \"on\"\nreading = 5\nboxes ∈ Array of { w ∈ Number } = [null, { w = 1 }]\n";
        let diagnostics = check_handlers(&parse(source));
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
    }

    #[test]
    fn a_field_the_label_does_not_name_is_reported() {
        let source = "point ∈ { x ∈ Number, y ∈ Number } = { x = 1, y = 2, z = 3 }\n";
        let diagnostics = check_handlers(&parse(source));
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert!(
            diagnostics[0]
                .message
                .contains("'point.z' is not in its label"),
            "{}",
            diagnostics[0].message
        );
    }

    #[test]
    fn labels_read_back_the_way_they_are_written() {
        let source = "Draw { shapes ∈ Array of { op ∈ String, at ∈ { x ∈ Number } }, counts ∈ Object of Number, tag ∈ Any } =>\n    return Ack {}\n";
        let program = parse(source);
        let Stmt::HandlerDef { fields, .. } = &program.statements[0] else {
            panic!("expected a handler");
        };
        let spelled: Vec<String> = fields
            .iter()
            .map(|f| f.annotation.as_ref().unwrap().spelling())
            .collect();
        assert_eq!(
            spelled,
            [
                "Array of { op ∈ String, at ∈ { x ∈ Number } }",
                "Object of Number",
                "Any"
            ]
        );
    }

    #[test]
    fn of_stays_an_ordinary_name_outside_a_label() {
        let source = "parts = { of = 1, array = 2 }\nassert parts.of = 1\nlist ∈ Array = [1]\n";
        assert!(check_handlers(&parse(source)).is_empty());
    }

    #[test]
    fn a_label_field_without_its_own_label_is_refused() {
        let lexed = lexer::tokenize("Move { fish ∈ { x, y } } =>\n    return Ack {}\n").unwrap();
        let error = parser::parse(&lexed).unwrap_err();
        assert!(
            error.msg.contains("field 'x' in a label needs one too"),
            "{}",
            error.msg
        );
    }

    #[test]
    fn checks_annotated_assignments() {
        let source = "count ∈ Number = \"three\"\n";
        let program = parse(source);
        let diagnostics = check_handlers(&program);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "type-mismatch");
        assert_eq!(diagnostics[0].expected.as_deref(), Some("Number"));
        assert_eq!(diagnostics[0].actual.as_deref(), Some("String"));
        assert_eq!(
            diagnostics[0].span,
            Some(crate::ast::Span {
                start: 0,
                end: source.trim_end().chars().count() as u32,
            })
        );
    }

    #[test]
    fn checks_handler_fields_and_suggests_typos() {
        let source =
            "Grade { score ∈ Number } =>\n    return Ack {}\n\nemit Grade { score = \"bad\", scoer = 1 } to this\n";
        let program = parse(source);
        let diagnostics = check_handlers(&program);
        assert_eq!(diagnostics.len(), 2);
        assert_eq!(diagnostics[0].code, "type-mismatch");
        // With no text to look for the field in, all of the emit.
        let emit = "emit Grade { score = \"bad\", scoer = 1 } to this";
        let end = source.trim_end().chars().count();
        assert_eq!(
            diagnostics[0].span,
            Some(Span::new((end - emit.chars().count()) as u32, end as u32))
        );
        assert_eq!(diagnostics[1].code, "unknown-field");
        assert_eq!(diagnostics[1].suggestion.as_deref(), Some("score"));
        let emit_start = source
            .find("emit")
            .map(|byte_offset| source[..byte_offset].chars().count())
            .unwrap() as u32;
        let emit_end = source.trim_end().chars().count() as u32;
        assert_eq!(
            diagnostics[1].span,
            Some(crate::ast::Span {
                start: emit_start,
                end: emit_end,
            })
        );
    }

    #[test]
    fn a_field_left_out_is_null_and_null_fits_its_label() {
        let source = "Grade { score ∈ Number } =>\n    return Ack {}\n\nemit Grade {} to this\n";
        assert!(check_handlers(&parse(source)).is_empty());
    }

    #[test]
    fn attaches_the_emit_boundary_to_unknown_handler_diagnostics() {
        let source = "emit Unknown {} to this\n";
        let program = parse(source);
        let diagnostics = check_handlers(&program);
        assert_eq!(
            diagnostics[0].span,
            Some(crate::ast::Span {
                start: 0,
                end: source.trim_end().chars().count() as u32,
            })
        );
    }

    /// The `(text, declared)` a report points at, through a real origin.
    fn places(source: &str) -> Vec<(String, Option<String>)> {
        let origin = Origin {
            file: "main.code".into(),
            source: source.into(),
        };
        let mut program = parse(source);
        program.origin = Some(origin);
        let cut = |span: Span| -> String {
            let length = (span.end - span.start) as usize;
            source
                .chars()
                .skip(span.start as usize)
                .take(length)
                .collect()
        };
        check_handlers(&program)
            .into_iter()
            .map(|d| (cut(d.span.unwrap()), d.declared_at.map(|(at, _)| cut(at))))
            .collect()
    }

    #[test]
    fn a_wrong_field_is_reported_where_the_emit_gives_it() {
        let source = "Greet { who ∈ String, times ∈ Number } =>
    return Ok {}

n = 5
emit Greet { who = 5, times = 1 } to this get a
emit Greet { times = 1, who = n } to this get b
if n = 5
    emit Greet {
        times = { who = \"}\" }
        whom = \"é\"
        who = [
            1
        ]
    } to this get c
";
        let who = Some("who ∈ String".to_string());
        let times = Some("times ∈ Number".to_string());
        let found = places(source);
        assert_eq!(
            found,
            [
                ("who = 5".to_string(), who.clone()),
                ("who = n".to_string(), who.clone()),
                ("times = { who = \"}\" }".to_string(), times),
                ("whom = \"é\"".to_string(), None),
                ("who = [\n            1\n        ]".to_string(), who),
            ]
        );
    }

    #[test]
    fn reports_a_static_non_particle_emit_boundary() {
        let source = "emit 5 to this\n";
        let program = parse(source);
        let diagnostics = check_handlers(&program);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "non-particle");
        assert_eq!(
            diagnostics[0].span,
            Some(crate::ast::Span {
                start: 0,
                end: source.trim_end().chars().count() as u32,
            })
        );
    }

    #[test]
    fn reports_a_static_unary_non_particle_from_a_known_binding() {
        let program = parse("x = 1\nemit -x to this\n");
        let diagnostics = check_handlers(&program);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "non-particle");
        assert_eq!(diagnostics[0].actual.as_deref(), Some("Number"));
    }

    #[test]
    fn leaves_unchecked_unary_operands_dynamic() {
        let program = parse("other ∈ Any = 1\nx = other\nemit -x to this\n");
        assert!(check_handlers(&program).is_empty());
    }

    #[test]
    fn does_not_check_static_values_sent_to_non_this_targets() {
        let program = parse("emit 5 to core\n");
        assert!(check_handlers(&program).is_empty());
    }

    #[test]
    fn leaves_dynamic_particle_values_unchecked() {
        let program = parse("particle = 5\nemit particle to this\n");
        assert!(check_handlers(&program).is_empty());
    }

    #[test]
    fn leaves_dynamic_particle_classes_unchecked() {
        let program = parse("class_name = \"Point\"\nemit { _class = class_name } to this\n");
        assert!(check_handlers(&program).is_empty());
    }

    #[test]
    fn reports_a_static_non_particle_handler_return() {
        let program = parse("Known {} =>\n    return 5\n");
        let diagnostics = check_handlers(&program);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "non-particle");
        assert_eq!(diagnostics[0].handler.as_deref(), Some("Known"));
        assert_eq!(
            diagnostics[0].span,
            Some(crate::ast::Span {
                start: "Known {} =>\n    ".chars().count() as u32,
                end: "Known {} =>\n    return 5".chars().count() as u32,
            })
        );
    }
}
