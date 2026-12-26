// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! Kinds fixed by their first assignment (ticket 122, stage A.2).
//!
//! A variable keeps the kind it first held, and so does every field of an
//! object and every element of a list: `person.age = 24` makes `age` a Number
//! for good. null is not a kind here — a value not set yet is null, whatever
//! it will hold — and an empty list's elements are what first joins it. A
//! list written with several types in it (`[name, icon]`) holds all of them
//! from the start. This works out every one of those kinds over the whole
//! file and reports a later assignment of another kind as an error: in
//! `code check`, and `verify.rs` refuses to run or build the program (A.4).
//! A value that is several types on purpose says so where it starts, with a
//! label: `controls ∈ Array of Element = []`.
//!
//! **Values flow, so kinds follow the flow.** `b = a`, two objects put in one
//! list, a particle emitted to a handler: whatever one value can reach has
//! one kind, so the analysis keeps a union-find of type variables and unifies
//! them along every flow, the way Hindley–Milner inference does. An object is
//! open — a field first written later is simply added — and two objects that
//! meet merge their fields. A field written under a name known only when the
//! program runs (`counts["$name"] = 1`) makes the object a map: one kind for
//! every value.
//!
//! What it cannot see is not guessed at: a module's answer, a field read by a
//! computed name, iterating a record's fields — those are `Any`, and `Any`
//! is never reported. A handler's field list is what arrives; its labels
//! (`fish ∈ { x ∈ Number }`) seed the kinds of what it receives.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::ast::{
    BinOp, EmitResult, EmitTarget, Expr, Field, FieldKey, Label, LabelValue, LoopOver,
    ObjectLiteral, Program, Span, Stmt, UnOp, ValueKind,
};
use crate::diagnostics::{Diagnostic, Severity};
use crate::span::Origin;
use crate::types::Types;

type Var = usize;

#[derive(Debug, Clone)]
enum Shape {
    /// Nothing known yet — only ever null so far, or not reached.
    Unknown,
    /// Any kind on purpose (`∈ Any`), or not knowable here. Never reported.
    Any,
    /// Number, String or Boolean.
    Scalar(ValueKind),
    /// One of several types, born that way: a list written with a text and
    /// an element in it (`[name, icon]`) holds `String ∪ Object`. More of
    /// those types may join it later; another type is a change.
    Mixed(Vec<ValueKind>),
    /// The `_class` of a particle: one of these written names. `Circle { }`
    /// gives its object the type `{ _class ∈ "Circle", … }`; a handler that
    /// answers with several classes, or a list written with several in it,
    /// has them all from the start.
    Classes(BTreeSet<String>),
    /// A list whose every element is the one variable.
    Array(Var),
    /// An object: its fields so far, or — once a field is named at run time —
    /// a map whose every value is `map`.
    Object {
        fields: BTreeMap<String, Var>,
        map: Option<Var>,
    },
}

/// The variables a list or an object is made of.
fn parts_of(shape: &Shape) -> Vec<Var> {
    match shape {
        Shape::Array(element) => vec![*element],
        Shape::Object { fields, map } => fields.values().chain(map).copied().collect(),
        _ => Vec::new(),
    }
}

/// The variable of an object's `_class`, when it is known to have one.
fn class_of(shape: &Shape) -> Option<Var> {
    match shape {
        Shape::Object { fields, .. } => fields.get("_class").copied(),
        _ => None,
    }
}

pub fn kind_warnings(program: &Program) -> Vec<Diagnostic> {
    let mut warnings = Vec::new();
    let mut suggestions = Vec::new();
    check_file(
        &program.statements,
        program.origin.as_ref(),
        &mut warnings,
        &mut suggestions,
        &Types::of(program),
    );
    warnings
}

/// The name `Suggestion::label` uses for a part nothing in the program
/// decides. Lowercase, so it can never be a kind or a class.
pub const UNKNOWN: &str = "_";

/// A label for a handler field that has none, as the inference sees it —
/// what `code check --write-types` writes (ticket 122, A.3).
pub struct Suggestion {
    /// The file the handler is in.
    pub origin: Option<Origin>,
    /// The field's declaration in that file.
    pub span: Option<Span>,
    pub handler: String,
    pub field: String,
    /// What the program shows, with `UNKNOWN` where it shows nothing.
    pub label: Option<Label>,
}

/// Where a `.field` read finds its field when the object is built the way
/// the program builds it (ticket 122, stage B): for the read at `expr` (by
/// address), the key list of an object literal that flows to it and the
/// field's position in that list. Codegen checks the object still has that
/// shape and reads the slot without a call.
#[derive(Default)]
pub struct Layouts {
    /// `.field` reads, by the read's address.
    pub fields: HashMap<usize, (Vec<String>, usize)>,
    /// `xs[i].x = v` writes: by the `SetAt`'s address and the step.
    pub parts: HashMap<(usize, usize), (Vec<String>, usize)>,
    /// The variable, `.field` and `[index]` reads whose value the program
    /// only ever makes a number (or null): their address. Codegen reads the number in
    /// line when the tag says so, and calls the runtime when it does not.
    pub numbers: std::collections::HashSet<usize>,
    /// The variable, `.field` and `[index]` reads whose value the program
    /// only ever makes one kind that is not a number (or null): a list, an
    /// object, a text, a boolean. A hint for which path to try first;
    /// codegen still checks.
    pub not_numbers: std::collections::HashSet<usize>,
    /// Every name of the file with what it holds, when that is asked for.
    names: Option<Vec<NameKind>>,
}

/// What one name of a file holds, as the inference sees it: for an editor.
#[derive(Debug, Clone, PartialEq)]
pub struct NameKind {
    /// The handler it is in, counted from the top of the file.
    pub handler: Option<usize>,
    pub name: String,
    /// With `UNKNOWN` where the file shows nothing.
    pub label: Label,
}

/// Every name `statements` gives, in the order they are given: the top level
/// first, then handler by handler. Of one file, linked or not.
pub fn name_kinds(program: &Program, types: &Types) -> Vec<NameKind> {
    let mut layouts = Layouts {
        names: Some(Vec::new()),
        ..Layouts::default()
    };
    check_file_into(
        &program.statements,
        program.origin.as_ref(),
        &mut Vec::new(),
        &mut Vec::new(),
        &mut layouts,
        types,
    );
    layouts.names.unwrap_or_default()
}

pub fn field_layouts(program: &Program) -> Layouts {
    let mut warnings = Vec::new();
    let mut suggestions = Vec::new();
    let mut layouts = Layouts::default();
    check_file_into(
        &program.statements,
        program.origin.as_ref(),
        &mut warnings,
        &mut suggestions,
        &mut layouts,
        &Types::of(program),
    );
    layouts
}

pub fn suggested_labels(program: &Program) -> Vec<Suggestion> {
    let mut warnings = Vec::new();
    let mut suggestions = Vec::new();
    check_file(
        &program.statements,
        program.origin.as_ref(),
        &mut warnings,
        &mut suggestions,
        &Types::of(program),
    );
    suggestions
}

fn check_file(
    statements: &[Stmt],
    origin: Option<&Origin>,
    warnings: &mut Vec<Diagnostic>,
    suggestions: &mut Vec<Suggestion>,
    defs: &Types,
) {
    let mut layouts = Layouts::default();
    check_file_into(
        statements,
        origin,
        warnings,
        suggestions,
        &mut layouts,
        defs,
    );
}

