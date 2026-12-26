// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
use std::collections::{BTreeSet, HashMap};

use crate::ast::{
    in_a_sentence, BinOp, EmitResult, EmitTarget, Expr, Field, FieldKey, Label, LabelValue,
    Program, Span, Stmt, UnOp, ValueKind,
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
    /// The label that would take the value if it said `∪ Null`, when null or
    /// a field left out is all that is wrong: what `--write-types` adds.
    pub lacking: Option<Lacking>,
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
pub(crate) const EXCEPTION_FIELDS: &[&str] =
    &["source", "message", "innerException", "at", "handler"];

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
        (&program.statements, &program.starts),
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
        .filter(|d| matches!(d.code, "type-mismatch" | "missing-field" | "unknown-field"))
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
    // A program refused for a part of a value is not doubted for it too.
    let refused: Vec<(Option<Span>, Option<Origin>)> = diagnostics
        .iter()
        .map(|d| (d.span, d.origin.clone()))
        .collect();
    let doubts = crate::doubts::found(program, contracts, &known.handlers, &defs);
    // One of the whole statement repeats the error found in a part of it.
    let repeats = |d: &Diagnostic| {
        d.severity == Severity::Error
            && d.span.is_some_and(|all| {
                refused.iter().any(|(at, origin)| {
                    at.is_some_and(|at| all.start <= at.start && at.end <= all.end)
                        && *origin == d.origin
                })
            })
    };
    let new = |d: &Diagnostic| !refused.contains(&(d.span, d.origin.clone())) && !repeats(d);
    diagnostics.extend(doubts.into_iter().filter(new));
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
            lacking: None,
        });
    }
    diagnostics
}

/// What there is to say about a loaded program: its own handlers, and every
/// emit to a module against the contract installed with it. What `code
/// check` reports, and `code run` and `code build` ask first.
pub fn check_program(program: &Program) -> Vec<Diagnostic> {
    #[cfg(feature = "install")]
    return check_with(program, &contracts_of(program));
    #[cfg(not(feature = "install"))]
    check_handlers(program)
}

/// What came installed with each native module `program` links, by its path.
pub(crate) fn contracts_of(program: &Program) -> Contracts {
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
        contracts
    }
    #[cfg(not(feature = "install"))]
    {
        let _ = program;
        Contracts::new()
    }
}

