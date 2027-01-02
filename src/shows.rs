// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! What a whole program shows of the values its labels say little of, for
//! `code check --write-types`.
//!
//! A field labelled `Any`, `Object` or `Array` holds something the program
//! knows more about: what is sent there, in this file or another, and what is
//! done with it, `+ 1` or a field read or an emit to a handler whose label says
//! more. Every value is a node here, and every place one goes to another is an
//! edge. What a value is goes forward along them, what is needed of it goes
//! back, and only the parts somebody reads are followed. So a label names the
//! fields its handler needs, and ends with `…` for what else there is.
//!
//! It is a suggestion and not a proof: the check and the run hold the program
//! to the label once it is written.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use crate::ast::{
    BinOp, EmitResult, EmitTarget, Expr, Field, FieldKey, IsTest, Label, Program, Span, Stmt, UnOp,
    ValueKind,
};
use crate::diagnostics::{Contracts, Step};
use crate::span::Origin;
use crate::types::Types;

type Id = usize;

/// A set of `ValueKind`s.
#[derive(Clone, Copy, Default, PartialEq)]
struct Kinds(u8);

impl Kinds {
    const ALL: [ValueKind; 6] = [
        ValueKind::Number,
        ValueKind::String,
        ValueKind::Boolean,
        ValueKind::Object,
        ValueKind::Array,
        ValueKind::Null,
    ];

    fn of(kind: ValueKind) -> Kinds {
        let at = Kinds::ALL.iter().position(|one| *one == kind);
        Kinds(1 << at.unwrap_or_default())
    }

    fn has(self, kind: ValueKind) -> bool {
        self.0 & Kinds::of(kind).0 != 0
    }

    fn and(self, other: Kinds) -> Kinds {
        Kinds(self.0 | other.0)
    }

    fn without(self, kind: ValueKind) -> Kinds {
        Kinds(self.0 & !Kinds::of(kind).0)
    }

    fn is_empty(self) -> bool {
        self.0 == 0
    }

    fn only(self, kind: ValueKind) -> bool {
        self == Kinds::of(kind)
    }
}

/// A part of a value: a field by its name, or any one element.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Field(String),
    Each,
}

#[derive(Default)]
struct Node {
    /// What it is given.
    have: Kinds,
    /// What the places it goes to take, whenever the program has it. What it
    /// is used as under an `if`, or past one that may have ended the body, may
    /// be so only there.
    need: Kinds,
    /// One of those places takes no null.
    strict: bool,
    /// Its own label takes null, whatever its body does with it.
    lax: bool,
    /// It is given something nobody knows.
    dark: bool,
    /// A run wrote down what came, and that is to be believed.
    seen: bool,
    /// A label says what it is, and what is given it is held to that.
    told: Option<Label>,
    /// An object written out, whose fields are all it has.
    written: bool,
    /// Somebody reads this part.
    used: bool,
    /// Its own body asks whether it is null, or what it is.
    asks_null: bool,
    asks_kind: bool,
    parts: BTreeMap<Part, Id>,
    to: BTreeSet<Id>,
    from: BTreeSet<Id>,
    depth: usize,
    /// The value it is a part of.
    within: Option<Id>,
    /// The name somebody gave it, for a type to be called by.
    called: Option<String>,
}

/// How far into a value its parts are followed. A type may hold itself.
const DEEPEST: usize = 5;

/// How many values and parts of values are followed in one program.
const MOST: usize = 400_000;

/// The node of a part that is not followed.
const NOWHERE: Id = 0;

/// `left + right`: what it is depends on what the two are.
struct Sum {
    left: Id,
    right: Id,
    made: Id,
    known: bool,
    /// Whether it is only reached at times.
    at_times: bool,
}

/// Where a label stands that a suggestion is about.
pub(crate) enum Spot {
    /// A handler's field, or a name in `get { … }` or with a label of its own.
    Name(Span),
    /// `type Name = …`.
    Type(String),
    /// A `type` the file does not have yet.
    New(String),
}

pub(crate) struct Shown {
    pub origin: Origin,
    pub spot: Spot,
    /// What it is, for a person: `Handler.field`.
    pub named: String,
    pub labelled: bool,
    /// The parts of the label that say little, each with what to write there.
    /// The whole of it, with no steps, where there is no label.
    pub parts: Vec<(Vec<Step>, Label)>,
}

/// A part of a module's answer that its contract cannot say more of, and that
/// the program goes on to use as something.
pub(crate) struct Outside {
    pub origin: Origin,
    pub span: Option<Span>,
    pub place: String,
    pub label: Label,
}

struct Named {
    origin: Option<Origin>,
    spot: Spot,
    named: String,
    label: Option<Label>,
    node: Id,
}

struct Answer {
    origin: Option<Origin>,
    span: Option<Span>,
    name: String,
    node: Id,
}

struct Shows<'a> {
    types: &'a Types,
    contracts: &'a Contracts,
    nodes: Vec<Node>,
    sums: Vec<Sum>,
    /// The right side of an object joined to another, by the left and the whole.
    over: HashMap<(Id, Id), Id>,
    /// The edges a value goes along only at times, or to where another part of
    /// the program uses it later: what is needed there is not needed here.
    weak: HashSet<(Id, Id)>,
    /// The innermost loop: the first node made in it, and an element of what
    /// it goes over.
    round: Option<(Id, Option<Id>)>,
    /// The classes named in a text, or in a particle that is not sent on the
    /// spot: a page or a timer sends those later, with what it has.
    loose: BTreeSet<String>,
    /// The particle about to be read is sent on the spot.
    direct: bool,
    /// Edges whose parts are still to be followed.
    todo: Vec<Id>,
    /// What each class of particle is taken as and answered with.
    inputs: HashMap<String, Id>,
    answers: HashMap<String, Id>,
    /// The value every place labelled with a `type` shares.
    shared: HashMap<String, Id>,
    /// The scopes of the names in view, innermost last.
    scopes: Vec<HashMap<String, Id>>,
    /// Where each linked module is, by its name.
    modules: HashMap<String, String>,
    origin: Option<Origin>,
    /// The answer of the handler being read.
    answer: Option<Id>,
    /// Whether what is read here is only reached at times.
    at_times: bool,
    named: Vec<Named>,
    outside: Vec<Answer>,
    /// Every class of particle the program names: no type is called by one.
    classes: BTreeSet<String>,
    /// What `written` found.
    written: RefCell<HashMap<Id, Rc<BTreeSet<Id>>>>,
}

/// What the program shows of its labels that say little, and of what comes
/// from outside it.
pub(crate) fn shown(
    program: &Program,
    types: &Types,
    contracts: &Contracts,
    observed: &HashMap<(String, String), Label>,
) -> (Vec<Shown>, Vec<Outside>) {
    let mut shows = Shows::new(program, types, contracts);
    shows.program(program, observed);
    shows.report()
}

fn gather<'a>(
    statements: &'a [Stmt],
    origin: Option<&'a Origin>,
    files: &mut Vec<(&'a [Stmt], Option<&'a Origin>)>,
) {
    files.push((statements, origin));
    for statement in statements {
        if let Stmt::Import { body, origin, .. } = statement {
            gather(body, Some(origin), files);
        }
    }
}

fn is_named(label: &Label, name: &str) -> bool {
    matches!(label, Label::Named(it) if it == name)
}

/// `Job` for the program's `Job (torrent.code)` (`parser::parse_file`).
fn as_written(name: &str) -> &str {
    name.split(" (").next().unwrap_or(name)
}