fn check_file_into(
    statements: &[Stmt],
    origin: Option<&Origin>,
    warnings: &mut Vec<Diagnostic>,
    suggestions: &mut Vec<Suggestion>,
    layouts: &mut Layouts,
    defs: &Types,
) {
    let mut infer = Infer {
        defs,
        type_vars: HashMap::new(),
        parent: Vec::new(),
        shapes: Vec::new(),
        labelled: Vec::new(),
        loose: Vec::new(),
        null: Vec::new(),
        open: Vec::new(),
        mixed: false,
        inputs: HashMap::new(),
        results: HashMap::new(),
        local: std::collections::HashSet::new(),
        scopes: vec![HashMap::new()],
        answer: None,
        answered: None,
        unanswered: Vec::new(),
        derived: Vec::new(),
        growing: None,
        growing_part: false,
        sets_class: false,
        span: None,
        handler: None,
        origin,
        warnings,
        suggestions,
        layouts,
        literal_shapes: Vec::new(),
        field_sites: Vec::new(),
        part_sites: Vec::new(),
        read_sites: Vec::new(),
        handlers: 0,
        names: Vec::new(),
    };
    for statement in statements {
        if let Stmt::HandlerDef { class_name, .. } = statement {
            infer.local.insert(class_name.clone());
        }
    }
    // A handler's labels say what it receives before any body sends it
    // something, wherever in the file the handler is written.
    for statement in statements {
        if let Stmt::HandlerDef {
            class_name, fields, ..
        } = statement
        {
            let input = infer.input(class_name);
            for field in fields {
                if let Some(label) = &field.annotation {
                    let var = infer.field(input, &field.field);
                    let labelled = infer.label_at(label, &field_label(field), field.span);
                    infer.unify(var, labelled, &format!("field '{}'", field.field));
                }
            }
        }
    }
    // What a handler answers with is known before anything reads it.
    for (class_name, classes) in answered_classes(statements) {
        let class = infer.fresh(match classes {
            Some(classes) if classes.is_empty() => continue,
            Some(classes) => Shape::Classes(classes),
            None => Shape::Any,
        });
        let answer = infer.fresh(Shape::Object {
            fields: BTreeMap::from([("_class".to_string(), class)]),
            map: None,
        });
        infer.results.insert(class_name.to_string(), answer);
    }
    // The top level first, handlers after: a handler sees its file's top
    // level whole, wherever in the file it is written.
    for statement in statements {
        if !matches!(statement, Stmt::HandlerDef { .. }) {
            infer.statement(statement);
        }
    }
    for statement in statements {
        if let Stmt::HandlerDef {
            class_name,
            fields,
            body,
            ..
        } = statement
        {
            infer.handler(class_name, fields, body);
        }
    }
    for statement in statements {
        if let Stmt::HandlerDef {
            class_name, fields, ..
        } = statement
        {
            let input = infer.input(class_name);
            for field in fields.iter().filter(|f| f.annotation.is_none()) {
                let var = infer.field(input, &field.field);
                let label = infer.label_of(var, &mut Vec::new());
                infer.suggestions.push(Suggestion {
                    origin: origin.cloned(),
                    span: field.span,
                    handler: class_name.clone(),
                    field: field.field.clone(),
                    label,
                });
            }
        }
    }
    if infer.layouts.names.is_some() {
        for (handler, name, var) in std::mem::take(&mut infer.names) {
            let label = infer.label_of(var, &mut Vec::new());
            let label = label.unwrap_or_else(|| Label::Named(UNKNOWN.to_string()));
            let kind = NameKind {
                handler,
                name,
                label,
            };
            infer.layouts.names.as_mut().expect("asked for").push(kind);
        }
    }
    // Each read's layout: the first shape built into its object's kind that
    // has the field. Another shape at run time just takes the slow path.
    for (handler, value) in std::mem::take(&mut infer.unanswered) {
        infer.span = None;
        if !matches!(infer.shape(value), Shape::Unknown) {
            infer.answers(&handler, value);
            infer.answered_all(&handler);
        }
    }
    let mut shapes: HashMap<Var, Vec<Vec<String>>> = HashMap::new();
    for (var, order) in std::mem::take(&mut infer.literal_shapes) {
        let root = infer.root(var);
        let known = shapes.entry(root).or_default();
        if !known.contains(&order) {
            known.push(order);
        }
    }
    for (made, from) in std::mem::take(&mut infer.derived) {
        let (made, from) = (infer.root(made), infer.root(from));
        if made == from {
            continue;
        }
        let orders = shapes.get(&from).cloned().unwrap_or_default();
        let known = shapes.entry(made).or_default();
        for order in orders {
            if !known.contains(&order) {
                known.push(order);
            }
        }
    }
    let layout_of = |infer: &mut Infer, object: Var, field: &str| {
        let root = infer.root(object);
        shapes.get(&root).and_then(|candidates| {
            candidates.iter().find_map(|order| {
                order
                    .iter()
                    .position(|k| k == field)
                    .map(|at| (order.clone(), at))
            })
        })
    };
    for (site, object, field) in std::mem::take(&mut infer.field_sites) {
        if let Some(layout) = layout_of(&mut infer, object, &field) {
            infer.layouts.fields.insert(site, layout);
        }
    }
    for (site, object, field) in std::mem::take(&mut infer.part_sites) {
        if let Some(layout) = layout_of(&mut infer, object, &field) {
            infer.layouts.parts.insert(site, layout);
        }
    }
    for (site, read) in std::mem::take(&mut infer.read_sites) {
        match infer.shape(read) {
            Shape::Scalar(ValueKind::Number) => {
                infer.layouts.numbers.insert(site);
            }
            Shape::Scalar(_) | Shape::Classes(_) | Shape::Array(_) | Shape::Object { .. } => {
                infer.layouts.not_numbers.insert(site);
            }
            _ => {}
        }
    }
}

/// `Point { … }` — an object literal whose `_class` is written down.
/// The types a shape's values are of: none for `Unknown` and `Any`.
fn kinds_of(shape: &Shape) -> Vec<ValueKind> {
    match shape {
        Shape::Unknown | Shape::Any => Vec::new(),
        Shape::Scalar(kind) => vec![*kind],
        Shape::Mixed(kinds) => kinds.clone(),
        Shape::Classes(_) => vec![ValueKind::String],
        Shape::Array(_) => vec![ValueKind::Array],
        Shape::Object { .. } => vec![ValueKind::Object],
    }
}

/// The classes each handler of a file answers with, or `None` where a
/// `return` gives something whose class is not written in the file.
fn answered_classes(statements: &[Stmt]) -> BTreeMap<&str, Option<BTreeSet<String>>> {
    let mut sources: BTreeMap<&str, Vec<Source>> = BTreeMap::new();
    for statement in statements {
        if let Stmt::HandlerDef {
            class_name,
            fields,
            body,
            ..
        } = statement
        {
            let of = sources.entry(class_name).or_default();
            each_statement(body, &mut |statement| {
                let Stmt::Return { value, .. } = statement else {
                    return;
                };
                match (built_class(value), value) {
                    (Some(class), _) => of.push(Source::Class(class)),
                    (None, Expr::Ident(name)) if fields.iter().all(|f| f.name != *name) => {
                        let before = of.len();
                        bound_to(body, name, of);
                        if of.len() == before {
                            of.push(Source::Unknown);
                        }
                    }
                    _ => of.push(Source::Unknown),
                }
            });
        }
    }
    let mut answers: BTreeMap<&str, Option<BTreeSet<String>>> = sources
        .keys()
        .map(|name| (*name, Some(BTreeSet::new())))
        .collect();
    // One handler hands on what another answered, so this goes round until
    // nothing more is learnt.
    loop {
        let mut learnt = false;
        for (name, sources) in &sources {
            let mut classes = Some(BTreeSet::new());
            for source in sources {
                let more = match source {
                    Source::Class(class) => Some(BTreeSet::from([class.to_string()])),
                    Source::Answer(handler) => answers.get(handler).cloned().flatten(),
                    Source::Unknown => None,
                };
                classes = match (classes, more) {
                    (Some(mut classes), Some(more)) => {
                        classes.extend(more);
                        Some(classes)
                    }
                    _ => None,
                };
            }
            if answers[name] != classes {
                answers.insert(name, classes);
                learnt = true;
            }
        }
        if !learnt {
            return answers;
        }
    }
}

/// Where a value a handler returns comes from.
enum Source<'a> {
    Class(&'a str),
    /// What this handler of the same file answered.
    Answer(&'a str),
    Unknown,
}

fn each_statement<'a>(body: &'a [Stmt], see: &mut impl FnMut(&'a Stmt)) {
    for statement in body {
        see(statement);
        if let Stmt::If { body, .. } | Stmt::Loop { body, .. } = statement {
            each_statement(body, see);
        }
    }
}

/// Everything `body` binds `name` to.
fn bound_to<'a>(body: &'a [Stmt], name: &str, found: &mut Vec<Source<'a>>) {
    each_statement(body, &mut |statement| match statement {
        Stmt::Assign {
            name: bound, value, ..
        } if bound == name => match value {
            // A part of it written: the class it has stays.
            Expr::SetAt { path, .. } if !matches!(path.as_slice(), [Expr::Str(field)] if field == "_class") =>
                {}
            _ => found.push(built_class(value).map_or(Source::Unknown, Source::Class)),
        },
        Stmt::Emit {
            particle,
            target,
            result: Some(EmitResult::Whole(bound)),
            ..
        } if bound == name => found.push(match (target, literal_class(particle)) {
            (EmitTarget::This, Some(class)) => Source::Answer(class),
            _ => Source::Unknown,
        }),
        Stmt::Emit {
            result: Some(EmitResult::Fields(fields)),
            ..
        } if fields.iter().any(|field| field.name == name) => found.push(Source::Unknown),
        Stmt::Loop {
            over: Some(over), ..
        } if over.value == name || over.key.as_deref() == Some(name) => found.push(Source::Unknown),
        _ => {}
    });
}

/// The label of what has any of these: the one, or their union.
fn one_of(labels: Vec<Label>) -> Label {
    let mut different: Vec<Label> = Vec::new();
    for label in labels {
        if !different.contains(&label) {
            different.push(label);
        }
    }
    match different.len() {
        1 => different.remove(0),
        _ => Label::Union(different),
    }
}

/// The names in a label that is only written texts: `"Circle" ∪ "Square"`.
fn classes_in(label: &Label) -> Option<BTreeSet<String>> {
    match label {
        Label::Value(LabelValue::Str(name)) => Some(BTreeSet::from([name.clone()])),
        Label::Union(members) => {
            let mut all = BTreeSet::new();
            for member in members {
                all.extend(classes_in(member)?);
            }
            Some(all)
        }
        _ => None,
    }
}

