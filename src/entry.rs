// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! What a handler's labels ask of a particle, and which of it is known
//! before the program runs.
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

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::rc::Rc;

use crate::ast::{
    BinOp, EmitResult, EmitTarget, Expr, Field, FieldKey, Label, LabelValue, LoopOver, Program,
    Stmt, UnOp, ValueKind,
};
use crate::held;
use crate::types::{answer_name, Types, ABSENT, FAILURE, LEFT_OUT, UNSAID};

/// What each handler asks, and the emits that are sure to give it.
#[derive(Default)]
pub struct Entries {
    /// By class: the position of each labelled field that asks something, and
    /// its label. `Any` asks nothing.
    pub asked: HashMap<String, Vec<(usize, Label)>>,
    /// The positions of the labelled fields a `send Class { … } to this` is
    /// sure to give, by the address of its particle.
    pub given: HashMap<usize, HashSet<usize>>,
    /// The particles that are sure to give all of them, and nothing the
    /// handler does not name.
    certain: HashSet<usize>,
    /// What modules take of what is sent to them as it is, by alias.
    pub modules: HashMap<String, Rc<Vec<Taken>>>,
    /// What modules say they answer, by alias.
    answers: HashMap<String, Vec<Rc<Answered>>>,
    /// What each linked module takes, by alias and in `link` order: who
    /// hears an `emit`. Empty in a program that emits nothing.
    pub listeners: Listeners,
    /// What a module written in Code emits to its base, by alias.
    pub emits: HashMap<String, Vec<String>>,
    /// The modules this program uses something for a link of, by their number.
    pub libraries: BTreeMap<usize, Library>,
}

/// Who asks, for a module that is given what its links are of: this and the
/// module's number. Must match `runtime.c`'s `LIBRARY_ASKS`.
pub const LIBRARY_ASKS: usize = 1 << 24;

/// A module that is given what its links are of: what it asked that for, and
/// is said later, is for the module.
pub struct Library {
    pub alias: String,
    /// The classes it takes.
    pub takes: Vec<String>,
}

/// Each linked module by its alias, and what it says it takes.
pub type Listeners = Vec<Listener>;

#[derive(Clone)]
pub struct Listener {
    pub alias: String,
    pub takes: Rc<Vec<Taken>>,
    /// Whether this is the link that opened the module: under this name it
    /// hears what is for everyone, once.
    pub opens: bool,
}

