// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! Which variables only ever hold a number, or only ever a boolean.
//! Such a variable needs no `CodeValue` slot: codegen keeps it in a
//! plain `double` (or flag) on the stack, which LLVM puts in a register, and
//! boxes it only where it leaves — into a list, an object, an emit.
//!
//! The rule is about operators, not declarations: `-`, `*`, `/` and unary
//! `-` can only answer a number (or fail), `+` a number when both sides are
//! numbers, and the comparisons, `=`, `≠`, `and`, `or`, `not` and `∈` only a
//! boolean. A variable is a number when every assignment to it is one of
//! those — worked out together, so `i = i + 1` keeps `i` a number. That is
//! sound by execution order: the first assignment to run reads only
//! variables that already hold values, and each of those that is classed a
//! number holds one.
//!
//! The answer is by *name*, per function — the top level of a program (with
//! everything it links, which runs in the same function) or one handler.
//! Two bindings of one name in one function are classed together, which can
//! only ever leave one boxed that need not be. A name is left out entirely
//! when something other than an assignment binds it (a loop variable, a
//! handler field that no label makes a number, a `get`, a link), and where it could be the same binding
//! as one in another function: a top-level name any handler mentions, and a
//! handler's name that is also a top-level one.

use std::collections::{HashMap, HashSet};

use crate::ast::{
    BinOp, EmitResult, EmitTarget, Expr, FieldKey, Label, LoopOver, Program, Stmt, UnOp, ValueKind,
};
use crate::types::Types;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Number,
    Boolean,
}

/// The classed variables: the top level's, and each handler's by class.
#[derive(Default)]
pub(crate) struct Kinds {
    pub top: HashMap<String, Kind>,
    pub handlers: HashMap<String, HashMap<String, Kind>>,
    /// Names bound only by `send … get name` and read only as `name.field`
    /// (never `_class`, never whole, never assigned): an answer the
    /// compiled program may keep as its fields rather than as an object
    /// (codegen.rs's `gen_direct_emit`). The top level's, then each
    /// handler's.
    pub answers_top: HashSet<String>,
    pub answers: HashMap<String, HashSet<String>>,
}

pub(crate) fn of_program(program: &Program) -> Kinds {
    of_program_reading(program, &HashSet::new())
}

/// Like `of_program`, also counting on what the program puts in its lists
/// and fields: `checked` holds the reads (`x`, `p.x`, `xs[i]`, by address)
/// that `infer.rs` finds only ever hold a number or null. Such a read is
/// not a number for sure — so it never makes a variable one by itself —
/// but beside a number under `+` it can only add (or fail: `1 + null`
/// does), so `total = total + x` keeps `total` a number. Codegen adds in
/// line when the tag says Number and calls `code_add` otherwise, so a null
/// fails with the words it always did. This trusts `infer.rs` the way
/// `verify.rs` does: a program whose list holds a number and a text is
/// refused before it is built.
///
/// A handler's field labelled `Number` counts like an assignment of one: what
/// comes in is held to its label before the body runs, on every path.
pub(crate) fn of_program_reading(program: &Program, checked: &HashSet<usize>) -> Kinds {
    let types = Types::of(program);
    let mut top = Function::default();
    let mut handlers = Vec::new();
    top.collect(&program.statements, &mut handlers);

    // Names a handler mentions, read or written: any of them may be the
    // top level's own binding.
    let mut mentioned = HashSet::new();
    for (_, function) in &mut handlers {
        for (name, label) in std::mem::take(&mut function.labelled) {
            let kind = match types.kind_of(label) {
                Some(ValueKind::Number) => Kind::Number,
                Some(ValueKind::Boolean) => Kind::Boolean,
                _ => {
                    function.bind(name);
                    continue;
                }
            };
            function.mentioned.insert(name.to_string());
            function.whole.insert(name.to_string());
            function.fields.insert(name.to_string(), kind);
        }
        mentioned.extend(function.mentioned.iter().cloned());
    }
    let top_names: HashSet<String> = top
        .assigned
        .iter()
        .map(|(name, _)| name.clone())
        .chain(top.bound.iter().cloned())
        .collect();

    let mut kinds = Kinds {
        top: top.classify(&mentioned, checked),
        handlers: HashMap::new(),
        // A handler can read a top-level name, and that read is the whole
        // value: a name any handler mentions is left alone.
        answers_top: top.answers(&mentioned),
        answers: HashMap::new(),
    };
    for (class, function) in &handlers {
        kinds
            .handlers
            .insert(class.clone(), function.classify(&top_names, checked));
        kinds
            .answers
            .insert(class.clone(), function.answers(&HashSet::new()));
    }
    kinds
}