/// Whether two shapes are of one kind, as far as their outside says.
fn meet(a: &Shape, b: &Shape) -> bool {
    let (a, b) = (kinds_of(a), kinds_of(b));
    a.is_empty() || b.is_empty() || a == b
}

/// The class of `Circle { … }`; `{ _class = "Circle" }` written by hand is
/// an object without a type.
fn built_class(expr: &Expr) -> Option<&str> {
    let Expr::Object(fields) = expr else {
        return None;
    };
    let class = literal_class(expr)?;
    let stated = fields.labels.first().is_some_and(|(at, label)| {
        *at == 0 && matches!(label, Label::Value(LabelValue::Str(name)) if name == class)
    });
    stated.then_some(class)
}

fn literal_class(expr: &Expr) -> Option<&str> {
    let Expr::Object(fields) = expr else {
        return None;
    };
    fields.iter().find_map(|(key, value)| match (key, value) {
        (FieldKey::Literal(name), Expr::Str(class)) if name == "_class" => Some(class.as_str()),
        _ => None,
    })
}

/// A label that was written: what on, and where.
#[derive(Debug, Clone)]
struct Said {
    on: std::rc::Rc<str>,
    at: Option<Span>,
}

struct Infer<'a> {
    /// The program's `type`s (ticket 123).
    defs: &'a Types,
    /// The variable each `type` name stands for in the label being read, so
    /// a type that contains itself (`Element`) is one variable, not an
    /// endless one.
    type_vars: HashMap<String, Var>,
    parent: Vec<Var>,
    shapes: Vec<Shape>,
    /// The label a variable's kind comes from, when one said it. It is what
    /// the kind stays, whatever is given to it later.
    labelled: Vec<Option<Said>>,
    /// The fields an open label (`…`) was given and does not name: any value
    /// may be there, so two that differ are no conflict, and nothing more is
    /// known of the field.
    loose: Vec<bool>,
    /// Only ever `null` so far, or holding nothing yet (the elements of
    /// `[]`): that decides nothing.
    null: Vec<bool>,
    /// The objects an open label describes.
    open: Vec<bool>,
    /// Set while the elements of one list literal meet: a list written with
    /// a text and an element in it is born of several types, which is no
    /// value changing type — its elements are `Shape::Mixed`.
    mixed: bool,
    /// What each of this file's handlers receives: the particles emitted to
    /// it flow in here. A class name groups nothing by itself — two
    /// `Result { … }` literals that never meet are two values.
    inputs: HashMap<String, Var>,
    /// What each handler answers: its `return`s flow in here, and `get`
    /// reads it out.
    results: HashMap<String, Var>,
    /// The classes this file has a handler for.
    local: std::collections::HashSet<String>,
    scopes: Vec<HashMap<String, Var>>,
    /// What the handler being looked at answers, all its `return`s joined,
    /// and where the last of them is.
    answer: Option<Var>,
    answered: Option<Span>,
    /// Answers nothing was known of when their `return` was read.
    unanswered: Vec<(String, Var)>,
    /// New values made of others (`a + b`): the variable, and one it has
    /// fields of. The layouts of the one are likely those of the other.
    derived: Vec<(Var, Var)>,
    /// The name being assigned to, and whether a part of it is.
    growing: Option<String>,
    growing_part: bool,
    /// Set while `x._class = …` is looked at.
    sets_class: bool,
    /// The statement being looked at, for the warning's location.
    span: Option<Span>,
    handler: Option<String>,
    origin: Option<&'a Origin>,
    warnings: &'a mut Vec<Diagnostic>,
    suggestions: &'a mut Vec<Suggestion>,
    layouts: &'a mut Layouts,
    /// Every object literal whose keys are all written down: its variable and
    /// its keys in order — the shapes the program builds.
    literal_shapes: Vec<(Var, Vec<String>)>,
    /// Every `.field` read: its address, the object's variable, the field.
    field_sites: Vec<(usize, Var, String)>,
    /// Every named step of a part write: (address, step), object, field.
    part_sites: Vec<((usize, usize), Var, String)>,
    /// Every `.field` and `[index]` read: its address and what it reads.
    read_sites: Vec<(usize, Var)>,
    /// How many handlers have been walked, the one being walked included.
    handlers: usize,
    /// Every name given, when `Layouts::names` is asked for.
    names: Vec<(Option<usize>, String, Var)>,
}