impl<'a> Shows<'a> {
    fn new(program: &Program, types: &'a Types, contracts: &'a Contracts) -> Shows<'a> {
        Shows {
            types,
            contracts,
            nodes: vec![Node {
                dark: true,
                used: true,
                ..Node::default()
            }],
            sums: Vec::new(),
            over: HashMap::new(),
            weak: HashSet::new(),
            round: None,
            loose: BTreeSet::new(),
            direct: false,
            todo: Vec::new(),
            inputs: HashMap::new(),
            answers: HashMap::new(),
            shared: HashMap::new(),
            scopes: Vec::new(),
            modules: crate::entry::native_links(program)
                .into_iter()
                .map(|(alias, path, _)| (alias, path))
                .collect(),
            origin: None,
            answer: None,
            at_times: false,
            named: Vec::new(),
            outside: Vec::new(),
            classes: BTreeSet::new(),
            written: RefCell::default(),
        }
    }

    fn program(&mut self, program: &Program, observed: &HashMap<(String, String), Label>) {
        let mut files = Vec::new();
        gather(&program.statements, program.origin.as_ref(), &mut files);
        for (statements, origin) in &files {
            self.headings(statements, *origin);
        }
        for (statements, origin) in &files {
            self.file(statements, *origin);
        }
        for class in std::mem::take(&mut self.loose) {
            if let Some(&input) = self.inputs.get(&class) {
                let parts: Vec<Id> = self.nodes[input].parts.values().copied().collect();
                for part in parts.into_iter().chain([input]) {
                    self.nodes[part].dark |= self.nodes[part].told.is_none();
                    self.todo.push(part);
                }
            }
        }
        for ((class, field), label) in observed {
            if let Some(&input) = self.inputs.get(class) {
                let part = self.part(input, Part::Field(field.clone()));
                let seen = self.label(label, false);
                self.edge(seen, part);
                self.nodes[part].seen = true;
            }
        }
        self.settle();
    }

    fn node(&mut self) -> Id {
        self.nodes.push(Node::default());
        self.nodes.len() - 1
    }

    fn dark(&mut self) -> Id {
        let node = self.node();
        self.nodes[node].dark = true;
        node
    }

    fn of(&mut self, kind: ValueKind) -> Id {
        let node = self.node();
        self.nodes[node].have = Kinds::of(kind);
        node
    }

    /// The kinds a value in `label` may be of, and whether it may be anything.
    fn kinds(&self, label: &Label) -> (Kinds, bool) {
        let (mut kinds, mut any) = (Kinds::default(), false);
        for member in self.types.members(label) {
            match self.types.kind_of(member) {
                Some(kind) => kinds = kinds.and(Kinds::of(kind)),
                None if is_named(member, "Any") => any = true,
                None => kinds = kinds.and(Kinds::of(ValueKind::Object)),
            }
        }
        (kinds, any)
    }

    /// A value in `label`. `takes` is a place that needs what it says.
    fn label(&mut self, label: &Label, takes: bool) -> Id {
        let node = self.node();
        self.tell(node, label, takes, 0);
        node
    }

    fn tell(&mut self, node: Id, label: &Label, takes: bool, depth: usize) {
        let (kinds, any) = self.kinds(label);
        let it = &mut self.nodes[node];
        it.have = kinds;
        it.told = (!any).then(|| label.clone());
        it.depth = it.depth.max(depth);
        if takes && !any {
            it.need = kinds.without(ValueKind::Null);
            it.lax = kinds.has(ValueKind::Null);
            it.strict = !it.lax && !kinds.is_empty();
        }
        if !takes || depth > 3 {
            return;
        }
        // Each part it names is a part it needs.
        let members: Vec<Label> = self.types.members(label).into_iter().cloned().collect();
        for member in members {
            let parts: Vec<Part> = match &member {
                Label::Fields(fields) | Label::Open(fields) => {
                    let names = fields.iter().filter(|(name, _)| name != "_class");
                    names.map(|(name, _)| Part::Field(name.clone())).collect()
                }
                Label::ArrayOf(_) | Label::ObjectOf(_) => vec![Part::Each],
                _ => Vec::new(),
            };
            for part in parts {
                let part = self.part(node, part);
                self.used(part);
                if let Some(label) = self.nodes[part].told.clone() {
                    self.tell(part, &label, true, depth + 1);
                }
            }
        }
    }

    /// The label of one part of a value in `label`; `None` where it says
    /// nothing of that part.
    fn label_of(&self, label: &Label, part: &Part) -> Option<Label> {
        let mut found: Vec<Label> = Vec::new();
        for member in self.types.members(label) {
            match (member, part) {
                (Label::Fields(fields), Part::Field(name)) => {
                    let field = fields.iter().find(|(field, _)| field == name);
                    let null = Label::Named("Null".to_string());
                    found.push(field.map_or(null, |(_, label)| label.clone()));
                }
                (Label::Open(fields), Part::Field(name)) => {
                    let field = fields.iter().find(|(field, _)| field == name);
                    found.push(field?.1.clone());
                }
                (Label::ObjectOf(of), _) | (Label::ArrayOf(of), Part::Each) => {
                    found.push((**of).clone())
                }
                (Label::Fields(fields), Part::Each) => {
                    found.extend(fields.iter().map(|(_, label)| label.clone()))
                }
                (Label::Named(name), _)
                    if matches!(name.as_str(), "Null" | "Number" | "String" | "Boolean") => {}
                (Label::Value(_), _) => {}
                _ => return None,
            }
        }
        found.dedup();
        match found.len() {
            0 => None,
            1 => found.pop(),
            _ => Some(Label::Union(found)),
        }
    }

    /// One part of a value. A type may hold itself, and a value be put into
    /// itself, so past `DEEPEST`, or `MOST` in all, every part is the one node
    /// nothing goes to or comes from: that is what ends the following.
    fn part(&mut self, of: Id, part: Part) -> Id {
        if let Some(&node) = self.nodes[of].parts.get(&part) {
            return node;
        }
        // A `type` is one thing wherever it is a label, so one that holds
        // itself is followed once.
        if let Some(name) = self.nodes[of].told.as_ref().and_then(|l| self.type_in(l)) {
            let shared = self.shared(&name);
            if shared != of {
                let node = self.part(shared, part.clone());
                self.nodes[of].parts.insert(part, node);
                return node;
            }
        }
        let depth = self.nodes[of].depth + 1;
        if depth > DEEPEST || self.nodes.len() > MOST {
            return NOWHERE;
        }
        let node = self.node();
        self.nodes[node].depth = depth;
        self.nodes[node].within = Some(of);
        self.nodes[of].parts.insert(part.clone(), node);
        self.nodes[node].called = match (&part, &self.nodes[of].called) {
            (Part::Field(name), _) => Some(name.clone()),
            (Part::Each, Some(list)) => Some(one_of_the(list)),
            (Part::Each, None) => None,
        };
        if let Some(told) = self.nodes[of].told.clone() {
            if let Some(label) = self.label_of(&told, &part) {
                let (kinds, any) = self.kinds(&label);
                let it = &mut self.nodes[node];
                (it.have, it.told) = (kinds, (!any).then_some(label));
            }
        } else if self.nodes[of].written {
            self.nodes[node].have = Kinds::of(ValueKind::Null);
        }
        match part {
            Part::Each => {
                let fields = self.nodes[of].parts.iter();
                let fields = fields.filter(|(part, _)| **part != Part::Each);
                for field in fields.map(|(_, id)| *id).collect::<Vec<_>>() {
                    self.edge(field, node);
                }
            }
            Part::Field(_) => {
                if let Some(&each) = self.nodes[of].parts.get(&Part::Each) {
                    self.edge(node, each);
                    self.edge(each, node);
                }
            }
        }
        node
    }

    /// The one `type` that `label` names, beside null.
    fn type_in(&self, label: &Label) -> Option<String> {
        match label {
            Label::Named(name) => self.types.get(name).map(|_| name.clone()),
            Label::Union(members) => {
                let mut rest = members.iter().filter(|one| !is_named(one, "Null"));
                match (rest.next(), rest.next()) {
                    (Some(one), None) => self.type_in(one),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn shared(&mut self, name: &str) -> Id {
        if let Some(&node) = self.shared.get(name) {
            return node;
        }
        let node = self.node();
        self.shared.insert(name.to_string(), node);
        let label = self.types.get(name).cloned();
        self.nodes[node].told = Some(label.expect("a type of the program"));
        self.nodes[node].have = Kinds::of(ValueKind::Object);
        node
    }

    /// What is in `from` goes to `to`.
    fn edge(&mut self, from: Id, to: Id) {
        self.goes(from, to, !self.sure(from));
    }

    fn goes(&mut self, from: Id, to: Id, weak: bool) {
        if from == to || from == NOWHERE || to == NOWHERE {
            return;
        }
        let new = self.nodes[from].to.insert(to);
        if new && weak {
            self.weak.insert((from, to));
        }
        if new || !weak && self.weak.remove(&(from, to)) {
            self.nodes[to].from.insert(from);
            self.todo.push(from);
            self.todo.push(to);
        }
    }

    /// Whether what is read now of `node` is read whenever the program has it:
    /// not under an `if`, nor in a loop that may go round no time at all.
    fn sure(&self, node: Id) -> bool {
        let Some((first, each)) = self.round else {
            return !self.at_times;
        };
        let mut at = Some(node);
        let own = std::iter::from_fn(|| {
            let now = at?;
            at = self.nodes[now].within;
            Some(now)
        });
        !self.at_times && own.into_iter().any(|one| one >= first || Some(one) == each)
    }

    fn used(&mut self, node: Id) {
        if !self.nodes[node].used {
            self.nodes[node].used = true;
        }
    }

    fn need(&mut self, node: Id, kind: ValueKind) {
        if self.sure(node) {
            let it = &mut self.nodes[node];
            it.need = it.need.and(Kinds::of(kind));
            it.strict |= !it.lax;
            self.todo.push(node);
        }
    }

    fn lookup(&mut self, name: &str) -> Id {
        let known = self.scopes.iter().rev().find_map(|scope| scope.get(name));
        match known {
            Some(&node) => node,
            None => self.dark(),
        }
    }

    fn bind(&mut self, name: &str, node: Id) {
        self.nodes[node].called.get_or_insert_with(|| name.into());
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), node);
        }
    }

    // ---- reading the program -------------------------------------------

    /// What each handler of a file takes, before anything is sent to one.
    fn headings(&mut self, statements: &[Stmt], origin: Option<&Origin>) {
        for statement in statements {
            match statement {
                Stmt::HandlerDef {
                    class_name, fields, ..
                } => {
                    let input = self.input(class_name);
                    for field in fields {
                        let part = self.part(input, Part::Field(field.field.clone()));
                        self.used(part);
                        self.heading(part, class_name, field, origin);
                    }
                }
                Stmt::TypeDef { name, label } => {
                    let node = self.shared(name);
                    self.named.push(Named {
                        origin: origin.cloned(),
                        spot: Spot::Type(name.clone()),
                        named: name.clone(),
                        label: Some(label.clone()),
                        node,
                    });
                }
                _ => {}
            }
        }
    }

    fn heading(&mut self, node: Id, class: &str, field: &Field, origin: Option<&Origin>) {
        let label = field.annotation.clone();
        let language = crate::sent::field(class, &field.field);
        if let Some(label) = &label {
            self.tell(node, label, true, 0);
        } else if let Some(label) = &language {
            self.tell(node, label, false, 0);
        }
        // What the language itself sends is what it is, where that is said.
        let settled = label.is_some() && language.is_some();
        if let (Some(span), false) = (field.span, settled) {
            self.named.push(Named {
                origin: origin.cloned(),
                spot: Spot::Name(span),
                named: format!("{class}.{}", field.field),
                label,
                node,
            });
        }
    }

    fn input(&mut self, class: &str) -> Id {
        if let Some(&node) = self.inputs.get(class) {
            return node;
        }
        let node = self.node();
        self.classes.insert(class.to_string());
        self.inputs.insert(class.to_string(), node);
        node
    }

    fn answer_of(&mut self, class: &str) -> Id {
        if let Some(&node) = self.answers.get(class) {
            return node;
        }
        let node = self.node();
        self.answers.insert(class.to_string(), node);
        node
    }

    fn file(&mut self, statements: &[Stmt], origin: Option<&Origin>) {
        self.origin = origin.cloned();
        self.scopes = vec![HashMap::new()];
        self.at_times = false;
        for statement in statements {
            if !matches!(statement, Stmt::HandlerDef { .. }) {
                self.statement(statement);
            }
        }
        for statement in statements {
            let Stmt::HandlerDef {
                class_name,
                fields,
                body,
                ..
            } = statement
            else {
                continue;
            };
            self.at_times = false;
            self.scopes.push(HashMap::new());
            let input = self.input(class_name);
            for field in fields {
                let part = self.part(input, Part::Field(field.field.clone()));
                self.bind(&field.name, part);
            }
            self.answer = Some(self.answer_of(class_name));
            self.body(body);
            self.answer = None;
            self.scopes.pop();
        }
        self.at_times = false;
    }

    fn body(&mut self, statements: &[Stmt]) {
        for statement in statements {
            self.statement(statement);
        }
    }

    /// A body that runs at times, or many times, with names of its own.
    fn inner(&mut self, statements: &[Stmt], at_times: bool) {
        let before = self.at_times;
        self.at_times = before || at_times;
        self.scopes.push(HashMap::new());
        self.body(statements);
        self.scopes.pop();
        self.at_times = before || leaves(statements);
    }

    fn statement(&mut self, statement: &Stmt) {
        match statement {
            Stmt::Assign {
                name,
                annotation,
                value,
                span,
            } => self.assign(name, annotation.as_ref(), value, *span),
            Stmt::Assert(expr) => {
                if let Expr::Is(of, IsTest::Kind(kind)) = expr {
                    let of = self.expr(of);
                    if *kind != ValueKind::Null {
                        self.need(of, *kind);
                    }
                    return;
                }
                let node = self.expr(expr);
                self.need(node, ValueKind::Boolean);
            }
            Stmt::If { condition, body } => {
                let node = self.expr(condition);
                self.need(node, ValueKind::Boolean);
                self.inner(body, true);
            }
            Stmt::Loop { over, body } => {
                let around = self.round;
                let mut of = None;
                self.scopes.push(HashMap::new());
                if let Some(over) = over {
                    let list = self.expr(&over.iterable);
                    if over.key.is_none() {
                        self.need(list, ValueKind::Array);
                    }
                    let each = self.part(list, Part::Each);
                    self.used(each);
                    of = Some(each);
                    self.bind(&over.value, each);
                    if let Some(key) = &over.key {
                        let node = self.node();
                        self.bind(key, node);
                    }
                }
                self.round = Some((self.nodes.len(), of));
                self.inner(body, false);
                self.round = around;
                self.scopes.pop();
            }
            Stmt::Send {
                particle,
                target,
                result,
                span,
                ..
            } => self.emit(particle, target, result.as_ref(), *span),
            Stmt::Emit {
                particle,
                target: Some(target),
                span,
            } => self.emit(particle, target, None, *span),
            // Whoever takes it: this program's own, and each module that does.
            Stmt::Emit { particle, span, .. } => {
                self.emit(particle, &EmitTarget::This, None, *span);
                if let Some(class) = crate::entry::class_sent(particle) {
                    let aliases: Vec<String> = self.modules.keys().cloned().collect();
                    for alias in aliases {
                        let sent = self.expr(particle);
                        self.by_contract(&alias, class, sent);
                    }
                }
            }
            Stmt::Return { value, .. } => {
                let node = self.expr(value);
                // Who asked uses it: another may use it as something else.
                if let Some(answer) = self.answer {
                    self.goes(node, answer, true);
                }
            }
            Stmt::OnFailure { fields, body, .. } => {
                self.scopes.push(HashMap::new());
                for field in fields {
                    let node = self.node();
                    let origin = self.origin.clone();
                    self.heading(node, "Exception", field, origin.as_ref());
                    self.bind(&field.name, node);
                }
                self.inner(body, true);
                self.scopes.pop();
            }
            Stmt::LinkRuntime { alias, path, .. } => {
                self.expr(path);
                let node = self.dark();
                self.bind(alias, node);
            }
            Stmt::Unlink(expr) => {
                self.expr(expr);
            }
            _ => {}
        }
    }

    fn assign(&mut self, name: &str, label: Option<&Label>, value: &Expr, span: Option<Span>) {
        if let Expr::SetAt { base, path, value } = value {
            let mut at = self.expr(base);
            for key in path {
                let key_node = self.expr(key);
                let part = match key {
                    Expr::Str(name) => Part::Field(name.clone()),
                    _ => {
                        if self.nodes[key_node].have.only(ValueKind::Number) {
                            self.need(at, ValueKind::Array);
                        }
                        Part::Each
                    }
                };
                at = self.part(at, part);
            }
            let value = self.expr(value);
            self.goes(value, at, true);
            return;
        }
        let value = self.expr(value);
        let known = self.scopes.iter().rev().find_map(|scope| scope.get(name));
        // A name of the file is used by its other handlers, some other time.
        let later = self.scopes.len() > 1 && self.scopes[0].contains_key(name);
        let node = match (known, label) {
            (Some(&node), _) => node,
            (None, Some(label)) => {
                let node = self.label(label, true);
                if let Some(span) = span {
                    self.named.push(Named {
                        origin: self.origin.clone(),
                        spot: Spot::Name(span),
                        named: name.to_string(),
                        label: Some(label.clone()),
                        node,
                    });
                }
                self.bind(name, node);
                node
            }
            (None, None) => {
                let node = self.node();
                self.bind(name, node);
                node
            }
        };
        self.goes(value, node, later || !self.sure(value));
    }

    fn emit(
        &mut self,
        particle: &Expr,
        target: &EmitTarget,
        result: Option<&EmitResult>,
        span: Option<Span>,
    ) {
        self.direct = matches!(particle, Expr::Object(_));
        let sent = self.expr(particle);
        let class = crate::entry::class_sent(particle).map(str::to_string);
        let mut outside = false;
        let answer = match (target, class) {
            (target, class) if target.is_file() => {
                match target.handler(particle).map(str::to_string) {
                    Some(class) => {
                        if let Some(&input) = self.inputs.get(&class) {
                            self.edge(sent, input);
                        }
                        self.answer_of(&class)
                    }
                    // Nobody there takes it.
                    None if class.is_some() => self.dark(),
                    None => {
                        self.loose.extend(self.inputs.keys().cloned());
                        self.dark()
                    }
                }
            }
            (EmitTarget::Module(alias), Some(class)) => {
                outside = true;
                self.by_contract(alias, &class, sent)
            }
            (EmitTarget::Core, Some(class)) => match crate::sent::answered(&class) {
                Some(label) => self.label(&label, false),
                None => self.dark(),
            },
            _ => self.dark(),
        };
        match result {
            Some(EmitResult::Whole(name)) => {
                if outside {
                    self.outside.push(Answer {
                        origin: self.origin.clone(),
                        span,
                        name: name.clone(),
                        node: answer,
                    });
                }
                self.bind(name, answer);
            }
            Some(EmitResult::Fields(fields)) => {
                for field in fields {
                    let part = self.part(answer, Part::Field(field.field.clone()));
                    self.used(part);
                    let node = match &field.annotation {
                        Some(label) => {
                            let node = self.label(label, true);
                            if let Some(span) = field.span {
                                self.named.push(Named {
                                    origin: self.origin.clone(),
                                    spot: Spot::Name(span),
                                    named: field.name.clone(),
                                    label: Some(label.clone()),
                                    node,
                                });
                            }
                            self.edge(part, node);
                            node
                        }
                        None => part,
                    };
                    self.bind(&field.name, node);
                }
            }
            None => {}
        }
    }

    /// What a module's contract says it takes and answers.
    fn by_contract(&mut self, alias: &str, class: &str, sent: Id) -> Id {
        let contracts = self.contracts;
        let contract = self.modules.get(alias).and_then(|path| contracts.get(path));
        let handler = contract.and_then(|contract| {
            let mut handlers = contract.handlers.iter().flatten();
            handlers.find(|handler| handler.name == class)
        });
        let Some(handler) = handler else {
            return self.dark();
        };
        let takes = Label::Open(crate::entry::labelled(&handler.fields));
        let takes = self.label(&takes, true);
        self.edge(sent, takes);
        let answer = self.node();
        for one in &handler.answers {
            self.classes.insert(one.name.clone());
            let fields = crate::entry::labelled(&one.fields);
            let label = match one.other_fields {
                true => Label::Open(fields),
                false => Label::Fields(fields),
            };
            let one = self.label(&label, false);
            self.edge(one, answer);
        }
        if handler.other_answers {
            self.nodes[answer].dark = true;
        }
        answer
    }

    fn expr(&mut self, expr: &Expr) -> Id {
        match expr {
            Expr::Number(_) => self.of(ValueKind::Number),
            Expr::Str(text) => {
                if text.starts_with(char::is_uppercase) {
                    self.loose.insert(text.clone());
                }
                self.of(ValueKind::String)
            }
            Expr::Bool(_) => self.of(ValueKind::Boolean),
            Expr::Null => self.of(ValueKind::Null),
            Expr::Interpolated(parts) => {
                parts.iter().for_each(|part| {
                    self.expr(part);
                });
                self.of(ValueKind::String)
            }
            Expr::Ident(name) => self.lookup(name),
            Expr::LengthOf(of) => {
                self.expr(of);
                self.of(ValueKind::Number)
            }
            Expr::Array(items) => {
                let list = self.of(ValueKind::Array);
                let each = self.part(list, Part::Each);
                for item in items {
                    let item = self.expr(item);
                    self.edge(item, each);
                }
                list
            }
            Expr::Object(literal) => {
                let object = self.of(ValueKind::Object);
                self.nodes[object].written = true;
                let class = crate::entry::class_sent(expr);
                self.classes.extend(class.map(str::to_string));
                if !std::mem::take(&mut self.direct) {
                    self.loose.extend(class.map(str::to_string));
                }
                for (at, (key, value)) in literal.iter().enumerate() {
                    let value = match key {
                        // Its class, which was looked at above.
                        FieldKey::Literal(name) if name == "_class" && class.is_some() => {
                            self.of(ValueKind::String)
                        }
                        _ => self.expr(value),
                    };
                    let part = match key {
                        FieldKey::Literal(name) => Part::Field(name.clone()),
                        FieldKey::Computed(name) => {
                            self.expr(name);
                            self.nodes[object].written = false;
                            Part::Each
                        }
                    };
                    let part = self.part(object, part);
                    if self.nodes[part].have.only(ValueKind::Null) {
                        self.nodes[part].have = Kinds::default();
                    }
                    let label = literal.labels.iter().find(|(on, _)| *on == at);
                    match label.filter(|(_, label)| !matches!(label, Label::Value(_))) {
                        Some((_, label)) => {
                            let label = self.label(label, true);
                            self.edge(value, label);
                            self.edge(label, part);
                        }
                        None => self.edge(value, part),
                    }
                }
                object
            }
            Expr::Field(of, name) => {
                let of = self.expr(of);
                self.need(of, ValueKind::Object);
                self.read(of, Part::Field(name.clone()))
            }
            Expr::Index(of, key) => {
                let of = self.expr(of);
                self.expr(key);
                match &**key {
                    Expr::Str(name) => {
                        self.need(of, ValueKind::Object);
                        self.read(of, Part::Field(name.clone()))
                    }
                    _ => self.read(of, Part::Each),
                }
            }
            Expr::Slice { value, from, to } => {
                let of = self.expr(value);
                for bound in [from, to] {
                    let bound = self.expr(bound);
                    self.need(bound, ValueKind::Number);
                }
                let made = self.node();
                self.edge(of, made);
                made
            }
            Expr::SetAt { base, .. } => self.expr(base),
            Expr::Unary(op, of) => {
                let of = self.expr(of);
                let kind = match op {
                    UnOp::Neg => ValueKind::Number,
                    UnOp::Not => ValueKind::Boolean,
                };
                self.need(of, kind);
                self.of(kind)
            }
            Expr::Is(of, test) => {
                let of = self.expr(of);
                match test {
                    IsTest::Kind(ValueKind::Null) => self.nodes[of].asks_null = true,
                    IsTest::Class(class) => {
                        self.classes.insert(class.clone());
                    }
                    _ => self.nodes[of].asks_kind = true,
                }
                self.of(ValueKind::Boolean)
            }
            Expr::Labelled(value, held) => {
                let value = self.expr(value);
                if !held.written {
                    return value;
                }
                self.label(&held.label, false)
            }
            Expr::Binary(left, op, right) => self.binary(left, *op, right),
        }
    }

    fn read(&mut self, of: Id, part: Part) -> Id {
        let node = self.part(of, part);
        self.used(node);
        self.todo.push(of);
        node
    }

    fn binary(&mut self, left: &Expr, op: BinOp, right: &Expr) -> Id {
        let l = self.expr(left);
        let before = self.at_times;
        self.at_times |= matches!(op, BinOp::And | BinOp::Or);
        let r = self.expr(right);
        let made = match op {
            BinOp::And | BinOp::Or => {
                self.need(r, ValueKind::Boolean);
                self.at_times = before;
                self.need(l, ValueKind::Boolean);
                ValueKind::Boolean
            }
            BinOp::Eq | BinOp::Ne => {
                for (one, of) in [(l, right), (r, left)] {
                    if let Expr::Null = of {
                        self.nodes[one].asks_null = true;
                    }
                }
                ValueKind::Boolean
            }
            BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge => {
                self.need(l, ValueKind::Number);
                self.need(r, ValueKind::Number);
                ValueKind::Boolean
            }
            BinOp::Sub | BinOp::Mul | BinOp::Div => {
                self.need(l, ValueKind::Number);
                self.need(r, ValueKind::Number);
                ValueKind::Number
            }
            BinOp::Add => {
                let made = self.node();
                self.sums.push(Sum {
                    left: l,
                    right: r,
                    made,
                    known: false,
                    at_times: !(self.sure(l) && self.sure(r)),
                });
                return made;
            }
        };
        self.of(made)
    }

    // ---- following it --------------------------------------------------

    fn settle(&mut self) {
        self.follow();
        // What nothing in the program gives a value may be anything, and so
        // may all it goes to.
        for node in 0..self.nodes.len() {
            let it = &mut self.nodes[node];
            if it.from.is_empty() && it.have.is_empty() {
                it.dark = true;
                self.todo.push(node);
            }
        }
        self.follow();
    }

    fn follow(&mut self) {
        loop {
            while let Some(node) = self.todo.pop() {
                self.spread(node);
            }
            for at in 0..self.sums.len() {
                self.sum(at);
            }
            if self.todo.is_empty() {
                self.objects();
            }
            if self.todo.is_empty() {
                return;
            }
        }
    }

    /// What an object is joined to is one too, where nothing shows a list.
    fn objects(&mut self) {
        let object = Kinds::of(ValueKind::Object);
        for at in 0..self.sums.len() {
            let Sum {
                left,
                right,
                made,
                known,
                at_times,
            } = self.sums[at];
            let have = |side: Id| self.nodes[side].have.without(ValueKind::Null);
            let other = match (have(left), have(right)) {
                (l, r) if l.is_empty() && r.only(ValueKind::Object) => left,
                (l, r) if r.is_empty() && l.only(ValueKind::Object) => right,
                _ => continue,
            };
            // A list takes an object as one more element.
            let sure = !at_times && self.nodes[made].need.only(ValueKind::Object);
            let it = &mut self.nodes[other];
            if !known && !it.need.has(ValueKind::Array) {
                if sure {
                    it.need = it.need.and(object);
                    it.strict |= !it.lax;
                }
                it.have = it.have.and(object);
                self.todo.push(other);
            }
        }
    }

    /// Carries what is known of `node` to its neighbours.
    fn spread(&mut self, node: Id) {
        let to: Vec<Id> = self.nodes[node].to.iter().copied().collect();
        let from: Vec<Id> = self.nodes[node].from.iter().copied().collect();
        let parts = |of: &Node| -> Vec<Part> {
            let parts = of.parts.iter();
            parts.map(|(part, _)| part.clone()).collect()
        };
        for next in to {
            let (have, dark) = (self.nodes[node].have, self.nodes[node].dark);
            let it = &mut self.nodes[next];
            let known = it.have.and(have);
            if it.told.is_none() && (known != it.have || dark && !it.dark) {
                it.have = known;
                it.dark |= dark;
                self.todo.push(next);
            }
        }
        for before in from {
            let weak = self.weak.contains(&(before, node));
            let (need, strict) = (self.nodes[node].need, self.nodes[node].strict);
            let it = &mut self.nodes[before];
            let now = (it.need.and(need), it.strict || strict && !it.lax);
            if !weak && now != (it.need, it.strict) {
                (it.need, it.strict) = now;
                self.todo.push(before);
            }
            // The parts read here are parts of what came from there.
            for part in parts(&self.nodes[node]) {
                let here = self.nodes[node].parts[&part];
                if !self.nodes[here].used || self.is_over(before, node, &part) {
                    continue;
                }
                let there = self.part(before, part);
                if !self.nodes[there].used {
                    self.nodes[there].used = true;
                    self.todo.push(before);
                }
                self.goes(there, here, weak);
            }
        }
    }

    /// Whether `left + { part = … }`, which is `made`, has the right one's.
    fn is_over(&self, left: Id, made: Id, part: &Part) -> bool {
        let right = self.over.get(&(left, made));
        right.is_some_and(|right| {
            let right = &self.nodes[*right];
            right.written && right.parts.contains_key(part)
        })
    }

    fn sum(&mut self, at: usize) {
        let Sum {
            left,
            right,
            made,
            known,
            at_times,
        } = self.sums[at];
        let (l, r) = (self.nodes[left].have, self.nodes[right].have);
        if known {
            return;
        }
        use ValueKind::{Array, Null, Number, Object, String};
        let (l, r) = (l.without(Null), r.without(Null));
        let gives = |shows: &mut Self, kind: ValueKind| {
            shows.nodes[made].have = Kinds::of(kind);
            shows.sums[at].known = true;
            shows.todo.push(made);
        };
        if l.has(Array) || r.has(Array) {
            gives(self, Array);
            let each = self.part(made, Part::Each);
            for (side, kinds) in [(left, l), (right, r)] {
                match kinds.has(Array) {
                    true => self.goes(side, made, at_times),
                    // Not known yet, it may be a list too.
                    false if kinds.is_empty() => {}
                    false => self.goes(side, each, at_times),
                }
            }
        } else if l.has(String) || r.has(String) {
            gives(self, String);
        } else if l.only(Number) && r.only(Number) {
            gives(self, Number);
        } else if l.only(Object) && r.only(Object) {
            gives(self, Object);
            self.over.insert((left, made), right);
            self.goes(left, made, at_times);
            self.goes(right, made, at_times);
        } else if self.nodes[made].need.only(Number) && l.is_empty() | r.is_empty() {
            for side in [left, right] {
                if !at_times && !self.nodes[side].need.has(Number) {
                    self.nodes[side].need = self.nodes[side].need.and(Kinds::of(Number));
                    self.nodes[side].strict |= !self.nodes[side].lax;
                    self.todo.push(side);
                }
            }
            gives(self, Number);
        }
    }

    // ---- what it came to -----------------------------------------------

    /// What `node` is, as far as the program shows it. `None` where it shows
    /// nothing, or where its own body asks.
    fn shape(&self, node: Id, depth: usize) -> Option<Label> {
        let it = &self.nodes[node];
        if let Some(told) = &it.told {
            let mut said = Vec::new();
            self.little(told, node, &mut Vec::new(), &mut said, depth);
            return Some(put(told.clone(), said)).filter(|label| !is_named(label, "Any"));
        }
        match it.asks_kind || depth > DEEPEST {
            true => None,
            false => self.made_of(node, depth),
        }
    }

    /// The same of a value no label says more of than that it may be anything.
    fn made_of(&self, node: Id, depth: usize) -> Option<Label> {
        use ValueKind::{Array, Null, Object};
        let it = &self.nodes[node];
        let have = it.have.without(Null);
        let mut null = it.asks_null || it.have.has(Null);
        // A label never says more than the program makes sure of: what comes
        // from outside is what every use of it takes, or may be anything. A
        // heading refuses the rest at run time, and a guess would refuse what
        // the program was fine with.
        let kinds = match (it.dark, it.need.is_empty()) {
            (false, _) if !have.is_empty() => have,
            _ if it.seen && !have.is_empty() => have.and(it.need),
            (_, false) => {
                null |= !it.strict;
                it.need
            }
            _ => return None,
        };
        let mut members = Vec::new();
        for kind in Kinds::ALL.into_iter().filter(|kind| kinds.has(*kind)) {
            members.push(match kind {
                Null => continue,
                Array => match self.each(node, depth) {
                    Some(each) => Label::ArrayOf(Box::new(each)),
                    None => Label::Named("Array".to_string()),
                },
                Object => self.object(node, depth),
                scalar => Label::Named(scalar.name().to_string()),
            });
        }
        if null {
            members.push(Label::Named("Null".to_string()));
        }
        match members.len() {
            0 => None,
            1 => members.pop(),
            _ => Some(Label::Union(members)),
        }
    }

    fn each(&self, node: Id, depth: usize) -> Option<Label> {
        let each = *self.nodes[node].parts.get(&Part::Each)?;
        self.shape(each, depth + 1)
    }

    /// An object by the fields somebody reads.
    fn object(&self, node: Id, depth: usize) -> Label {
        let fields: Vec<(String, Label)> = self.nodes[node]
            .parts
            .iter()
            .filter_map(|(part, id)| match part {
                Part::Field(name) if self.nodes[*id].used && name != "_class" => {
                    let any = || Label::Named("Any".to_string());
                    let label = self.shape(*id, depth + 1).unwrap_or_else(any);
                    Some((name.clone(), label))
                }
                _ => None,
            })
            .collect();
        match (fields.is_empty(), self.each(node, depth)) {
            (true, Some(each)) => Label::ObjectOf(Box::new(each)),
            (true, None) => Label::Named("Object".to_string()),
            _ => Label::Open(fields),
        }
    }

    /// The parts of `label`, the label of `node`, that say little, with what
    /// the program shows of each.
    fn little(
        &self,
        label: &Label,
        node: Id,
        steps: &mut Vec<Step>,
        found: &mut Vec<(Vec<Step>, Label)>,
        depth: usize,
    ) {
        let it = &self.nodes[node];
        match label {
            Label::Named(name) if matches!(name.as_str(), "Any" | "Array" | "Object") => {
                if it.asks_kind && name == "Any" {
                    return;
                }
                let says = match name.as_str() {
                    "Array" => self
                        .each(node, depth)
                        .map(|each| Label::ArrayOf(Box::new(each))),
                    "Object" => Some(self.object(node, depth)),
                    _ => self.made_of(node, depth),
                };
                if let Some(says) = says.filter(|says| says != label) {
                    found.push((steps.clone(), says));
                }
            }
            Label::Fields(fields) | Label::Open(fields) => {
                for (name, label) in fields {
                    if let Some(&part) = it.parts.get(&Part::Field(name.clone())) {
                        steps.push(Step::Field(name.clone()));
                        self.little(label, part, steps, found, depth + 1);
                        steps.pop();
                    }
                }
            }
            Label::ArrayOf(of) | Label::ObjectOf(of) => {
                if let Some(&part) = it.parts.get(&Part::Each) {
                    steps.push(Step::Element);
                    self.little(of, part, steps, found, depth + 1);
                    steps.pop();
                }
            }
            Label::Union(members) => {
                // One that says little beside `Null`; more than one is a
                // question already.
                let mut rest = members.iter().filter(|one| !is_named(one, "Null"));
                if let (Some(one), None) = (rest.next(), rest.next()) {
                    let before = found.len();
                    self.little(one, node, steps, found, depth);
                    for (at, label) in &mut found[before..] {
                        if *at == *steps {
                            *label = label.clone().without_null().0.unwrap_or(label.clone());
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn report(self) -> (Vec<Shown>, Vec<Outside>) {
        let mut shown = Vec::new();
        let mut files: HashMap<String, Names> = HashMap::new();
        // The file each type of the program is in.
        let types = self.named.iter().filter_map(|named| match &named.spot {
            Spot::Type(name) => Some((name.as_str(), named.origin.as_ref()?.file.as_str())),
            _ => None,
        });
        let types: HashMap<&str, &str> = types.collect();
        for named in &self.named {
            let Some(origin) = named.origin.clone() else {
                continue;
            };
            let mut parts = Vec::new();
            match &named.label {
                Some(label) => {
                    self.little(label, named.node, &mut Vec::new(), &mut parts, 0);
                }
                None => {
                    let any = || Label::Named("Any".to_string());
                    parts.push((Vec::new(), self.shape(named.node, 0).unwrap_or_else(any)));
                }
            }
            if parts.is_empty() {
                continue;
            }
            let names = files.entry(origin.file.clone()).or_default();
            let here = |name: &str| types.get(name) == Some(&origin.file.as_str());
            let own = |name: &str| types.keys().any(|one| here(one) && as_written(one) == name);
            for (steps, label) in &mut parts {
                let node = self.at(named.node, steps);
                let taken = |name: &str| self.classes.contains(name) || own(name);
                let said = self.said_here(label, &here, &mut Vec::new());
                *label = self.with_names(said, node, names, &taken);
            }
            shown.push(Shown {
                origin,
                spot: match &named.spot {
                    Spot::Name(span) => Spot::Name(*span),
                    Spot::Type(name) | Spot::New(name) => Spot::Type(as_written(name).to_string()),
                },
                named: named.named.clone(),
                labelled: named.label.is_some(),
                parts,
            });
        }
        // The types come last: more than one place says what each holds.
        for (file, names) in files {
            let origin = shown.iter().find(|one: &&Shown| one.origin.file == file);
            let Some(origin) = origin.map(|one| one.origin.clone()) else {
                continue;
            };
            for (name, (label, _)) in names.0 {
                shown.push(Shown {
                    origin: origin.clone(),
                    spot: Spot::New(name.clone()),
                    named: name.clone(),
                    labelled: true,
                    parts: vec![(Vec::new(), label)],
                });
            }
        }
        let mut outside = Vec::new();
        for answer in &self.outside {
            let Some(origin) = answer.origin.clone() else {
                continue;
            };
            self.used_as(answer, answer.node, &answer.name, 0, &origin, &mut outside);
        }
        (shown, outside)
    }

    /// `label` for a file that has the types `here` tells: another file's is
    /// what it says instead of its name.
    fn said_here(
        &self,
        label: &Label,
        here: &dyn Fn(&str) -> bool,
        inside: &mut Vec<String>,
    ) -> Label {
        if matches!(label, Label::Named(name) if inside.contains(name)) {
            return Label::Named("Any".to_string());
        }
        let mut part = |label: &Label| self.said_here(label, here, inside);
        match label {
            Label::Named(name) if here(name) => Label::Named(as_written(name).to_string()),
            Label::Named(name) if !crate::types::is_predefined(name) => {
                let Some(says) = self.types.get(name) else {
                    return label.clone();
                };
                inside.push(name.clone());
                let says = self.said_here(says, here, inside);
                inside.pop();
                says
            }
            Label::Named(_) | Label::Value(_) => label.clone(),
            Label::Fields(fields) | Label::Open(fields) => {
                let each = fields.iter().map(|(name, of)| (name.clone(), part(of)));
                let each = each.collect();
                match label {
                    Label::Open(_) => Label::Open(each),
                    _ => Label::Fields(each),
                }
            }
            Label::ArrayOf(of) => Label::ArrayOf(Box::new(part(of))),
            Label::ObjectOf(of) => Label::ObjectOf(Box::new(part(of))),
            Label::Union(members) => Label::Union(members.iter().map(part).collect()),
        }
    }

    /// The part of `node` that `steps` lead to.
    fn at(&self, node: Id, steps: &[Step]) -> Id {
        steps.iter().fold(node, |at, step| {
            let part = match step {
                Step::Field(name) => Part::Field(name.clone()),
                Step::Element => Part::Each,
            };
            self.nodes[at].parts.get(&part).copied().unwrap_or(at)
        })
    }

    /// `label` with each object in it that is long to read given a name.
    fn with_names(
        &self,
        label: Label,
        node: Id,
        names: &mut Names,
        taken: &dyn Fn(&str) -> bool,
    ) -> Label {
        let part = |part: Part| self.nodes[node].parts.get(&part).copied();
        match label {
            Label::Union(members) => {
                let members = members.into_iter();
                let named = members.map(|one| self.with_names(one, node, names, taken));
                Label::Union(named.collect())
            }
            Label::ArrayOf(of) => {
                let each = part(Part::Each).unwrap_or(node);
                Label::ArrayOf(Box::new(self.with_names(*of, each, names, taken)))
            }
            Label::ObjectOf(of) => {
                let each = part(Part::Each).unwrap_or(node);
                Label::ObjectOf(Box::new(self.with_names(*of, each, names, taken)))
            }
            Label::Open(_) | Label::Fields(_) => {
                let open = matches!(label, Label::Open(_));
                let (Label::Open(fields) | Label::Fields(fields)) = label else {
                    unreachable!("just matched");
                };
                let mut named = Vec::new();
                for (name, label) in fields {
                    let label = match part(Part::Field(name.clone())) {
                        Some(part) => self.with_names(label, part, names, taken),
                        None => label,
                    };
                    named.push((name, label));
                }
                let label = match open {
                    true => Label::Open(named),
                    false => Label::Fields(named),
                };
                match label.spelling().chars().count() > LONG {
                    true => self.with_name(label, node, names, taken),
                    false => label,
                }
            }
            one => one,
        }
    }

    fn with_name(
        &self,
        label: Label,
        node: Id,
        names: &mut Names,
        taken: &dyn Fn(&str) -> bool,
    ) -> Label {
        let base = type_name(&self.name_of(node));
        let more = ["", "Fields", "Part", "Facts", "Shape", "Kind", "Sort"];
        let numbers = (2..).map(|n| n.to_string());
        let here = self.written(node);
        for end in more.iter().map(|end| end.to_string()).chain(numbers) {
            let name = format!("{base}{end}");
            if taken(&name) || crate::types::is_predefined(&name) {
                continue;
            }
            let Some((known, written)) = names.0.get_mut(&name) else {
                names.0.insert(name.clone(), (label, here.as_ref().clone()));
                return Label::Named(name);
            };
            let both = joined(known, &label);
            let of_the_known = both == *known || written.iter().all(|one| self.has(*one, &both));
            if of_the_known && here.iter().all(|one| self.has(*one, &both)) {
                *known = both;
                written.extend(here.iter());
                return Label::Named(name);
            }
        }
        label
    }

    /// The objects written out that come to `node`.
    fn written(&self, node: Id) -> Rc<BTreeSet<Id>> {
        if let Some(known) = self.written.borrow().get(&node) {
            return known.clone();
        }
        let (mut seen, mut todo) = (BTreeSet::from([node]), vec![node]);
        let mut found = BTreeSet::new();
        while let Some(at) = todo.pop() {
            let it = &self.nodes[at];
            if it.written {
                found.insert(at);
            }
            todo.extend(it.from.iter().filter(|from| seen.insert(**from)));
        }
        let found = Rc::new(found);
        self.written.borrow_mut().insert(node, found.clone());
        found
    }

    /// Whether the object written out at `node` has what `label` says it has.
    fn has(&self, node: Id, label: &Label) -> bool {
        let Label::Open(fields) = label else {
            return true;
        };
        let parts = &self.nodes[node].parts;
        fields.iter().all(|(name, label)| {
            let part = parts.get(&Part::Field(name.clone()));
            let given = part.is_some_and(|part| !self.nodes[*part].from.is_empty());
            given || self.types.admits_null(label)
        })
    }

    /// What to call what `node` holds: its own name, or that of what it came
    /// from where its own is a letter.
    fn name_of(&self, node: Id) -> String {
        let (mut seen, mut todo) = (BTreeSet::from([node]), std::collections::VecDeque::new());
        todo.push_back(node);
        while let Some(at) = todo.pop_front() {
            let it = &self.nodes[at];
            if let Some(name) = it.called.as_ref().filter(|name| {
                let says = !matches!(name.as_str(), "value" | "item" | "one" | "row" | "body");
                name.chars().count() > 2 && says
            }) {
                return name.clone();
            }
            if seen.len() < 200 {
                todo.extend(it.from.iter().filter(|from| seen.insert(**from)));
            }
        }
        self.nodes[node].called.clone().unwrap_or("Record".into())
    }

    /// The parts of a module's answer that may be anything and are used as
    /// something.
    fn used_as(
        &self,
        answer: &Answer,
        node: Id,
        place: &str,
        depth: usize,
        origin: &Origin,
        found: &mut Vec<Outside>,
    ) {
        for (part, id) in &self.nodes[node].parts {
            let it = &self.nodes[*id];
            let Part::Field(name) = part else {
                continue;
            };
            if !it.used {
                continue;
            }
            let place = format!("{place}.{name}");
            if it.told.is_some() || !it.dark {
                if depth < 2 {
                    self.used_as(answer, *id, &place, depth + 1, origin, found);
                }
                continue;
            }
            if let Some(label) = self.made_of(*id, 0) {
                found.push(Outside {
                    origin: origin.clone(),
                    span: answer.span,
                    place,
                    label,
                });
            }
        }
    }
}

/// The new types of one file, each with the objects written out that
/// are of it.
#[derive(Default)]
struct Names(BTreeMap<String, (Label, BTreeSet<Id>)>);

/// An object spelled longer than this has a name of its own.
const LONG: usize = 60;

/// `channels` holds each a `channel`.
fn one_of_the(list: &str) -> String {
    let stem = |end: &str, new: &str| list.strip_suffix(end).map(|stem| format!("{stem}{new}"));
    if ["ss", "us", "is", "news", "ews"]
        .iter()
        .any(|end| list.ends_with(end))
    {
        return list.to_string();
    }
    stem("ies", "y")
        .or_else(|| stem("ches", "ch"))
        .or_else(|| stem("shes", "sh"))
        .or_else(|| stem("xes", "x"))
        .or_else(|| stem("sses", "ss"))
        .or_else(|| stem("s", ""))
        .unwrap_or_else(|| list.to_string())
}

/// `run_line` as a type is called: `RunLine`.
fn type_name(name: &str) -> String {
    let words = name.split(|c: char| !c.is_alphanumeric());
    let named: String = words
        .filter_map(|word| {
            let mut letters = word.chars();
            let first = letters.next()?.to_uppercase();
            Some(first.chain(letters).collect::<String>())
        })
        .collect();
    if crate::ast::names_class(&named) {
        named
    } else {
        format!("A{named}")
    }
}

/// The fields of both, and what either says of one that both have.
fn joined(a: &Label, b: &Label) -> Label {
    let (Label::Open(one), Label::Open(other)) = (a, b) else {
        return if a == b { a.clone() } else { either(a, b) };
    };
    let mut fields: BTreeMap<String, Label> = one.iter().cloned().collect();
    for (name, label) in other {
        let both = match fields.get(name) {
            Some(known) => either(known, label),
            None => label.clone(),
        };
        fields.insert(name.clone(), both);
    }
    Label::Open(fields.into_iter().collect())
}

fn either(a: &Label, b: &Label) -> Label {
    let any = |label: &Label| is_named(label, "Any");
    if a == b || any(b) {
        return a.clone();
    }
    if any(a) {
        return b.clone();
    }
    let ((one, null), (other, also)) = (a.clone().without_null(), b.clone().without_null());
    let label = match (one, other) {
        (Some(one), Some(other)) if one == other => one,
        (Some(one @ Label::Open(_)), Some(other @ Label::Open(_))) => joined(&one, &other),
        (Some(Label::ArrayOf(one)), Some(Label::ArrayOf(other))) => {
            Label::ArrayOf(Box::new(either(&one, &other)))
        }
        // One of them says no more than what kind it is.
        (Some(Label::Named(kind)), Some(more)) | (Some(more), Some(Label::Named(kind)))
            if kind == "Array" && matches!(more, Label::ArrayOf(_))
                || kind == "Object" && matches!(more, Label::Open(_) | Label::ObjectOf(_)) =>
        {
            more
        }
        (Some(one), Some(other)) => Label::Union(vec![one, other]),
        (Some(one), None) | (None, Some(one)) => one,
        (None, None) => return a.clone(),
    };
    match null || also {
        true => label.or_null(),
        false => label,
    }
}

/// `label` with each of `parts` written where its steps lead.
pub(crate) fn put(label: Label, parts: Vec<(Vec<Step>, Label)>) -> Label {
    parts
        .into_iter()
        .fold(label, |label, (steps, new)| put_one(label, &steps, &new))
}

fn put_one(label: Label, steps: &[Step], new: &Label) -> Label {
    let little = |one: &Label| ["Any", "Array", "Object"].iter().any(|n| is_named(one, n));
    match (label, steps.split_first()) {
        (Label::Union(members), _) => {
            let members = members.into_iter().map(|one| match is_named(&one, "Null") {
                true => one,
                false => put_one(one, steps, new),
            });
            let mut flat: Vec<Label> = Vec::new();
            for one in members {
                match one {
                    Label::Union(more) => flat.extend(more),
                    one => flat.push(one),
                }
            }
            flat.dedup();
            Label::Union(flat)
        }
        (one, None) if little(&one) => new.clone(),
        (Label::Fields(fields), Some((Step::Field(name), rest))) => {
            Label::Fields(put_field(fields, name, rest, new))
        }
        (Label::Open(fields), Some((Step::Field(name), rest))) => {
            Label::Open(put_field(fields, name, rest, new))
        }
        (Label::ArrayOf(of), Some((Step::Element, rest))) => {
            Label::ArrayOf(Box::new(put_one(*of, rest, new)))
        }
        (Label::ObjectOf(of), Some((Step::Element, rest))) => {
            Label::ObjectOf(Box::new(put_one(*of, rest, new)))
        }
        (one, _) => one,
    }
}

fn put_field(
    fields: Vec<(String, Label)>,
    name: &str,
    rest: &[Step],
    new: &Label,
) -> Vec<(String, Label)> {
    let fields = fields.into_iter().map(|(field, label)| {
        let label = match field == name {
            true => put_one(label, rest, new),
            false => label,
        };
        (field, label)
    });
    fields.collect()
}

/// Whether a body may end what it is in: a `return`, a `continue` or a
/// `break`, so that what comes after it only runs at times.
fn leaves(statements: &[Stmt]) -> bool {
    statements.iter().any(|statement| match statement {
        Stmt::Return { .. } | Stmt::Continue | Stmt::Break => true,
        Stmt::If { body, .. } | Stmt::Loop { body, .. } => leaves(body),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nodes(source: &str) -> usize {
        let program = crate::parser::parse(&crate::lexer::tokenize(source).unwrap()).unwrap();
        let (types, none) = (Types::of(&program), Contracts::new());
        let mut shows = Shows::new(&program, &types, &none);
        shows.program(&program, &HashMap::new());
        shows.nodes.len()
    }

    /// A value put into itself, by a type or by a name, has no end to follow.
    #[test]
    fn what_holds_itself_is_followed_only_so_far() {
        let tree = "type Node = { size ∈ Any, next ∈ Node ∪ Null, … }\n\n\
                    Walk { node ∈ Node, by ∈ Any } =>\n    at = node\n    loop\n        \
                    if at = null, break\n        by = by + at.size\n        at = at.next\n    \
                    send Walk { node = node.next, by = { past = by } } to this get r\n    \
                    return Size { value = r.by.past.past }\n\n\
                    send Walk { node = { size = 1, next = null }, by = 0 } to this\n";
        assert!(nodes(tree) < 5_000, "{}", nodes(tree));
        let list = "all = []\nloop one over all\n    one.up = all\n    all += one.up[0].up\n";
        assert!(nodes(list) < 5_000, "{}", nodes(list));
    }
}
