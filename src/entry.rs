// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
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
//! literals, what an operator answers, and the label on a name, which
//! `held.rs` has every value given to it looked at for.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::rc::Rc;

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
    /// The particles that are sure to give all of them, and nothing the
    /// handler does not name.
    certain: HashSet<usize>,
    /// What modules take of what is sent to them as it is, by alias.
    pub modules: HashMap<String, Rc<Vec<Taken>>>,
}

/// Who takes a particle of `class`: this program's handler, or a module's.
pub fn taker(module: Option<&str>, class: &str) -> String {
    match module {
        Some(module) => format!("'{class}' of module '{module}'"),
        None => format!("handler '{class}'"),
    }
}

/// What a `taker` that asks for `field ∈ label` and is not given it says, up
/// to what it was given instead. Both backends end it: `, and the particle
/// has none`, `, and the string it is given is not one`, or where inside it
/// the first thing wrong is: `, and 'tree.left' is missing`.
pub fn asks(taker: &str, field: &str, label: &Label) -> String {
    let label = crate::ast::in_a_sentence(&label.spelling());
    format!("{taker} takes '{field}' ∈ {label}")
}

/// What a `taker` whose list is closed says of a particle with a field it
/// does not name.
pub fn takes_no(taker: &str, field: &str) -> String {
    format!("{taker} takes no field '{field}'")
}

/// What a module takes for one class, by its contract.
#[derive(Debug, Clone)]
pub struct Taken {
    pub class: String,
    /// As `taker` says it.
    pub taker: String,
    /// Each field, and its label (`Any` for one with none).
    pub fields: Vec<(String, Label)>,
    pub open: bool,
}

/// What the module of this `contract` takes. A label this compiler cannot
/// read asks nothing: the contract may be newer than it.
fn taken(contract: &crate::diagnostics::ModuleContract) -> Vec<Taken> {
    let any = || Label::Named("Any".to_string());
    let handlers = contract.handlers.iter().flatten();
    handlers
        .map(|handler| Taken {
            class: handler.name.clone(),
            taker: taker(Some(&contract.name), &handler.name),
            fields: handler
                .fields
                .iter()
                .map(|field| {
                    let label = field.type_name.as_deref();
                    let label = label.and_then(|label| crate::parser::parse_label(label).ok());
                    (field.wire_name.clone(), label.unwrap_or_else(any))
                })
                .collect(),
            open: handler.other_fields,
        })
        .collect()
}

/// By alias, what each module takes that is sent a value from somewhere else
/// as it is (`emit r.value to json`). A particle written out in its `emit` has
/// the fields it is seen to have, which is `code check`'s to look at.
fn module_takes(program: &Program) -> HashMap<String, Rc<Vec<Taken>>> {
    fn sent_whole<'a>(statements: &'a [Stmt], aliases: &mut HashSet<&'a str>) {
        for statement in statements {
            match statement {
                Stmt::Emit {
                    particle,
                    target: EmitTarget::Module(alias),
                    ..
                } if !matches!(particle, Expr::Object(_)) => {
                    aliases.insert(alias);
                }
                Stmt::If { body, .. }
                | Stmt::Loop { body, .. }
                | Stmt::HandlerDef { body, .. }
                | Stmt::Import { body, .. } => sent_whole(body, aliases),
                _ => {}
            }
        }
    }
    let mut aliases = HashSet::new();
    sent_whole(&program.statements, &mut aliases);
    if aliases.is_empty() {
        return HashMap::new();
    }
    let contracts = crate::diagnostics::contracts_of(program);
    let links = crate::introspection::native_links(program);
    links
        .into_iter()
        .filter(|(alias, _)| aliases.contains(alias.as_str()))
        .filter_map(|(alias, path)| Some((alias, Rc::new(taken(contracts.get(&path)?)))))
        .filter(|(_, taken)| !taken.is_empty())
        .collect()
}

/// Whether a handler with these fields names `field`. A particle's class is
/// what it is, and not one of them.
pub fn names(fields: &[Field], field: &str) -> bool {
    field == "_class" || fields.iter().any(|one| one.field == field)
}