impl Infer<'_> {
    fn fresh(&mut self, shape: Shape) -> Var {
        let var = self.parent.len();
        self.parent.push(var);
        self.shapes.push(shape);
        self.labelled.push(None);
        self.loose.push(false);
        self.null.push(false);
        self.open.push(false);
        var
    }

    fn root(&mut self, var: Var) -> Var {
        let mut at = var;
        while self.parent[at] != at {
            self.parent[at] = self.parent[self.parent[at]];
            at = self.parent[at];
        }
        at
    }

    fn shape(&mut self, var: Var) -> Shape {
        let root = self.root(var);
        self.shapes[root].clone()
    }

    /// Of no type yet, because it holds nothing.
    fn nothing(&mut self) -> Var {
        let var = self.fresh(Shape::Unknown);
        self.null[var] = true;
        var
    }

    fn scalar(&mut self, kind: ValueKind) -> Var {
        self.fresh(Shape::Scalar(kind))
    }

    /// Makes `a` and `b` one kind. `what` names the thing whose kind is
    /// being fixed, for the warning: `'count'`, `field 'pos.x'`.
    fn unify(&mut self, a: Var, b: Var, what: &str) {
        let (ra, rb) = (self.root(a), self.root(b));
        if ra == rb {
            return;
        }
        let (sa, sb) = (self.shapes[ra].clone(), self.shapes[rb].clone());
        // `b` is folded into `a`; the merged shape is written to `a`.
        self.parent[rb] = ra;
        let (label_a, label_b) = (self.labelled[ra].clone(), self.labelled[rb].clone());
        self.labelled[ra] = label_a.clone().or(label_b.clone());
        // Where values of several types may stand side by side (a list written
        // with them, a handler's answers), one not known yet may turn out to
        // be another than its neighbour.
        let unlike = self.mixed
            && matches!(sa, Shape::Unknown) != matches!(sb, Shape::Unknown)
            && !(self.null[ra] || self.null[rb]);
        self.null[ra] = self.null[ra] && self.null[rb];
        let loose = self.loose[ra] || self.loose[rb] || unlike;
        self.loose[ra] = loose;
        // A label that does not say `_class` (`Object`, `{ x ∈ Number }`) lets
        // the name hold one class and then another.
        for (label, says, given) in [(&label_a, &sa, &sb), (&label_b, &sb, &sa)] {
            if label.is_some() && matches!(says, Shape::Unknown | Shape::Object { .. }) {
                if let (None, Some(class)) = (class_of(says), class_of(given)) {
                    self.loosen(&[class]);
                }
            }
        }
        // What is inside a value that may be another is no more certain.
        if loose {
            let inside: Vec<Var> = [&sa, &sb].into_iter().flat_map(parts_of).collect();
            self.loosen(&inside);
        }
        let (open_a, open_b) = (self.open[ra], self.open[rb]);
        self.open[ra] = open_a || open_b;
        let merged = match (sa, sb) {
            (sa, sb) if loose && !meet(&sa, &sb) => Shape::Any,
            (Shape::Unknown, other) | (other, Shape::Unknown) => other,
            (Shape::Any, _) | (_, Shape::Any) => Shape::Any,
            (Shape::Scalar(x), Shape::Scalar(y)) if x == y => Shape::Scalar(x),
            (Shape::Array(x), Shape::Array(y)) => {
                self.unify(x, y, &format!("an element of {what}"));
                Shape::Array(x)
            }
            (
                Shape::Object {
                    fields: mut fa,
                    map: ma,
                },
                Shape::Object {
                    fields: fb,
                    map: mb,
                },
            ) => {
                if open_b && !open_a {
                    let unnamed: Vec<Var> = fa
                        .iter()
                        .filter(|(name, _)| !fb.contains_key(*name))
                        .map(|(_, var)| *var)
                        .collect();
                    self.loosen(&unnamed);
                }
                for (name, vb) in fb {
                    match fa.get(&name) {
                        Some(&va) => self.unify(va, vb, &field_of(what, &name)),
                        None => {
                            if open_a && !open_b {
                                self.loosen(&[vb]);
                            }
                            fa.insert(name, vb);
                        }
                    }
                }
                let map = match (ma, mb) {
                    (Some(x), Some(y)) => {
                        self.unify(x, y, &format!("a value of {what}"));
                        Some(x)
                    }
                    (x, y) => x.or(y),
                };
                if let Some(values) = map {
                    for var in fa.values().copied().collect::<Vec<_>>() {
                        self.unify(values, var, &format!("a value of {what}"));
                    }
                }
                Shape::Object { fields: fa, map }
            }
            (Shape::Classes(x), Shape::Classes(y)) => {
                let all: BTreeSet<String> = x.union(&y).cloned().collect();
                if self.mixed || loose {
                    Shape::Classes(all)
                } else if label_a.is_some() && !x.is_disjoint(&y) {
                    Shape::Classes(x)
                } else if label_b.is_some() && !x.is_disjoint(&y) {
                    Shape::Classes(y)
                } else if all.len() == x.len() || all.len() == y.len() {
                    // One of several given where one of them is, or the
                    // other way round: which it is only the run can say.
                    Shape::Classes(all)
                } else {
                    self.conflict(what, Shape::Classes(x), Shape::Classes(y), label_a, label_b)
                }
            }
            // A written-out `_class` is a String like any other, and a
            // class's name is one.
            (Shape::Scalar(ValueKind::String), Shape::Classes(_)) => {
                Shape::Scalar(ValueKind::String)
            }
            (Shape::Classes(_), Shape::Scalar(ValueKind::String)) if label_b.is_some() => {
                Shape::Scalar(ValueKind::String)
            }
            // `{ _class = "Circle", … }` where a label wants a Circle: which
            // text it is, the label asks of the value.
            (Shape::Classes(x), Shape::Scalar(ValueKind::String)) if label_a.is_some() => {
                Shape::Classes(x)
            }
            (sa, sb) => {
                let (ka, kb) = (kinds_of(&sa), kinds_of(&sb));
                let joined = {
                    let mut all = ka.clone();
                    for kind in &kb {
                        if !all.contains(kind) {
                            all.push(*kind);
                        }
                    }
                    all
                };
                if self.mixed {
                    Shape::Mixed(joined)
                } else if joined.len() == ka.len() && matches!(sa, Shape::Mixed(_)) {
                    sa
                } else if joined.len() == kb.len() && matches!(sb, Shape::Mixed(_)) {
                    sb
                } else {
                    self.conflict(what, sa, sb, label_a, label_b)
                }
            }
        };
        self.shapes[ra] = merged;
    }

    fn loosen(&mut self, vars: &[Var]) {
        for var in vars {
            let root = self.root(*var);
            self.loose[root] = true;
        }
    }

    /// What is left of a name given two types that do not meet: a label stays
    /// what it says; without one nothing more is known.
    fn conflict(
        &mut self,
        what: &str,
        sa: Shape,
        sb: Shape,
        label_a: Option<Said>,
        label_b: Option<Said>,
    ) -> Shape {
        match (label_a, label_b) {
            (Some(said), _) => {
                self.report(what, &sa, &sb, Some(said));
                sa
            }
            (None, Some(said)) => {
                self.report(what, &sb, &sa, Some(said));
                sb
            }
            (None, None) => {
                self.report(what, &sa, &sb, None);
                Shape::Any
            }
        }
    }

    fn report(&mut self, what: &str, was: &Shape, now: &Shape, said: Option<Said>) {
        let name = |shape: &Shape| match shape {
            Shape::Scalar(kind) => kind.name().to_string(),
            Shape::Array(_) => "Array".to_string(),
            Shape::Object { .. } => "Object".to_string(),
            Shape::Mixed(kinds) => kinds
                .iter()
                .map(|kind| kind.name())
                .collect::<Vec<_>>()
                .join(" ∪ "),
            Shape::Classes(names) => {
                let names: Vec<_> = names.iter().map(|name| format!("\"{name}\"")).collect();
                names.join(" ∪ ")
            }
            Shape::Any | Shape::Unknown => "Any".to_string(),
        };
        // A conflict in `_class` is about the particle it is the class of.
        let particle = particle_of(what).filter(|_| matches!(was, Shape::Classes(_)));
        let several = particle.as_ref().is_some_and(|p| p.contains("element of"));
        let (was, now) = (name(was), name(now));
        let (code, message) =
            match &said {
                None if particle.is_some() && self.sets_class => (
                    "type-change",
                    format!(
                        "{} is {}, and a particle keeps the class it was built with — build the \
                     other one under another name (`other = this + {{ _class = … }}`)",
                        particle.unwrap_or_default(),
                        class_name(&was)
                    ),
                ),
                None if particle.is_some() => (
                    "type-change",
                    format!(
                    "{} is {} and is given {} here — a name keeps the type it starts with; use \
                     another name, or a label (`∈ {}`) for one that holds more than one class",
                    particle.unwrap_or_default(),
                    class_name(&was),
                    class_name(&now),
                    if several { "Array of Particle" } else { "Particle" }
                ),
                ),
                None => (
                    "type-change",
                    format!(
                        "{what} holds {} and is given {} here — a name keeps the type it starts \
                     with (null aside); use another name, or a label where it starts for one \
                     that is several types on purpose (`∈ {}`)",
                        article(&was),
                        article(&now),
                        match what.starts_with("an element of") {
                            true => format!("Array of ({was} ∪ {now})"),
                            false => format!("{was} ∪ {now}"),
                        }
                    ),
                ),
                Some(said) => (
                    "type-mismatch",
                    format!(
                        "{what} is given {} here, and the label on {} says {} — a label holds \
                     wherever its name does; if both are meant, it is `{was} ∪ {now}`",
                        article(&now),
                        said.on,
                        article(&was)
                    ),
                ),
            };
        self.warnings.push(Diagnostic {
            code,
            severity: Severity::Error,
            message,
            handler: self.handler.clone(),
            particle: None,
            target: None,
            field: None,
            expected: Some(was),
            actual: Some(now),
            suggestion: None,
            span: self.span,
            origin: self.origin.cloned(),
            declared_at: said.and_then(|said| said.at).zip(self.origin.cloned()),
            lacking: None,
        });
    }

    fn input(&mut self, class: &str) -> Var {
        if let Some(&var) = self.inputs.get(class) {
            return var;
        }
        let var = self.fresh(Shape::Unknown);
        self.inputs.insert(class.to_string(), var);
        var
    }

    fn result(&mut self, class: &str) -> Var {
        if let Some(&var) = self.results.get(class) {
            return var;
        }
        let var = self.fresh(Shape::Unknown);
        self.results.insert(class.to_string(), var);
        var
    }

    /// The variable for field `name` of `object`, made if it is not there.
    fn field(&mut self, object: Var, name: &str) -> Var {
        let root = self.root(object);
        match self.shapes[root].clone() {
            Shape::Unknown => {
                let field = self.fresh(Shape::Unknown);
                self.shapes[root] = Shape::Object {
                    fields: BTreeMap::from([(name.to_string(), field)]),
                    map: None,
                };
                field
            }
            Shape::Object { mut fields, map } => {
                if let Some(&field) = fields.get(name) {
                    return field;
                }
                // An open label says nothing of a field it does not name: it
                // may be a list here and a text there, by the class.
                if map.is_none() && self.open[root] {
                    return self.fresh(Shape::Any);
                }
                let field = match map {
                    Some(values) => values,
                    None => self.fresh(Shape::Unknown),
                };
                fields.insert(name.to_string(), field);
                self.shapes[root] = Shape::Object { fields, map };
                field
            }
            _ => self.fresh(Shape::Any),
        }
    }

    /// The one variable every value of a map shares; `object` becomes a map.
    fn map_values(&mut self, object: Var, what: &str) -> Var {
        let root = self.root(object);
        match self.shapes[root].clone() {
            Shape::Unknown => {
                let values = self.nothing();
                self.shapes[root] = Shape::Object {
                    fields: BTreeMap::new(),
                    map: Some(values),
                };
                values
            }
            Shape::Object { fields, map } => {
                let values = match map {
                    Some(values) => values,
                    None => self.nothing(),
                };
                self.shapes[root] = Shape::Object {
                    fields: fields.clone(),
                    map: Some(values),
                };
                for var in fields.values() {
                    self.unify(values, *var, &format!("a value of {what}"));
                }
                values
            }
            _ => self.fresh(Shape::Any),
        }
    }

    fn element(&mut self, list: Var) -> Var {
        let root = self.root(list);
        match self.shapes[root].clone() {
            Shape::Unknown => {
                let element = self.fresh(Shape::Unknown);
                self.shapes[root] = Shape::Array(element);
                element
            }
            Shape::Array(element) => element,
            Shape::Scalar(ValueKind::String) => self.scalar(ValueKind::String),
            _ => self.fresh(Shape::Any),
        }
    }

    /// The variable of what `label` admits; `on` names what it is written on.
    fn label(&mut self, label: &Label, on: &str) -> Var {
        let at = self.span;
        self.label_at(label, on, at)
    }

    fn label_at(&mut self, label: &Label, on: &str, at: Option<Span>) -> Var {
        let on = Said { on: on.into(), at };
        // Two names of one type are two values: what one is given says
        // nothing of the other. Inside one label a type that contains
        // itself is one variable.
        self.type_vars.clear();
        self.said(label, &on)
    }

    fn said(&mut self, label: &Label, on: &Said) -> Var {
        let var = self.label_shape(label, on);
        let root = self.root(var);
        self.labelled[root].get_or_insert_with(|| on.clone());
        var
    }

    fn label_shape(&mut self, label: &Label, on: &Said) -> Var {
        match label {
            Label::Named(name) => match name.as_str() {
                "Any" => self.fresh(Shape::Any),
                "Null" => self.fresh(Shape::Unknown),
                "Array" => {
                    let element = self.fresh(Shape::Unknown);
                    self.fresh(Shape::Array(element))
                }
                // `{ … }`: what it has is not said, and one field may be
                // read as a list here and as a text there.
                "Object" => {
                    let var = self.fresh(Shape::Object {
                        fields: BTreeMap::new(),
                        map: None,
                    });
                    self.open[var] = true;
                    var
                }
                other if self.defs.get(other).is_some() => {
                    if let Some(&var) = self.type_vars.get(other) {
                        return var;
                    }
                    let var = self.fresh(Shape::Unknown);
                    self.type_vars.insert(other.to_string(), var);
                    let def = self.defs.get(other).cloned().expect("checked above");
                    let shape = self.said(
                        &def,
                        &Said {
                            on: format!("type \'{other}\'").into(),
                            at: None,
                        },
                    );
                    self.unify(var, shape, &format!("type '{other}'"));
                    var
                }
                other => match ValueKind::parse(other) {
                    Some(kind) => self.scalar(kind),
                    // No type of that name: refused where it is written.
                    None => self.fresh(Shape::Unknown),
                },
            },
            Label::Fields(fields) | Label::Open(fields) => {
                let mut vars = BTreeMap::new();
                for (name, field) in fields {
                    let var = match classes_in(field).filter(|_| name == "_class") {
                        Some(classes) => {
                            let var = self.fresh(Shape::Classes(classes));
                            self.labelled[var] = Some(on.clone());
                            var
                        }
                        None => self.said(field, on),
                    };
                    vars.insert(name.clone(), var);
                }
                let var = self.fresh(Shape::Object {
                    fields: vars,
                    map: None,
                });
                self.open[var] = matches!(label, Label::Open(_));
                var
            }
            Label::ArrayOf(element) => {
                let element = self.said(element, on);
                self.fresh(Shape::Array(element))
            }
            Label::ObjectOf(values) => {
                let values = self.said(values, on);
                self.fresh(Shape::Object {
                    fields: BTreeMap::new(),
                    map: Some(values),
                })
            }
            Label::Value(value) => self.scalar(value.kind()),
            // One type throughout (`"red" ∪ "green"`, two object labels):
            // what its members have between them; several types: `Any`, until
            // a value's type is something the compiler keeps per value.
            Label::Union(members) => match self.defs.kind_of(label) {
                Some(kind) => self.union_of(kind, label, members, on),
                None => {
                    let kinds: Option<Vec<ValueKind>> =
                        members.iter().map(|m| self.defs.kind_of(m)).collect();
                    let shape =
                        kinds.map_or(Shape::Any, |mut kinds| {
                            let mut seen = Vec::new();
                            kinds.retain(|k| {
                                let new = !seen.contains(k) && *k != ValueKind::Null;
                                seen.push(*k);
                                new
                            });
                            match kinds.as_slice() {
                                [only @ (ValueKind::Number
                                | ValueKind::String
                                | ValueKind::Boolean)] => Shape::Scalar(*only),
                                [_] => Shape::Any,
                                _ => Shape::Mixed(kinds),
                            }
                        });
                    self.fresh(shape)
                }
            },
        }
    }

    /// A union whose members are all of one type. Its members stay the types
    /// they are: `Circle ∪ Square` has the fields of both, and a field both
    /// have is what either says it is.
    fn union_of(&mut self, kind: ValueKind, label: &Label, members: &[Label], on: &Said) -> Var {
        let name = label.to_string();
        if let Some(&var) = self.type_vars.get(&name) {
            return var;
        }
        let var = self.fresh(Shape::Unknown);
        self.type_vars.insert(name, var);
        let mut parts = Vec::new();
        let shape = match kind {
            _ if !self.parts_of(members, &mut parts, &mut BTreeSet::new()) => Shape::Any,
            ValueKind::Array => {
                let elements = parts.iter().filter_map(|part| match part {
                    Label::ArrayOf(element) => Some((**element).clone()),
                    _ => None,
                });
                let element = one_of(elements.collect());
                Shape::Array(self.said(&element, on))
            }
            ValueKind::Object => {
                let mut fields: BTreeMap<String, Vec<Label>> = BTreeMap::new();
                for part in &parts {
                    let (Label::Fields(named) | Label::Open(named)) = part else {
                        // A map beside a record: nothing is known of a field.
                        self.shapes[var] = Shape::Any;
                        return var;
                    };
                    self.open[var] |= matches!(part, Label::Open(_));
                    for (name, field) in named {
                        fields.entry(name.clone()).or_default().push(field.clone());
                    }
                }
                let fields = fields
                    .into_iter()
                    .map(|(name, labels)| (name, one_of(labels)))
                    .collect();
                let merged = self.said(&Label::Fields(fields), on);
                self.shape(merged)
            }
            scalar => Shape::Scalar(scalar),
        };
        self.shapes[var] = shape;
        var
    }

    /// The labels a union comes to once its members' names are followed, or
    /// false when one of them says nothing of its parts (`Object`, `Array`).
    fn parts_of(
        &self,
        members: &[Label],
        parts: &mut Vec<Label>,
        seen: &mut BTreeSet<String>,
    ) -> bool {
        members.iter().all(|member| match member {
            Label::Union(members) => self.parts_of(members, parts, seen),
            Label::Named(name) => match self.defs.get(name) {
                Some(_) if !seen.insert(name.clone()) => true,
                Some(def) => self.parts_of(std::slice::from_ref(def), parts, seen),
                None => !matches!(
                    ValueKind::parse(name),
                    Some(ValueKind::Object | ValueKind::Array)
                ),
            },
            _ => {
                parts.push(member.clone());
                true
            }
        })
    }

    /// The label that says what `var` holds, to the last field. A part
    /// nothing in the program decides (only ever null, or never reached) is
    /// `UNKNOWN`, for `write_types` to fill from what the fixtures saw; a
    /// shape that contains itself is `Any` where it repeats.
    fn label_of(&mut self, var: Var, visiting: &mut Vec<Var>) -> Option<Label> {
        let root = self.root(var);
        if visiting.contains(&root) || visiting.len() > 12 {
            return Some(Label::Named("Any".to_string()));
        }
        visiting.push(root);
        let any = || Label::Named(UNKNOWN.to_string());
        let label = match self.shape(root) {
            Shape::Unknown => Some(any()),
            Shape::Any => Some(Label::Named("Any".to_string())),
            Shape::Scalar(kind) => Some(Label::Named(kind.name().to_string())),
            Shape::Classes(_) => Some(Label::Named("String".to_string())),
            Shape::Mixed(kinds) => Some(Label::Union(
                kinds
                    .iter()
                    .map(|kind| Label::Named(kind.name().to_string()))
                    .collect(),
            )),
            Shape::Array(element) => Some(Label::ArrayOf(Box::new(
                self.label_of(element, visiting).unwrap_or_else(any),
            ))),
            Shape::Object {
                map: Some(values), ..
            } => Some(Label::ObjectOf(Box::new(
                self.label_of(values, visiting).unwrap_or_else(any),
            ))),
            Shape::Object { fields, map: None } if fields.contains_key("_class") => {
                Some(Label::Named("Particle".to_string()))
            }
            Shape::Object { fields, map: None } => {
                let mut labelled = Vec::new();
                for (name, field) in fields {
                    let label = self.label_of(field, visiting).unwrap_or_else(any);
                    labelled.push((name, label));
                }
                Some(Label::Fields(labelled))
            }
        };
        visiting.pop();
        label
    }

    fn lookup(&self, name: &str) -> Option<Var> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).copied())
    }

    fn bind(&mut self, name: &str, var: Var) {
        if self.layouts.names.is_some() {
            let handler = self.handler.is_some().then(|| self.handlers - 1);
            self.names.push((handler, name.to_string(), var));
        }
        self.scopes
            .last_mut()
            .expect("a scope")
            .insert(name.to_string(), var);
    }

    /// `name` takes `value`: the binding's kind if it has one, its first
    /// otherwise.
    fn assign(&mut self, name: &str, value: Var) {
        match self.lookup(name) {
            Some(var) => self.unify(var, value, &format!("'{name}'")),
            None => self.bind(name, value),
        }
    }

    fn handler(&mut self, class_name: &str, fields: &[Field], body: &[Stmt]) {
        self.handler = Some(class_name.to_string());
        self.handlers += 1;
        let class = self.input(class_name);
        self.scopes.push(HashMap::new());
        for field in fields {
            let var = self.field(class, &field.field);
            if let Some(label) = &field.annotation {
                let labelled = self.label_at(label, &field_label(field), field.span);
                self.unify(var, labelled, &format!("field '{}'", field.field));
            }
            self.bind(&field.name, var);
        }
        self.statements(body);
        self.scopes.pop();
        self.answered_all(class_name);
        self.handler = None;
    }

    /// Everything `handler` answers is what a `get` of it reads.
    fn answered_all(&mut self, handler: &str) {
        if let Some(answer) = self.answer.take() {
            let result = self.result(handler);
            self.span = self.answered;
            self.unify(result, answer, &format!("what {handler} answers"));
        }
    }

    /// `handler` answers with `value`, among others: a handler is no name
    /// given one answer and then another, it is one thing that answers with
    /// any of them. The classes were gathered before (`answered_classes`), so
    /// what one handler hands on never becomes what the other answers.
    fn answers(&mut self, handler: &str, value: Var) {
        let given = match self.shape(value) {
            Shape::Object { mut fields, map } => {
                fields.remove("_class");
                let given = self.fresh(Shape::Object { fields, map });
                self.derived.push((given, value));
                given
            }
            // Asked again once the whole file has been read.
            Shape::Unknown => {
                self.unanswered.push((handler.to_string(), value));
                return;
            }
            // No particle: said by the check of the `return` itself.
            _ => return,
        };
        let answer = *self.answer.get_or_insert(given);
        let mixed = std::mem::replace(&mut self.mixed, true);
        self.unify(answer, given, &format!("what {handler} answers"));
        self.mixed = mixed;
        self.answered = self.span;
    }

    fn statements(&mut self, statements: &[Stmt]) {
        for statement in statements {
            self.statement(statement);
        }
    }

    fn statement(&mut self, statement: &Stmt) {
        // A statement with no span of its own (an `assert`) is not said to
        // be where the one before it was.
        self.span = None;
        match statement {
            Stmt::Assign {
                name,
                annotation,
                value,
                span,
            } => {
                self.span = *span;
                self.growing = Some(name.clone());
                let value = self.expr(value);
                self.growing = None;
                if let Some(label) = annotation {
                    let labelled = self.label(label, &format!("'{name}'"));
                    self.unify(labelled, value, &format!("'{name}'"));
                    self.assign(name, labelled);
                } else {
                    self.assign(name, value);
                }
            }
            Stmt::Assert(expr) => {
                self.expr(expr);
            }
            Stmt::If { condition, body } => {
                self.expr(condition);
                self.scopes.push(HashMap::new());
                self.statements(body);
                self.scopes.pop();
            }
            Stmt::Loop { over, body } => {
                self.scopes.push(HashMap::new());
                if let Some(over) = over {
                    self.loop_over(over);
                }
                self.statements(body);
                self.scopes.pop();
            }
            Stmt::Emit {
                particle,
                target,
                result,
                span,
            } => {
                self.span = *span;
                let sent = self.expr(particle);
                let local = match target {
                    EmitTarget::This => literal_class(particle)
                        .filter(|class| self.local.contains(*class))
                        .map(str::to_string),
                    _ => None,
                };
                let answer = match (&local, target) {
                    (Some(class), _) => {
                        let input = self.input(class);
                        self.unify(input, sent, &format!("a {class} sent"));
                        self.result(class)
                    }
                    (None, EmitTarget::This | EmitTarget::Base) => self.fresh(Shape::Unknown),
                    (None, EmitTarget::Core | EmitTarget::Module(_)) => self.fresh(Shape::Any),
                };
                match result {
                    Some(EmitResult::Whole(name)) => self.assign(name, answer),
                    Some(EmitResult::Fields(fields)) => {
                        for field in fields {
                            let var = self.field(answer, &field.field);
                            if let Some(label) = &field.annotation {
                                let labelled =
                                    self.label_at(label, &field_label(field), field.span);
                                self.unify(var, labelled, &format!("field '{}'", field.field));
                            }
                            self.assign(&field.name, var);
                        }
                    }
                    None | Some(EmitResult::Unwanted) => {}
                }
            }
            Stmt::Return { value, span } => {
                self.span = *span;
                let value = self.expr(value);
                if let Some(handler) = self.handler.clone() {
                    self.answers(&handler, value);
                }
            }
            Stmt::Import { body, origin, .. } => check_file_into(
                body,
                Some(origin),
                self.warnings,
                self.suggestions,
                self.layouts,
                self.defs,
            ),
            Stmt::Link { alias, .. } => {
                if let Some(alias) = alias {
                    let any = self.fresh(Shape::Any);
                    self.bind(alias, any);
                }
            }
            Stmt::ImportNative { alias, .. } | Stmt::LinkRuntime { alias, .. } => {
                let any = self.fresh(Shape::Any);
                self.bind(alias, any);
            }
            Stmt::Unlink(expr) => {
                self.expr(expr);
            }
            Stmt::HandlerDef { .. } | Stmt::Continue | Stmt::Break | Stmt::TypeDef { .. } => {}
        }
    }

    fn loop_over(&mut self, over: &LoopOver) {
        let iterable = self.expr(&over.iterable);
        let (key, value) = match self.shape(iterable) {
            Shape::Array(element) => (self.scalar(ValueKind::Number), element),
            Shape::Object {
                map: Some(values), ..
            } => (self.scalar(ValueKind::String), values),
            // A record's fields are of many kinds; walking them is dynamic.
            Shape::Object { .. } => (self.scalar(ValueKind::String), self.fresh(Shape::Any)),
            _ => (self.fresh(Shape::Unknown), self.fresh(Shape::Unknown)),
        };
        if let Some(name) = &over.key {
            self.bind(name, key);
        }
        self.bind(&over.value, value);
    }

    fn expr(&mut self, expr: &Expr) -> Var {
        match expr {
            Expr::Number(_) | Expr::LengthOf(_) => {
                if let Expr::LengthOf(inner) = expr {
                    self.expr(inner);
                }
                self.scalar(ValueKind::Number)
            }
            Expr::Str(_) => self.scalar(ValueKind::String),
            Expr::Interpolated(parts) => {
                for part in parts {
                    self.expr(part);
                }
                self.scalar(ValueKind::String)
            }
            Expr::Bool(_) => self.scalar(ValueKind::Boolean),
            Expr::Null => self.nothing(),
            Expr::Ident(name) => match self.lookup(name) {
                Some(var) => {
                    self.read_sites.push((expr as *const Expr as usize, var));
                    var
                }
                None => self.fresh(Shape::Any),
            },
            Expr::Array(items) => {
                let element = self.nothing();
                let items: Vec<Var> = items.iter().map(|item| self.expr(item)).collect();
                let mixed = std::mem::replace(&mut self.mixed, true);
                for item in items {
                    self.unify(element, item, "an element of a list");
                }
                self.mixed = mixed;
                self.fresh(Shape::Array(element))
            }
            Expr::Object(fields) => self.object(fields),
            Expr::Field(object, name) => {
                let object = self.expr(object);
                self.field_sites
                    .push((expr as *const Expr as usize, object, name.clone()));
                let read = self.field(object, name);
                self.read_sites.push((expr as *const Expr as usize, read));
                read
            }
            Expr::Index(container, index) => {
                let read = self.index(container, index);
                self.read_sites.push((expr as *const Expr as usize, read));
                read
            }
            Expr::Slice { value, from, to } => {
                self.expr(from);
                self.expr(to);
                self.expr(value)
            }
            Expr::SetAt { .. } => self.set_at(expr),
            Expr::Unary(UnOp::Neg, inner) => {
                self.expr(inner);
                self.scalar(ValueKind::Number)
            }
            Expr::Unary(UnOp::Not, inner) | Expr::Is(inner, _) => {
                self.expr(inner);
                self.scalar(ValueKind::Boolean)
            }
            Expr::Binary(left, op, right) => self.binary(left, *op, right),
            Expr::Labelled(value, _) => self.expr(value),
        }
    }

    fn index(&mut self, container_expr: &Expr, index: &Expr) -> Var {
        let container = self.expr(container_expr);
        self.expr(index);
        match (self.shape(container), index) {
            (Shape::Array(element), _) => element,
            (Shape::Scalar(ValueKind::String), _) => self.scalar(ValueKind::String),
            (
                Shape::Object {
                    map: Some(values), ..
                },
                _,
            ) => values,
            (Shape::Object { .. } | Shape::Unknown, Expr::Str(name)) => self.field(container, name),
            // A text is indexed by number too (`s[0]`), so an index alone does
            // not make an unknown value a list.
            (Shape::Unknown, _) => self.fresh(Shape::Any),
            _ => self.fresh(Shape::Any),
        }
    }

    fn set_at(&mut self, expr: &Expr) -> Var {
        let Expr::SetAt { base, path, value } = expr else {
            unreachable!("set_at is given a SetAt");
        };
        let base = self.expr(base);
        let mut at = base;
        let mut spelled = String::new();
        for (step, key) in path.iter().enumerate() {
            let key_var = self.expr(key);
            at = match key {
                Expr::Str(name) => {
                    spelled.push('.');
                    spelled.push_str(name);
                    self.part_sites
                        .push(((expr as *const Expr as usize, step), at, name.clone()));
                    self.field(at, name)
                }
                _ => match self.shape(key_var) {
                    Shape::Scalar(ValueKind::Number) => {
                        spelled.push_str("[…]");
                        self.element(at)
                    }
                    _ => {
                        spelled.push_str("[…]");
                        self.map_values(at, "an object")
                    }
                },
            };
        }
        let value = match (path.last(), &**value) {
            // The class it already has may be written again.
            (Some(Expr::Str(field)), Expr::Str(class)) if field == "_class" => {
                match self.shape(at) {
                    Shape::Classes(_) => {
                        self.fresh(Shape::Classes(BTreeSet::from([class.clone()])))
                    }
                    _ => self.scalar(ValueKind::String),
                }
            }
            _ => {
                let part = std::mem::replace(&mut self.growing_part, true);
                let value = self.expr(value);
                self.growing_part = part;
                value
            }
        };
        let what = match base_name(expr) {
            Some(name) => format!("'{name}{spelled}'"),
            None => format!("'{spelled}'"),
        };
        self.sets_class = matches!(path.last(), Some(Expr::Str(name)) if name == "_class");
        self.unify(at, value, &what);
        self.sets_class = false;
        base
    }

    fn object(&mut self, fields: &ObjectLiteral) -> Var {
        let mut known = BTreeMap::new();
        let mut map = None;
        let order: Option<Vec<String>> = fields
            .iter()
            .map(|(key, _)| match key {
                FieldKey::Literal(name) => Some(name.clone()),
                FieldKey::Computed(_) => None,
            })
            .collect();
        for (at, (key, value)) in fields.iter().enumerate() {
            let mut value = self.expr(value);
            if let Some((_, label)) = fields.labels.iter().find(|(on, _)| *on == at) {
                let what = match key.as_literal() {
                    Some(name) => format!("field '{name}'"),
                    None => "a value of an object".to_string(),
                };
                let class = classes_in(label)
                    .filter(|_| at == 0 && matches!(key.as_literal(), Some("_class")));
                if let Some(class) = class {
                    // `Circle { … }`: its class, and no label anybody wrote.
                    value = self.fresh(Shape::Classes(class));
                } else {
                    let labelled = self.label(label, &what);
                    self.unify(labelled, value, &what);
                    value = labelled;
                }
            }
            match key {
                FieldKey::Literal(name) => {
                    known.insert(name.clone(), value);
                }
                FieldKey::Computed(name) => {
                    self.expr(name);
                    let values = *map.get_or_insert_with(|| self.nothing());
                    // Written together, its values are born of whatever
                    // they hold — as a list written with several types is.
                    let mixed = std::mem::replace(&mut self.mixed, true);
                    self.unify(values, value, "a value of an object");
                    self.mixed = mixed;
                }
            }
        }
        let var = self.fresh(Shape::Object { fields: known, map });
        if let Some(order) = order.filter(|order| !order.is_empty()) {
            self.literal_shapes.push((var, order));
        }
        var
    }

    fn binary(&mut self, left: &Expr, op: BinOp, right: &Expr) -> Var {
        let l = self.expr(left);
        let r = self.expr(right);
        // A list written right here and joined (`[name] + controls`, `[1] +
        // true`, `"x" + [1, 2]`) is a new list, born of whatever both sides
        // hold — as a list written with several types is. `xs + [x]` is
        // `xs` growing, and keeps its type.
        let written = matches!(left, Expr::Array(_))
            || (matches!(right, Expr::Array(_)) && !matches!(self.shape(l), Shape::Array(_)));
        let mixed = self.mixed;
        self.mixed = mixed || written;
        if op == BinOp::Add && !self.grows(left, right) {
            if let Some(sum) = self.sum(l, r) {
                self.mixed = mixed;
                return sum;
            }
        }
        let var = self.binary_of(left, op, right, l, r);
        self.mixed = mixed;
        var
    }

    /// Whether `left + right` is given back to one of the two, as in `xs = xs +
    /// [x]`: that is `xs` growing, and it keeps its type.
    fn grows(&self, left: &Expr, right: &Expr) -> bool {
        fn names(expr: &Expr, name: &str) -> bool {
            match expr {
                Expr::Ident(ident) => ident == name,
                Expr::Binary(left, BinOp::Add, right) => names(left, name) || names(right, name),
                _ => false,
            }
        }
        self.growing_part
            || self
                .growing
                .as_ref()
                .is_some_and(|name| names(left, name) || names(right, name))
    }

    /// A list or an object made of two values: a new one, that gives neither
    /// of them anything. `None` where the two are not known to make one.
    fn sum(&mut self, l: Var, r: Var) -> Option<Var> {
        match (self.shape(l), self.shape(r)) {
            (Shape::Array(a), Shape::Array(b)) => Some(self.list_of(a, b)),
            (Shape::Array(element), other) if !matches!(other, Shape::Unknown) => {
                Some(self.list_of(element, r))
            }
            (other, Shape::Array(element)) if !matches!(other, Shape::Unknown) => {
                Some(self.list_of(element, l))
            }
            (
                Shape::Object {
                    mut fields,
                    map: None,
                },
                Shape::Object {
                    fields: added,
                    map: None,
                },
            ) => {
                fields.extend(added);
                let sum = self.fresh(Shape::Object { fields, map: None });
                self.derived.extend([(sum, l), (sum, r)]);
                Some(sum)
            }
            _ => None,
        }
    }

    /// Another variable of the same type, that what the first is given later
    /// says nothing of.
    fn copy(&mut self, var: Var) -> Var {
        let root = self.root(var);
        let copy = self.fresh(self.shapes[root].clone());
        self.null[copy] = self.null[root];
        copy
    }

    fn list_of(&mut self, a: Var, b: Var) -> Var {
        let (element, other) = (self.copy(a), self.copy(b));
        self.derived.extend([(element, a), (element, b)]);
        let mixed = std::mem::replace(&mut self.mixed, true);
        self.unify(element, other, "an element of a list");
        self.mixed = mixed;
        self.fresh(Shape::Array(element))
    }

    fn binary_of(&mut self, left: &Expr, op: BinOp, right: &Expr, l: Var, r: Var) -> Var {
        match op {
            BinOp::Add => match (self.shape(l), self.shape(r)) {
                // `xs + ys` joins; `xs + x` appends; `x + xs` prepends. A side
                // not known yet next to a list is taken to be a list when it
                // is on the left (`stones += [ … ]`), and left alone on the
                // right, where it could be either.
                (Shape::Array(_), Shape::Array(_)) | (Shape::Unknown, Shape::Array(_)) => {
                    self.unify(l, r, &list_named(left));
                    l
                }
                (Shape::Array(_), Shape::Unknown) => l,
                (Shape::Array(element), _) => {
                    self.unify(element, r, &list_named(left));
                    l
                }
                (_, Shape::Array(element)) => {
                    self.unify(element, l, &list_named(right));
                    r
                }
                // A text and anything but a list is a text, as the
                // interpreter adds them; a list with a text appends it
                // (above).
                (Shape::Scalar(ValueKind::String), _) | (_, Shape::Scalar(ValueKind::String)) => {
                    self.scalar(ValueKind::String)
                }
                (
                    Shape::Object { fields, map },
                    Shape::Object {
                        fields: added,
                        map: more,
                    },
                ) if fields.contains_key("_class") && added.contains_key("_class") => {
                    // Another particle made of this one: its class is what
                    // is on the right, and `left` keeps its own.
                    let what = match left {
                        Expr::Ident(name) => format!("'{name}'"),
                        _ => "an object".to_string(),
                    };
                    let class = added["_class"];
                    let without = |mut fields: BTreeMap<String, Var>| {
                        fields.remove("_class");
                        fields
                    };
                    let kept = self.fresh(Shape::Object {
                        fields: without(fields),
                        map,
                    });
                    let added = self.fresh(Shape::Object {
                        fields: without(added),
                        map: more,
                    });
                    self.unify(kept, added, &what);
                    let root = self.root(kept);
                    if let Shape::Object { fields, .. } = &mut self.shapes[root] {
                        fields.insert("_class".to_string(), class);
                    }
                    kept
                }
                (Shape::Object { .. }, Shape::Object { .. }) => {
                    let what = match left {
                        Expr::Ident(name) => format!("'{name}'"),
                        _ => "an object".to_string(),
                    };
                    self.unify(l, r, &what);
                    l
                }
                (Shape::Scalar(ValueKind::Number), Shape::Scalar(ValueKind::Number)) => {
                    self.scalar(ValueKind::Number)
                }
                _ => self.fresh(Shape::Unknown),
            },
            BinOp::Sub | BinOp::Mul | BinOp::Div => self.scalar(ValueKind::Number),
            BinOp::Eq
            | BinOp::Ne
            | BinOp::Lt
            | BinOp::Gt
            | BinOp::Le
            | BinOp::Ge
            | BinOp::And
            | BinOp::Or => self.scalar(ValueKind::Boolean),
        }
    }
}

