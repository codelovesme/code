//! What a handler's labels ask of a particle, and which of it is known
//! before the program runs (#244).
//!
//! A handler's field list is the type of what it takes, so a particle that
//! lacks a labelled field, or holds something else in it, does not reach the
//! body. Both backends look when the handler is entered. Looking costs, and
//! for a deep value (`view ∈ Element`) it costs the whole of it, so what an
//! emit is sure to give is not looked at again: that is what this file finds.
//!
//! It proves types as `kinds.rs` proves numbers: a name has a type when
//! everything it is ever given is in it, worked out together. Only what is
//! checked when the program runs counts as a proof — a handler's own labels,
//! literals, what an operator answers. The label on a variable is where the
//! guess comes from and not a proof: what a module answered may be given to
//! it, and that is only known to the run.

use std::collections::{HashMap, HashSet};

use crate::ast::{
    BinOp, EmitResult, EmitTarget, Expr, Field, FieldKey, Label, LabelValue, LoopOver, Program,
    Stmt, UnOp, ValueKind,
};
use crate::types::Types;

/// What each handler asks, and the emits that are sure to give it.
#[derive(Default)]
pub struct Entries {
    /// By class: the position of each labelled field that asks something, and
    /// its label. `Any` asks nothing.
    pub asked: HashMap<String, Vec<(usize, Label)>>,
    /// The positions of the labelled fields an `emit Class { … } to this` is
    /// sure to give, by the address of its particle.
    pub given: HashMap<usize, HashSet<usize>>,
    /// The particles that are sure to give all of them.
    certain: HashSet<usize>,
    /// When asked for: every read of a field that none of the values it is
    /// read from has (#198), by the address of the read, or of the field in a
    /// `get { … }`, with the fields there are.
    absent: Option<HashMap<usize, Vec<String>>>,
}

/// What a handler that asks for `field ∈ label` and is not given it says, up
/// to what it was given instead. Both backends end it: `, and the particle
/// has none`, `, and the string it is given is not one`, or where inside it
/// the first thing wrong is: `, and 'tree.left' is missing`.
pub fn asks(class: &str, field: &str, label: &Label) -> String {
    let label = crate::ast::in_a_sentence(&label.spelling());
    format!("handler '{class}' takes '{field}' ∈ {label}")
}

/// The reads of `program` that are sure to find nothing (#198), as
/// `Entries::absent`.
pub fn absent_reads(program: &Program, types: &Types) -> HashMap<usize, Vec<String>> {
    let mut entries = Entries {
        absent: Some(HashMap::new()),
        ..Entries::default()
    };
    file(&program.statements, &HashMap::new(), types, &mut entries);
    entries.absent.unwrap_or_default()
}

impl Entries {
    pub fn of(program: &Program) -> Entries {
        let types = Types::of(program);
        let mut handlers = HashMap::new();
        collect(&program.statements, &mut handlers);
        let mut entries = Entries::default();
        for (class, fields) in &handlers {
            let asked: Vec<(usize, Label)> = fields
                .iter()
                .enumerate()
                .filter_map(|(at, field)| Some((at, field.annotation.clone()?)))
                .filter(|(_, label)| !matches!(types.resolve(label), Label::Named(n) if n == "Any"))
                .collect();
            if !asked.is_empty() {
                entries.asked.insert(class.to_string(), asked);
            }
        }
        if !entries.asked.is_empty() {
            file(&program.statements, &handlers, &types, &mut entries);
        }
        entries
    }

    /// Whether nothing is left to look at when `particle`, sent to this
    /// program's own handler, arrives there.
    pub fn certain(&self, particle: &Expr) -> bool {
        self.certain.contains(&(particle as *const Expr as usize))
    }

    /// The kinds a value may be of to be in `label`, where nothing more is
    /// asked of it: `Number`, `String ∪ Null`.
    pub fn kinds(label: &Label, types: &Types) -> Option<Vec<ValueKind>> {
        match types.resolve(label) {
            Label::Named(name) => Some(vec![ValueKind::parse(name)?]),
            Label::Union(members) => {
                let mut kinds = Vec::new();
                for member in members {
                    kinds.extend(Entries::kinds(member, types)?);
                }
                Some(kinds)
            }
            _ => None,
        }
    }
}

type Handlers<'a> = HashMap<&'a str, &'a [Field]>;