/// What one function's statements do with names.
#[derive(Default)]
struct Function<'p> {
    /// Every assignment, in order: the name and the value.
    assigned: Vec<(String, &'p Expr)>,
    /// A handler's fields whose label admits only numbers, or only booleans.
    fields: HashMap<String, Kind>,
    /// A handler's labelled fields, until `fields` or `bound` has them.
    labelled: Vec<(&'p str, &'p Label)>,
    /// Names bound some other way, or used where a module is expected.
    bound: HashSet<String>,
    /// Every name read or written — what another function could share.
    mentioned: HashSet<String>,
    /// Bound by `send … get name`.
    got: HashSet<String>,
    /// Bound some other way, assigned, or read other than as `name.field`.
    whole: HashSet<String>,
}

impl<'p> Function<'p> {
    /// Walks `stmts`, gathering nested handler bodies into `handlers` as
    /// functions of their own.
    fn collect(&mut self, stmts: &'p [Stmt], handlers: &mut Vec<(String, Function<'p>)>) {
        for stmt in stmts {
            match stmt {
                Stmt::Assign { name, value, .. } => {
                    self.mentioned.insert(name.clone());
                    self.whole.insert(name.clone());
                    self.expr(value);
                    self.assigned.push((name.clone(), value));
                }
                Stmt::Assert(value) | Stmt::Unlink(value) => self.expr(value),
                Stmt::If { condition, body } => {
                    self.expr(condition);
                    self.collect(body, handlers);
                }
                Stmt::Loop { over, body } => {
                    if let Some(LoopOver {
                        key,
                        value,
                        iterable,
                    }) = over
                    {
                        self.expr(iterable);
                        self.bind(value);
                        if let Some(key) = key {
                            self.bind(key);
                        }
                    }
                    self.collect(body, handlers);
                }
                Stmt::Continue | Stmt::Break | Stmt::TypeDef { .. } => {}
                Stmt::Link { alias, .. } => {
                    if let Some(alias) = alias {
                        self.bind(alias);
                    }
                }
                Stmt::Import { alias, body, .. } => {
                    if let Some(alias) = alias {
                        self.bind(alias);
                    }
                    self.collect(body, handlers);
                }
                Stmt::ImportNative { alias, .. } => self.bind(alias),
                Stmt::LinkRuntime { alias, path, .. } => {
                    self.expr(path);
                    self.bind(alias);
                }
                Stmt::Send {
                    particle,
                    target,
                    result,
                    ..
                } => {
                    self.expr(particle);
                    if let EmitTarget::Module(name) = target {
                        self.bind(name);
                    }
                    match result {
                        Some(EmitResult::Whole(name)) => {
                            self.bound.insert(name.clone());
                            self.mentioned.insert(name.clone());
                            self.got.insert(name.clone());
                        }
                        Some(EmitResult::Fields(fields)) => {
                            for field in fields {
                                self.bind(&field.name);
                            }
                        }
                        None => {}
                    }
                }
                Stmt::Emit {
                    particle, target, ..
                } => {
                    self.expr(particle);
                    if let Some(EmitTarget::Module(name)) = target {
                        self.bind(name);
                    }
                }
                Stmt::HandlerDef {
                    class_name,
                    fields,
                    body,
                    ..
                } => {
                    let mut handler = Function::default();
                    for field in fields {
                        match &field.annotation {
                            Some(label) => handler.labelled.push((&field.name, label)),
                            None => handler.bind(&field.name),
                        }
                    }
                    handler.collect(body, handlers);
                    handlers.push((class_name.clone(), handler));
                }
                Stmt::Return { value, .. } => self.expr(value),
                // It may run before the body has come to a name, which then
                // is null: whatever it mentions is no register's.
                Stmt::OnFailure { fields, body, .. } => {
                    let mut last = Function::default();
                    fields.iter().for_each(|field| last.bind(&field.name));
                    last.collect(body, handlers);
                    let names = last.mentioned.iter().chain(&last.bound).chain(&last.got);
                    names.for_each(|name| self.bind(name));
                }
                Stmt::Pass => {}
            }
        }
    }

    fn bind(&mut self, name: &str) {
        self.bound.insert(name.to_string());
        self.mentioned.insert(name.to_string());
        self.whole.insert(name.to_string());
    }

    /// The names an answer may be kept as fields for: see `Kinds::answers`.
    fn answers(&self, excluded: &HashSet<String>) -> HashSet<String> {
        self.got
            .iter()
            .filter(|name| !self.whole.contains(*name) && !excluded.contains(*name))
            .cloned()
            .collect()
    }

    fn expr(&mut self, expr: &Expr) {
        match expr {
            Expr::Number(_) | Expr::Str(_) | Expr::Bool(_) | Expr::Null => {}
            Expr::Ident(name) => {
                self.mentioned.insert(name.clone());
                self.whole.insert(name.clone());
            }
            // `name.field` reads the answer's field, not the answer whole.
            Expr::Field(value, field)
                if field != "_class" && matches!(&**value, Expr::Ident(_)) =>
            {
                if let Expr::Ident(name) = &**value {
                    self.mentioned.insert(name.clone());
                }
            }
            Expr::Interpolated(parts) | Expr::Array(parts) => {
                for part in parts {
                    self.expr(part);
                }
            }
            Expr::Object(fields) => {
                for (key, value) in fields {
                    if let FieldKey::Computed(key) = key {
                        self.expr(key);
                    }
                    self.expr(value);
                }
            }
            Expr::Field(value, _)
            | Expr::LengthOf(value)
            | Expr::Unary(_, value)
            | Expr::Is(value, _)
            | Expr::Labelled(value, _) => self.expr(value),
            Expr::Index(value, index) => {
                self.expr(value);
                self.expr(index);
            }
            Expr::Slice { value, from, to } => {
                self.expr(value);
                self.expr(from);
                self.expr(to);
            }
            Expr::SetAt { base, path, value } => {
                self.expr(base);
                for key in path {
                    self.expr(key);
                }
                self.expr(value);
            }
            Expr::Binary(lhs, _, rhs) => {
                self.expr(lhs);
                self.expr(rhs);
            }
        }
    }

    /// The largest set of names whose every assignment is a number (then,
    /// separately, a boolean), leaving out `excluded` and whatever is bound
    /// another way.
    fn classify(
        &self,
        excluded: &HashSet<String>,
        checked: &HashSet<usize>,
    ) -> HashMap<String, Kind> {
        let mut kinds = HashMap::new();
        for kind in [Kind::Number, Kind::Boolean] {
            let mut names: HashSet<&str> = self
                .assigned
                .iter()
                .map(|(name, _)| name.as_str())
                .chain(self.fields.keys().map(String::as_str))
                // A field is what its label says to begin with.
                .filter(|name| self.fields.get(*name).is_none_or(|is| *is == kind))
                .filter(|name| !excluded.contains(*name) && !self.bound.contains(*name))
                .collect();
            loop {
                let before = names.len();
                for (name, value) in &self.assigned {
                    if names.contains(name.as_str())
                        && kind_of(value, &names, kind, checked) != Some(kind)
                    {
                        names.remove(name.as_str());
                    }
                }
                if names.len() == before {
                    break;
                }
            }
            for name in names {
                kinds.insert(name.to_string(), kind);
            }
        }
        kinds
    }
}