fn field_label(field: &Field) -> String {
    format!("field '{}'", field.field)
}

/// What a `_class` is the class of, from the name `field_of` gave it.
fn particle_of(what: &str) -> Option<String> {
    if let Some(inner) = what.strip_suffix("._class'") {
        return Some(format!("{inner}'"));
    }
    what.strip_prefix("field '_class' of ").map(str::to_string)
}

/// `"Circle"` as a type is said: a Circle.
fn class_name(shape: &str) -> String {
    if !shape.starts_with('"') {
        return article(shape);
    }
    let names = shape.replace('"', "");
    match names.chars().next() {
        _ if names.contains('∪') => names,
        Some('A' | 'E' | 'I' | 'O' | 'U') => format!("an {names}"),
        _ => format!("a {names}"),
    }
}

fn field_of(what: &str, name: &str) -> String {
    match what.strip_prefix('\'').and_then(|w| w.strip_suffix('\'')) {
        Some(inner) => format!("'{inner}.{name}'"),
        None => format!("field '{name}' of {what}"),
    }
}

fn list_named(list: &Expr) -> String {
    match list {
        Expr::Ident(name) => format!("an element of '{name}'"),
        _ => "an element of a list".to_string(),
    }
}

fn base_name(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::SetAt { base, .. } => match &**base {
            Expr::Ident(name) => Some(name),
            _ => None,
        },
        _ => None,
    }
}