/// Set by `code test` for the fixtures it runs. A fixture links the part of a
/// program it is about, and that part may tell handlers of the rest, which are
/// not there: no mistake of the part. The fixture's own emits are held to what
/// it links, and so is every emit when the program itself is run or built.
pub const PART_TESTED: &str = "CODE_PART_TESTED";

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
    if std::env::var_os(PART_TESTED).is_some() {
        found.retain(|diagnostic| {
            let linked = diagnostic
                .origin
                .as_ref()
                .is_some_and(|o| Some(&o.file) != own);
            !(linked
                && diagnostic.code == "unknown-handler"
                && diagnostic.target.as_deref() == Some("this"))
        });
    }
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
/// Each handler's fields, the file they are written in, and whether the list
/// is open.
pub(crate) type Handlers<'a> = HashMap<String, (&'a [Field], Option<&'a Origin>, bool)>;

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
                class_name,
                fields,
                open,
                ..
            } => {
                handlers
                    .entry(class_name.clone())
                    .or_insert((fields.as_slice(), origin, *open));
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
    (statements, starts): (&'a [Stmt], &[u32]),
    known: &mut Known<'a>,
    origin: Option<&Origin>,
    diagnostics: &mut Vec<Diagnostic>,
    defs: &Types,
) {
    // A file's own world for bindings: nothing from the file that linked it.
    let mut names = Names::default();
    for statement in statements {
        if let Stmt::Assign {
            name,
            annotation: Some(label),
            ..
        } = statement
        {
            let label = names.file.entry(name.clone()).or_insert(label.clone());
            if let Some(known) = static_type_from_annotation(label, defs) {
                names.file_types.insert(name.clone(), known);
            }
        }
    }
    let natives = statements
        .iter()
        .filter_map(|statement| match statement {
            Stmt::ImportNative { alias, path, .. } => Some((alias.as_str(), path.as_str())),
            _ => None,
        })
        .collect();
    let linking = std::mem::replace(&mut known.natives, natives);
    check_statements(
        (statements, starts),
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
    /// What the file's own labelled names are, which its handlers see.
    file: HashMap<String, Label>,
    file_types: HashMap<String, StaticType>,
}

fn check_statements<'a>(
    (statements, starts): (&'a [Stmt], &[u32]),
    known: &mut Known<'a>,
    current_handler: Option<&str>,
    names: &mut Names,
    origin: Option<&Origin>,
    diagnostics: &mut Vec<Diagnostic>,
    defs: &Types,
) {
    for (i, statement) in statements.iter().enumerate() {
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
                // A condition has no span of its own: the text from where its
                // statement starts.
                let place = span.or(starts.get(i).map(|start| Span::new(*start, u32::MAX)));
                check_reads(value, names, current_handler, &mut context, place);
            }
        }
        match statement {
            Stmt::HandlerDef {
                class_name,
                fields,
                open,
                body,
            } => {
                // What `core` sends it is known, and nobody hears of a
                // `Trace` that is refused.
                let given = crate::flows::TRACE_FIELDS.iter();
                let more = given.filter(|name| !crate::entry::names(fields, name));
                if let Some(more) = more.take(1).find(|_| class_name == "Trace" && !open) {
                    let names = fields.iter().map(|field| field.field.as_str()).collect();
                    let at = fields.first().and_then(|field| field.span);
                    let found = unnamed_by(None, class_name, more, names, at, origin);
                    diagnostics.push(Diagnostic {
                        message: format!(
                            "handler 'Trace' is given '{more}' too — end its fields with `…`, or \
                             name it"
                        ),
                        suggestion: None,
                        lacking: Some(Lacking {
                            place: Place::Rest(class_name.clone()),
                            steps: Vec::new(),
                        }),
                        ..found
                    });
                }
                let mut inside = Names {
                    types: names.file_types.clone(),
                    labels: names.file.clone(),
                    ..Names::default()
                };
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
                    (body, &body.starts),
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
            } => check_file(
                (body, &body.starts),
                known,
                Some(imported_origin),
                diagnostics,
                defs,
            ),
            Stmt::If { body, .. } | Stmt::Loop { body, .. } => {
                let mut nested = names.clone();
                if let Stmt::Loop {
                    over: Some(over), ..
                } = statement
                {
                    // The loop's name is the list's element, whose type the
                    // list's label says.
                    if let Some(element) = element_label(&over.iterable, names, defs) {
                        nested.labels.insert(over.value.clone(), element);
                    }
                }
                check_statements(
                    (body, &body.starts),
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
                } else if let Some(value_type) = static_type(value, &names.types)
                    // null decides nothing.
                    .filter(|kind| *kind != StaticType::Kind(ValueKind::Null))
                {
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
                    EmitTarget::Core => {
                        check_core_emit(particle, current_handler, &mut context, *span)
                    }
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
    let mut at = vec![label];
    for key in path {
        let name = match key {
            Expr::Str(part) => Some(part.as_str()),
            _ => None,
        };
        let inside = part_labels(&at, name, defs);
        if let (Part::Unnamed(closed), Some(part)) = (&inside, name) {
            let found = unnamed_part(&spelled, part, closed, current_handler, context, span);
            context.diagnostics.push(found);
        }
        let Part::Labels(inside) = inside else {
            return;
        };
        match name {
            Some(part) => {
                spelled.push('.');
                spelled.push_str(part);
            }
            None => spelled.push_str("[…]"),
        }
        at = inside;
    }
    let label = match at.as_slice() {
        [one] => (*one).clone(),
        several => Label::Union(several.iter().map(|label| (*label).clone()).collect()),
    };
    let named = Some(spelled.as_str());
    check_value_against_annotation(&label, value, types, current_handler, context, named, span);
}

/// What the labels of a value say of one part of it.
enum Part<'a> {
    /// Nothing, or not enough: a value of any kind may be there.
    Unknown,
    /// Every type it can be is closed and names no such field.
    Unnamed(Vec<&'a Label>),
    /// The part is one of these.
    Labels(Vec<&'a Label>),
}

/// The part of a value labelled `labels` (one of them) that `name` reads, or
/// with no `name` a computed key. A member of a union that has no parts, as
/// null has none, is not what is being read.
fn part_labels<'a>(labels: &[&'a Label], name: Option<&str>, defs: &'a Types) -> Part<'a> {
    let mut inside = Vec::new();
    let mut closed = Vec::new();
    let mut left: Vec<&'a Label> = labels.iter().rev().copied().collect();
    while let Some(label) = left.pop() {
        match (defs.resolve(label), name) {
            (Label::Union(members), _) => left.extend(members.iter().rev()),
            (Label::Fields(fields) | Label::Open(fields), Some(name)) => {
                match fields.iter().find(|(field, _)| field == name) {
                    Some((_, part)) => inside.push(part),
                    // Any particle may be asked its class.
                    None if name == "_class" => return Part::Unknown,
                    None if matches!(defs.resolve(label), Label::Open(_)) => return Part::Unknown,
                    None => closed.push(label),
                }
            }
            (Label::ObjectOf(value), _) => inside.push(value),
            (Label::ArrayOf(element), None) => inside.push(element),
            (Label::ArrayOf(_) | Label::Value(_), _) => {}
            (Label::Named(kind), _) if matches!(&**kind, "Null" | "Number" | "Boolean") => {}
            _ => return Part::Unknown,
        }
    }
    match (inside.is_empty(), closed.is_empty()) {
        (false, _) => Part::Labels(inside),
        (true, false) => Part::Unnamed(closed),
        (true, true) => Part::Unknown,
    }
}

/// What the labels in scope say `expr` is, when it is a labelled name or a
/// part of one.
fn labels_of<'a>(expr: &Expr, names: &'a Names, defs: &'a Types) -> Part<'a> {
    let (of, name) = match expr {
        Expr::Ident(name) => {
            return names
                .labels
                .get(name)
                .map_or(Part::Unknown, |label| Part::Labels(vec![label]));
        }
        // Part of a list is a list of the same.
        Expr::Slice { value, .. } => return labels_of(value, names, defs),
        Expr::Field(of, name) => (of, Some(name.as_str())),
        Expr::Index(of, key) => match &**key {
            Expr::Str(name) => (of, Some(name.as_str())),
            _ => (of, None),
        },
        _ => return Part::Unknown,
    };
    match labels_of(of, names, defs) {
        Part::Labels(labels) => part_labels(&labels, name, defs),
        _ => Part::Unknown,
    }
}

/// The type of what a loop over `iterable` names, when its label says.
fn element_label(iterable: &Expr, names: &Names, defs: &Types) -> Option<Label> {
    let Part::Labels(labels) = labels_of(iterable, names, defs) else {
        return None;
    };
    match part_labels(&labels, None, defs) {
        Part::Labels(elements) => match elements.as_slice() {
            [one] => Some((*one).clone()),
            several => Some(Label::Union(several.iter().map(|l| (*l).clone()).collect())),
        },
        _ => None,
    }
}

/// Every field `expr` reads from a value whose type is closed and does not
/// name it (#241). An open type, and a value with no label, may be asked for
/// anything: what is not there is null.
fn check_reads(
    expr: &Expr,
    names: &Names,
    current_handler: Option<&str>,
    context: &mut CheckContext<'_>,
    place: Option<Span>,
) {
    let read = match expr {
        Expr::Field(of, name) => Some((of, name)),
        Expr::Index(of, key) => match &**key {
            Expr::Str(name) => Some((of, name)),
            _ => None,
        },
        _ => None,
    };
    if let Some((of, name)) = read {
        if let Part::Unnamed(closed) = labels_of(expr, names, context.defs) {
            let at = place.and_then(|place| read_span(context.origin, place, name));
            let spelled = spelled(of);
            let found = unnamed_part(&spelled, name, &closed, current_handler, context, at);
            context.diagnostics.push(found);
        }
    }
    expr.each_part(&mut |part| check_reads(part, names, current_handler, context, place));
}

/// A labelled name, or a part of one, as it is written.
pub(crate) fn spelled(expr: &Expr) -> String {
    match expr {
        Expr::Ident(name) => name.clone(),
        Expr::Field(of, name) => format!("{}.{name}", spelled(of)),
        Expr::Index(of, key) => match &**key {
            Expr::Str(name) => format!("{}.{name}", spelled(of)),
            Expr::Number(n) => format!("{}[{n}]", spelled(of)),
            Expr::Ident(name) => format!("{}[{name}]", spelled(of)),
            _ => format!("{}[…]", spelled(of)),
        },
        _ => "…".to_string(),
    }
}

/// Where `.name` is read, in the statement at `place`: the tree keeps no
/// place for a part of an expression.
pub(crate) fn read_span(origin: Option<&Origin>, place: Span, name: &str) -> Option<Span> {
    let source: Vec<char> = origin?.source.chars().collect();
    let end = (place.end as usize).min(source.len());
    let text = source.get(place.start as usize..end)?;
    let name: Vec<char> = name.chars().collect();
    let word = |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric() || *c == '_');
    let at = (1..text.len()).find(|&i| {
        matches!(text[i - 1], '.' | '"')
            && text[i..].starts_with(&name)
            && !word(text.get(i + name.len()))
    });
    let start = place.start + at.unwrap_or(0) as u32;
    let length = at.map_or(0, |_| name.len() as u32);
    Some(Span::new(start, start + length))
}

/// `spelled.name`, read or written where no type of `spelled` names it.
fn unnamed_part(
    spelled: &str,
    name: &str,
    closed: &[&Label],
    current_handler: Option<&str>,
    context: &CheckContext<'_>,
    span: Option<Span>,
) -> Diagnostic {
    let types: Vec<String> = closed.iter().map(|label| label.spelling()).collect();
    let expected = types.join(" ∪ ");
    // A long type is not read in a sentence.
    let shown = match expected.chars().count() {
        0..=60 => format!("{expected}, which has no field '{name}'"),
        _ => format!("a type that names its fields, and '{name}' is not one of them"),
    };
    let named = closed.iter().flat_map(|label| {
        let fields = match context.defs.resolve(label) {
            Label::Fields(fields) => fields.as_slice(),
            _ => &[],
        };
        fields.iter().map(|(field, _)| field.as_str())
    });
    let suggestion = closest_name(name, named);
    let near = match &suggestion {
        Some(near) => format!(" (try '{near}')"),
        None => String::new(),
    };
    Diagnostic {
        code: "unknown-field",
        severity: Severity::Error,
        message: format!(
            "'{spelled}' is {shown}{near} — add '{name}' to the type, or end the type with `…` if \
             it may have more than it names"
        ),
        handler: current_handler.map(str::to_owned),
        particle: None,
        target: None,
        field: Some(format!("{spelled}.{name}")),
        expected: Some(expected),
        actual: Some(name.to_string()),
        suggestion,
        span,
        origin: context.origin.cloned(),
        declared_at: None,
        lacking: None,
    }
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
    expr.each_part(&mut |part| check_written_labels(part, types, current_handler, context, span));
    if let Expr::Object(literal) = expr {
        for (at, label) in &literal.labels {
            let (key, value) = &literal[*at];
            let name = key.as_literal();
            let at = match name {
                Some(name) => field_span(context.origin, span, name),
                None => span,
            };
            check_value_against_annotation(label, value, types, current_handler, context, name, at);
        }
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
        lacking: None,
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
    let mut found = Vec::new();
    let mut labelled = Vec::new();
    for (name, value) in static_object_fields(particle).unwrap_or_default() {
        if name == "_class" {
            continue;
        }
        // A label this compiler cannot read says nothing: the contract may be
        // a newer one's.
        let asked = handler.fields.iter().find(|field| field.wire_name == name);
        if asked.is_none() && !handler.other_fields {
            let names = handler.fields.iter().map(|field| field.wire_name.as_str());
            let at = field_span(context.origin, span, name);
            let to = Some((alias, module.as_str()));
            found.push(Diagnostic {
                handler: current_handler.map(str::to_owned),
                ..unnamed_by(to, class_name, name, names.collect(), at, context.origin)
            });
        }
        let label = asked.and_then(|field| field.type_name.as_deref());
        if let Some(Ok(label)) = label.map(crate::parser::parse_label) {
            labelled.push((label, value, name));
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
    if let Some(given) = whole_literal(particle) {
        let asked = handler.fields.iter().filter_map(|field| {
            let label = crate::parser::parse_label(field.type_name.as_deref()?).ok()?;
            Some((field.wire_name.as_str(), label, None))
        });
        let taker = format!("'{class_name}' of module '{module}'");
        let place = (current_handler, span);
        check_missing(&taker, (class_name, alias), asked, &given, place, context);
    }
    for (label, value, name) in labelled {
        let before = context.diagnostics.len();
        let named = Some(name);
        let at = field_span(context.origin, span, name);
        check_value_against_annotation(&label, value, types, current_handler, context, named, at);
        for mismatch in &mut context.diagnostics[before..] {
            // The module's label is not the program's to widen.
            let said = mismatch.message.split(" — ").next().unwrap_or_default();
            mismatch.message = format!("'{class_name}' of module '{module}': {said}");
            mismatch.particle = Some(class_name.to_owned());
            mismatch.target = Some(alias.to_string());
            mismatch.lacking = None;
        }
    }
}

/// What `to core` answers. The list is closed and short, so a class that is
/// not in it is a slip, or a handler core used to have, and its answer would
/// be a null nobody asked for.
pub const CORE_HANDLERS: [&str; 3] = ["Timestamp", "TimezoneOffset", "Linked"];

fn check_core_emit(
    particle: &Expr,
    current_handler: Option<&str>,
    context: &mut CheckContext<'_>,
    span: Option<Span>,
) {
    let Some(class_name) = static_particle_class(particle) else {
        return;
    };
    if CORE_HANDLERS.contains(&class_name) {
        return;
    }
    let suggestion = closest_name(class_name, CORE_HANDLERS.iter().copied());
    let hint = match (class_name, &suggestion) {
        (_, Some(name)) => format!(" (try '{name}')"),
        ("Length", None) => " — `arrays` and `strings` have it".to_string(),
        ("ParseInt", None) => " — `math` has 'Parse'".to_string(),
        _ => String::new(),
    };
    context.diagnostics.push(Diagnostic {
        code: "unknown-handler",
        severity: Severity::Error,
        message: format!("core has no handler named '{class_name}'{hint}"),
        handler: current_handler.map(str::to_owned),
        particle: Some(class_name.to_owned()),
        target: Some("core".to_string()),
        field: None,
        expected: None,
        actual: None,
        suggestion,
        span,
        origin: context.origin.cloned(),
        declared_at: None,
        lacking: None,
    });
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
            lacking: None,
        });
        return;
    }
    let Some(class_name) = static_particle_class(particle) else {
        return;
    };
    let Some(&(fields, declared_in, open)) = handlers.get(class_name) else {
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
            lacking: None,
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
            if !open {
                let names = fields.iter().map(|field| field.field.as_str()).collect();
                let at = field_span(context.origin, span, field_name);
                let found = unnamed_by(None, class_name, field_name, names, at, context.origin);
                context.diagnostics.push(Diagnostic {
                    handler: current_handler.map(str::to_owned),
                    ..found
                });
            }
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
                if let Some(lacking) = &mut mismatch.lacking {
                    if lacking.place == Place::Here {
                        let field = field_name.to_string();
                        lacking.place = Place::Field(class_name.to_string(), field);
                    }
                }
            }
        }
    }

    if let Some(given) = whole_literal(particle) {
        let asked = fields.iter().map(|field| {
            let label = field.annotation.clone();
            let label = label.unwrap_or_else(|| Label::Named("Any".to_string()));
            (
                field.field.as_str(),
                label,
                field.span.zip(declared_in.cloned()),
            )
        });
        let taker = format!("handler '{class_name}'");
        let place = (current_handler, span);
        check_missing(&taker, (class_name, "this"), asked, &given, place, context);
    }
}

/// The fields of an object written out whole: none of its keys is computed,
/// so what is not there is missing.
fn whole_literal(particle: &Expr) -> Option<Vec<(&str, &Expr)>> {
    let Expr::Object(fields) = particle else {
        return None;
    };
    fields
        .iter()
        .map(|(key, value)| Some((key.as_literal()?, value)))
        .collect()
}

/// What `taker` asks for with a label and an emit does not give. A field that
/// is there and null is as good as missing, and is said by the check of what
/// each field is given.
fn check_missing<'a>(
    taker: &str,
    (class_name, target): (&str, &str),
    asked: impl Iterator<Item = (&'a str, Label, Option<(Span, Origin)>)>,
    given: &[(&str, &Expr)],
    (current_handler, span): (Option<&str>, Option<Span>),
    context: &mut CheckContext<'_>,
) {
    let asked: Vec<_> = asked.collect();
    for (name, label, declared_at) in &asked {
        let written = given.iter().any(|(field, _)| field == name);
        if written || context.defs.admits_null(label) {
            continue;
        }
        // A field it does carry and nobody asks for, spelt nearly the same.
        let others = given.iter().map(|(field, _)| *field).filter(|field| {
            *field != "_class" && !asked.iter().any(|(asked, _, _)| asked == field)
        });
        let suggestion = closest_name(name, others);
        let misspelt = suggestion.is_some();
        let expected = label.spelling();
        let shown = in_a_sentence(&expected);
        let hint = match &suggestion {
            Some(near) => format!(" — the emit gives '{near}': is that the one meant?"),
            // A module's label is not the program's to widen.
            None if declared_at.is_none() => String::new(),
            None => format!(
                " — give it, or {} there if it may be left out",
                match expected.chars().count() {
                    0..=60 => format!("label it `{expected} ∪ Null`"),
                    _ => "add `∪ Null` to its label".to_string(),
                }
            ),
        };
        // Said here, with the name that was meant.
        context.diagnostics.retain(|other| {
            other.code != "unknown-field"
                || other.particle.as_deref() != Some(class_name)
                || other
                    .span
                    .zip(span)
                    .is_none_or(|(at, emit)| at.start < emit.start || at.end > emit.end)
                || other.origin.as_ref().map(|o| &o.file) != context.origin.map(|o| &o.file)
                || other.field != suggestion
        });
        context.diagnostics.push(Diagnostic {
            code: "missing-field",
            severity: Severity::Error,
            message: format!(
                "{taker} takes '{name}' ∈ {shown}, and this emit does not give it{hint}"
            ),
            handler: current_handler.map(str::to_owned),
            particle: Some(class_name.to_owned()),
            target: Some(target.to_string()),
            field: Some(name.to_string()),
            expected: Some(expected),
            actual: None,
            suggestion,
            span,
            origin: context.origin.cloned(),
            declared_at: declared_at.clone(),
            lacking: (declared_at.is_some() && !misspelt).then(|| Lacking {
                place: Place::Field(class_name.to_owned(), name.to_string()),
                steps: Vec::new(),
            }),
        });
    }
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
        lacking: None,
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
    let (code, message) = mismatch.how.told(&at, &expected, &actual_name);
    context.diagnostics.push(Diagnostic {
        code,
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
        lacking: mismatch.null.map(|(within, steps)| Lacking {
            place: within.map_or(Place::Here, Place::Type),
            steps,
        }),
    });
}

impl How {
    /// Whether the label would take it with null in it.
    pub(crate) fn is_null(self) -> bool {
        matches!(self, How::Missing | How::Null)
    }

    /// The code and the words of it, wherever it is found: `at` is given
    /// `actual` where `expected` is the label.
    pub(crate) fn told(self, at: &str, expected: &str, actual: &str) -> (&'static str, String) {
        let shown = in_a_sentence(expected);
        match self {
            How::Unnamed => ("unknown-field", unnamed_field(at, &shown)),
            How::Missing => ("missing-field", missing_part(at, expected)),
            How::Wrong | How::Null => {
                let way = way_out(expected, actual);
                let actual = in_a_sentence(actual);
                let message = format!(
                    "{at} expects {shown}, but the statically known value is {actual}{way}"
                );
                ("type-mismatch", message)
            }
        }
    }
}

/// The label to write where a value of both types is meant: the type of what
/// is given, not that one value.
fn way_out(expected: &str, actual: &str) -> String {
    let actual = match crate::parser::parse_label(actual) {
        Ok(Label::Value(value)) => value.kind().name(),
        Ok(Label::Fields(_) | Label::Open(_) | Label::ObjectOf(_)) => ValueKind::Object.name(),
        Ok(Label::ArrayOf(_)) => ValueKind::Array.name(),
        // Any other name is the class of a particle.
        _ => ValueKind::parse(actual).map_or("Particle", |kind| kind.name()),
    };
    match expected.chars().count() {
        0..=60 => format!(" — if it may be that too, label it `{expected} ∪ {actual}`"),
        _ => format!(" — if it may be that too, add `∪ {actual}` to its label"),
    }
}

/// `at` is not there, and what should be is `expected`.
pub(crate) fn missing_part(at: &str, expected: &str) -> String {
    format!(
        "{at} is missing, and its label says {} — give it, or {} where the label is for one \
         that may be left out",
        in_a_sentence(expected),
        match expected.chars().count() {
            0..=60 => format!("write `{expected} ∪ Null`"),
            _ => "write `∪ Null` after it".to_string(),
        }
    )
}

/// `field`, given to a handler that names every field it takes and not this
/// one. `module` is its alias and its name, where it is a module's handler.
pub(crate) fn unnamed_by(
    module: Option<(&str, &str)>,
    class_name: &str,
    field: &str,
    names: Vec<&str>,
    span: Option<Span>,
    origin: Option<&Origin>,
) -> Diagnostic {
    let suggestion = closest_name(field, names.iter().copied());
    let taker = crate::entry::taker(module.map(|(_, name)| name), class_name);
    let taker = crate::entry::takes_no(&taker, field);
    let hint = match (&suggestion, module) {
        (Some(near), _) => format!(" (try '{near}')"),
        (None, None) => {
            " — add it to the handler's fields, or end them with `…` if there may be more"
                .to_string()
        }
        // A module's fields are not the program's to add to.
        (None, Some(_)) if names.is_empty() => String::new(),
        (None, Some(_)) => format!(" (it takes {})", names.join(", ")),
    };
    let opens = module.is_none() && suggestion.is_none();
    Diagnostic {
        code: "unknown-field",
        severity: Severity::Error,
        message: format!("{taker}{hint}"),
        handler: None,
        particle: Some(class_name.to_owned()),
        target: Some(module.map_or("this", |(alias, _)| alias).to_string()),
        field: Some(field.to_owned()),
        expected: Some(names.join(", ")),
        actual: Some(field.to_owned()),
        suggestion,
        span,
        origin: origin.cloned(),
        declared_at: None,
        lacking: opens.then(|| Lacking {
            place: Place::Rest(class_name.to_owned()),
            steps: Vec::new(),
        }),
    }
}

fn unnamed_field(at: &str, expected: &str) -> String {
    format!(
        "{at} is not in its label {expected} — a label names every field: add it there, or end \
         the label with `…` if there may be more"
    )
}

/// A label that does not admit null and was given it: where the label it is
/// part of is written, and the way in from there.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Lacking {
    pub place: Place,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    /// `type Name = …`.
    Type(String),
    /// A handler's field.
    Field(String, String),
    /// Beside the value that was checked: an assignment's label.
    Here,
    /// The end of this handler's fields, where a `…` is wanting.
    Rest(String),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    Field(String),
    /// What follows `Array of` or `Object of`.
    Element,
}

