// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! The one check both backends run before a program starts.
//!
//! `verify_defined` lived in `codegen.rs` until 2026-08-28, which made it a
//! *compile-time* check that `code run` had no counterpart for: the
//! interpreter found an undefined name only when it evaluated it, so
//! `code build` refused a program that `code run` would happily start and
//! then fail partway through, after any side effects it had already caused.
//!
//! Phase 4 made that gap load-bearing rather than merely untidy. Once a
//! runtime error inside a handler becomes an `Exception` value, an undefined
//! name in a handler body stops ending the interpreted program at all — so
//! `code build` would reject a program `code run` ran to completion, which is
//! the one divergence the two output modes are not allowed to have (the
//! fixture harness compares pass/fail, so it *would* have caught this, and
//! did).
//!
//! Nothing here touches inkwell, so it compiles in the wasm build too, where
//! `codegen` does not exist at all. Owner's call, 2026-08-28: an error before
//! the program starts is acceptable, and preferable to one halfway through.
//!
//! It is also the one list of them. `refusals` answers everything a program
//! is refused for before its first statement runs, each with a code and the
//! place it is about; `code run` and `code build` stop at the first
//! (`verify_defined`), `code check` and the editor show them all
//! (`diagnostics::check_handlers`), so what one refuses the others report.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::ast::{Body, EmitResult, EmitTarget, Expr, FieldKey, Program, Span, Stmt, TypeName};
use crate::diagnostics::{closest_name, Diagnostic, Severity};
use crate::lexer::{Lexed, StringPart, Token};
use crate::span::Origin;

/// The first of `refusals`, as `code run` and `code build` print it: the
/// message and the place it is about.
pub fn verify_defined(program: &Program) -> Result<(), String> {
    match refusals(program).into_iter().next() {
        None => Ok(()),
        Some(refusal) => Err(match &refusal.origin {
            Some(origin) => crate::span::render(
                &origin.source,
                &origin.file,
                refusal.span.map(|span| span.start),
                &refusal.message,
            ),
            None => refusal.message,
        }),
    }
}

/// Everything `program` is refused for before it runs, in the order it is
/// looked for: its `type`s, then names, targets and links as they are read,
/// a class handled twice, and a value given another type.
///
/// Nothing is evaluated. Every `Expr::Ident` has to be reachable from an
/// earlier assignment: the language has no forward references or hoisting,
/// so this is a simple sequential scan, scope-aware since `if` bodies get
/// their own scope (see memory `new-code-if-scoping`): a name first assigned
/// inside an `if` is only "defined" for the rest of that `if`'s body, not
/// after it, unless it was already defined outside.
///
/// Also refuses an `emit … to base` outside a linked module: the parser
/// cannot see the `link` (every file is parsed on its own), so the resolved
/// tree is the earliest place the question is answerable.
pub fn refusals(program: &Program) -> Vec<Diagnostic> {
    refusals_and_labels(program).0
}

/// `refusals`, and every label a value that flows to it breaks. Those are
/// `code check`'s to report: a program runs with a label it contradicts.
pub(crate) fn refusals_and_labels(program: &Program) -> (Vec<Diagnostic>, Vec<Diagnostic>) {
    let mut checker = Checker {
        program,
        types: crate::types::Types::of(program),
        found: Vec::new(),
        scopes: vec![HashSet::new()],
        natives: HashSet::new(),
        told: HashSet::new(),
        handler: None,
        file: File::of(program.origin.as_ref()),
    };
    if let Some((message, name)) = crate::types::Types::problem(program) {
        let written = type_definitions(program, &name);
        let (origin, span) = written.last().cloned().unwrap_or_default();
        let first = match written.as_slice() {
            [(Some(origin), Some(span)), _, ..] => Some((*span, origin.clone())),
            _ => None,
        };
        let message = format!("{message}{}", first_at(&first));
        let mut twice = refusal("type-definition", message, origin, span);
        twice.declared_at = first;
        checker.found.push(twice);
    }
    checker.type_names(&program.type_names);
    checker.statements(&program.statements, &program.starts, checker.file.length, 0);
    checker.file = File::of(program.origin.as_ref());
    checker.duplicate_handlers(&program.statements, &program.starts, &mut HashMap::new());
    // A value keeps the type it first held (ticket 122): one given another
    // type, with no label saying it may be, is refused before it runs. Last:
    // a name bound twice looks like this too, and the name is the mistake.
    let (changes, labels) = crate::infer::kind_warnings(program)
        .into_iter()
        .partition::<Vec<_>, _>(|d| d.code == "type-change");
    checker.found.extend(changes);
    (checker.found, labels)
}