fn article(kind: &str) -> String {
    match kind {
        _ if kind.contains('∪') => kind.to_string(),
        "Array" | "Object" | "Any" => format!("an {kind}"),
        _ => format!("a {kind}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lexer, parser};

    fn warnings(source: &str) -> Vec<String> {
        let lexed = lexer::tokenize(source).expect("tokenize");
        let program = parser::parse(&lexed).expect("parse");
        kind_warnings(&program)
            .into_iter()
            .map(|d| d.message)
            .collect()
    }

    #[test]
    fn a_variable_keeps_its_first_kind() {
        let found = warnings("count = 1\ncount = 2\ncount = \"three\"\n");
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].starts_with("'count' holds a Number and is given a String"));
    }

    #[test]
    fn a_list_born_mixed_holds_its_types() {
        assert!(warnings("x = [1, \"two\"]\nx += [3]\nx += [\"four\"]\n").is_empty());
        let late = warnings("x = [1, \"two\"]\nx += [true]\n");
        assert_eq!(late.len(), 1, "{late:?}");
        assert!(late[0].contains("Number ∪ String"), "{late:?}");
    }

    #[test]
    fn an_empty_list_takes_its_type_from_what_joins_it() {
        assert!(warnings("x = []\nx += [1]\nx += [2]\n").is_empty());
        assert_eq!(warnings("x = []\nx += [1]\nx += [\"two\"]\n").len(), 1);
        assert!(
            warnings("x ∈ Array of (Number ∪ String) = []\nx += [1]\nx += [\"two\"]\n").is_empty()
        );
    }

    #[test]
    fn a_text_added_to_a_list_is_an_element() {
        assert!(warnings("wrong = []\nwrong += \"bad key\"\nwrong += \"bad value\"\n").is_empty());
        assert!(warnings("names = [\"a\"]\nnames = \"b\" + names\n").is_empty());
    }

    #[test]
    fn a_list_written_and_joined_is_born_mixed() {
        assert!(warnings("x = [1] + true\ny = \"a\" + [1, 2]\n").is_empty());
        assert_eq!(warnings("xs = [1]\nxs += true\n").len(), 1);
    }

    #[test]
    fn null_is_not_a_kind() {
        assert!(warnings("id = null\nid = 5\nid = null\nname = \"\"\n").is_empty());
    }

    #[test]
    fn a_field_keeps_its_first_kind_however_it_is_written() {
        let found = warnings(
            "person = { name = \"Ali\" }\nperson.age = 24\nperson = person + { age = 25 }\nperson.age = \"old\"\n",
        );
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].starts_with("'person.age' holds a Number and is given a String"));
    }

    #[test]
    fn values_that_meet_share_kinds() {
        let found =
            warnings("a = { x = 1 }\nb = a\nb.x = \"one\"\nxs = [{ y = 1 }]\nxs += { y = true }\n");
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].contains("'b.x'"), "{}", found[0]);
        assert!(found[1].contains("an element of 'xs'"), "{}", found[1]);
    }

    #[test]
    fn a_list_written_with_mixed_kinds_is_born_that_way() {
        // A text and an element side by side is what a UI tree is; until
        // ticket 123 gives it a union, its elements are `Any`.
        assert!(warnings(
            "page = { tag = \"p\", children = [\"Hi \", { tag = \"b\", children = [\"you\"] }] }\n"
        )
        .is_empty());
        // A list that was one kind still keeps it.
        let found = warnings("xs = [1, 2]\nxs += [\"three\"]\n");
        assert_eq!(found.len(), 1, "{found:?}");
    }

    #[test]
    fn a_text_is_indexed_by_number_too() {
        assert!(warnings(
            "S { s ∈ String } =>\n    t = s\n    if t[0] = \"T\", t = \"Add time\"\n    return Ok {}\n"
        )
        .is_empty());
    }

    #[test]
    fn a_label_speaks_before_the_bodies_that_send_to_it() {
        assert!(warnings(
            "A =>\n    emit Read { fallback = {} } to this\n    emit Read { fallback = [] } to this\n    return Ok {}\n\nRead { fallback ∈ Any } =>\n    return Ok {}\n"
        )
        .is_empty());
    }

    #[test]
    fn a_list_of_objects_may_differ_in_which_fields_they_have() {
        assert!(
            warnings("xs = [{ x = 1 }, { x = 2, z = \"a\" }]\nxs += { z = \"b\" }\n").is_empty()
        );
    }

    #[test]
    fn what_is_sent_to_one_handler_is_one_record() {
        let found = warnings(
            "Show { x } =>\n    return Ack {}\n\nemit Show { x = 1 } to this\nemit Show { x = \"far\" } to this\n",
        );
        assert_eq!(found.len(), 1, "{found:?}");
        // Literals of one class that never meet are two values.
        assert!(warnings("a = Store { value = [1] }\nb = Store { value = \"s\" }\n").is_empty());
    }

    #[test]
    fn what_a_handler_receives_follows_its_emits() {
        let found = warnings(
            "Move { fish, by } =>\n    fish.x = fish.x + by\n    return Moved { fish = fish }\n\nemit Move { fish = { x = 1 }, by = 1 } to this\nemit Move { fish = { x = \"left\" }, by = 1 } to this\n",
        );
        assert_eq!(found.len(), 1, "{found:?}");
        // A label says it instead of the first value.
        let found = warnings(
            "Move { fish ∈ { x ∈ Number } } =>\n    return Moved {}\n\nemit Move { fish = { x = \"left\" } } to this\n",
        );
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].contains("the label on field 'fish' says a Number"),
            "{found:?}"
        );
    }

    #[test]
    fn what_a_handler_answers_is_what_get_reads() {
        let found = warnings(
            "Count {} =>\n    return Counted { value = 3 }\n\nemit Count {} to this get c\nn = c.value\nn = \"many\"\n",
        );
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("Count answers"), "{}", found[0]);
    }

    #[test]
    fn a_computed_name_makes_a_map() {
        let found = warnings(
            "counts = {}\nname = \"a\"\ncounts[name] = 1\ncounts = counts + { \"$name\" = 2 }\ncounts.b = \"x\"\n",
        );
        assert_eq!(found.len(), 1, "{found:?}");
    }

    #[test]
    fn any_is_never_reported() {
        assert!(warnings("reading ∈ Any = true\nreading = 5\nreading = \"on\"\n").is_empty());
    }

    #[test]
    fn a_module_answer_is_not_guessed_at() {
        assert!(warnings(
            "emit Read { key = \"a\" } to core get r\nemit Read { key = \"b\" } to core get r\nx = r.value\nx = 5\nx = \"s\"\n"
        )
        .is_empty());
    }

    #[test]
    fn every_name_is_given_with_what_it_holds() {
        let source = "n = 1\nxs = []\nGo { p, by ∈ Number as step } =>\n    q = { a = p, b = \"t\" }\n    xs = xs + [step]\n";
        let program = crate::parser::parse(&crate::lexer::tokenize(source).unwrap()).unwrap();
        let names: Vec<_> = name_kinds(&program, &Types::of(&program))
            .into_iter()
            .map(|kind| (kind.handler, kind.name, kind.label.spelling()))
            .collect();
        let given =
            |handler, name: &str, label: &str| (handler, name.to_string(), label.to_string());
        assert_eq!(
            names,
            [
                given(None, "n", "Number"),
                given(None, "xs", "Array of Number"),
                given(Some(0), "p", "_"),
                given(Some(0), "step", "Number"),
                given(Some(0), "q", "{ a ∈ _, b ∈ String }"),
            ]
        );
    }

    #[test]
    fn separate_blocks_bind_separate_names() {
        assert!(warnings("if true\n    t = 1\nif true\n    t = \"x\"\n").is_empty());
    }
}