impl Entries {
    pub fn of(program: &Program) -> Entries {
        let types = Types::of(program);
        let mut handlers = HashMap::new();
        collect(&program.statements, &mut handlers);
        let mut entries = Entries {
            modules: module_takes(program),
            ..Entries::default()
        };
        for (class, (fields, _)) in &handlers {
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
        let asks = |(fields, open): &(&[Field], bool)| !open || !fields.is_empty();
        if handlers.values().any(asks) {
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

/// Each handler's fields, and whether its list is open.
type Handlers<'a> = HashMap<&'a str, (&'a [Field], bool)>;

fn collect<'a>(statements: &'a [Stmt], handlers: &mut Handlers<'a>) {
    for statement in statements {
        match statement {
            Stmt::HandlerDef {
                class_name,
                fields,
                open,
                ..
            } => {
                handlers.entry(class_name).or_insert((fields, *open));
            }
            Stmt::Import { body, .. } => collect(body, handlers),
            _ => {}
        }
    }
}

/// What gives a name its value.
enum Gives<'a> {
    Value(&'a Expr),
    /// This, looked at for the label its name has.
    Held(&'a Expr, &'a Label),
    /// Each value of this list or object, in turn.
    Each(&'a Expr),
    /// Each key of it.
    Key(&'a Expr),
    /// A handler's field with this label, or one of a `get` list: looked at
    /// on the way in.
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

/// Which emits of this file, and of those it links, need no look.
fn file<'a>(statements: &'a [Stmt], handlers: &Handlers<'a>, types: &Types, entries: &mut Entries) {
    for statement in statements {
        if let Stmt::Import { body, .. } = statement {
            file(body, handlers, types, entries);
        }
    }
    let proof = prove(statements, types, false, None);
    let mut emits = Vec::new();
    sent(statements, 0, &mut emits);
    for statement in statements {
        if let Stmt::HandlerDef {
            class_name, body, ..
        } = statement
        {
            sent(body, proof.handled[class_name.as_str()], &mut emits);
        }
    }
    for (from, particle) in emits {
        let Expr::Object(literal) = particle else {
            continue;
        };
        let Some((FieldKey::Literal(key), Expr::Str(class))) = literal.first() else {
            continue;
        };
        let Some((fields, open)) = handlers.get(class.as_str()).filter(|_| key == "_class") else {
            continue;
        };
        let computed = literal.iter().any(|(key, _)| key.as_literal().is_none());
        if computed {
            continue;
        }
        let named = |(key, _): &(FieldKey, Expr)| {
            let key = key.as_literal();
            key.is_some_and(|key| names(fields, key))
        };
        let nothing_more = *open || literal.iter().all(named);
        let asked = entries.asked.get(class).map_or(&[][..], Vec::as_slice);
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
        if given.len() == asked.len() && nothing_more {
            entries.certain.insert(address);
        }
        entries.given.insert(address, given);
    }
}

/// What is known of the names in one file. With `written_only`, only what the
/// file writes out counts, and no label. `held` are the assignments whose
/// value is looked at for a label, by its address, where the program does not
/// say so itself yet (`Expr::Labelled`).
pub(crate) fn prove<'a>(
    statements: &'a [Stmt],
    types: &'a Types,
    written_only: bool,
    held: Option<&HashMap<usize, &'a Label>>,
) -> Proof<'a> {
    let mut functions = vec![Names::default()];
    // A name written in a handler is the file's own when the top level has
    // it, so those are gathered first.
    walk(statements, 0, &HashSet::new(), held, &mut functions);
    let top: HashSet<&str> = functions[0].given.keys().copied().collect();
    let mut handled = HashMap::new();
    for statement in statements {
        if let Stmt::HandlerDef {
            class_name,
            fields,
            body,
            ..
        } = statement
        {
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
            walk(body, at, &top, held, &mut functions);
        }
    }

    // Everything is guessed to be of the type it starts with, and what is
    // given something else is dropped, until nothing is: what is left holds
    // together, and the first value of each was in its type.
    let labels = functions.iter().enumerate().flat_map(|(at, names)| {
        let labels = names.labels.iter();
        labels.map(move |(name, label)| ((at, *name), *label))
    });
    let only = functions.iter().enumerate().flat_map(|(at, names)| {
        names.given.iter().filter_map(move |(name, given)| {
            let [(from, Gives::Value(value))] = given.as_slice() else {
                return None;
            };
            let written = matches!(
                value,
                Expr::Object(_)
                    | Expr::Array(_)
                    | Expr::Number(_)
                    | Expr::Str(_)
                    | Expr::Bool(_)
                    | Expr::Null
            );
            written.then_some(((at, *name), (*value, *from)))
        })
    });
    let mut proof = Proof {
        labels: labels.collect(),
        only: only.collect(),
        types,
        written_only,
        handled,
        known: HashMap::new(),
        top,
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
                        .map(|label| widened(&label, written_only))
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
    proof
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
/// stands for its kind (`i = 0` counts on). A particle's class stays the one
/// it is where `classes` are asked for.
fn widened(label: &Label, classes: bool) -> Label {
    let widened = |label: &Label| widened(label, classes);
    let fields = |fields: &[(String, Label)]| {
        let widen = |(name, label): &(String, Label)| match label {
            Label::Value(_) if classes && name == "_class" => (name.clone(), label.clone()),
            _ => (name.clone(), widened(label)),
        };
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

/// So many labels are looked through faster than they are hashed.
const FEW: usize = 16;

/// All of `members` as one type: each once, and one list of what several
/// lists hold.
fn union(members: Vec<Label>) -> Label {
    let mut each: Vec<Label> = Vec::new();
    // Where in `each` a label of this hash is, once there are more than a few:
    // a list written out with a thousand rows may have as many members.
    let mut places: HashMap<u64, Vec<usize>> = HashMap::new();
    let hasher = RandomState::new();
    let mut elements: Option<Vec<Label>> = None;
    let mut left: Vec<Label> = members;
    left.reverse();
    while let Some(member) = left.pop() {
        match member {
            Label::Union(parts) => left.extend(parts.into_iter().rev()),
            Label::ArrayOf(element) => elements.get_or_insert_with(Vec::new).push(*element),
            one if each.len() < FEW => {
                if !each.contains(&one) {
                    each.push(one);
                }
            }
            one => {
                if places.is_empty() {
                    for (at, one) in each.iter().enumerate() {
                        places.entry(hasher.hash_one(one)).or_default().push(at);
                    }
                }
                let there = places.entry(hasher.hash_one(&one)).or_default();
                if !there.iter().any(|at| each[*at] == one) {
                    there.push(each.len());
                    each.push(one);
                }
            }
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
pub(crate) fn exception() -> Label {
    let any = |name: &str| (name.to_string(), Label::Named("Any".to_string()));
    let fields = crate::diagnostics::EXCEPTION_FIELDS.iter().copied();
    Label::Fields(std::iter::once("_class").chain(fields).map(any).collect())
}

/// The class of a particle written in place and sent to `this`.
pub(crate) fn own_class<'a>(particle: &'a Expr, target: &EmitTarget) -> Option<&'a str> {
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
    held: Option<&HashMap<usize, &'a Label>>,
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
                let address = value as *const Expr as usize;
                match held.and_then(|held| held.get(&address)) {
                    Some(label) => give(name, Gives::Held(value, label)),
                    None => give(name, Gives::Value(value)),
                }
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
                walk(body, at, top, held, functions);
            }
            Stmt::If { body, .. } => walk(body, at, top, held, functions),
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
                        match &field.annotation {
                            Some(label) => give(&field.name, Gives::Label(label)),
                            None => give(&field.name, Gives::Unknown),
                        }
                    }
                }
                None | Some(EmitResult::Unwanted) => {}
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

/// The types of a file's names, by the function they are in: 0 is the top
/// level, then each handler in the order written.
pub(crate) struct Proof<'a> {
    types: &'a Types,
    /// Whether only what the file writes out counts, and no label.
    written_only: bool,
    /// The function each class's handler is, in this file.
    handled: HashMap<&'a str, usize>,
    known: Known,
    top: HashSet<&'a str>,
    /// The label written on a name, by the function it is in.
    labels: HashMap<(usize, &'a str), &'a Label>,
    /// The names given one value and nothing else, by the function they are
    /// in: a value written out, and the function it is written in.
    only: HashMap<(usize, &'a str), (&'a Expr, usize)>,
}

impl Proof<'_> {
    /// The value written out that is all `name` ever is.
    pub(crate) fn only(&self, name: &str, from: usize) -> Option<(&Expr, usize)> {
        let of = if self.top.contains(name) { 0 } else { from };
        self.only.get(&(of, name)).copied()
    }

    pub(crate) fn types(&self) -> &Types {
        self.types
    }

    /// The function this file's handler for `class` is.
    pub(crate) fn function(&self, class: &str) -> usize {
        self.handled[class]
    }

    /// The label written on `name`, as it is seen in the function `from`.
    pub(crate) fn label(&self, name: &str, from: usize) -> Option<&Label> {
        let of = if self.top.contains(name) { 0 } else { from };
        self.labels.get(&(of, name)).copied()
    }

    fn name(&self, name: &str, from: usize) -> Option<&Label> {
        let of = if self.top.contains(name) { 0 } else { from };
        self.known.get(&(of, name.to_string()))
    }

    /// What this file's handler for `class` answers, null and a failure's
    /// Exception among it.
    pub(crate) fn answer(&self, class: &str) -> Option<Label> {
        let of = *self.handled.get(class)?;
        let answer = self.known.get(&(of, ANSWER.to_string()))?.clone();
        Some(union(vec![answer, kind(ValueKind::Null), exception()]))
    }

    /// The type of what a binding gives, where it is known.
    fn given(&self, gives: &Gives<'_>, from: usize) -> Option<Label> {
        match gives {
            Gives::Value(value) => self.type_of(value, from),
            Gives::Held(value, _) if self.written_only => self.type_of(value, from),
            Gives::Held(_, label) => Some((*label).clone()),
            // What came in is no more than its label says, and that is where to
            // say it.
            Gives::Label(_) if self.written_only => None,
            Gives::Label(label) => Some((*label).clone()),
            Gives::Answer(class) => self.answer(class),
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
            Gives::Held(value, _) if self.written_only => self.fits(value, label, from),
            Gives::Held(value, held) => {
                self.within(held, label, 0) || self.fits(value, label, from)
            }
            other => self
                .given(other, from)
                .is_some_and(|given| self.within(&given, label, 0)),
        }
    }

    /// Whether `value` is sure to be in `label`.
    pub(crate) fn fits(&self, value: &Expr, label: &Label, from: usize) -> bool {
        match (value, self.types.resolve(label)) {
            (_, Label::Named(any)) if any == "Any" => true,
            (Expr::Labelled(value, held), _) => {
                self.within(&held.label, label, 0) || self.fits(value, label, from)
            }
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
            // What cannot be joined gives nothing at all.
            (Expr::Binary(left, BinOp::Add, right), _) if self.never_joins(left, right, from) => {
                true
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
                let either = |side: &Expr| match side {
                    Expr::Labelled(_, held) => self.joins_on(&held.label, label, element),
                    _ => false,
                };
                (list(left) && (list(right) || one(right) || either(right)))
                    || (one(left) && list(right))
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

    /// Whether each of `more` is a list in `label`, or one `element` that is
    /// no list: joined to a list in `label`, it stays in it.
    fn joins_on(&self, more: &Label, label: &Label, element: &Label) -> bool {
        match self.types.resolve(more) {
            Label::Union(members) => members.iter().all(|m| self.joins_on(m, label, element)),
            one => match self.types.kind_of(one) {
                Some(ValueKind::Array) => self.within(one, label, 0),
                Some(_) => self.within(one, element, 0),
                None => false,
            },
        }
    }

    /// The label of the part of a `label` that `path` leads to, where writing
    /// it keeps the whole in `label`.
    pub(crate) fn part(&self, label: &Label, path: &[Expr]) -> Option<Label> {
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

    fn never_joins(&self, left: &Expr, right: &Expr, from: usize) -> bool {
        let kind = |side: &Expr| self.kind_of(&self.type_of(side, from)?);
        matches!((kind(left), kind(right)), (Some(l), Some(r)) if !joins(l, r))
    }

    /// The one of the six types all of `label` is of.
    pub(crate) fn kind_of(&self, label: &Label) -> Option<ValueKind> {
        self.types.kind_of(label)
    }

    /// The type every value `value` can have here is in, where it is known.
    pub(crate) fn type_of(&self, value: &Expr, from: usize) -> Option<Label> {
        match value {
            Expr::Labelled(value, held) => match self.type_of(value, from) {
                Some(known) if self.within(&known, &held.label, 0) => Some(known),
                _ => Some(held.label.clone()),
            },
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
                    // A text and any of the bare values are a text.
                    let bare = |of: &Label| {
                        let kinds = Entries::kinds(of, self.types);
                        kinds.is_some_and(|kinds| {
                            !kinds.contains(&ValueKind::Array)
                                && !kinds.contains(&ValueKind::Object)
                        })
                    };
                    if self.types.kind_of(&l) == Some(ValueKind::String) && bare(&r) {
                        return Some(kind(ValueKind::String));
                    }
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
    pub(crate) fn within(&self, inner: &Label, outer: &Label, depth: usize) -> bool {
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

/// Whether `+` takes the two: numbers, two objects, a list and anything, a
/// text and anything but an object or null.
pub(crate) fn joins(left: ValueKind, right: ValueKind) -> bool {
    use ValueKind::{Array, Null, Number, Object, String as Text};
    match (left, right) {
        (Array, _) | (_, Array) => true,
        (Text, other) | (other, Text) => !matches!(other, Object | Null),
        (Number, Number) | (Object, Object) => true,
        _ => false,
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
    fn a_label_on_a_variable_is_a_proof_once_it_is_held_to() {
        let source = "Take { n ∈ Number } =>\n    return Ok\n\nemit Read to core get r\nn ∈ \
                      Number = r.n\nemit Take { n = n } to this\n";
        assert!(!certain(source));
        let program = crate::parser::parse(&crate::lexer::tokenize(source).unwrap()).unwrap();
        let program = crate::held::looked_at(&program);
        let entries = Entries::of(&program);
        let mut emits = Vec::new();
        sent(&program.statements, 0, &mut emits);
        assert!(entries.certain(emits.last().expect("an emit").1));
    }
}