/// What `expr` always answers, given that every name in `names` holds a
/// `assumed` — `None` when it could be anything.
fn kind_of(
    expr: &Expr,
    names: &HashSet<&str>,
    assumed: Kind,
    checked: &HashSet<usize>,
) -> Option<Kind> {
    match expr {
        Expr::Number(_) => Some(Kind::Number),
        Expr::Bool(_) => Some(Kind::Boolean),
        Expr::Ident(name) if names.contains(name.as_str()) => Some(assumed),
        Expr::Unary(UnOp::Neg, _) => Some(Kind::Number),
        Expr::Labelled(value, held) => match held.kind {
            Some(ValueKind::Number) => Some(Kind::Number),
            Some(ValueKind::Boolean) => Some(Kind::Boolean),
            _ => kind_of(value, names, assumed, checked),
        },
        Expr::Unary(UnOp::Not, _) | Expr::Is(..) => Some(Kind::Boolean),
        Expr::Binary(_, BinOp::Sub | BinOp::Mul | BinOp::Div, _) => Some(Kind::Number),
        Expr::Binary(lhs, BinOp::Add, rhs) => {
            let number = |side: &Expr| kind_of(side, names, assumed, checked) == Some(Kind::Number);
            // Two reads that only ever hold a number or null add as numbers
            // or fail (`null + null` fails too), like a number beside one.
            let numbers = (number(lhs) && (number(rhs) || is_checked(rhs, checked)))
                || (is_checked(lhs, checked) && (number(rhs) || is_checked(rhs, checked)));
            numbers.then_some(Kind::Number)
        }
        Expr::Binary(
            _,
            BinOp::Eq
            | BinOp::Ne
            | BinOp::Lt
            | BinOp::Gt
            | BinOp::Le
            | BinOp::Ge
            | BinOp::And
            | BinOp::Or,
            _,
        ) => Some(Kind::Boolean),
        _ => None,
    }
}