/// Where a statically known value does not fit a label, and how.
struct Mismatch {
    path: String,
    expected: String,
    actual: String,
    how: How,
    /// Set when null is what is wrong: the type it is in, and the way there.
    null: Option<(Option<String>, Vec<Step>)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum How {
    /// A value that is not in the label.
    Wrong,
    /// A field the label does not name; `expected` is the label it is
    /// missing from.
    Unnamed,
    /// A field the label names and the value lacks; `expected` is what it
    /// should hold.
    Missing,
    /// Null, where its label does not admit it.
    Null,
}

/// Checks `value` against `label` as far as it is known here: a literal is
/// walked into — every field of an object literal, every element of a list
/// literal — anything else only by its type. null is in `Null` and `Any`
/// only, and a field left out is one that holds null. A `type`'s name stands for its label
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
    let wrong = |expected: String| {
        Some(Mismatch {
            path: String::new(),
            expected,
            actual: actual.name(),
            how: How::Wrong,
            null: matches!(actual, StaticType::Kind(ValueKind::Null)).then(|| (None, Vec::new())),
        })
    };
    let inside = |path: String, step: Step, found: Mismatch| Mismatch {
        path: format!("{path}{}", found.path),
        null: found.null.map(|(within, mut steps)| {
            if within.is_none() {
                steps.insert(0, step);
            }
            (within, steps)
        }),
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
                    expected: if found.path.is_empty() && found.how == How::Wrong {
                        name.clone()
                    } else {
                        found.expected
                    },
                    null: found
                        .null
                        .map(|(within, steps)| (within.or_else(|| Some(name.clone())), steps)),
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
            // Nothing is missing for certain where a name is computed.
            let written = |name: &str| {
                let mut names = literal.iter().map(|(key, _)| key.as_literal());
                names.any(|key| key == Some(name))
            };
            let computed = literal.iter().any(|(key, _)| key.as_literal().is_none());
            let missing = fields
                .iter()
                .find(|(field, label)| !computed && !written(field) && !defs.admits_null(label));
            if let Some((field, field_label)) = missing {
                return Some(Mismatch {
                    path: format!(".{field}"),
                    expected: field_label.spelling(),
                    actual: "missing".to_string(),
                    how: How::Missing,
                    null: Some((None, vec![Step::Field(field.clone())])),
                });
            }
            for (key, field_value) in literal {
                let FieldKey::Literal(name) = key else {
                    continue;
                };
                match fields.iter().find(|(field, _)| field == name) {
                    Some((_, field_label)) => {
                        if let Some(found) = fits(field_label, field_value) {
                            let step = Step::Field(name.to_string());
                            return Some(inside(format!(".{name}"), step, found));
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
                            how: How::Unnamed,
                            null: None,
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
                fits(element, item).map(|found| inside(format!("[{i}]"), Step::Element, found))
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
                fits(element, item).map(|found| inside(name, Step::Element, found))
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
        Expr::Is(value, _) | Expr::Labelled(value, _) => expr_contains_dynamic_value(value),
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
        Expr::Labelled(value, _) => static_type(value, types),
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
            // With every letter changed it is another word, not a near one.
            let some_kept = distance < needle.chars().count().max(candidate.chars().count());
            (distance <= limit && some_kept).then_some((distance, candidate))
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
    fn null_fits_only_a_label_that_says_so() {
        let source = "count ∈ Number = null\nfish ∈ { x ∈ Number, y ∈ Number } = { x = null, y = 2 }\nreading ∈ Any = \"on\"\nreading = 5\nboxes ∈ Array of { w ∈ Number } = [null, { w = 1 }]\n";
        let diagnostics = check_handlers(&parse(source));
        let messages: Vec<&str> = diagnostics.iter().map(|d| d.message.as_str()).collect();
        assert_eq!(diagnostics.len(), 3, "{messages:?}");
        assert!(messages[0].contains("'count'"), "{}", messages[0]);
        assert!(messages[1].contains("'fish.x'"), "{}", messages[1]);
        assert!(messages[2].contains("'boxes[0]'"), "{}", messages[2]);
        let source = "count ∈ Number ∪ Null = null\nfish ∈ { x ∈ Number ∪ Null, y ∈ Number } = { y = 2 }\nreading ∈ Any = null\nboxes ∈ Array of ({ w ∈ Number } ∪ Null) = [null, { w = 1 }]\n";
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
    fn a_label_field_without_its_own_label_may_hold_anything() {
        let label = parser::parse_label("{ x, y ∈ Number }").unwrap();
        assert_eq!(
            label,
            parser::parse_label("{ x ∈ Any, y ∈ Number }").unwrap()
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
            "Grade { score ∈ Number } =>\n    return Ack {}\n\nemit Grade { score = \"bad\", by = 1 } to this\nemit Grade { scoer = 1 } to this\n";
        let diagnostics = check_handlers(&parse(source));
        assert_eq!(diagnostics.len(), 3, "{diagnostics:?}");
        assert_eq!(diagnostics[0].code, "type-mismatch");
        // With no text to look for the field in, all of the emit.
        let place = |emit: &str| {
            let start = source[..source.find(emit).unwrap()].chars().count();
            Some(Span::new(
                start as u32,
                (start + emit.chars().count()) as u32,
            ))
        };
        assert_eq!(
            diagnostics[0].span,
            place("emit Grade { score = \"bad\", by = 1 } to this")
        );
        assert_eq!(diagnostics[1].code, "unknown-field");
        assert_eq!(diagnostics[1].field.as_deref(), Some("by"));
        // One missing and one too many, nearly the same: one slip, said once.
        assert_eq!(diagnostics[2].code, "missing-field");
        assert_eq!(diagnostics[2].suggestion.as_deref(), Some("scoer"));
        assert_eq!(
            diagnostics[2].span,
            place("emit Grade { scoer = 1 } to this")
        );
    }

    /// A field list says what arrives (#244): a labelled field is there
    /// unless its label admits null.
    #[test]
    fn a_labelled_field_left_out_is_reported() {
        let source = "Grade { score ∈ Number } =>\n    return Ack {}\n\nemit Grade {} to this\n";
        let diagnostics = check_handlers(&parse(source));
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert_eq!(diagnostics[0].code, "missing-field");
        for source in [
            "Grade { score } =>\n    return Ack {}\n\nemit Grade {} to this\n",
            "Grade { score ∈ Number ∪ Null } =>\n    return Ack {}\n\nemit Grade {} to this\n",
            "Grade { score ∈ Number, … } =>\n    return Ack {}\n\nemit Grade { score = 1, by = 2 } to this\n",
        ] {
            let diagnostics = check_handlers(&parse(source));
            assert!(diagnostics.is_empty(), "{diagnostics:?}");
        }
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