/// Each link of a native module in the program's files, in the order they
/// run: its alias, the module's path and whether it opens it.
pub(crate) fn native_links(program: &Program) -> Vec<(String, String, bool)> {
    fn each(statements: &[Stmt], found: &mut Vec<(String, String, bool)>) {
        for statement in statements {
            match statement {
                Stmt::ImportNative {
                    alias, path, opens, ..
                } => found.push((alias.clone(), path.clone(), *opens)),
                Stmt::Import { body, .. } => each(body, found),
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    each(&program.statements, &mut found);
    found
}

/// Whether anything in `statements`, or in a file they link, is an `emit`.
pub fn emits(statements: &[Stmt]) -> bool {
    statements.iter().any(|statement| match statement {
        Stmt::Emit { .. } => true,
        Stmt::If { body, .. }
        | Stmt::Loop { body, .. }
        | Stmt::OnFailure { body, .. }
        | Stmt::HandlerDef { body, .. }
        | Stmt::Import { body, .. } => emits(body),
        _ => false,
    })
}

/// Who takes a particle of `class`: this program's handler, or a module's.
pub fn taker(module: Option<&str>, class: &str) -> String {
    match module {
        Some(module) => format!("'{class}' of module '{module}'"),
        None => format!("handler '{}'", crate::links::written(class)),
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

/// What a module answers for one class, by its contract. Its code is not this
/// compiler's to read, so each answer is held to it as it comes.
#[derive(Debug)]
pub struct Answered {
    pub class: String,
    /// `'Upper' of module 'strings'`.
    pub who: String,
    /// The classes, as a sentence has them: `UpperResult ∪ Sent`.
    pub says: String,
    pub answers: Vec<Taken>,
    /// Whether it answers other classes too.
    pub others: bool,
}

impl Answered {
    /// What `answer` is that the contract does not say. Must match
    /// `runtime.c`'s `code_module_answers`.
    pub fn fault(&self, answer: &crate::value::Value, types: &Types) -> Option<String> {
        use crate::value::Value;
        let who = &self.who;
        let given: &[(String, Value)] = match answer {
            Value::Object(fields) => fields,
            _ => &[],
        };
        let class = given.iter().find_map(|(key, value)| match value {
            Value::Str(class) if key == "_class" => Some(&**class),
            _ => None,
        });
        let Some(class) = class else {
            return Some(format!("{who} answered no particle"));
        };
        if class == "Exception" {
            return None;
        }
        let Some(said) = self.answers.iter().find(|one| one.class == class) else {
            let says = &self.says;
            let fault = format!("{who} answered '{class}', and its contract says {says}");
            return (!self.others).then_some(fault);
        };
        let lacks = said.fields.iter().find(|(field, label)| {
            let value = given.iter().find(|(key, _)| key == field);
            !types.contains(label, value.map_or(&Value::Null, |(_, value)| value))
        });
        if let Some((field, label)) = lacks {
            return Some(broken(who, field, label));
        }
        let named = |key: &str| key == "_class" || said.fields.iter().any(|(f, _)| f == key);
        let more = given.iter().find(|(key, _)| !said.open && !named(key));
        more.map(|(key, _)| format!("{who} answered '{key}', a field its contract does not have"))
    }
}

/// What is said of an answer whose `field` is not what the contract says.
pub fn broken(who: &str, field: &str, label: &Label) -> String {
    let label = crate::ast::in_a_sentence(&label.spelling());
    format!("{who} says it answers '{field}' ∈ {label}, and did not")
}

/// What a contract says of some fields. A label this compiler cannot read asks
/// nothing: the contract may be newer than it.
pub(crate) fn labelled(fields: &[crate::introspection::FieldDescription]) -> Vec<(String, Label)> {
    let any = || Label::Named("Any".to_string());
    let read = |field: &crate::introspection::FieldDescription| {
        let label = field.type_name.as_deref();
        let label = label.and_then(|label| crate::parser::parse_label(label).ok());
        (field.wire_name.clone(), label.unwrap_or_else(any))
    };
    fields.iter().map(read).collect()
}

/// What the module of this `contract` says it answers.
fn answers(contract: &crate::diagnostics::ModuleContract) -> Vec<Rc<Answered>> {
    answers_of(
        &contract.name,
        contract.handlers.as_deref().unwrap_or_default(),
    )
}

/// What these handlers of the module `name` say they answer.
pub(crate) fn answers_of(
    name: &str,
    handlers: &[crate::introspection::HandlerDescription],
) -> Vec<Rc<Answered>> {
    let one = |handler: &crate::introspection::HandlerDescription| {
        let classes = handler.answers.iter().map(|answer| answer.name.as_str());
        let answers = handler.answers.iter().map(|answer| Taken {
            class: answer.name.clone(),
            taker: String::new(),
            fields: labelled(&answer.fields),
            open: answer.other_fields,
        });
        Rc::new(Answered {
            class: handler.name.clone(),
            who: taker(Some(name), &handler.name),
            says: classes.collect::<Vec<_>>().join(" ∪ "),
            answers: answers.collect(),
            others: handler.other_answers,
        })
    };
    handlers.iter().map(one).collect()
}

/// What the module of this `contract` takes.
fn taken(contract: &crate::diagnostics::ModuleContract) -> Vec<Taken> {
    let handlers = contract.handlers.iter().flatten();
    handlers
        .map(|handler| Taken {
            class: handler.name.clone(),
            taker: taker(Some(&contract.name), &handler.name),
            fields: labelled(&handler.fields),
            open: handler.other_fields,
        })
        .collect()
}

/// The modules that are given something by a link of them in `statements`, or
/// in a file linked there.
fn libraries(
    statements: &[Stmt],
    contracts: &crate::diagnostics::Contracts,
) -> BTreeMap<usize, Library> {
    let mut found = BTreeMap::new();
    for statement in statements {
        match statement {
            Stmt::Import { body, .. } => found.extend(libraries(body, contracts)),
            Stmt::ImportNative {
                alias,
                path,
                module,
                uses,
                ..
            } if !uses.is_empty() => {
                let handlers = contracts.get(path).and_then(|one| one.handlers.as_ref());
                let takes = handlers.into_iter().flatten();
                let library = Library {
                    alias: alias.clone(),
                    takes: takes.map(|handler| handler.name.clone()).collect(),
                };
                found.insert(*module, library);
            }
            _ => {}
        }
    }
    found
}

/// By alias, what each module takes that is sent a value from somewhere else
/// as it is (`send r.value to json`). A particle written out in its `send` has
/// the fields it is seen to have, which is `code check`'s to look at.
fn module_takes(
    program: &Program,
    contracts: &crate::diagnostics::Contracts,
) -> HashMap<String, Rc<Vec<Taken>>> {
    fn sent_whole<'a>(statements: &'a [Stmt], aliases: &mut HashSet<&'a str>) {
        for statement in statements {
            match statement {
                Stmt::Send {
                    particle,
                    target: EmitTarget::Module(alias),
                    ..
                } if !matches!(particle, Expr::Object(_)) => {
                    aliases.insert(alias);
                }
                Stmt::If { body, .. }
                | Stmt::Loop { body, .. }
                | Stmt::OnFailure { body, .. }
                | Stmt::HandlerDef { body, .. }
                | Stmt::Import { body, .. } => sent_whole(body, aliases),
                _ => {}
            }
        }
    }
    let mut aliases = HashSet::new();
    sent_whole(&program.statements, &mut aliases);
    native_links(program)
        .into_iter()
        .filter(|(alias, ..)| aliases.contains(alias.as_str()))
        .filter_map(|(alias, path, _)| Some((alias, Rc::new(taken(contracts.get(&path)?)))))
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
        let types = answered(program, &Types::of(program), None, None);
        let mut handlers = HashMap::new();
        collect(&program.statements, &mut handlers);
        let contracts = crate::diagnostics::contracts_of(program);
        let links = native_links(program).into_iter();
        let listeners = match emits(&program.statements) {
            true => links.clone(),
            false => Vec::new().into_iter(),
        };
        let mut entries = Entries {
            listeners: listeners
                .filter_map(|(alias, path, opens)| {
                    let takes = Rc::new(taken(contracts.get(&path)?));
                    Some(Listener {
                        alias,
                        takes,
                        opens,
                    })
                })
                .collect(),
            modules: module_takes(program, &contracts),
            emits: links
                .clone()
                .filter_map(|(alias, path, _)| Some((alias, contracts.get(&path)?.emits.clone())))
                .filter(|(_, emits)| !emits.is_empty())
                .collect(),
            libraries: libraries(&program.statements, &contracts),
            answers: links
                .filter_map(|(alias, path, _)| Some((alias, answers(contracts.get(&path)?))))
                .collect(),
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

    /// What the module linked as `alias` says it answers to `particle`: for
    /// its class where that is written out, and else for each it takes.
    pub fn answers(&self, alias: &str, particle: &Expr) -> Rc<[Rc<Answered>]> {
        let each = self.answers.get(alias).into_iter().flatten();
        let sent = class_sent(particle);
        let fits = |one: &&Rc<Answered>| sent.is_none_or(|class| one.class == class);
        each.filter(fits).cloned().collect()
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
    /// What this program's handler for the class answers, or that of the
    /// module by that alias, and whether a failure is asked about there.
    Answer(Option<&'a str>, Option<&'a str>, bool),
    /// This field of a failure.
    Failure(&'a str),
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
    let proof = prove(statements, types, false, None, None);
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
    for (from, class, particle) in emits {
        let (Expr::Object(literal), Some(class)) = (particle, class) else {
            continue;
        };
        let Some((fields, open)) = handlers.get(class) else {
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

/// What values are, by the address of the expression.
pub(crate) type Seen = HashMap<usize, Label>;

/// What is known of the names in one file. With `written_only`, only what the
/// file writes out counts, and no label. `held` are the assignments whose
/// value is looked at for a label, by its address, where the program does not
/// say so itself yet (`Expr::Labelled`). With `asked`, a name that starts with
/// a value of a known type keeps to it when it is given what may be anything:
/// the check refuses that one where it is given (`doubts/unasked.rs`), so
/// this is not for what runs the program without it.
pub(crate) fn prove<'a>(
    statements: &'a [Stmt],
    types: &Types,
    written_only: bool,
    held: Option<&HashMap<usize, &'a Label>>,
    asked: Option<&Rc<Seen>>,
) -> Proof<'a> {
    let asks = asked.is_some();
    let begun = asks.then(|| held::begun(statements));
    let held = held.or(begun.as_ref().map(|names| &names.labels));
    let mut functions = vec![Names::default()];
    // A name written in a handler is the file's own when the top level has
    // it, so those are gathered first.
    walk(statements, 0, &HashSet::new(), held, &mut functions);
    // Not one that only a block of the top level has: no handler sees it.
    let mut top: HashSet<&str> = HashSet::new();
    for statement in statements {
        match statement {
            Stmt::Import { alias, .. } | Stmt::Link { alias, .. } => top.extend(alias.as_deref()),
            Stmt::ImportNative { alias, .. } => {
                top.insert(alias);
            }
            other => top.extend(names_given(other)),
        }
    }
    let links = statements.iter().filter_map(|statement| match statement {
        Stmt::ImportNative { alias, path, .. } => Some((alias.as_str(), path.as_str())),
        _ => None,
    });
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
    let shared = functions[0]
        .given
        .iter()
        .filter_map(|(name, given)| given.iter().any(|(from, _)| *from != 0).then_some(*name));
    let shared = shared.collect();
    let mut proof = Proof {
        labels: labels.collect(),
        only: only.collect(),
        types: types.with_answers(),
        links: links.collect(),
        shared,
        written_only,
        keeps: HashMap::new(),
        asked: asked.cloned().unwrap_or_default(),
        handled,
        known: HashMap::new(),
        top,
    };
    let begins = begun.as_ref().map(|names| &names.begins);
    let mut wanted: Vec<(usize, &str)> = Vec::new();
    for (at, names) in functions.iter().enumerate() {
        for name in names.given.keys() {
            wanted.push((at, name));
        }
    }
    wanted.sort();
    // The class each function answers, for those that are handlers.
    let mut answers: HashMap<usize, &str> = HashMap::new();
    for (class, at) in &proof.handled {
        answers.insert(*at, class);
        proof.types.undefine(&answer_name(None, class));
    }
    // What was given something of no known type, or did not hold together.
    let mut unknown = vec![false; wanted.len()];
    // Whether a guess took a part nothing is known of to be what the rest of
    // it is, and what was guessed without that when it did not hold.
    let mut supposes = vec![false; wanted.len()];
    let mut plainly = vec![false; wanted.len()];
    let leans = Leans::of(&wanted, &functions, &proof, &answers);
    // What has to be guessed, and looked at: again only when something it is
    // read from is guessed to be something else.
    let mut stale = vec![true; wanted.len()];
    let mut unseen = vec![true; wanted.len()];
    loop {
        // A name with a label is guessed to keep to it; another to be all it
        // is seen to be given, which takes a few rounds where one name's value
        // reads another's (or its own: `xs += x`).
        for _ in 0..4 {
            for (one, &(at, name)) in wanted.iter().enumerate() {
                if unknown[one] || !std::mem::take(&mut stale[one]) {
                    continue;
                }
                let names = &functions[at];
                let guess = match names.labels.get(name) {
                    Some(_) if proof.written_only => continue,
                    Some(label) => (*label).clone(),
                    None => {
                        let given = &names.given[name];
                        let mut labels: Vec<Option<Label>> = given
                            .iter()
                            .map(|(from, gives)| proof.given(gives, *from))
                            .collect();
                        let mut kept = Vec::new();
                        if let Some(begins) = begins {
                            for (one, value, label) in proof.keeps(given, &labels, begins) {
                                labels[one] = None;
                                kept.push((value, label));
                            }
                        }
                        let given: Vec<Label> = labels.iter().flatten().map(widened).collect();
                        proof.keeps.extend(kept);
                        if given.is_empty() {
                            continue;
                        }
                        let guess = match answers.get(&at).filter(|_| name == ANSWER) {
                            Some(class) => proof.merged(given, &answer_name(None, class)),
                            None => union(given),
                        };
                        match plainly[one] {
                            true => guess,
                            false => {
                                let supposed = supposed(guess.clone());
                                supposes[one] = supposed != guess;
                                supposed
                            }
                        }
                    }
                };
                let known = (at, name.to_string());
                if size(&guess) <= LARGEST_GUESS && proof.known.get(&known) != Some(&guess) {
                    if let Some(class) = answers.get(&at).filter(|_| name == ANSWER) {
                        proof.types.define(&answer_name(None, class), guess.clone());
                    }
                    proof.known.insert(known, guess);
                    unseen[one] = true;
                    leans.on(one, |other| {
                        stale[other] = true;
                        unseen[other] = true;
                    });
                }
            }
        }
        let wrong: Vec<usize> = (0..wanted.len())
            .filter(|&one| std::mem::take(&mut unseen[one]))
            .filter(|&one| {
                let (at, name) = wanted[one];
                let Some(label) = proof.known.get(&(at, name.to_string())) else {
                    return false;
                };
                functions[at].given[name].iter().any(|(from, gives)| {
                    let told = |value: &Expr| proof.keeps.contains_key(&held::address(value));
                    !matches!(gives, Gives::Value(value) if told(value))
                        && !proof.gives(gives, label, *from)
                })
            })
            .collect();
        if wrong.is_empty() {
            break;
        }
        // What leaned on one of them is guessed again without it.
        for one in leans.under(&wrong) {
            let (at, name) = wanted[one];
            proof.known.remove(&(at, name.to_string()));
            for (_, gives) in &functions[at].given[name] {
                if let Gives::Value(value) = gives {
                    proof.keeps.remove(&held::address(value));
                }
            }
            if let Some(class) = answers.get(&at).filter(|_| name == ANSWER) {
                proof.types.undefine(&answer_name(None, class));
            }
            stale[one] = true;
            unseen[one] = true;
        }
        for one in wrong {
            match supposes[one] && !plainly[one] {
                true => plainly[one] = true,
                false => unknown[one] = true,
            }
        }
    }
    proof
}

/// Which names' types are read from which others', each by its place among
/// those that are wanted.
struct Leans {
    /// The names that read each.
    readers: Vec<Vec<usize>>,
    /// Whether it is what a handler answers. That goes by a name in the types
    /// read from it, so what leans on one of those does on it too.
    answers: Vec<bool>,
}

impl Leans {
    fn of(
        wanted: &[(usize, &str)],
        functions: &[Names<'_>],
        proof: &Proof<'_>,
        answers: &HashMap<usize, &str>,
    ) -> Leans {
        fn names<'a>(value: &'a Expr, found: &mut Vec<&'a str>) {
            if let Expr::Ident(name) = value {
                found.push(name);
            }
            value.each_part(&mut |part| names(part, found));
        }
        let places: HashMap<(usize, &str), usize> = wanted
            .iter()
            .enumerate()
            .map(|(one, name)| (*name, one))
            .collect();
        let is_answer = |(at, name): &(usize, &str)| *name == ANSWER && answers.contains_key(at);
        let answers: Vec<bool> = wanted.iter().map(is_answer).collect();
        let mut readers = vec![Vec::new(); wanted.len()];
        for (one, (at, name)) in wanted.iter().enumerate() {
            let mut reads = HashSet::new();
            for (from, gives) in &functions[*at].given[name] {
                match gives {
                    Gives::Value(value)
                    | Gives::Held(value, _)
                    | Gives::Each(value)
                    | Gives::Key(value) => {
                        let mut found = Vec::new();
                        names(value, &mut found);
                        reads.extend(found.into_iter().filter_map(|name| {
                            let of = if proof.top.contains(name) { 0 } else { *from };
                            places.get(&(of, name)).copied()
                        }));
                    }
                    Gives::Answer(None, None, _) => {
                        reads.extend((0..wanted.len()).filter(|one| answers[*one]))
                    }
                    Gives::Answer(None, Some(class), _) => match proof.handled.get(class) {
                        Some(at) => reads.extend(places.get(&(*at, ANSWER))),
                        // Another file's, which may answer what one here does.
                        None => reads.extend((0..wanted.len()).filter(|one| answers[*one])),
                    },
                    Gives::Answer(..) | Gives::Label(_) | Gives::Failure(_) | Gives::Unknown => {}
                }
            }
            for read in reads {
                readers[read].push(one);
            }
        }
        Leans { readers, answers }
    }

    /// Goes over what to look at again when `one` is something else now.
    fn on(&self, one: usize, mut look: impl FnMut(usize)) {
        match self.answers[one] {
            true => self.under(&[one]).into_iter().for_each(look),
            false => self.readers[one].iter().for_each(|other| look(*other)),
        }
    }

    /// `names`, and everything that leans on one of them.
    fn under(&self, names: &[usize]) -> Vec<usize> {
        let mut seen = vec![false; self.readers.len()];
        let mut found = Vec::new();
        let mut left = names.to_vec();
        while let Some(one) = left.pop() {
            if !std::mem::replace(&mut seen[one], true) {
                found.push(one);
                left.extend(&self.readers[one]);
            }
        }
        found
    }
}

/// The types of `program`, with what each of its handlers answers, and with
/// `contracts` what the modules' do. Files are read by themselves, so an
/// answer that goes through several of them takes a round for each. `asked`
/// is `prove`'s.
pub(crate) fn answered(
    program: &Program,
    types: &Types,
    contracts: Option<&HashMap<String, crate::diagnostics::ModuleContract>>,
    asked: Option<&Rc<Seen>>,
) -> Types {
    fn files<'a>(statements: &'a [Stmt], found: &mut Vec<&'a [Stmt]>) {
        found.push(statements);
        for statement in statements {
            if let Stmt::Import { body, .. } = statement {
                files(body, found);
            }
        }
    }
    let mut types = types.with_answers();
    if let Some(contracts) = contracts {
        modules(program, contracts, &mut types);
    }
    let mut each = Vec::new();
    files(&program.statements, &mut each);
    each.retain(|file| file.iter().any(|s| matches!(s, Stmt::HandlerDef { .. })));
    // What each file sends to others' handlers: it is read again only when
    // one of those answers something else than was known.
    let mut sends: Vec<HashSet<&str>> = Vec::new();
    for file in &each {
        let mut emits = Vec::new();
        for statement in *file {
            if let Stmt::HandlerDef { body, .. } = statement {
                sent(body, 0, &mut emits);
            }
        }
        sent(file, 0, &mut emits);
        sends.push(emits.iter().filter_map(|(_, to, _)| *to).collect());
    }
    let mut changed: Option<HashSet<String>> = None;
    for _ in 0..3 {
        let mut next = types.clone();
        let mut told: HashSet<String> = HashSet::new();
        for (file, sends) in each.iter().zip(&sends) {
            let own = |class: &str| {
                let is = |s: &Stmt| matches!(s, Stmt::HandlerDef { class_name, .. } if class_name == class);
                file.iter().any(is)
            };
            let news = changed.as_ref().is_none_or(|changed| {
                sends
                    .iter()
                    .any(|class| changed.contains(*class) && !own(class))
            });
            if !news {
                continue;
            }
            let proof = prove(file, &types, false, None, asked);
            for class in proof.handled.keys() {
                let name = answer_name(None, class);
                if let Some(label) = proof.types.get(&name) {
                    if types.get(&name) != Some(label) {
                        told.insert(class.to_string());
                        next.define(&name, label.clone());
                    }
                }
            }
        }
        types = next;
        if told.is_empty() || each.len() == 1 {
            break;
        }
        changed = Some(told);
    }
    types
}

/// Stands for the class of a particle that is not known before it is sent.
const SOME_CLASS: &str = "";

/// What the modules `program` links answer, as their contracts say.
fn modules(
    program: &Program,
    contracts: &HashMap<String, crate::diagnostics::ModuleContract>,
    types: &mut Types,
) {
    let mut paths: HashMap<String, Option<String>> = HashMap::new();
    for (alias, path, _) in native_links(program) {
        let one = paths.entry(alias).or_insert_with(|| Some(path.clone()));
        if one.as_ref() != Some(&path) {
            *one = None;
        }
    }
    for (alias, path) in paths {
        if let Some(path) = path {
            types.module(&alias, &path);
        }
    }
    // Every handler answers with a particle, also one no contract tells of.
    let particle = || Label::Named("Particle".to_string());
    types.define(&answer_name(None, SOME_CLASS), particle());
    for (path, contract) in contracts {
        if contract.other_classes {
            types.define(&answer_name(Some(path), SOME_CLASS), particle());
        }
        for handler in contract.handlers.iter().flatten() {
            let mut each: Vec<Label> = Vec::new();
            for answer in &handler.answers {
                let class = Label::Value(LabelValue::Str(answer.name.clone()));
                let mut fields = vec![("_class".to_string(), class)];
                fields.extend(labelled(&answer.fields));
                each.push(match answer.other_fields {
                    true => unsaid(Label::Open(fields)),
                    false => Label::Fields(fields),
                });
            }
            if handler.other_answers {
                each.push(particle());
            }
            types.define(&answer_name(Some(path), &handler.name), union(each));
        }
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
/// stands for its kind (`i = 0` counts on). A particle's class stays the one
/// it is.
pub(crate) fn widened(label: &Label) -> Label {
    let fields = |fields: &[(String, Label)]| {
        let widen = |(name, label): &(String, Label)| match label {
            Label::Value(_) if name == "_class" => (name.clone(), label.clone()),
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
pub(crate) fn union(members: Vec<Label>) -> Label {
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
            // Anything at all, whatever else it may be.
            Label::Named(any) if any == ANY => return Label::Named(any),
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

/// Whether `label`, one of the things a value can be, is a failure's.
pub(crate) fn failed(label: &Label) -> bool {
    matches!(label, Label::Named(name) if name == FAILURE)
        || crate::lacks::class_of(label) == Some("Exception")
}

/// Whether `label`, one of the things a value can be, is there only because
/// an emit may fail or a list may end: what nobody meant, and is not said
/// again at every use.
pub(crate) fn unmeant(label: &Label) -> bool {
    matches!(label, Label::Named(name) if name == ABSENT) || failed(label)
}

/// The class of a particle written in place.
pub(crate) fn class_sent(particle: &Expr) -> Option<&str> {
    match particle {
        Expr::Object(literal) => match literal.first() {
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
            Stmt::Send {
                particle,
                target,
                result,
                asked,
                ..
            } => match result {
                Some(EmitResult::Whole(name)) => {
                    let class = class_sent(particle);
                    match target {
                        target if target.is_file() => {
                            // One that nobody there takes is known by its class too:
                            // what comes back is a failure, and nothing else.
                            let class = target.handler(particle).or(class);
                            give(name, Gives::Answer(None, class, *asked))
                        }
                        EmitTarget::Module(alias) => {
                            give(name, Gives::Answer(Some(alias), class, *asked))
                        }
                        EmitTarget::Core => give(name, Gives::Answer(Some("core"), class, *asked)),
                        _ => give(name, Gives::Unknown),
                    }
                }
                Some(EmitResult::Fields(fields)) => {
                    for field in fields {
                        match &field.annotation {
                            Some(label) => give(&field.name, Gives::Label(label)),
                            None => give(&field.name, Gives::Unknown),
                        }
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
            Stmt::OnFailure { fields, body, .. } => {
                for name in statements.iter().flat_map(names_given) {
                    give(name, Gives::Value(&Expr::Null));
                }
                for field in fields {
                    give(&field.name, Gives::Failure(&field.field));
                }
                walk(body, at, top, held, functions);
            }
            _ => {}
        }
    }
}

/// The names `statement` gives a value in the body it stands in. Where that
/// body fails first they are null, for the `Exception … =>` at its end.
pub(crate) fn names_given(statement: &Stmt) -> Vec<&str> {
    match statement {
        Stmt::Assign { name, .. } | Stmt::LinkRuntime { alias: name, .. } => vec![name],
        Stmt::Send {
            result: Some(result),
            ..
        } => match result {
            EmitResult::Whole(name) => vec![name],
            EmitResult::Fields(fields) => fields.iter().map(|field| field.name.as_str()).collect(),
        },
        _ => Vec::new(),
    }
}

/// Every particle `statements` send to this program's own handlers.
/// Who it goes to is there where its class is written out.
fn sent<'a>(
    statements: &'a [Stmt],
    at: usize,
    emits: &mut Vec<(usize, Option<&'a str>, &'a Expr)>,
) {
    for statement in statements {
        match statement {
            Stmt::Send {
                particle, target, ..
            } if target.is_file() => emits.push((at, target.handler(particle), particle)),
            Stmt::If { body, .. } | Stmt::Loop { body, .. } | Stmt::OnFailure { body, .. } => {
                sent(body, at, emits)
            }
            _ => {}
        }
    }
}

/// The types of a file's names, by the function they are in: 0 is the top
/// level, then each handler in the order written.
pub(crate) struct Proof<'a> {
    /// The program's, with what this file's handlers answer.
    types: Types,
    /// The path of each module this file links, by alias.
    links: HashMap<&'a str, &'a str>,
    /// The top level's names that a handler gives a value too: an emit may
    /// change one.
    shared: HashSet<&'a str>,
    /// Whether only what the file writes out counts, and no label.
    written_only: bool,
    /// What each name that is given what may be anything keeps to, by the
    /// address of what it is given.
    keeps: HashMap<usize, Label>,
    /// What some values are known to be where they stand, for what the
    /// program has asked by then.
    asked: Rc<Seen>,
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
        &self.types
    }

    /// Whether an emit may change `name`.
    pub(crate) fn shared(&self) -> &HashSet<&str> {
        &self.shared
    }

    /// Which of the values one name is `given` may be anything, while the name
    /// began with a value of a known type, and what that is. Null, `{}` and
    /// `[]` say nothing of what a name will hold. `labels` has the type of
    /// each, and `begins` where the name of each value began.
    fn keeps(
        &self,
        given: &[(usize, Gives<'_>)],
        labels: &[Option<Label>],
        begins: &HashMap<usize, usize>,
    ) -> Vec<(usize, usize, Label)> {
        let any = Some(any());
        let begins = |one: usize| match given[one].1 {
            Gives::Value(value) => begins.get(&held::address(value)),
            _ => None,
        };
        let mut keeps = Vec::new();
        for (one, (_, gives)) in given.iter().enumerate() {
            let (Gives::Value(value), true) = (gives, labels[one] == any) else {
                continue;
            };
            let Some(began) = begins(one) else {
                continue;
            };
            let own = || (0..given.len()).filter(|other| begins(*other) == Some(began));
            let says = |other: &usize| labels[*other].as_ref().is_none_or(|l| !self.empty(l));
            let known = |at: usize| {
                let sure = |label: &Label| !self.types.members(label).contains(&&unsure());
                labels[at].as_ref().is_some_and(sure)
            };
            if own()
                .find(says)
                .is_some_and(|at| known(at) && labels[at] != any)
            {
                let own = own().filter(|other| known(*other) && labels[*other] != any);
                let own = own.filter_map(|other| labels[other].as_ref()).map(widened);
                keeps.push((one, held::address(value), union(own.collect())));
            }
        }
        keeps
    }

    /// What the name given `value`, which may be anything, keeps to.
    pub(crate) fn kept(&self, value: &Expr) -> Option<&Label> {
        self.keeps.get(&held::address(value))
    }

    /// Whether `label` is of null, `{}` or `[]` alone.
    fn empty(&self, label: &Label) -> bool {
        match self.types.resolve(label) {
            Label::Fields(fields) => fields.is_empty(),
            Label::ArrayOf(element) => matches!(&**element, Label::Union(of) if of.is_empty()),
            Label::Named(name) => name == ValueKind::Null.name(),
            Label::Union(members) => members.iter().all(|one| self.empty(one)),
            _ => false,
        }
    }

    /// Whether `name` is the file's own, and no handler's.
    pub(crate) fn is_top(&self, name: &str) -> bool {
        self.top.contains(name)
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

    /// What `class` sent to this program, or to the module by that `alias`,
    /// is answered: what its handler returns, or nothing. A failure only
    /// where the emit is `asked` about one; elsewhere it goes up from there.
    /// With no `class` it is one not known before it is sent, and an `alias`
    /// that is no module's is a name an address is in: some particle.
    pub(crate) fn answer(
        &self,
        alias: Option<&str>,
        class: Option<&str>,
        asked: bool,
    ) -> Option<Label> {
        if alias == Some("core") {
            return crate::sent::answered(class?);
        }
        let own = |alias: &str| self.links.get(alias).copied();
        let path = alias.and_then(|alias| own(alias).or_else(|| self.types.module_path(alias)));
        let (told, unsaid) = match (class, alias.is_some() && path.is_none()) {
            (Some(class), false) => (answer_name(path, class), answer_name(path, SOME_CLASS)),
            _ => (String::new(), answer_name(None, SOME_CLASS)),
        };
        let name = match self.types.get(&told) {
            Some(_) => told,
            None if class.is_some() && alias.is_none() => return None,
            None => unsaid,
        };
        let answers = self.types.get(&name)?;
        let named = |name: &str| Label::Named(name.to_string());
        if asked {
            return Some(union(vec![named(&name), named(FAILURE)]));
        }
        let members = self.types.members(answers);
        let left = match members.iter().any(|member| failed(member)) {
            true => {
                let stays = members.into_iter().filter(|member| !failed(member));
                stays.cloned().collect()
            }
            false => vec![named(&name)],
        };
        (!left.is_empty()).then(|| union(left))
    }

    /// What a handler's `answers` are together, its type going by the name
    /// `own`: one of each class, where a field some of them lack may be null.
    fn merged(&self, answers: Vec<Label>, own: &str) -> Label {
        let mut classes: Vec<(String, Label)> = Vec::new();
        let mut others = Vec::new();
        let mut seen = vec![own.to_string()];
        let mut left = answers;
        left.reverse();
        while let Some(one) = left.pop() {
            match one {
                Label::Union(parts) => left.extend(parts.into_iter().rev()),
                Label::Named(name) if seen.contains(&name) => {}
                Label::Named(name) if name.starts_with("what '") => match self.types.get(&name) {
                    Some(label) => {
                        left.push(label.clone());
                        seen.push(name);
                    }
                    None => others.push(Label::Named(name)),
                },
                one => match crate::lacks::class_of(&one).map(str::to_string) {
                    Some(class) => match classes.iter_mut().find(|(of, _)| *of == class) {
                        Some((_, label)) => *label = one_class(label, &one),
                        None => classes.push((class, one)),
                    },
                    None => others.push(one),
                },
            }
        }
        union(classes.into_iter().map(|(_, l)| l).chain(others).collect())
    }

    /// The type of the field `name` of a value in `of`, where that is known.
    /// Of nothing there is none, and one of the things the value can be may
    /// lack it.
    pub(crate) fn field(&self, of: &Label, name: &str) -> Option<Label> {
        let mut found = Vec::new();
        for member in self.types.members(of) {
            let lacking = match failed(member) {
                true => Label::Named(ABSENT.to_string()),
                false => kind(ValueKind::Null),
            };
            match self.types.resolve(member) {
                Label::Fields(fields) => match fields.iter().find(|(field, _)| field == name) {
                    Some((_, label)) => found.push(label.clone()),
                    None if name == "_class" => return None,
                    None => found.push(lacking),
                },
                Label::Open(fields) => {
                    let label = fields.iter().find(|(field, _)| field == name);
                    if label.is_none() && fields.iter().any(|(field, _)| field == UNSAID) {
                        return None;
                    }
                    found.push(label.map_or_else(any, |(_, label)| label.clone()));
                }
                Label::Named(name) if name == UNSURE => found.push(unsure()),
                one if self.untold(one) => found.push(any()),
                // Reading it fails.
                Label::Named(null) if null == ValueKind::Null.name() => {}
                _ => return None,
            }
        }
        (!found.is_empty()).then(|| union(found))
    }

    /// Whether `label` says nothing of what is in a value: `Any`, or an
    /// `Object` or `Array` of no further type.
    pub(crate) fn untold(&self, label: &Label) -> bool {
        matches!(self.types.resolve(label), Label::Named(name)
            if matches!(name.as_str(), ANY | "Object" | "Array"))
    }

    /// The type of each element of a value in `of`.
    pub(crate) fn element(&self, of: &Label) -> Option<Label> {
        let mut found = Vec::new();
        for member in self.types.members(of) {
            match self.types.resolve(member) {
                Label::ArrayOf(element) | Label::ObjectOf(element) => {
                    found.push((**element).clone())
                }
                Label::Named(name) if name == UNSURE => found.push(unsure()),
                one if self.untold(one) => found.push(any()),
                one if self.types.kind_of(one) == Some(ValueKind::Null) => {}
                _ => return None,
            }
        }
        (!found.is_empty()).then(|| union(found))
    }

    /// What `value` is known to be where it stands. Of a list and what it
    /// grows by, by each of them: what the list may hold elsewhere says
    /// nothing of what joins it here.
    fn grown(&self, value: &Expr, from: usize) -> Option<Label> {
        let known = |value: &Expr| self.asked.get(&held::address(value));
        if let Expr::Binary(left, BinOp::Add, right) = value {
            if known(left).is_some() || known(right).is_some() {
                let part = |of: &Expr| self.grown(of, from).or_else(|| self.type_of(of, from));
                let is_list = |of: &Label| self.types.kind_of(of) == Some(ValueKind::Array);
                let both = [part(left), part(right)].into_iter();
                let both: Option<Vec<Label>> = both.map(|of| of.filter(is_list)).collect();
                if let Some(both) = both {
                    return Some(union(both));
                }
            }
        }
        known(value).cloned()
    }

    /// The type of what a binding gives, where it is known.
    fn given(&self, gives: &Gives<'_>, from: usize) -> Option<Label> {
        match gives {
            Gives::Value(value) => self
                .grown(value, from)
                .or_else(|| self.type_of(value, from)),
            Gives::Held(value, _) if self.written_only => self.type_of(value, from),
            Gives::Held(_, label) => Some((*label).clone()),
            // What came in is no more than its label says, and that is where to
            // say it.
            Gives::Label(_) if self.written_only => None,
            Gives::Label(label) => Some((*label).clone()),
            Gives::Answer(alias, class, asked) => self.answer(*alias, *class, *asked),
            Gives::Failure(field) => match crate::failures::exception() {
                Label::Open(fields) => {
                    let label = fields.into_iter().find(|(name, _)| name == field);
                    label.map(|(_, label)| label)
                }
                _ => None,
            },
            Gives::Each(of) => {
                let asked = self.asked.get(&held::address(of)).cloned();
                self.element(&asked.or_else(|| self.type_of(of, from))?)
            }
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
            Gives::Value(value) => {
                let asked = self.asked.get(&held::address(value));
                asked.is_some_and(|asked| self.within(asked, label, 0))
                    || self.fits(value, label, from)
            }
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
            // Guessed of a part nothing is known of: whatever goes there does.
            (_, Label::Named(unsure)) if unsure == UNSURE => true,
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

    fn may_be_a_list(&self, label: &Label) -> bool {
        let list = |one: &&Label| {
            let kind = self.types.kind_of(one);
            kind.is_none_or(|kind| kind == ValueKind::Array) && !unmeant(one)
        };
        self.types.members(label).iter().any(list)
    }

    /// `label` where it is not null.
    fn no_null(&self, label: Label) -> Label {
        let null = |one: &Label| unmeant(one) || self.types.kind_of(one) == Some(ValueKind::Null);
        let members = self.types.members(&label);
        if !members.iter().any(|one| null(one)) || members.iter().all(|one| null(one)) {
            return label;
        }
        let left = members.into_iter().filter(|one| !null(one));
        union(left.cloned().collect())
    }

    /// What two objects are together: the right one's field where both have
    /// it, or either's where the right one may lack it.
    fn merge(&self, left: &Label, right: &Label) -> Option<Label> {
        let (l, r) = (self.types.resolve(left), self.types.resolve(right));
        let (Label::Fields(of) | Label::Open(of), Label::Fields(more) | Label::Open(more)) = (l, r)
        else {
            return None;
        };
        // What one that is open has besides may be one of the other's too.
        if matches!(r, Label::Open(_)) {
            return None;
        }
        let mut fields = of.clone();
        for (name, label) in more {
            match fields.iter_mut().find(|(field, _)| field == name) {
                Some((_, own)) if self.may_lack(label) => {
                    *own = union(vec![own.clone(), label.clone()]);
                }
                Some((_, own)) => *own = label.clone(),
                None => fields.push((name.clone(), label.clone())),
            }
        }
        Some(match l {
            Label::Open(_) => Label::Open(fields),
            _ => Label::Fields(fields),
        })
    }

    /// Whether a field labelled `label` may not be there at all.
    fn may_lack(&self, label: &Label) -> bool {
        let lacks = |one: &&Label| {
            unmeant(one) || self.types.kind_of(one).is_none_or(|k| k == ValueKind::Null)
        };
        self.types.members(label).iter().any(lacks)
    }

    /// The one of the six types all of `label` is of.
    pub(crate) fn kind_of(&self, label: &Label) -> Option<ValueKind> {
        self.types.kind_of(label)
    }

    /// The type every value `value` can have here is in, where it is known.
    pub(crate) fn type_of(&self, value: &Expr, from: usize) -> Option<Label> {
        self.typed(value, from, &[])
    }

    /// `typed`, of a value that goes somewhere as it is: with what is known
    /// here of each part of it.
    pub(crate) fn typed_whole(
        &self,
        value: &Expr,
        from: usize,
        narrowed: &[&BTreeMap<String, Label>],
    ) -> Option<Label> {
        let mut label = self.typed(value, from, narrowed)?;
        if narrowed.iter().all(|known| known.is_empty()) {
            return Some(label);
        }
        if let Some(place) = place(value) {
            let inside = format!("{place}.");
            for known in narrowed {
                let parts = known.range(inside.clone()..);
                for (part, is) in parts.take_while(|(part, _)| part.starts_with(&inside)) {
                    let steps: Vec<&str> = part[inside.len()..].split('.').collect();
                    self.set_part(&mut label, &steps, is);
                }
            }
        }
        Some(label)
    }

    /// Makes the part of `label` that `steps` lead to `is`, where that says
    /// more than the label.
    fn set_part(&self, label: &mut Label, steps: &[&str], is: &Label) {
        let Some((step, rest)) = steps.split_first() else {
            let open = |one: &&Label| self.types.kind_of(one).is_none();
            if self.types.members(label).iter().any(open) || self.within(is, label, 0) {
                *label = is.clone();
            }
            return;
        };
        let mut members: Vec<Label> = self.types.members(label).into_iter().cloned().collect();
        let mut changed = false;
        for member in &mut members {
            let mut of = self.types.resolve(member).clone();
            if let Label::Fields(fields) | Label::Open(fields) = &mut of {
                if let Some((_, part)) = fields.iter_mut().find(|(name, _)| name == step) {
                    let before = part.clone();
                    self.set_part(part, rest, is);
                    if *part != before {
                        *member = of;
                        changed = true;
                    }
                }
            }
        }
        if changed {
            *label = union(members);
        }
    }

    /// `type_of`, where the places in `narrowed` are known to be of the type
    /// given there.
    pub(crate) fn typed(
        &self,
        value: &Expr,
        from: usize,
        narrowed: &[&BTreeMap<String, Label>],
    ) -> Option<Label> {
        if let Some(known) = narrowly(value, narrowed) {
            return Some(known.clone());
        }
        // One that is only read a part of is not copied for that.
        let read = |value: &Expr| match (narrowly(value, narrowed), value) {
            (Some(known), _) => Some(Cow::Borrowed(known)),
            (None, Expr::Ident(name)) => self.name(name, from).map(Cow::Borrowed),
            _ => self.typed(value, from, narrowed).map(Cow::Owned),
        };
        let type_of = |value: &Expr| self.typed(value, from, narrowed);
        let whole = |value: &Expr| self.typed_whole(value, from, narrowed);
        match value {
            Expr::Labelled(value, held) => match type_of(value) {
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
                let items: Option<Vec<Label>> = items.iter().map(whole).collect();
                // Of nothing: in every list's type.
                Some(Label::ArrayOf(Box::new(union(items?))))
            }
            Expr::Object(literal) => {
                let mut fields = Vec::new();
                for (key, value) in literal {
                    let label = whole(value);
                    let label = label.unwrap_or_else(unsure);
                    fields.push((key.as_literal()?.to_string(), label));
                }
                Some(Label::Fields(fields))
            }
            Expr::Field(of, name) => self.field(&*read(of)?, name),
            Expr::Index(of, key) if matches!(&**key, Expr::Str(_)) => {
                let Expr::Str(name) = &**key else {
                    return None;
                };
                match self.types.resolve(&*read(of)?) {
                    Label::ObjectOf(values) => {
                        let absent = Label::Named(ABSENT.to_string());
                        Some(union(vec![(**values).clone(), absent]))
                    }
                    of => self.field(of, name),
                }
            }
            // A place past the end answers null.
            Expr::Index(of, _) => {
                let of = read(of)?;
                let element = match self.types.kind_of(&of) {
                    Some(ValueKind::String) => kind(ValueKind::String),
                    _ => self.element(&of)?,
                };
                let absent = Label::Named(ABSENT.to_string());
                Some(union(vec![element, absent]))
            }
            Expr::Slice { value, .. } => {
                let of = type_of(value)?;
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
                    let (l, r) = (whole(left)?, whole(right)?);
                    // Only a list takes null, so where there is none there
                    // was no null, or the `+` failed.
                    let (l, r) = match self.may_be_a_list(&l) || self.may_be_a_list(&r) {
                        true => (l, r),
                        false => (self.no_null(l), self.no_null(r)),
                    };
                    // A text and any of the bare values are a text.
                    let bare = |of: &Label| {
                        let kinds = Entries::kinds(of, &self.types);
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
                        (ValueKind::Object, ValueKind::Object) => self.merge(&l, &r),
                        _ => None,
                    }
                }
                _ => Some(kind(ValueKind::Boolean)),
            },
        }
    }

    /// What is in both `a` and `b`, of which some value may be. Where that
    /// cannot be said shorter, `a`.
    pub(crate) fn both(&self, a: &Label, b: &Label, depth: usize) -> Label {
        let types = &self.types;
        if types.kind_of(a).is_none() && types.members(a).len() == 1 || self.within(b, a, 0) {
            return b.clone();
        }
        if depth > 8 || self.within(a, b, 0) {
            return a.clone();
        }
        let of = |x: &Label, y: &Label| self.both(x, y, depth + 1);
        // A map says nothing of a field it does not have: that reads as null.
        let absent = |y: &Label, x: &Label| types.admits_null(y) && !types.admits_null(x);
        let each = |fields: &[(String, Label)], x: &Label| -> Vec<(String, Label)> {
            let narrowed = fields.iter().map(|(name, y)| {
                let both = match types.meet(y, x) {
                    true => of(y, x),
                    false => return (name.clone(), y.clone()),
                };
                match absent(y, x) {
                    true => (name.clone(), union(vec![both, Label::Named("Null".into())])),
                    false => (name.clone(), both),
                }
            });
            narrowed.collect()
        };
        let (one, other) = (types.members(a), types.members(b));
        if one.len() > 1 || other.len() > 1 {
            let mut parts = Vec::new();
            for x in one {
                let meeting = other.iter().filter(|y| types.meet(x, y));
                parts.extend(meeting.map(|y| of(x, y)));
            }
            return union(parts);
        }
        match (types.resolve(a), types.resolve(b)) {
            (Label::ArrayOf(x), Label::ArrayOf(y)) if types.meet(x, y) => {
                Label::ArrayOf(Box::new(of(x, y)))
            }
            (Label::ObjectOf(x), Label::ObjectOf(y)) if types.meet(x, y) => {
                Label::ObjectOf(Box::new(of(x, y)))
            }
            (
                x @ (Label::Fields(known) | Label::Open(known)),
                y @ (Label::Fields(asked) | Label::Open(asked)),
            ) => {
                let mut fields = known.clone();
                for (name, label) in asked {
                    match fields.iter_mut().find(|(field, _)| field == name) {
                        Some((_, known)) => *known = of(known, label),
                        None if matches!(x, Label::Open(_)) => {
                            fields.push((name.clone(), label.clone()))
                        }
                        // It has no such field: null, which the other takes.
                        None => {}
                    }
                }
                match (x, y) {
                    (Label::Open(_), Label::Open(_)) => Label::Open(fields),
                    _ => Label::Fields(fields),
                }
            }
            (Label::Fields(fields), Label::ObjectOf(y))
                if !fields.iter().any(|(_, x)| absent(x, y)) =>
            {
                Label::Fields(each(fields, y))
            }
            // Every field is one of the map's, those nobody named too.
            (Label::Fields(_) | Label::Open(_), Label::ObjectOf(_)) => b.clone(),
            (Label::ObjectOf(x), Label::Fields(fields)) => Label::Fields(each(fields, x)),
            (Label::ObjectOf(x), Label::Open(fields)) => Label::Open(each(fields, x)),
            _ => a.clone(),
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

/// Two answers of one class as one: a field only one of them has may be null.
fn one_class(a: &Label, b: &Label) -> Label {
    let (Label::Fields(x) | Label::Open(x), Label::Fields(y) | Label::Open(y)) = (a, b) else {
        return union(vec![a.clone(), b.clone()]);
    };
    // Of one that is open it is not known whether it has the field.
    let lacking = |of: &Label| match of {
        Label::Open(fields) if fields.iter().any(|(name, _)| name == UNSAID) => unsure(),
        Label::Open(_) => any(),
        _ => Label::Named(LEFT_OUT.to_string()),
    };
    let find = |of: &[(String, Label)], name: &str| {
        let found = of.iter().find(|(field, _)| field == name);
        found.map(|(_, label)| label.clone())
    };
    let mut fields: Vec<(String, Label)> = Vec::new();
    for (name, label) in x {
        let other = find(y, name).unwrap_or_else(|| lacking(b));
        fields.push((name.clone(), union(vec![label.clone(), other])));
    }
    for (name, label) in y.iter().filter(|(name, _)| find(x, name).is_none()) {
        fields.push((name.clone(), union(vec![label.clone(), lacking(a)])));
    }
    match (a, b) {
        (Label::Fields(_), Label::Fields(_)) => Label::Fields(fields),
        _ => Label::Open(fields),
    }
}

/// `n`, `p.name`: what is asked about by the words it is written with.
pub(crate) fn place(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Ident(name) => Some(name.clone()),
        Expr::Field(of, name) => Some(format!("{}.{name}", place(of)?)),
        Expr::Index(of, key) => match &**key {
            Expr::Str(name) => Some(format!("{}.{name}", place(of)?)),
            _ => None,
        },
        _ => None,
    }
}

/// What `value` is known to be by its place, in the first that has it.
fn narrowly<'l>(value: &Expr, narrowed: &[&'l BTreeMap<String, Label>]) -> Option<&'l Label> {
    if narrowed.iter().all(|known| known.is_empty()) {
        return None;
    }
    let place = place(value)?;
    narrowed.iter().find_map(|known| known.get(&place))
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

/// `label`, with what it leaves out of a particle marked as not said.
pub(crate) fn unsaid(label: Label) -> Label {
    match label {
        Label::Open(mut fields) if fields.iter().any(|(name, _)| name == "_class") => {
            fields.push((UNSAID.to_string(), any()));
            Label::Open(fields)
        }
        Label::Union(members) => Label::Union(members.into_iter().map(unsaid).collect()),
        other => other,
    }
}

/// The type every value is in.
const ANY: &str = "Any";

/// The type of a part of a value of which nothing is known, not even that it
/// may be anything: no place takes it for sure, and nothing is told of it.
pub(crate) const UNSURE: &str = "something unknown";

fn unsure() -> Label {
    Label::Named(UNSURE.to_string())
}

/// `label` without what is not known of a part of which something else is. A
/// guess: a handler that sends to itself answers what it answers, and the
/// first time round that is not known yet.
fn supposed(label: Label) -> Label {
    let fields = |fields: Vec<(String, Label)>| {
        let one = |(name, label)| (name, supposed(label));
        fields.into_iter().map(one).collect()
    };
    match label {
        Label::Union(members) => {
            let says =
                |one: &Label| *one != unsure() && !unmeant(one) && *one != kind(ValueKind::Null);
            let known = members.iter().any(says);
            let left = members.into_iter().filter(|one| !known || *one != unsure());
            union(left.map(supposed).collect())
        }
        Label::Fields(of) => Label::Fields(fields(of)),
        Label::Open(of) => Label::Open(fields(of)),
        Label::ArrayOf(element) => Label::ArrayOf(Box::new(supposed(*element))),
        other => other,
    }
}

pub(crate) fn any() -> Label {
    Label::Named(ANY.to_string())
}

fn kind(kind: ValueKind) -> Label {
    Label::Named(kind.name().to_string())
}

/// A type longer than this says more than its reader wants.
const LONGEST: usize = 2000;

/// How many names of types are written out in one. Each may name others, all
/// of them written out again wherever they are named.
const MOST_NAMES: usize = 200;

/// `label` for a reader who has none of the program's own types.
pub(crate) fn spelled(label: &Label, types: &Types) -> String {
    let label = widened(&written_out(label, types, &mut Vec::new(), &mut {
        MOST_NAMES
    }));
    let whole = label.spelling();
    match (whole.len() > LONGEST, &label) {
        (false, _) => whole,
        (true, Label::ArrayOf(_)) => "Array".to_string(),
        (true, Label::Fields(_) | Label::Open(_) | Label::ObjectOf(_)) => "Object".to_string(),
        _ => "Any".to_string(),
    }
}

fn written_out(label: &Label, types: &Types, inside: &mut Vec<String>, names: &mut usize) -> Label {
    let named = |name: &str| Label::Named(name.to_string());
    let mut fields = |of: &[(String, Label)]| {
        let kept = of.iter().filter(|(name, _)| name != UNSAID);
        let each =
            kept.map(|(name, label)| (name.clone(), written_out(label, types, inside, names)));
        each.collect::<Vec<_>>()
    };
    match label {
        Label::Fields(of) => Label::Fields(fields(of)),
        Label::Open(of) => Label::Open(fields(of)),
        // Nothing ever goes into it that says what it is a list of.
        Label::ArrayOf(of) if matches!(&**of, Label::Union(none) if none.is_empty()) => {
            named("Array")
        }
        Label::ArrayOf(of) => Label::ArrayOf(Box::new(written_out(of, types, inside, names))),
        Label::ObjectOf(of) => Label::ObjectOf(Box::new(written_out(of, types, inside, names))),
        Label::Union(members) => {
            let each = members
                .iter()
                .map(|one| written_out(one, types, inside, names));
            union(each.collect())
        }
        Label::Value(_) => label.clone(),
        Label::Named(name) => match name.as_str() {
            ABSENT | LEFT_OUT => named("Null"),
            FAILURE => named("Exception"),
            UNSURE => named("Any"),
            name if crate::types::is_predefined(name) => label.clone(),
            // A type that contains itself is written out once.
            name if inside.iter().any(|one| one == name) => named("Any"),
            name => {
                let def = types.get(name).filter(|_| *names > 0);
                let Some(def) = def else {
                    return named("Any");
                };
                *names -= 1;
                inside.push(name.to_string());
                let all = written_out(def, types, inside, names);
                inside.pop();
                all
            }
        },
    }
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
        entries.certain(emits.last().expect("an emit").2)
    }

    #[test]
    fn a_value_written_out_is_known() {
        let take = "Take { xs ∈ Array of Number, name ∈ String ∪ Null } =>\n    return Ok\n\n";
        assert!(certain(&format!(
            "{take}send Take {{ xs = [1, 2] }} to this\n"
        )));
        assert!(certain(&format!(
            "{take}ys = []\nys += 3\nsend Take {{ xs = ys, name = \"a\" + 1 }} to this\n"
        )));
        assert!(!certain(&format!(
            "{take}send Read to core get r\nsend Take {{ xs = r.xs }} to this\n"
        )));
    }

    #[test]
    fn what_came_in_through_a_label_goes_on_without_a_look() {
        let types = "type Tree = { name ∈ String, children ∈ Array of Tree }\n";
        assert!(certain(&format!(
            "{types}Walk {{ tree ∈ Tree }} =>\n    loop child over tree.children\n        send \
             Walk {{ tree = child }} to this\n    return Ok\n"
        )));
        assert!(!certain(&format!(
            "{types}Walk {{ tree ∈ Tree }} =>\n    send Read to core get r\n    tree = r.tree\n    \
             send Walk {{ tree = tree }} to this\n    return Ok\n"
        )));
    }

    #[test]
    fn a_label_on_a_variable_is_a_proof_once_it_is_held_to() {
        let source = "Take { n ∈ Number } =>\n    return Ok\n\nsend Read to core get r\nn ∈ \
                      Number = r.n\nsend Take { n = n } to this\n";
        assert!(!certain(source));
        let program = crate::parser::parse(&crate::lexer::tokenize(source).unwrap()).unwrap();
        let program = crate::held::looked_at(&program);
        let entries = Entries::of(&program);
        let mut emits = Vec::new();
        sent(&program.statements, 0, &mut emits);
        assert!(entries.certain(emits.last().expect("an emit").2));
    }
}