fn collect<'a>(statements: &'a [Stmt], handlers: &mut Handlers<'a>) {
    for statement in statements {
        match statement {
            Stmt::HandlerDef {
                class_name, fields, ..
            } => {
                handlers.entry(class_name).or_insert(fields);
            }
            Stmt::Import { body, .. } => collect(body, handlers),
            _ => {}
        }
    }
}

/// What gives a name its value.
enum Gives<'a> {
    Value(&'a Expr),
    /// Each value of this list or object, in turn.
    Each(&'a Expr),
    /// Each key of it.
    Key(&'a Expr),
    /// A handler's field with this label: looked at on the way in.
    Label(&'a Label),
    /// What this file's handler for the class answers.
    Answer(&'a str),
    Unknown,
}

/// One function's names, or a file's top level.
#[derive(Default)]
struct Names<'a> {
    given: HashMap<&'a str, Vec<(usize, Gives<'a>)>>,
    /// The label written on a name.
    labels: HashMap<&'a str, &'a Label>,
}

/// A name's proven type, by the function it is in (0: the file's top level).
type Known = HashMap<(usize, String), Label>;

fn file<'a>(statements: &'a [Stmt], handlers: &Handlers<'a>, types: &Types, entries: &mut Entries) {
    let mut functions = vec![Names::default()];
    // A name written in a handler is the file's own when the top level has
    // it, so those are gathered first.
    walk(statements, 0, &HashSet::new(), &mut functions);
    let top: HashSet<&str> = functions[0].given.keys().copied().collect();
    let mut emits = Vec::new();
    sent(statements, 0, &mut emits);
    let mut bodies: Vec<&[Stmt]> = vec![statements];
    let mut handled = HashMap::new();
    for statement in statements {
        match statement {
            Stmt::HandlerDef {
                class_name,
                fields,
                body,
            } => {
                let at = functions.len();
                handled.insert(class_name.as_str(), at);
                functions.push(Names::default());
                for field in fields {
                    let gives = match &field.annotation {
                        Some(label) => {
                            functions[at].labels.insert(&field.name, label);
                            Gives::Label(label)
                        }
                        None => Gives::Unknown,
                    };
                    let given = functions[at].given.entry(&field.name).or_default();
                    given.push((at, gives));
                }
                walk(body, at, &top, &mut functions);
                sent(body, at, &mut emits);
                bodies.push(body);
            }
            Stmt::Import { body, .. } => file(body, handlers, types, entries),
            _ => {}
        }
    }

    // Everything is guessed to be of the type it starts with, and what is
    // given something else is dropped, until nothing is: what is left holds
    // together, and the first value of each was in its type.
    let mut proof = Proof {
        types,
        written_only: entries.absent.is_some(),
        handled,
        known: HashMap::new(),
        top: &top,
    };
    let mut wanted: Vec<(usize, &str)> = Vec::new();
    for (at, names) in functions.iter().enumerate() {
        for name in names.given.keys() {
            wanted.push((at, name));
        }
    }
    wanted.sort();
    // A name with a label is guessed to keep to it; another to be all it is
    // seen to be given, which takes a few rounds where one name's value reads
    // another's (or its own: `xs += x`).
    for _ in 0..4 {
        for &(at, name) in &wanted {
            let names = &functions[at];
            let guess = match names.labels.get(name) {
                Some(_) if proof.written_only => continue,
                Some(label) => (*label).clone(),
                None => {
                    let given: Vec<Label> = names.given[name]
                        .iter()
                        .filter_map(|(from, gives)| proof.given(gives, *from))
                        .map(|label| widened(&label))
                        .collect();
                    if given.is_empty() {
                        continue;
                    }
                    union(given)
                }
            };
            if size(&guess) <= LARGEST_GUESS {
                proof.known.insert((at, name.to_string()), guess);
            }
        }
    }
    loop {
        let wrong: Vec<(usize, String)> = proof
            .known
            .iter()
            .filter(|((at, name), label)| {
                functions[*at].given[name.as_str()]
                    .iter()
                    .any(|(from, gives)| !proof.gives(gives, label, *from))
            })
            .map(|(key, _)| key.clone())
            .collect();
        if wrong.is_empty() {
            break;
        }
        for key in wrong {
            proof.known.remove(&key);
        }
    }

    if let Some(absent) = &mut entries.absent {
        for (at, body) in bodies.iter().enumerate() {
            proof.absent(body, at, absent);
        }
    }
    for (from, particle) in emits {
        let Expr::Object(literal) = particle else {
            continue;
        };
        let Some((FieldKey::Literal(key), Expr::Str(class))) = literal.first() else {
            continue;
        };
        let Some(fields) = handlers.get(class.as_str()).filter(|_| key == "_class") else {
            continue;
        };
        let computed = literal.iter().any(|(key, _)| key.as_literal().is_none());
        if computed {
            continue;
        }
        let Some(asked) = entries.asked.get(class) else {
            continue;
        };
        let given: HashSet<usize> = asked
            .iter()
            .filter(|(at, label)| {
                let name = &fields[*at].field;
                let value = literal
                    .iter()
                    .find(|(key, _)| key.as_literal() == Some(name));
                match value {
                    Some((_, value)) => proof.fits(value, label, from),
                    None => types.admits_null(label),
                }
            })
            .map(|(at, _)| *at)
            .collect();
        let address = particle as *const Expr as usize;
        if given.len() == asked.len() {
            entries.certain.insert(address);
        }
        entries.given.insert(address, given);
    }
}

/// A guess with more parts than this is not worth following.
const LARGEST_GUESS: usize = 200;

fn size(label: &Label) -> usize {
    1 + match label {
        Label::Fields(fields) | Label::Open(fields) => fields.iter().map(|(_, l)| size(l)).sum(),
        Label::ArrayOf(inner) | Label::ObjectOf(inner) => size(inner),
        Label::Union(members) => members.iter().map(size).sum(),
        Label::Named(_) | Label::Value(_) => 0,
    }
}

/// The type a name given a `label` is guessed to keep: a written value
/// stands for its kind (`i = 0` counts on).
fn widened(label: &Label) -> Label {
    let fields = |fields: &[(String, Label)]| {
        let widen = |(name, label): &(String, Label)| (name.clone(), widened(label));
        fields.iter().map(widen).collect()
    };
    match label {
        Label::Value(value) => kind(value.kind()),
        Label::ArrayOf(element) => Label::ArrayOf(Box::new(widened(element))),
        Label::ObjectOf(values) => Label::ObjectOf(Box::new(widened(values))),
        Label::Fields(of) => Label::Fields(fields(of)),
        Label::Open(of) => Label::Open(fields(of)),
        Label::Union(members) => union(members.iter().map(widened).collect()),
        Label::Named(_) => label.clone(),
    }
}

/// All of `members` as one type: each once, and one list of what several
/// lists hold.
fn union(members: Vec<Label>) -> Label {
    let mut each: Vec<Label> = Vec::new();
    let mut elements: Option<Vec<Label>> = None;
    let mut left: Vec<Label> = members;
    left.reverse();
    while let Some(member) = left.pop() {
        match member {
            Label::Union(parts) => left.extend(parts.into_iter().rev()),
            Label::ArrayOf(element) => elements.get_or_insert_with(Vec::new).push(*element),
            one if each.contains(&one) => {}
            one => each.push(one),
        }
    }
    if let Some(elements) = elements {
        each.push(Label::ArrayOf(Box::new(union(elements))));
    }
    match each.len() {
        1 => each.remove(0),
        _ => Label::Union(each),
    }
}

/// The name a handler's answers go by among its own: no name has a space.
const ANSWER: &str = "the answer";

/// What a failed emit answers instead: `core`'s Exception.
fn exception() -> Label {
    let any = |name: &str| (name.to_string(), Label::Named("Any".to_string()));
    let fields = crate::diagnostics::EXCEPTION_FIELDS.iter().copied();
    Label::Fields(std::iter::once("_class").chain(fields).map(any).collect())
}

/// The class of a particle written in place and sent to `this`.
fn own_class<'a>(particle: &'a Expr, target: &EmitTarget) -> Option<&'a str> {
    match (particle, target) {
        (Expr::Object(literal), EmitTarget::This) => match literal.first() {
            Some((FieldKey::Literal(key), Expr::Str(class))) if key == "_class" => Some(class),
            _ => None,
        },
        _ => None,
    }
}