fn refusal(
    code: &'static str,
    message: String,
    origin: Option<Origin>,
    span: Option<Span>,
) -> Diagnostic {
    Diagnostic {
        code,
        severity: Severity::Error,
        message,
        handler: None,
        particle: None,
        target: None,
        field: None,
        expected: None,
        actual: None,
        suggestion: None,
        span,
        origin,
        declared_at: None,
        lacking: None,
    }
}

/// Everywhere `type name` is written, in the order it is read: once, or twice
/// when that is what is wrong with it.
fn type_definitions(program: &Program, name: &str) -> Vec<(Option<Origin>, Option<Span>)> {
    fn each(
        stmts: &[Stmt],
        starts: &[u32],
        origin: Option<&Origin>,
        name: &str,
        found: &mut Vec<(Option<Origin>, Option<Span>)>,
    ) {
        for (i, stmt) in stmts.iter().enumerate() {
            match stmt {
                Stmt::TypeDef { name: defined, .. } if defined == name => {
                    let span = starts.get(i).map(|at| Span::new(*at, *at + 4));
                    found.push((origin.cloned(), span));
                }
                Stmt::Import { body, origin, .. } => {
                    each(body, &body.starts, Some(origin), name, found)
                }
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    each(
        &program.statements,
        &program.starts,
        program.origin.as_ref(),
        name,
        &mut found,
    );
    found
}

/// Locates top-level declarations of `name` in the loaded program, not in
/// arbitrary files beside it or among another handler's locals. This explains
/// why a name cannot be seen without exposing a module's bindings to a caller
/// (or its siblings). `file` is the one the name is used in: a declaration
/// there comes later, or the name would have been seen. With the place of it.
fn undefined_variable(
    program: &Program,
    name: &str,
    file: Option<&Origin>,
    in_handler: bool,
) -> (String, Option<(Span, Origin)>) {
    let message = format!("undefined variable '{name}'");
    type Place = (Origin, Option<u32>);
    fn owners(
        stmts: &[Stmt],
        starts: &[u32],
        origin: Option<&Origin>,
        name: &str,
        found: &mut Vec<Place>,
    ) {
        for (i, stmt) in stmts.iter().enumerate() {
            let declares = match stmt {
                Stmt::Assign { name: declared, .. }
                | Stmt::ImportNative {
                    alias: declared, ..
                } => declared == name,
                Stmt::Import { alias, .. } => alias.as_deref() == Some(name),
                Stmt::Emit {
                    result: Some(EmitResult::Whole(declared)),
                    ..
                } => declared == name,
                Stmt::Emit {
                    result: Some(EmitResult::Fields(fields)),
                    ..
                } => fields.iter().any(|field| field.name == name),
                _ => false,
            };
            if declares {
                if let Some(origin) = origin {
                    found.push((origin.clone(), starts.get(i).copied()));
                }
            }
            if let Stmt::Import { body, origin, .. } = stmt {
                owners(body, &body.starts, Some(origin), name, found);
            }
        }
    }
    let mut found = Vec::new();
    owners(
        &program.statements,
        &program.starts,
        program.origin.as_ref(),
        name,
        &mut found,
    );
    let later = found
        .iter()
        .find(|(origin, _)| file.is_some_and(|file| file.file == origin.file));
    if let Some((origin, Some(start))) = later {
        let (line, _) = crate::span::line_col(&origin.source, *start);
        let why = if in_handler {
            "below this handler — a handler sees the top-level names above it, so move the \
             declaration above the handler"
        } else {
            "below this — a name is declared before it is used"
        };
        let end = start + name.chars().count() as u32;
        return (
            format!("{message} — it is declared on line {line}, {why}"),
            Some((Span::new(*start, end), origin.clone())),
        );
    }
    let files: BTreeSet<String> = found.into_iter().map(|(origin, _)| origin.file).collect();
    if files.is_empty() {
        return (message, None);
    }
    let files = files.into_iter().collect::<Vec<_>>().join(", ");
    (
        format!(
            "{message} — a top-level binding with this name is declared in {files}; this use \
             cannot see it"
        ),
        None,
    )
}

/// ` (the first is at file:line)`, for something that is defined twice.
fn first_at(first: &Option<(Span, Origin)>) -> String {
    match first {
        Some((span, origin)) => {
            let (line, _) = crate::span::line_col(&origin.source, span.start);
            format!(" (the first is at {}:{line})", origin.file)
        }
        None => String::new(),
    }
}

/// The file being read, and its tokens once a place in it is asked for: the
/// tree says where each statement starts, not each name.
struct File {
    origin: Option<Origin>,
    length: u32,
    lexed: std::cell::OnceCell<Option<Lexed>>,
}

impl File {
    fn of(origin: Option<&Origin>) -> Self {
        File {
            origin: origin.cloned(),
            length: origin.map_or(0, |o| o.source.chars().count() as u32),
            lexed: std::cell::OnceCell::new(),
        }
    }

    /// The places in `within` where a token `wanted` picks stands, in order,
    /// each with whether an `=` follows it.
    fn tokens(&self, within: Span, wanted: impl Fn(&Token) -> bool) -> Vec<(Span, bool)> {
        let lexed = self.lexed.get_or_init(|| {
            let origin = self.origin.as_ref()?;
            crate::lexer::tokenize(&origin.source).ok()
        });
        let Some(lexed) = lexed else {
            return Vec::new();
        };
        let first = lexed.starts.partition_point(|at| *at < within.start);
        (first..lexed.tokens.len())
            .take_while(|&i| lexed.starts[i] < within.end)
            .filter(|&i| wanted(&lexed.tokens[i]))
            // `.name` is a field, whatever variable shares its name.
            .filter(|&i| i == 0 || lexed.tokens[i - 1] != Token::Dot)
            .map(|i| {
                (
                    Span::new(lexed.starts[i], lexed.ends[i]),
                    lexed.tokens.get(i + 1) == Some(&Token::Equals),
                )
            })
            .collect()
    }

    /// Where `name` is used in the statement at `within`: not where it is
    /// written before an `=`, a field's name or what is being assigned,
    /// unless there is no other. The whole of a text that interpolates it.
    fn used(&self, within: Span, name: &str) -> Option<Span> {
        let places = self.tokens(within, |token| match token {
            Token::Ident(found) => found == name,
            Token::InterpStr(parts) => parts
                .iter()
                .any(|part| matches!(part, StringPart::Var { name: found, .. } if found == name)),
            _ => false,
        });
        places
            .iter()
            .find(|(_, before_equals)| !before_equals)
            .or(places.first())
            .map(|(span, _)| *span)
    }

    fn token(&self, within: Span, wanted: impl Fn(&Token) -> bool, last: bool) -> Option<Span> {
        let mut places = self.tokens(within, wanted).into_iter();
        if last { places.last() } else { places.next() }.map(|(span, _)| span)
    }
}

struct Checker<'a> {
    program: &'a Program,
    types: crate::types::Types,
    found: Vec<Diagnostic>,
    scopes: Vec<HashSet<String>>,
    natives: HashSet<String>,
    /// The undefined names already reported in this file's top level or this
    /// handler: each is told once, where it is first met.
    told: HashSet<String>,
    handler: Option<String>,
    file: File,
}

impl Checker<'_> {
    /// Reports a refusal about `at`, or about the whole statement when the
    /// name it is about was not found in it.
    fn refuse(
        &mut self,
        code: &'static str,
        message: String,
        at: Option<Span>,
        stmt: Option<Span>,
    ) {
        let mut found = refusal(code, message, self.file.origin.clone(), at.or(stmt));
        found.handler = self.handler.clone();
        self.found.push(found);
    }

    /// Refuses a name written where a type belongs that is no type. It is
    /// often a class, which `is` asks for.
    fn type_names(&mut self, names: &[TypeName]) {
        for TypeName { name, span, sign } in names {
            if self.types.is_type(name) {
                continue;
            }
            let near = similar(name, self.types.names());
            let or = match sign {
                Some(sign) => {
                    let (sign, is) = if sign.negated {
                        ('∉', "is not")
                    } else {
                        ('∈', "is")
                    };
                    format!("'{sign}' asks about a type. To ask for the class, write `{is} {name}`")
                }
                None => format!(
                    "a label is a type. A particle of that class is `{{ _class ∈ \"{name}\", … }}`"
                ),
            };
            let message = match &near {
                Some(near) if sign.is_none() => {
                    format!("no type is named '{name}' (try '{near}')")
                }
                Some(near) => format!("no type is named '{name}' (try '{near}') — {or}"),
                None => format!("no type is named '{name}' — {or}"),
            };
            self.refuse("unknown-type", message, Some(*span), None);
            if let Some(told) = self.found.last_mut() {
                told.suggestion = near;
            }
        }
    }

    fn statements(&mut self, stmts: &[Stmt], starts: &[u32], end: u32, depth: usize) {
        for (i, stmt) in stmts.iter().enumerate() {
            let within = starts.get(i).map(|start| {
                let next = starts.get(i + 1).copied().unwrap_or(end);
                Span::new(*start, next.max(*start + 1))
            });
            self.statement(stmt, within, depth);
        }
    }

    /// A statement's nested body, up to where the statement ends.
    fn body(&mut self, body: &Body, within: Option<Span>, depth: usize) {
        let end = within.map_or(0, |span| span.end);
        self.statements(body, &body.starts, end, depth);
    }

    fn statement(&mut self, stmt: &Stmt, within: Option<Span>, depth: usize) {
        // What the statement says itself, without the body under it.
        let header = |body: &Body| {
            within.map(|span| match body.starts.first() {
                Some(first) => Span::new(span.start, *first),
                None => span,
            })
        };
        match stmt {
            Stmt::HandlerDef {
                fields,
                body,
                class_name,
                ..
            } => {
                let outer = self.handler.replace(class_name.clone());
                // The bound name, not the wire field: `{ current as pw }`
                // puts `pw` in scope and nothing else (see `ast::Field`).
                let mut scope: HashSet<String> = HashSet::new();
                for field in fields {
                    self.bind_fresh(&field.name, "a handler's field list", field.span, within);
                    scope.insert(field.name.clone());
                }
                // Only the top level is visible, matching what the body will
                // actually close over — not whatever scopes happen to be open
                // where the definition sits (it is top-level only anyway).
                let enclosing = std::mem::replace(&mut self.scopes, vec![scope]);
                self.scopes.insert(0, enclosing[0].clone());
                let told = std::mem::take(&mut self.told);
                // A handler keeps the depth of the level it is defined at:
                // a `to base` inside its body means *its* parent, matching
                // `interpreter::HandlerBody::defining_depth`.
                self.body(body, within, depth);
                self.told = told;
                self.scopes = enclosing;
                self.handler = outer;
            }
            Stmt::Return { value, .. } => self.expr(value, within),

            Stmt::Link { path, .. } => {
                let message = format!("internal error: link \"{path}\" reached codegen unresolved");
                self.refuse("internal", message, None, within)
            }
            Stmt::Import {
                alias,
                body,
                origin,
                ..
            } => {
                // A linked file is a world of its own, and the link has a
                // *direction*: nothing travels down, and since `export` was
                // removed nothing travels up either. So the body is checked
                // against a fresh stack rather than one stacked on this
                // file's — a module cannot see the names of a program that
                // links it, and does not know it was linked at all. Its one
                // way back is `emit ... to base`, which reaches handlers,
                // not names.
                let enclosing = std::mem::replace(&mut self.scopes, vec![HashSet::new()]);
                let told = std::mem::take(&mut self.told);
                let file = std::mem::replace(&mut self.file, File::of(Some(origin)));
                // One level further out in the module graph — where `to
                // base` becomes legal, and where its parent lives.
                let end = self.file.length;
                self.type_names(&body.type_names);
                self.statements(body, &body.starts, end, depth + 1);
                self.file = file;
                self.told = told;
                self.scopes = enclosing;
                // The module's own scope is gone. An alias still names
                // something — an empty object — so it is defined here; a
                // link without one introduces no names at all.
                if let Some(alias) = alias {
                    self.define(alias);
                }
            }
            Stmt::ImportNative { alias, .. } => {
                // **The name is the module.** Linking twice under one name
                // is refused, whichever files they are.
                //
                // Not a matter of taste. Until this check existed, a second
                // link silently shadowed the first: `link "math.so" as m`
                // followed by `link "jwt.so" as m` compiled, ran, and sent
                // `m`'s particles to whichever won — answering null for
                // every class the other one handled, with nothing said. And
                // linking the *same* file twice was worse, because it looked
                // like two modules and was one: configuring the second
                // changed the first's settings underneath it.
                //
                // Both readings of a repeated name are mistakes, and neither
                // has a sensible meaning to preserve. Refusing before the
                // program starts is the whole of the fix for the first, and
                // half of it for the second — see `Stmt::ImportNative`'s doc
                // comment for the other half.
                if !self.natives.insert(alias.clone()) {
                    let at = within.and_then(|w| self.file.token(w, is(alias), true));
                    let message = format!(
                        "'{alias}' is already linked — a name is one module, and linking \
                         another under the same name would silently replace it"
                    );
                    self.refuse("duplicate-link", message, at, within);
                }
                // The alias serves two roles, so it is recorded in both
                // namespaces: in `natives` (a separate namespace from
                // `scopes`, matching `interpreter::Environment::native_modules`)
                // so `emit ... to <alias>` can dispatch to the module, and in
                // `scopes` so `alias.name` — the module's exported variables,
                // bound as an object — resolves as an ordinary field access.
                self.define(alias);
            }
            Stmt::Assign { name, value, .. } => {
                self.expr(value, within);
                // Assigns the visible binding, or introduces one here. No
                // check to make: the two readings are never both available,
                // because nothing may shadow a visible name (`bind_fresh`).
                if !self.is_defined(name) {
                    self.define(name);
                }
            }
            Stmt::Assert(expr) => self.expr(expr, within),
            Stmt::If { condition, body } => {
                self.expr(condition, header(body));
                self.scopes.push(HashSet::new());
                self.body(body, within, depth);
                self.scopes.pop();
            }
            Stmt::Loop { over, body } => {
                // Both the iterable and the accumulator's initial value are
                // evaluated in the *enclosing* scope, before the loop
                // variables exist — so `loop x over x` correctly resolves
                // the right-hand `x` to an outer binding, or errors if there
                // isn't one.
                let header = header(body);
                let mut scope = HashSet::new();
                if let Some(over) = over {
                    self.expr(&over.iterable, header);
                    for name in std::iter::once(&over.value).chain(&over.key) {
                        let at = header.and_then(|w| self.file.token(w, is(name), false));
                        self.bind_fresh(name, "a loop", at, header);
                        scope.insert(name.clone());
                    }
                }
                self.scopes.push(scope);
                self.body(body, within, depth);
                self.scopes.pop();
            }
            Stmt::Emit {
                particle,
                target,
                result,
                ..
            } => {
                self.expr(particle, within);
                if let EmitTarget::Module(alias) = target {
                    // A statically linked alias is the common case and keeps
                    // its check exactly as it was. Otherwise the name may be
                    // an ordinary binding holding an address from a `link`
                    // that ran inside a handler (`Stmt::LinkRuntime`) — which
                    // cannot be checked further here, since whether it really
                    // holds an address is only knowable at runtime.
                    //
                    // What survives is the check that actually catches
                    // mistakes: a name that is neither is still refused
                    // before the program starts, so a typo'd alias never
                    // becomes a runtime failure.
                    if !self.natives.contains(alias)
                        && !self.is_defined(alias)
                        && self.told.insert(alias.clone())
                    {
                        let at = within.and_then(|w| self.file.used(w, alias));
                        let message = format!(
                            "'emit ... to {alias}' but no native module is linked as '{alias}' \
                             and no variable of that name is in scope"
                        );
                        self.refuse("unknown-target", message, at, within);
                        let linked = self.natives.iter().map(String::as_str);
                        let suggestion = similar(alias, linked);
                        if let Some(told) = self.found.last_mut() {
                            told.target = Some(alias.clone());
                            told.suggestion = suggestion;
                        }
                    }
                }
                if matches!(target, EmitTarget::Base) && depth == 0 {
                    let at = within.and_then(|w| self.file.token(w, |t| *t == Token::Base, true));
                    let message = "'emit ... to base' outside a linked module — there is no \
                                   parent to send it to";
                    self.refuse("no-base", message.to_string(), at, within);
                }
                match result {
                    Some(EmitResult::Whole(name)) => {
                        let at = within.and_then(|w| self.file.token(w, is(name), true));
                        self.bind_fresh(name, "`get`", at, within);
                        self.define(name);
                    }
                    Some(EmitResult::Fields(fields)) => {
                        for entry in fields {
                            self.bind_fresh(&entry.name, "`get`", entry.span, within);
                            self.define(&entry.name);
                        }
                    }
                    None | Some(EmitResult::Unwanted) => {}
                }
            }
            Stmt::LinkRuntime { alias, path } => {
                self.expr(path, within);
                // An ordinary binding in the current scope, not a native
                // alias: what it holds is an address value, and `emit ... to
                // <alias>` reaches it through the variable lookup above, not
                // through `natives`. Registering it here would claim a
                // compile-time guarantee this form cannot make.
                self.define(alias);
            }
            Stmt::Unlink(address) => self.expr(address, within),
            // Nothing to check — the parser already rejected any `break`
            // or `continue` that isn't inside a loop.
            Stmt::Break | Stmt::Continue | Stmt::TypeDef { .. } => {}
        }
    }

    fn is_defined(&self, name: &str) -> bool {
        self.scopes.iter().rev().any(|s| s.contains(name))
    }

    fn define(&mut self, name: &str) {
        self.scopes.last_mut().unwrap().insert(name.to_string());
    }

    /// Refuses a binder that would shadow a name already visible where it
    /// stands — a handler's field list, a loop's variables, a `get`.
    ///
    /// This is the rule `let` was retired for. With nothing able to shadow,
    /// `name = value` has only ever one reading available: the name is visible,
    /// so it is assigned, or it is not, so it is introduced. No keyword has to
    /// choose, and neither does a reader.
    ///
    /// A binder is the one place the rule can bite through no fault of the
    /// line's author — a handler's field names are the *particle's*, not
    /// theirs — which is what `as` is for: `Change { email as e }`.
    fn bind_fresh(&mut self, name: &str, what: &str, at: Option<Span>, stmt: Option<Span>) {
        if self.is_defined(name) {
            let message = format!(
                "'{name}' in {what} is already the name of something in scope — nothing may \
                 shadow a visible name. Rename it, or bind it under another name with 'as'"
            );
            self.refuse("shadowed-name", message, at, stmt);
        }
    }

    /// Every class handled a second time, in whichever file, with where it is
    /// handled first.
    fn duplicate_handlers(
        &mut self,
        stmts: &[Stmt],
        starts: &[u32],
        seen: &mut HashMap<String, Option<(Span, Origin)>>,
    ) {
        for (i, stmt) in stmts.iter().enumerate() {
            match stmt {
                Stmt::HandlerDef { class_name, .. } => {
                    // A handler starts with the class it is for.
                    let length = class_name.chars().count() as u32;
                    let at = starts.get(i).map(|at| Span::new(*at, *at + length));
                    let Some(first) = seen.get(class_name) else {
                        let place = at.zip(self.file.origin.clone());
                        seen.insert(class_name.clone(), place);
                        continue;
                    };
                    let message = format!(
                        "duplicate handler for '{class_name}': only one handler per class{}",
                        first_at(first)
                    );
                    let first = first.clone();
                    self.refuse("duplicate-handler", message, at, None);
                    if let Some(refused) = self.found.last_mut() {
                        refused.declared_at = first;
                    }
                }
                Stmt::Import { body, origin, .. } => {
                    let file = std::mem::replace(&mut self.file, File::of(Some(origin)));
                    self.duplicate_handlers(body, &body.starts, seen);
                    self.file = file;
                }
                _ => {}
            }
        }
    }

    fn expr(&mut self, expr: &Expr, within: Option<Span>) {
        match expr {
            Expr::Number(_) | Expr::Str(_) | Expr::Bool(_) | Expr::Null => {}
            Expr::Interpolated(parts) => parts.iter().for_each(|part| self.expr(part, within)),
            Expr::Ident(name) => {
                if !self.is_defined(name) && self.told.insert(name.clone()) {
                    let at = within.and_then(|w| self.file.used(w, name));
                    let (message, declared_at) = undefined_variable(
                        self.program,
                        name,
                        self.file.origin.as_ref(),
                        self.handler.is_some(),
                    );
                    self.refuse("undefined-variable", message, at, within);
                    let visible = self.scopes.iter().flatten().map(String::as_str);
                    let suggestion = similar(name, visible);
                    if let Some(told) = self.found.last_mut() {
                        told.declared_at = declared_at;
                        told.suggestion = suggestion;
                    }
                }
            }
            Expr::Array(items) => items.iter().for_each(|item| self.expr(item, within)),
            // A computed key (`{ "$name" = v }`) reads a variable like anything
            // else, so it is checked like anything else — otherwise `code build`
            // would refuse a program `code run` accepted, or the reverse.
            Expr::Object(fields) => {
                for (key, value) in fields {
                    if let FieldKey::Computed(expr) = key {
                        self.expr(expr, within);
                    }
                    self.expr(value, within);
                }
            }
            Expr::Field(value, _)
            | Expr::LengthOf(value)
            | Expr::Unary(_, value)
            | Expr::Is(value, _)
            | Expr::Labelled(value, _) => self.expr(value, within),
            Expr::Slice { value, from, to } => {
                self.expr(value, within);
                self.expr(from, within);
                self.expr(to, within);
            }
            Expr::Index(value, index) => {
                self.expr(value, within);
                self.expr(index, within);
            }
            Expr::SetAt { base, path, value } => {
                self.expr(base, within);
                path.iter().for_each(|key| self.expr(key, within));
                self.expr(value, within);
            }
            Expr::Binary(lhs, _, rhs) => {
                self.expr(lhs, within);
                self.expr(rhs, within);
            }
        }
    }
}

fn is(name: &str) -> impl Fn(&Token) -> bool + '_ {
    move |token| matches!(token, Token::Ident(found) if found == name)
}

/// The name in `known` that `name` was probably meant to be. Of one or two
/// letters nothing can be said: every other such name is as close.
fn similar<'a>(name: &str, known: impl Iterator<Item = &'a str>) -> Option<String> {
    (name.chars().count() > 2)
        .then(|| closest_name(name, known))
        .flatten()
}
