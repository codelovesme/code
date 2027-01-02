// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! The interpreter's executable tree. Names are resolved once, after verification.
//! Lexical blocks share their function's frame; only file and handler calls
//! switch frames. The parsed AST stays untouched for checking and compilation.
use std::collections::HashMap;
use std::ops::{Deref, Range};
use std::rc::Rc;

use crate::ast::{self, BinOp, IsTest, NativeFormat, UnOp};
use crate::span::Source;
use crate::value::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Binding {
    pub name: String,
    pub frame: usize,
    pub slot: usize,
    pub number: Option<usize>,
}
impl Deref for Binding {
    type Target = str;
    fn deref(&self) -> &str {
        &self.name
    }
}
impl std::fmt::Display for Binding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.name.fmt(f)
    }
}

#[derive(Debug, Clone)]
pub(super) struct Field {
    pub field: String,
    pub name: Binding,
    /// What a `get { … }` list is held to; a handler's fields have `asked`.
    pub label: Option<ast::Label>,
}
#[derive(Debug, Clone)]
pub(super) enum EmitResult {
    Whole(Binding),
    Fields(Vec<Field>),
}
#[derive(Debug, Clone)]
pub(super) enum EmitTarget {
    Core,
    /// A file of the program, and how a trace names it.
    File(usize, Rc<str>),
    /// By its name or what holds its address, and the file this stands in.
    Module(String, Option<Binding>, usize),
}
#[derive(Debug, Clone)]
pub(super) struct LoopOver {
    pub key: Option<Binding>,
    pub value: Binding,
    pub iterable: Expr,
}
#[derive(Debug, Clone)]
pub(super) enum FieldKey {
    Literal(String),
    Computed(Expr),
}
#[derive(Debug, Clone)]
pub(super) enum NumberExpr {
    Literal(f64),
    Slot {
        frame: usize,
        number: usize,
    },
    BoxedSlot {
        frame: usize,
        slot: usize,
    },
    Index {
        frame: usize,
        slot: usize,
        index: Box<NumberExpr>,
    },
    Neg(Box<NumberExpr>),
    Binary(Box<NumberExpr>, NumberOp, Box<NumberExpr>),
}
impl NumberExpr {
    fn single_boxed_operation(&self) -> bool {
        let atom = |value: &Self| {
            matches!(
                value,
                Self::Literal(_) | Self::Slot { .. } | Self::BoxedSlot { .. }
            )
        };
        match self {
            Self::Binary(lhs, _, rhs) => atom(lhs) && atom(rhs) && (!lhs.scalar() || !rhs.scalar()),
            Self::Neg(value) => matches!(&**value, Self::BoxedSlot { .. }),
            _ => false,
        }
    }
    /// The block VM keeps its original scalar-only dispatch loop. Guarded
    /// value/container reads run in the expression VM instead.
    pub fn scalar(&self) -> bool {
        match self {
            Self::Literal(_) | Self::Slot { .. } => true,
            Self::Neg(value) => value.scalar(),
            Self::Binary(lhs, _, rhs) => lhs.scalar() && rhs.scalar(),
            Self::BoxedSlot { .. } | Self::Index { .. } => false,
        }
    }
}
#[derive(Debug, Clone, Copy)]
pub(super) enum NumberOp {
    Add,
    Sub,
    Mul,
    Div,
}
#[derive(Debug, Clone)]
pub(super) enum Expr {
    Code(Box<super::expression::Expression>),
    Number {
        fast: NumberExpr,
        fallback: Box<Expr>,
    },
    NumberCompare {
        lhs: Box<NumberExpr>,
        op: BinOp,
        rhs: Box<NumberExpr>,
        fallback: Box<Expr>,
    },
    Literal(Value),
    Ident(Binding),
    Interpolated(Vec<Expr>),
    Array(Vec<Expr>),
    Object(Vec<(FieldKey, Expr)>),
    Field(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    Slice {
        value: Box<Expr>,
        from: Box<Expr>,
        to: Box<Expr>,
    },
    LengthOf(Box<Expr>),
    SetAt {
        base: Box<Expr>,
        path: Vec<Expr>,
        value: Box<Expr>,
    },
    Binary(Box<Expr>, BinOp, Box<Expr>),
    Unary(UnOp, Box<Expr>),
    Is(Box<Expr>, IsTest),
    Labelled(Box<Expr>, Rc<ast::Held>),
}
#[derive(Debug, Clone)]
pub(super) enum Stmt {
    Assign {
        name: Binding,
        value: Expr,
    },
    Assert(Expr),
    If {
        condition: Expr,
        body: Block,
    },
    Loop {
        over: Option<LoopOver>,
        body: Block,
    },
    Import {
        alias: Option<Binding>,
        body: Block,
        file: usize,
    },
    ImportNative {
        alias: Binding,
        path: String,
        format: NativeFormat,
        module: usize,
        opens: bool,
        /// What is used for its own links, and the file this stands in.
        uses: Vec<(String, EmitTarget)>,
        file: usize,
    },
    /// A link of a file that is open: its name is an empty object.
    Linked(Binding),
    LinkRuntime {
        alias: Binding,
        path: Expr,
        new: bool,
        file: usize,
    },
    Unlink(Expr),
    Send {
        particle: Expr,
        target: EmitTarget,
        result: Option<EmitResult>,
        certain: bool,
        /// `ast::Stmt::Send::asked`.
        asked: bool,
        /// What a module sent something as it is takes.
        takes: Option<Rc<Vec<crate::entry::Taken>>>,
        /// What a module says it answers to it.
        answers: Rc<[Rc<crate::entry::Answered>]>,
    },
    Emit {
        particle: Expr,
        target: Option<EmitTarget>,
    },
    Break,
    Continue,
    HandlerDef {
        class_name: String,
        fields: Vec<Field>,
        open: bool,
        /// `Entries::asked` of this handler.
        asked: Rc<Vec<(usize, ast::Label)>>,
        body: Block,
    },
    Return {
        value: Expr,
    },
    /// The last statement of a handler's body that has one: what it does
    /// when the body fails (`run_handler`). In its turn it does nothing.
    OnFailure {
        fields: Vec<Field>,
        body: Block,
    },
    Pass,
    TypeDef,
    /// Asks the debugger, before the statement that starts here. Only in a
    /// program that is watched.
    Pause(crate::debug::Place),
}

pub(super) type Names = Rc<HashMap<String, usize>>;
#[derive(Debug, Clone, Default)]
pub(super) struct Layout {
    pub names: Names,
    pub size: usize,
    pub numbers: Rc<HashMap<usize, usize>>,
}
#[derive(Debug, Clone)]
pub(super) struct Block {
    pub statements: Vec<Stmt>,
    /// Slots introduced here (including nested blocks), cleared on every exit.
    pub locals: Range<usize>,
    pub frame: usize,
    pub layout: Layout,
    pub code: Option<Rc<super::bytecode::Code>>,
    /// Where each statement starts (`ast::Body::starts`), and in which file.
    pub starts: Vec<u32>,
    pub source: Option<Rc<Source>>,
}
impl Deref for Block {
    type Target = [Stmt];
    fn deref(&self) -> &[Stmt] {
        &self.statements
    }
}

pub(super) struct Tree {
    pub body: Block,
    pub files: Vec<Layout>,
    pub listeners: crate::entry::Listeners,
    pub apart: crate::apart::Apart,
    /// Modules that are given what their links are of.
    pub libraries: std::collections::BTreeMap<usize, crate::entry::Library>,
}

struct Resolver {
    scopes: Vec<HashMap<String, Binding>>,
    next: usize,
    frame: usize,
    files: Vec<Layout>,
    kinds: crate::kinds::Kinds,
    scalar: HashMap<String, crate::kinds::Kind>,
    numbers: HashMap<usize, usize>,
    inferred: crate::infer::Layouts,
    entries: crate::entry::Entries,
    /// The file being resolved, and its number.
    source: Option<Rc<Source>>,
    file: usize,
}
impl Resolver {
    fn lookup(&self, name: &str) -> Option<Binding> {
        self.scopes.iter().rev().find_map(|s| s.get(name)).cloned()
    }
    fn bind(&mut self, name: &str) -> Binding {
        let number = (self.scalar.get(name) == Some(&crate::kinds::Kind::Number)).then(|| {
            let index = self.numbers.len();
            self.numbers.insert(self.next, index);
            index
        });
        let binding = Binding {
            name: name.into(),
            frame: self.frame,
            slot: self.next,
            number,
        };
        self.next += 1;
        self.scopes
            .last_mut()
            .unwrap()
            .insert(name.into(), binding.clone());
        binding
    }
    fn fields(&mut self, fields: &[ast::Field]) -> Vec<Field> {
        fields
            .iter()
            .map(|f| Field {
                field: f.field.clone(),
                name: self.bind(&f.name),
                label: f.annotation.clone(),
            })
            .collect()
    }
    fn number(&self, e: &ast::Expr) -> Option<NumberExpr> {
        Some(match e {
            ast::Expr::Number(n) => NumberExpr::Literal(*n),
            ast::Expr::Ident(name)
                if self
                    .inferred
                    .numbers
                    .contains(&(e as *const ast::Expr as usize)) =>
            {
                let binding = self.lookup(name)?;
                if let Some(number) = binding.number {
                    NumberExpr::Slot {
                        frame: binding.frame,
                        number,
                    }
                } else {
                    NumberExpr::BoxedSlot {
                        frame: binding.frame,
                        slot: binding.slot,
                    }
                }
            }
            ast::Expr::Index(base, index)
                if self
                    .inferred
                    .numbers
                    .contains(&(e as *const ast::Expr as usize)) =>
            {
                let ast::Expr::Ident(name) = &**base else {
                    return None;
                };
                let binding = self.lookup(name)?;
                NumberExpr::Index {
                    frame: binding.frame,
                    slot: binding.slot,
                    index: Box::new(self.number(index)?),
                }
            }
            ast::Expr::Unary(UnOp::Neg, value) => NumberExpr::Neg(Box::new(self.number(value)?)),
            ast::Expr::Binary(lhs, op, rhs) => {
                let op = match op {
                    BinOp::Add => NumberOp::Add,
                    BinOp::Sub => NumberOp::Sub,
                    BinOp::Mul => NumberOp::Mul,
                    BinOp::Div => NumberOp::Div,
                    _ => return None,
                };
                NumberExpr::Binary(Box::new(self.number(lhs)?), op, Box::new(self.number(rhs)?))
            }
            _ => return None,
        })
    }
    fn expr(&self, e: &ast::Expr) -> Expr {
        // A literal already borrows its payload in generic expressions.
        // Numeric arithmetic includes it directly in its own compact tree.
        if matches!(e, ast::Expr::Number(_)) {
            return self.plain_expr(e, false);
        }
        // A list element already borrows its payload. Only arithmetic and
        // comparisons need a guarded read into a numeric register.
        if matches!(e, ast::Expr::Index(..)) {
            return self.plain_expr(e, true);
        }
        if matches!(e, ast::Expr::Ident(name) if self.scopes.iter().rev().find_map(|s| s.get(name)).is_some_and(|b| b.number.is_none()))
        {
            return self.plain_expr(e, false);
        }
        if let Some(fast) = self.number(e) {
            // One operation on borrowed boxed numbers is already cheap. A
            // numeric register round trip adds guards and boxes it again.
            // Larger expressions and guarded container reads amortize that work.
            if fast.single_boxed_operation() {
                return self.plain_expr(e, true);
            }
            return Expr::Number {
                fast,
                fallback: Box::new(self.plain_expr(e, false)),
            };
        }
        if let ast::Expr::Binary(
            lhs,
            op @ (BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge),
            rhs,
        ) = e
        {
            if let (Some(lhs), Some(rhs)) = (self.number(lhs), self.number(rhs)) {
                return Expr::NumberCompare {
                    lhs: Box::new(lhs),
                    op: *op,
                    rhs: Box::new(rhs),
                    fallback: Box::new(self.plain_expr(e, false)),
                };
            }
        }
        self.plain_expr(e, true)
    }
    fn plain_expr(&self, e: &ast::Expr, specialise: bool) -> Expr {
        let child = |e| {
            if specialise {
                self.expr(e)
            } else {
                self.plain_expr(e, false)
            }
        };
        let boxed = |e| Box::new(child(e));
        match e {
            ast::Expr::Number(n) => Expr::Literal(Value::Number(*n)),
            ast::Expr::Str(s) => Expr::Literal(Value::Str(s.as_str().into())),
            ast::Expr::Bool(b) => Expr::Literal(Value::Bool(*b)),
            ast::Expr::Null => Expr::Literal(Value::Null),
            ast::Expr::Ident(n) => Expr::Ident(self.lookup(n).expect("verified name")),
            ast::Expr::Interpolated(v) => Expr::Interpolated(v.iter().map(&child).collect()),
            ast::Expr::Array(v) => Expr::Array(v.iter().map(&child).collect()),
            ast::Expr::Object(v) => Expr::Object(
                v.iter()
                    .map(|(k, v)| {
                        (
                            match k {
                                ast::FieldKey::Literal(s) => FieldKey::Literal(s.clone()),
                                ast::FieldKey::Computed(e) => FieldKey::Computed(child(e)),
                            },
                            child(v),
                        )
                    })
                    .collect(),
            ),
            ast::Expr::Field(e, n) => Expr::Field(boxed(e), n.clone()),
            ast::Expr::Index(e, i) => Expr::Index(boxed(e), boxed(i)),
            ast::Expr::Slice { value, from, to } => Expr::Slice {
                value: boxed(value),
                from: boxed(from),
                to: boxed(to),
            },
            ast::Expr::LengthOf(e) => Expr::LengthOf(boxed(e)),
            ast::Expr::SetAt { base, path, value } => Expr::SetAt {
                base: boxed(base),
                path: path.iter().map(&child).collect(),
                value: boxed(value),
            },
            ast::Expr::Binary(a, op, b) => Expr::Binary(boxed(a), *op, boxed(b)),
            ast::Expr::Unary(op, e) => Expr::Unary(*op, boxed(e)),
            ast::Expr::Is(e, t) => Expr::Is(boxed(e), t.clone()),
            ast::Expr::Labelled(e, held) => Expr::Labelled(boxed(e), Rc::clone(held)),
        }
    }
    fn block(
        &mut self,
        stmts: &ast::Body,
        fields: &[ast::Field],
        over: Option<&ast::LoopOver>,
    ) -> (Block, Vec<Field>, Option<LoopOver>) {
        let start = self.next;
        // The iterable belongs to the enclosing scope, before the binders.
        let iterable = over.map(|o| self.expr(&o.iterable));
        self.scopes.push(HashMap::new());
        let fields = self.fields(fields);
        let over = over.zip(iterable).map(|(o, iterable)| LoopOver {
            key: o.key.as_ref().map(|k| self.bind(k)),
            value: self.bind(&o.value),
            iterable,
        });
        let statements = self.stmts(stmts);
        let names = self
            .scopes
            .pop()
            .unwrap()
            .into_iter()
            .map(|(n, b)| (n, b.slot))
            .collect();
        (
            Block {
                statements,
                locals: start..self.next,
                frame: self.frame,
                code: None,
                layout: Layout {
                    names: Rc::new(names),
                    size: self.next,
                    numbers: Rc::default(),
                },
                starts: stmts.starts.clone(),
                source: self.source.clone(),
            },
            fields,
            over,
        )
    }
    fn target(&self, target: &ast::EmitTarget) -> EmitTarget {
        match target {
            ast::EmitTarget::Core => EmitTarget::Core,
            ast::EmitTarget::File(to) => EmitTarget::File(to.file, target.traced().into()),
            // What is left of `to base`: nobody who links the file takes it.
            ast::EmitTarget::This | ast::EmitTarget::Base => {
                EmitTarget::File(usize::MAX, target.traced().into())
            }
            ast::EmitTarget::Module(n) => EmitTarget::Module(n.clone(), self.lookup(n), self.file),
        }
    }
    fn stmts(&mut self, stmts: &[ast::Stmt]) -> Vec<Stmt> {
        stmts
            .iter()
            .map(|s| match s {
                ast::Stmt::Assign { name, value, .. } => {
                    let value = self.expr(value);
                    let name = self.lookup(name).unwrap_or_else(|| self.bind(name));
                    Stmt::Assign { name, value }
                }
                ast::Stmt::Assert(e) => Stmt::Assert(self.expr(e)),
                ast::Stmt::If { condition, body } => {
                    let condition = self.expr(condition);
                    let (body, _, _) = self.block(body, &[], None);
                    Stmt::If { condition, body }
                }
                ast::Stmt::Loop { over, body } => {
                    let (body, _, over) = self.block(body, &[], over.as_ref());
                    Stmt::Loop { over, body }
                }
                ast::Stmt::HandlerDef {
                    class_name,
                    fields,
                    open,
                    body,
                } => {
                    let globals = self.scopes[0].clone();
                    let saved = std::mem::replace(&mut self.scopes, vec![globals]);
                    let next = std::mem::replace(&mut self.next, 0);
                    let frame = std::mem::replace(&mut self.frame, 1);
                    let numbers = std::mem::take(&mut self.numbers);
                    let scalar = std::mem::replace(
                        &mut self.scalar,
                        self.kinds
                            .handlers
                            .get(class_name)
                            .cloned()
                            .unwrap_or_default(),
                    );
                    let asked = self.entries.asked.get(class_name);
                    let asked = asked.cloned().unwrap_or_default();
                    let (mut body, fields, _) = self.block(body, fields, None);
                    body.layout.numbers = Rc::new(std::mem::replace(&mut self.numbers, numbers));
                    self.scalar = scalar;
                    self.scopes = saved;
                    self.next = next;
                    self.frame = frame;
                    Stmt::HandlerDef {
                        class_name: class_name.clone(),
                        fields,
                        open: *open,
                        asked: Rc::new(asked),
                        body,
                    }
                }
                ast::Stmt::Import {
                    alias,
                    body,
                    file,
                    origin,
                    ..
                } => {
                    let source = Rc::new(Source::new(origin));
                    let importing = self.source.replace(Rc::clone(&source));
                    let linking = std::mem::replace(&mut self.file, *file);
                    let saved = std::mem::replace(&mut self.scopes, vec![HashMap::new()]);
                    let next = std::mem::replace(&mut self.next, 0);
                    let frame = std::mem::replace(&mut self.frame, 0);
                    let numbers = std::mem::take(&mut self.numbers);
                    let statements = self.stmts(body);
                    let layout = self.layout();
                    if self.files.len() <= *file {
                        self.files.resize_with(file + 1, Layout::default);
                    }
                    self.files[*file] = layout.clone();
                    let body = Block {
                        statements,
                        locals: 0..self.next,
                        frame: 0,
                        layout,
                        code: None,
                        starts: body.starts.clone(),
                        source: Some(source),
                    };
                    self.source = importing;
                    self.file = linking;
                    self.scopes = saved;
                    self.next = next;
                    self.frame = frame;
                    self.numbers = numbers;
                    Stmt::Import {
                        alias: alias.as_ref().map(|n| self.bind(n)),
                        body,
                        file: *file,
                    }
                }
                ast::Stmt::ImportNative {
                    alias,
                    path,
                    format,
                    module,
                    opens,
                    uses,
                    ..
                } => Stmt::ImportNative {
                    alias: self.bind(alias),
                    path: path.clone(),
                    format: format.clone(),
                    module: *module,
                    opens: *opens,
                    uses: uses
                        .iter()
                        .map(|(its, mine)| (its.clone(), self.target(mine)))
                        .collect(),
                    file: self.file,
                },
                ast::Stmt::LinkRuntime { alias, path, new } => {
                    let path = self.expr(path);
                    Stmt::LinkRuntime {
                        alias: self.bind(alias),
                        path,
                        new: *new,
                        file: self.file,
                    }
                }
                ast::Stmt::Unlink(e) => Stmt::Unlink(self.expr(e)),
                ast::Stmt::Send {
                    particle,
                    target,
                    result,
                    asked,
                    ..
                } => {
                    // Nothing is looked at on the way into a handler that is
                    // sure to be given what it asks (`entry.rs`).
                    let certain = target.is_file() && self.entries.certain(particle);
                    // What a module is sent as it is, its contract has a say in.
                    let takes = match (target, particle) {
                        (_, ast::Expr::Object(_)) => None,
                        (ast::EmitTarget::Module(alias), _) => self.entries.modules.get(alias),
                        _ => None,
                    };
                    let takes = takes.cloned();
                    let answers = match target {
                        ast::EmitTarget::Module(alias) => self.entries.answers(alias, particle),
                        _ => Rc::default(),
                    };
                    let particle = self.expr(particle);
                    let target = self.target(target);
                    let result = result.as_ref().map(|r| match r {
                        ast::EmitResult::Whole(n) => EmitResult::Whole(self.bind(n)),
                        ast::EmitResult::Fields(f) => EmitResult::Fields(self.fields(f)),
                    });
                    Stmt::Send {
                        particle,
                        target,
                        result,
                        certain,
                        asked: *asked,
                        takes,
                        answers,
                    }
                }
                ast::Stmt::Emit {
                    particle, target, ..
                } => Stmt::Emit {
                    particle: self.expr(particle),
                    target: target.as_ref().map(|target| self.target(target)),
                },
                ast::Stmt::Return { value, .. } => Stmt::Return {
                    value: self.expr(value),
                },
                ast::Stmt::OnFailure { fields, body, .. } => {
                    let (body, fields, _) = self.block(body, fields, None);
                    Stmt::OnFailure { fields, body }
                }
                ast::Stmt::Pass => Stmt::Pass,
                ast::Stmt::Break => Stmt::Break,
                ast::Stmt::Continue => Stmt::Continue,
                ast::Stmt::TypeDef { .. } => Stmt::TypeDef,
                ast::Stmt::Link { alias, .. } => match alias {
                    Some(alias) => Stmt::Linked(self.bind(alias)),
                    None => Stmt::Pass,
                },
            })
            .collect()
    }
    fn layout(&self) -> Layout {
        Layout {
            names: Rc::new(
                self.scopes[0]
                    .iter()
                    .map(|(n, b)| (n.clone(), b.slot))
                    .collect(),
            ),
            size: self.next,
            numbers: Rc::new(self.numbers.clone()),
        }
    }
}
pub(super) fn resolve(program: &ast::Program, watched: bool) -> Tree {
    let apart = crate::apart::Apart::of(program);
    let program = &*crate::apart::named(program, &apart);
    let program = &*crate::held::looked_at(program);
    let kinds = crate::kinds::of_program(program);
    let scalar = kinds.top.clone();
    let mut r = Resolver {
        scopes: vec![HashMap::new()],
        next: 0,
        frame: 0,
        file: 0,
        files: vec![Layout::default()],
        kinds,
        scalar,
        numbers: HashMap::new(),
        inferred: crate::infer::field_layouts(program),
        entries: crate::entry::Entries::of(program),
        source: program.origin.as_ref().map(|o| Rc::new(Source::new(o))),
    };
    let statements = r.stmts(&program.statements);
    let layout = r.layout();
    r.files[0] = layout.clone();
    let mut body = Block {
        statements,
        locals: 0..r.next,
        frame: 0,
        layout,
        code: None,
        starts: program.starts.clone(),
        source: r.source.clone(),
    };
    super::bytecode::lower(&mut body, watched);
    Tree {
        body,
        files: r.files,
        listeners: r.entries.listeners,
        libraries: r.entries.libraries,
        apart,
    }
}

#[cfg(test)]
mod measurements {
    #[test]
    #[ignore = "set CODE_LOWER_SAMPLE_FILE to measure loading without executing the program"]
    fn lowering_cost() {
        let path = std::env::var("CODE_LOWER_SAMPLE_FILE").expect("CODE_LOWER_SAMPLE_FILE");
        let start = std::time::Instant::now();
        let program = crate::loader::load(&path, &crate::loader::FilesystemResolver).unwrap();
        let load = start.elapsed();
        crate::verify::verify_defined(&program).unwrap();
        let mut samples = Vec::new();
        for _ in 0..11 {
            let start = std::time::Instant::now();
            let lowered = super::resolve(&program, false);
            samples.push(start.elapsed().as_secs_f64() * 1000.0);
            std::hint::black_box(&lowered);
        }
        samples.sort_by(f64::total_cmp);
        eprintln!(
            "parse/load {:.3} ms; resolve/lower median {:.3} ms, range {:.3}..{:.3} ms",
            load.as_secs_f64() * 1000.0,
            samples[5],
            samples[0],
            samples[10]
        );
    }
}