/// Every name `statements` binds, into its own function's names or, when the
/// top level has it, the file's.
fn walk<'a>(
    statements: &'a [Stmt],
    at: usize,
    top: &HashSet<&'a str>,
    functions: &mut Vec<Names<'a>>,
) {
    for statement in statements {
        let mut give = |name: &'a str, gives: Gives<'a>| {
            let of = if top.contains(name) { 0 } else { at };
            functions[of]
                .given
                .entry(name)
                .or_default()
                .push((at, gives));
        };
        match statement {
            Stmt::Assign {
                name,
                value,
                annotation,
                ..
            } => {
                give(name, Gives::Value(value));
                if let Some(label) = annotation {
                    let of = if top.contains(name.as_str()) { 0 } else { at };
                    functions[of].labels.entry(name).or_insert(label);
                }
            }
            Stmt::Loop { over, body } => {
                if let Some(LoopOver {
                    key,
                    value,
                    iterable,
                }) = over
                {
                    give(value, Gives::Each(iterable));
                    if let Some(key) = key {
                        give(key, Gives::Key(iterable));
                    }
                }
                walk(body, at, top, functions);
            }
            Stmt::If { body, .. } => walk(body, at, top, functions),
            Stmt::Emit {
                particle,
                target,
                result,
                ..
            } => match result {
                Some(EmitResult::Whole(name)) => match own_class(particle, target) {
                    Some(class) => give(name, Gives::Answer(class)),
                    None => give(name, Gives::Unknown),
                },
                Some(EmitResult::Fields(fields)) => {
                    for field in fields {
                        give(&field.name, Gives::Unknown);
                    }
                }
                None => {}
            },
            Stmt::Import { alias, .. } | Stmt::Link { alias, .. } => {
                if let Some(alias) = alias {
                    give(alias, Gives::Unknown);
                }
            }
            Stmt::ImportNative { alias, .. } | Stmt::LinkRuntime { alias, .. } => {
                give(alias, Gives::Unknown)
            }
            Stmt::Return { value, .. } => {
                let given = functions[at].given.entry(ANSWER).or_default();
                given.push((at, Gives::Value(value)));
            }
            _ => {}
        }
    }
}