/// A read `infer.rs` finds only ever holds a number or null.
fn is_checked(expr: &Expr, checked: &HashSet<usize>) -> bool {
    matches!(expr, Expr::Ident(_) | Expr::Field(..) | Expr::Index(..))
        && checked.contains(&(expr as *const Expr as usize))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(source: &str) -> Kinds {
        let program = crate::parser::parse(&crate::lexer::tokenize(source).unwrap()).unwrap();
        of_program(&program)
    }

    #[test]
    fn a_counter_and_a_running_total_are_numbers() {
        let k = kinds(
            "n = 10\ni = 0\nt = 0\nloop\n    if i = n, break\n    t = t + i * i\n    i = i + 1\n",
        );
        assert_eq!(k.top.get("i"), Some(&Kind::Number));
        assert_eq!(k.top.get("t"), Some(&Kind::Number));
        assert_eq!(k.top.get("n"), Some(&Kind::Number));
    }

    #[test]
    fn a_variable_that_changes_kind_stays_boxed() {
        let k = kinds("x = 1\nx = \"a\"\ny = 1\ny = y + x\nz = 2 - x\n");
        assert_eq!(k.top.get("x"), None);
        assert_eq!(
            k.top.get("y"),
            None,
            "`+` with something unknown may join text"
        );
        assert_eq!(
            k.top.get("z"),
            Some(&Kind::Number),
            "`-` only ever answers a number"
        );
    }

    #[test]
    fn a_field_is_a_number_when_its_label_says_so() {
        let k = kinds(
            "Move { x ∈ Number, on ∈ Boolean, y ∈ Any, z ∈ Number ∪ Null, n ∈ Number, m ∈ Number } =>\n    \
             x = x + 1\n    n = y\n    far = x + m\n    return Moved { x = x }\n",
        );
        let named = &k.handlers["Move"];
        for name in ["x", "m", "far"] {
            assert_eq!(named.get(name), Some(&Kind::Number), "{name}");
        }
        assert_eq!(named.get("on"), Some(&Kind::Boolean));
        for name in ["y", "z", "n"] {
            assert_eq!(named.get(name), None, "{name}");
        }
    }

    #[test]
    fn comparisons_make_booleans() {
        let k = kinds("a = 1\nb = a < 2\nc = b and not b\n");
        assert_eq!(k.top.get("b"), Some(&Kind::Boolean));
        assert_eq!(k.top.get("c"), Some(&Kind::Boolean));
    }

    #[test]
    fn a_top_level_name_a_handler_mentions_stays_boxed() {
        let k = kinds("count = 0\nlimit = 3\nTick =>\n    count = count + 1\n    local = count * 2\n    return Done\n");
        assert_eq!(k.top.get("count"), None);
        assert_eq!(k.top.get("limit"), Some(&Kind::Number));
        assert_eq!(k.handlers["Tick"].get("local"), Some(&Kind::Number));
        assert_eq!(k.handlers["Tick"].get("count"), None);
    }

    #[test]
    fn a_total_of_list_elements_is_a_number() {
        let source = "xs = [1, 2]\nt = 0\nloop x over xs\n    t += x\nu = 0\nloop x over xs\n    u = x + x\n";
        let program = crate::parser::parse(&crate::lexer::tokenize(source).unwrap()).unwrap();
        let checked = crate::infer::field_layouts(&program).numbers;
        let k = of_program_reading(&program, &checked);
        assert_eq!(k.top.get("t"), Some(&Kind::Number));
        assert_eq!(
            k.top.get("u"),
            Some(&Kind::Number),
            "two elements that may be null add as numbers or fail: `null + null` fails"
        );
        assert_eq!(of_program(&program).top.get("t"), None);
    }

    #[test]
    fn names_bound_another_way_stay_boxed() {
        let k = kinds("Step { dx ∈ Any } =>\n    dx2 = dx * 2\n    return Done\nloop v over [1, 2]\n    w = v - 1\n");
        assert_eq!(k.handlers["Step"].get("dx"), None);
        assert_eq!(k.handlers["Step"].get("dx2"), Some(&Kind::Number));
        assert_eq!(k.top.get("v"), None);
        assert_eq!(k.top.get("w"), Some(&Kind::Number));
    }

    #[test]
    fn an_answer_read_only_by_field_may_be_kept_as_fields() {
        let k = kinds(concat!(
            "Twice { v ∈ Number } =>\n",
            "    send Half { v = v } to this get h\n",
            "    return Num { value = h.value * 4 }\n",
            "send Twice { v = 1 } to this get a\n",
            "x = a.value\n",
            "send Twice { v = 2 } to this get b\n",
            "y = b\n",
            "send Twice { v = 3 } to this get c\n",
            "z = c._class\n",
            "send Twice { v = 4 } to this get d\n",
            "d = 5\n",
        ));
        assert!(k.answers["Twice"].contains("h"));
        assert!(k.answers_top.contains("a"));
        assert!(!k.answers_top.contains("b"), "read whole");
        assert!(!k.answers_top.contains("c"), "its class read");
        assert!(!k.answers_top.contains("d"), "assigned");
    }

    #[test]
    fn a_top_level_answer_a_handler_mentions_is_not_kept() {
        let k = kinds(concat!(
            "send Twice { v = 1 } to this get a\n",
            "Show =>\n",
            "    return Shown { value = a.value }\n",
        ));
        assert!(!k.answers_top.contains("a"));
    }
}