/// Every particle `statements` send to this program's own handlers.
fn sent<'a>(statements: &'a [Stmt], at: usize, emits: &mut Vec<(usize, &'a Expr)>) {
    for statement in statements {
        match statement {
            Stmt::Emit {
                particle,
                target: EmitTarget::This,
                ..
            } => emits.push((at, particle)),
            Stmt::If { body, .. } | Stmt::Loop { body, .. } => sent(body, at, emits),
            _ => {}
        }
    }
}

struct Proof<'a> {
    types: &'a Types,
    /// Whether only what the file writes out counts, and no label.
    written_only: bool,
    /// The function each class's handler is, in this file.
    handled: HashMap<&'a str, usize>,
    known: Known,
    top: &'a HashSet<&'a str>,
}

impl Proof<'_> {
    fn name(&self, name: &str, from: usize) -> Option<&Label> {
        let of = if self.top.contains(name) { 0 } else { from };
        self.known.get(&(of, name.to_string()))
    }

    /// The fields `label` names, when it is only objects written out in the
    /// program, or null, and none of them has `name`. What has a label is held
    /// to that by itself (#241).
    fn lacks(&self, label: &Label, name: &str) -> Option<Vec<String>> {
        let members = match label {
            Label::Union(members) => members.as_slice(),
            one => std::slice::from_ref(one),
        };
        let mut there = Vec::new();
        for member in members {
            match member {
                Label::Fields(fields) if fields.iter().all(|(field, _)| field != name) => {
                    there.extend(fields.iter().map(|(field, _)| field.clone()))
                }
                Label::Named(null) if null == ValueKind::Null.name() => {}
                _ => return None,
            }
        }
        (name != "_class" && members.iter().any(|m| matches!(m, Label::Fields(_)))).then_some(there)
    }

    /// Finds the reads in `body` that find nothing.
    fn absent<'b>(&self, body: &'b [Stmt], at: usize, found: &mut HashMap<usize, Vec<String>>) {
        for statement in body {
            statement.each_expr(&mut |expr| self.absent_in(expr, at, found));
            match statement {
                Stmt::If { body, .. } | Stmt::Loop { body, .. } => self.absent(body, at, found),
                Stmt::Emit {
                    particle,
                    target,
                    result: Some(EmitResult::Fields(fields)),
                    ..
                } => {
                    let class = own_class(particle, target);
                    let answer = class.and_then(|class| self.given(&Gives::Answer(class), at));
                    for field in fields {
                        let there = answer.as_ref().and_then(|a| self.lacks(a, &field.field));
                        if let Some(there) = there {
                            found.insert(field as *const Field as usize, there);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn absent_in(&self, expr: &Expr, at: usize, found: &mut HashMap<usize, Vec<String>>) {
        let read = match expr {
            Expr::Field(of, name) => Some((of, name)),
            Expr::Index(of, key) => match &**key {
                Expr::Str(name) => Some((of, name)),
                _ => None,
            },
            _ => None,
        };
        if let Some((of, name)) = read {
            let there = self
                .type_of(of, at)
                .and_then(|label| self.lacks(&label, name));
            if let Some(there) = there {
                found.insert(expr as *const Expr as usize, there);
            }
        }
        expr.each_part(&mut |part| self.absent_in(part, at, found));
    }

    /// The type of what a binding gives, where it is known.
    fn given(&self, gives: &Gives<'_>, from: usize) -> Option<Label> {
        match gives {
            Gives::Value(value) => self.type_of(value, from),
            // What came in is no more than its label says, and that is where to
            // say it.
            Gives::Label(_) if self.written_only => None,
            Gives::Label(label) => Some((*label).clone()),
            Gives::Answer(class) => {
                let of = *self.handled.get(class)?;
                let answer = self.known.get(&(of, ANSWER.to_string()))?.clone();
                // It may reach its end, or fail.
                Some(union(vec![answer, kind(ValueKind::Null), exception()]))
            }
            Gives::Each(of) => match self.types.resolve(&self.type_of(of, from)?) {
                Label::ArrayOf(element) | Label::ObjectOf(element) => Some((**element).clone()),
                _ => None,
            },
            Gives::Key(of) => match self.types.resolve(&self.type_of(of, from)?) {
                Label::ArrayOf(_) => Some(kind(ValueKind::Number)),
                Label::ObjectOf(_) => Some(kind(ValueKind::String)),
                _ => None,
            },
            Gives::Unknown => None,
        }
    }

    fn gives(&self, gives: &Gives<'_>, label: &Label, from: usize) -> bool {
        match gives {
            Gives::Value(value) => self.fits(value, label, from),
            other => self
                .given(other, from)
                .is_some_and(|given| self.within(&given, label, 0)),
        }
    }

    /// Whether `value` is sure to be in `label`.
    fn fits(&self, value: &Expr, label: &Label, from: usize) -> bool {
        match (value, self.types.resolve(label)) {
            (_, Label::Named(any)) if any == "Any" => true,
            (_, Label::Union(members)) if members.iter().any(|m| self.fits(value, m, from)) => true,
            (Expr::Object(literal), Label::Fields(fields) | Label::Open(fields)) => {
                let written = |name: &str| {
                    let found = literal
                        .iter()
                        .find(|(key, _)| key.as_literal() == Some(name));
                    found.map(|(_, value)| value)
                };
                let open = matches!(self.types.resolve(label), Label::Open(_));
                literal.iter().all(|(key, _)| match key.as_literal() {
                    None => false,
                    Some(name) => {
                        open || name == "_class" || fields.iter().any(|(field, _)| field == name)
                    }
                }) && fields.iter().all(|(name, field)| match written(name) {
                    Some(value) => self.fits(value, field, from),
                    None => self.types.admits_null(field),
                })
            }
            (Expr::Object(literal), Label::ObjectOf(values)) => {
                literal.iter().all(|(_, v)| self.fits(v, values, from))
            }
            (Expr::Array(items), Label::ArrayOf(element)) => {
                items.iter().all(|item| self.fits(item, element, from))
            }
            // Joining two lists, or a list and one more: each side by itself.
            (Expr::Binary(left, BinOp::Add, right), Label::ArrayOf(element)) => {
                let list = |side: &Expr| self.fits(side, label, from);
                let one = |side: &Expr| {
                    self.fits(side, element, from)
                        && self
                            .type_of(side, from)
                            .and_then(|of| self.types.kind_of(&of))
                            .is_some_and(|kind| kind != ValueKind::Array)
                };
                (list(left) && (list(right) || one(right))) || (one(left) && list(right))
            }
            (
                Expr::SetAt {
                    base,
                    path,
                    value: part,
                },
                _,
            ) => {
                self.fits(base, label, from)
                    && self
                        .part(label, path)
                        .is_some_and(|at| self.fits(part, &at, from))
            }
            _ => self
                .type_of(value, from)
                .is_some_and(|given| self.within(&given, label, 0)),
        }
    }

    /// The label of the part of a `label` that `path` leads to, where writing
    /// it keeps the whole in `label`.
    fn part(&self, label: &Label, path: &[Expr]) -> Option<Label> {
        let mut at = label.clone();
        for key in path {
            at = match (self.types.resolve(&at), key) {
                (Label::Fields(fields) | Label::Open(fields), Expr::Str(name)) => {
                    let found = fields.iter().find(|(field, _)| field == name)?;
                    found.1.clone()
                }
                (Label::ArrayOf(element), key) if !matches!(key, Expr::Str(_)) => {
                    (**element).clone()
                }
                (Label::ObjectOf(values), _) => (**values).clone(),
                _ => return None,
            };
        }
        Some(at)
    }

    fn type_of(&self, value: &Expr, from: usize) -> Option<Label> {
        match value {
            Expr::Number(n) => Some(Label::Value(LabelValue::Number(*n))),
            Expr::Str(text) => Some(Label::Value(LabelValue::Str(text.clone()))),
            Expr::Bool(b) => Some(Label::Value(LabelValue::Bool(*b))),
            Expr::Null => Some(kind(ValueKind::Null)),
            Expr::Interpolated(_) => Some(kind(ValueKind::String)),
            Expr::LengthOf(_) | Expr::Unary(UnOp::Neg, _) => Some(kind(ValueKind::Number)),
            Expr::Unary(UnOp::Not, _) | Expr::Is(..) => Some(kind(ValueKind::Boolean)),
            Expr::Ident(name) => self.name(name, from).cloned(),
            Expr::Array(items) => {
                let items: Option<Vec<Label>> =
                    items.iter().map(|item| self.type_of(item, from)).collect();
                // Of nothing: in every list's type.
                Some(Label::ArrayOf(Box::new(union(items?))))
            }
            Expr::Object(literal) => {
                let mut fields = Vec::new();
                for (key, value) in literal {
                    let label = self.type_of(value, from);
                    let label = label.unwrap_or_else(|| Label::Named("Any".to_string()));
                    fields.push((key.as_literal()?.to_string(), label));
                }
                Some(Label::Fields(fields))
            }
            Expr::Field(of, name) => match self.types.resolve(&self.type_of(of, from)?) {
                Label::Fields(fields) => {
                    Some(match fields.iter().find(|(field, _)| field == name) {
                        Some((_, label)) => label.clone(),
                        None if name == "_class" => return None,
                        None => kind(ValueKind::Null),
                    })
                }
                Label::Open(fields) => {
                    let found = fields.iter().find(|(field, _)| field == name)?;
                    Some(found.1.clone())
                }
                _ => None,
            },
            // A place past the end answers null.
            Expr::Index(of, _) => match self.types.resolve(&self.type_of(of, from)?) {
                Label::ArrayOf(element) | Label::ObjectOf(element) => {
                    Some(union(vec![(**element).clone(), kind(ValueKind::Null)]))
                }
                _ => None,
            },
            Expr::Slice { value, .. } => {
                let of = self.type_of(value, from)?;
                match self.types.kind_of(&of)? {
                    ValueKind::String => Some(kind(ValueKind::String)),
                    ValueKind::Array => Some(of),
                    _ => None,
                }
            }
            Expr::SetAt { .. } => None,
            Expr::Binary(left, op, right) => match op {
                BinOp::Sub | BinOp::Mul | BinOp::Div => Some(kind(ValueKind::Number)),
                BinOp::Add => {
                    let (l, r) = (self.type_of(left, from)?, self.type_of(right, from)?);
                    match (self.types.kind_of(&l)?, self.types.kind_of(&r)?) {
                        (ValueKind::Number, ValueKind::Number) => Some(kind(ValueKind::Number)),
                        // One more element, or as many as the other has.
                        (ValueKind::Array, ValueKind::Array) => Some(union(vec![l, r])),
                        (ValueKind::Array, _) => Some(union(vec![l, Label::ArrayOf(Box::new(r))])),
                        (_, ValueKind::Array) => Some(union(vec![Label::ArrayOf(Box::new(l)), r])),
                        (ValueKind::String, _) | (_, ValueKind::String) => {
                            Some(kind(ValueKind::String))
                        }
                        _ => None,
                    }
                }
                _ => Some(kind(ValueKind::Boolean)),
            },
        }
    }

    /// Whether every value in `inner` is in `outer`.
    fn within(&self, inner: &Label, outer: &Label, depth: usize) -> bool {
        if inner == outer {
            return true;
        }
        if depth > 24 {
            return false;
        }
        let deeper = |a: &Label, b: &Label| self.within(a, b, depth + 1);
        let (a, b) = (self.types.resolve(inner), self.types.resolve(outer));
        match (a, b) {
            (_, Label::Named(any)) if any == "Any" => true,
            (Label::Union(members), _) => members.iter().all(|member| deeper(member, outer)),
            (_, Label::Union(members)) => members.iter().any(|member| deeper(inner, member)),
            (Label::Named(any), _) if any == "Any" => false,
            (_, Label::Named(name)) => match ValueKind::parse(name) {
                Some(kind) => self.types.kind_of(a) == Some(kind),
                None => false,
            },
            (Label::Value(x), Label::Value(y)) => x == y,
            (Label::ArrayOf(x), Label::ArrayOf(y)) | (Label::ObjectOf(x), Label::ObjectOf(y)) => {
                deeper(x, y)
            }
            (Label::Fields(fields), Label::ObjectOf(y)) => fields.iter().all(|(_, x)| deeper(x, y)),
            (
                Label::Fields(given) | Label::Open(given),
                Label::Fields(asked) | Label::Open(asked),
            ) => {
                let given_open = matches!(a, Label::Open(_));
                let asked_open = matches!(b, Label::Open(_));
                asked.iter().all(
                    |(name, y)| match given.iter().find(|(field, _)| field == name) {
                        Some((_, x)) => deeper(x, y),
                        None => !given_open && name != "_class" && self.types.admits_null(y),
                    },
                ) && (asked_open
                    || !given_open
                        && given.iter().all(|(name, _)| {
                            name == "_class" || asked.iter().any(|(field, _)| field == name)
                        }))
            }
            _ => false,
        }
    }
}

fn kind(kind: ValueKind) -> Label {
    Label::Named(kind.name().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether the last emit written is sure to be taken.
    fn certain(source: &str) -> bool {
        let program = crate::parser::parse(&crate::lexer::tokenize(source).unwrap()).unwrap();
        let entries = Entries::of(&program);
        let mut emits = Vec::new();
        for statement in &program.statements {
            if let Stmt::HandlerDef { body, .. } = statement {
                sent(body, 1, &mut emits);
            }
        }
        sent(&program.statements, 0, &mut emits);
        entries.certain(emits.last().expect("an emit").1)
    }

    #[test]
    fn a_value_written_out_is_known() {
        let take = "Take { xs ∈ Array of Number, name ∈ String ∪ Null } =>\n    return Ok\n\n";
        assert!(certain(&format!(
            "{take}emit Take {{ xs = [1, 2] }} to this\n"
        )));
        assert!(certain(&format!(
            "{take}ys = []\nys += 3\nemit Take {{ xs = ys, name = \"a\" + 1 }} to this\n"
        )));
        assert!(!certain(&format!(
            "{take}emit Read to core get r\nemit Take {{ xs = r.xs }} to this\n"
        )));
    }

    #[test]
    fn what_came_in_through_a_label_goes_on_without_a_look() {
        let types = "type Tree = { name ∈ String, children ∈ Array of Tree }\n";
        assert!(certain(&format!(
            "{types}Walk {{ tree ∈ Tree }} =>\n    loop child over tree.children\n        emit \
             Walk {{ tree = child }} to this\n    return Ok\n"
        )));
        assert!(!certain(&format!(
            "{types}Walk {{ tree ∈ Tree }} =>\n    emit Read to core get r\n    tree = r.tree\n    \
             emit Walk {{ tree = tree }} to this\n    return Ok\n"
        )));
    }

    #[test]
    fn a_label_on_a_variable_is_no_proof() {
        assert!(!certain(
            "Take { n ∈ Number } =>\n    return Ok\n\nemit Read to core get r\nn ∈ Number = \
             r.n\nemit Take { n = n } to this\n"
        ));
    }
}
