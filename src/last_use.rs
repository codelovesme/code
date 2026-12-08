//! Reads after which a variable, or the part of it read, is never read
//! again (performance, 2026-12-08).
//!
//! A read normally copies: the value read gains a reference, and the
//! variable keeps its own. When the variable is not read again before it is
//! reassigned or goes out of reach, that copy is a count raised now and
//! lowered later, two touches of the value's memory for nothing. At such a
//! read codegen may *move* instead: when the variable's block has no other
//! holder at run time (its count is 1), the part read is handed over and its
//! place in the block set to null. Nothing can tell: the only way to reach
//! that place was through the variable, and the variable is not read again.
//! With another holder the read copies, as before. The idea is Perceus'
//! (Koka) reuse of unique cells, decided at compile time for the last use
//! and at run time for uniqueness.
//!
//! The analysis is liveness by name, backwards over the statements, with a
//! fixed point for loops. What stays live is not just "the variable" but
//! which parts of it are still read:
//!
//! - `x` itself (as a value, in a comparison, a slice, `x += …`): all of it;
//! - `x.f`: field `f`;
//! - `x[e]`: some element (which one is not tracked);
//! - `length` of `x`: only its shape, which a move does not change.
//!
//! A read of `x.f` may move when, after it, `x` itself, `x.f` and `x[…]`
//! are not read; a read of `x[e]` when `x` itself, its elements and its
//! fields are not; a read of `x` when nothing of it is.
//!
//! Only names local to a loop's body, an `if`'s body or a handler qualify.
//! A top-level variable is visible to every handler, and handlers run
//! between top-level statements and at every emit, so its reads are never
//! last. Within one statement the variable must be read exactly once, and
//! must not be the one assigned: the order of the reads inside a statement
//! is codegen's business, not this file's.
//!
//! The answer is a set of read sites (the address of an `Ident`, `Field` or
//! `Index` node). Codegen moves only at the sites it knows how to, and only
//! where nothing after the move can redo the statement (a loop's fast
//! version redoes a statement in its generic one when a check fails).

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::ast::{EmitTarget, Expr, FieldKey, Stmt};

/// What of one variable is still to be read.
#[derive(Clone, Default, PartialEq, Debug)]
struct Demand {
    whole: bool,
    elements: bool,
    shape: bool,
    fields: BTreeSet<String>,
}

impl Demand {
    fn join(&mut self, other: &Demand) {
        self.whole |= other.whole;
        self.elements |= other.elements;
        self.shape |= other.shape;
        self.fields.extend(other.fields.iter().cloned());
    }
}

/// Variables still to be read, and what of each. `everything` stands for
/// a statement the analysis does not look into: all of every variable.
#[derive(Clone, Default, PartialEq, Debug)]
struct Live {
    everything: bool,
    vars: HashMap<String, Demand>,
}

impl Live {
    fn join(&mut self, other: &Live) {
        self.everything |= other.everything;
        for (name, demand) in &other.vars {
            self.vars.entry(name.clone()).or_default().join(demand);
        }
    }

    fn kill(&mut self, name: &str) {
        self.vars.remove(name);
    }

    fn demand(&self, name: &str) -> Option<Demand> {
        if self.everything {
            return Some(Demand {
                whole: true,
                ..Demand::default()
            });
        }
        self.vars.get(name).cloned()
    }
}

/// How one read uses its variable.
enum Read<'e> {
    Whole,
    Field(&'e str),
    Element,
    Shape,
}

/// Every variable read in `expr`, with the node that reads it and how.
fn reads<'e>(expr: &'e Expr, out: &mut Vec<(&'e str, &'e Expr, Read<'e>)>) {
    match expr {
        Expr::Ident(name) => out.push((name, expr, Read::Whole)),
        Expr::Field(base, field) => match &**base {
            Expr::Ident(name) => out.push((name, expr, Read::Field(field))),
            other => reads(other, out),
        },
        Expr::Index(base, index) => {
            match &**base {
                Expr::Ident(name) => out.push((name, expr, Read::Element)),
                other => reads(other, out),
            }
            reads(index, out);
        }
        Expr::LengthOf(base) => match &**base {
            Expr::Ident(name) => out.push((name, expr, Read::Shape)),
            other => reads(other, out),
        },
        Expr::Interpolated(parts) | Expr::Array(parts) => {
            for part in parts {
                reads(part, out);
            }
        }
        Expr::Object(fields) => {
            for (key, value) in fields {
                if let FieldKey::Computed(key) = key {
                    reads(key, out);
                }
                reads(value, out);
            }
        }
        Expr::Slice { value, from, to } => {
            reads(value, out);
            reads(from, out);
            reads(to, out);
        }
        Expr::SetAt { base, path, value } => {
            reads(base, out);
            for step in path {
                reads(step, out);
            }
            reads(value, out);
        }
        Expr::Binary(lhs, _, rhs) => {
            reads(lhs, out);
            reads(rhs, out);
        }
        Expr::Unary(_, operand) | Expr::Is(operand, _) => reads(operand, out),
        Expr::Number(_) | Expr::Str(_) | Expr::Bool(_) | Expr::Null => {}
    }
}

fn add_reads(live: &mut Live, expr: &Expr) {
    let mut found = Vec::new();
    reads(expr, &mut found);
    for (name, _, read) in found {
        let demand = live.vars.entry(name.to_string()).or_default();
        match read {
            Read::Whole => demand.whole = true,
            Read::Field(field) => {
                demand.fields.insert(field.to_string());
            }
            Read::Element => demand.elements = true,
            Read::Shape => demand.shape = true,
        }
    }
}

struct Walker<'g> {
    globals: &'g HashSet<String>,
    found: HashSet<usize>,
    /// Live at a loop's exit (`break`) and at its head (`continue`),
    /// innermost last.
    loops: Vec<(Live, Live)>,
}

impl Walker<'_> {
    /// What is live before `stmts`, given what is live after them. Records
    /// last reads only when `record`.
    fn block(&mut self, stmts: &[Stmt], after: Live, record: bool) -> Live {
        let mut live = after;
        for stmt in stmts.iter().rev() {
            live = self.stmt(stmt, live, record);
        }
        live
    }

    fn stmt(&mut self, stmt: &Stmt, after: Live, record: bool) -> Live {
        match stmt {
            Stmt::Assign { name, value, .. } => {
                if record {
                    self.record(name, value, &after);
                }
                let mut live = after;
                live.kill(name);
                add_reads(&mut live, value);
                live
            }
            Stmt::Assert(expr) | Stmt::Unlink(expr) => {
                let mut live = after;
                add_reads(&mut live, expr);
                live
            }
            Stmt::Emit {
                particle, target, ..
            } => {
                let mut live = after;
                add_reads(&mut live, particle);
                // `emit … to a`: the target is a name too, read whole.
                if let EmitTarget::Module(name) = target {
                    live.vars.entry(name.clone()).or_default().whole = true;
                }
                live
            }
            Stmt::Return { value, .. } => {
                let mut live = Live::default();
                add_reads(&mut live, value);
                live
            }
            Stmt::If { condition, body } => {
                let mut live = self.block(body, after.clone(), record);
                live.join(&after);
                add_reads(&mut live, condition);
                live
            }
            Stmt::Break => self
                .loops
                .last()
                .map(|(exit, _)| exit.clone())
                .unwrap_or_else(everything),
            Stmt::Continue => self
                .loops
                .last()
                .map(|(_, head)| head.clone())
                .unwrap_or_else(everything),
            Stmt::Loop { over, body } => {
                // The head: what the body needs at its start, what follows
                // the loop when an `over` runs out, and the iterable, which
                // the loop keeps reading.
                let head_of = |walker: &mut Self, head: &Live, record: bool| {
                    walker.loops.push((after.clone(), head.clone()));
                    let mut live = walker.block(body, head.clone(), record);
                    walker.loops.pop();
                    if let Some(over) = over {
                        live.kill(&over.value);
                        if let Some(key) = &over.key {
                            live.kill(key);
                        }
                        live.join(&after);
                        add_reads(&mut live, &over.iterable);
                    }
                    live
                };
                let mut head = Live::default();
                loop {
                    let next = head_of(self, &head, false);
                    let mut joined = head.clone();
                    joined.join(&next);
                    if joined == head {
                        break;
                    }
                    head = joined;
                }
                if record {
                    head_of(self, &head, true);
                }
                head
            }
            // Handlers are walked on their own; nothing here reads a local.
            Stmt::HandlerDef { .. } | Stmt::TypeDef { .. } | Stmt::Link { .. } => after,
            Stmt::Import { .. } | Stmt::ImportNative { .. } | Stmt::LinkRuntime { .. } => {
                everything()
            }
        }
    }

    /// The reads in `name = value` that are their variable's last.
    fn record(&mut self, name: &str, value: &Expr, after: &Live) {
        let mut found = Vec::new();
        reads(value, &mut found);
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for (read, _, _) in &found {
            *counts.entry(read).or_default() += 1;
        }
        for (read, node, how) in found {
            if read == name || counts[read] != 1 || self.globals.contains(read) {
                continue;
            }
            let demand = after.demand(read).unwrap_or_default();
            let last = match how {
                Read::Whole => demand == Demand::default(),
                Read::Field(field) => {
                    !demand.whole && !demand.elements && !demand.fields.contains(field)
                }
                Read::Element => !demand.whole && !demand.elements && demand.fields.is_empty(),
                Read::Shape => false,
            };
            if last {
                self.found.insert(node as *const Expr as usize);
            }
        }
    }
}

fn everything() -> Live {
    Live {
        everything: true,
        ..Live::default()
    }
}

/// The read sites in `statements` (a program's top level, with its
/// handlers) after which their variable, or the part read, is not read
/// again. See the module comment.
pub fn last_reads(statements: &[Stmt]) -> HashSet<usize> {
    let globals: HashSet<String> = statements
        .iter()
        .filter_map(|stmt| match stmt {
            Stmt::Assign { name, .. } => Some(name.clone()),
            Stmt::Import {
                alias: Some(alias), ..
            } => Some(alias.clone()),
            _ => None,
        })
        .collect();
    let mut walker = Walker {
        globals: &globals,
        found: HashSet::new(),
        loops: Vec::new(),
    };
    walker.block(statements, Live::default(), true);
    for stmt in statements {
        if let Stmt::HandlerDef { body, .. } = stmt {
            walker.block(body, Live::default(), true);
        }
    }
    walker.found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sites(source: &str) -> Vec<String> {
        let lexed = crate::lexer::tokenize(source).expect("tokenize");
        let program = crate::parser::parse(&lexed).expect("parse");
        let found = last_reads(&program.statements);
        let mut out = Vec::new();
        fn walk(stmts: &[Stmt], found: &HashSet<usize>, out: &mut Vec<String>) {
            for stmt in stmts {
                match stmt {
                    Stmt::Assign { name, value, .. } => {
                        let mut reads_found = Vec::new();
                        reads(value, &mut reads_found);
                        for (read, node, _) in reads_found {
                            if found.contains(&(node as *const Expr as usize)) {
                                out.push(format!("{name} <- {read}"));
                            }
                        }
                    }
                    Stmt::If { body, .. }
                    | Stmt::Loop { body, .. }
                    | Stmt::HandlerDef { body, .. } => walk(body, found, out),
                    _ => {}
                }
            }
        }
        walk(&program.statements, &found, &mut out);
        out
    }

    #[test]
    fn a_walk_moves_each_field_on_its_last_read() {
        let found = sites(
            "loop\n    stack = [{ l = null, r = null }]\n    loop\n        if stack = [], break\n        node = stack[length - 1]\n        stack = stack[0, length - 1)\n        if node.l ≠ null\n            stack += node.l\n            stack += node.r\n    break\n",
        );
        assert_eq!(found, ["stack <- node", "stack <- node"]);
    }

    #[test]
    fn a_variable_read_again_next_time_round_is_not_moved() {
        let found = sites(
            "loop\n    xs = [[1]]\n    ys = []\n    loop\n        if ys ≠ [], break\n        ys += xs[0]\n    break\n",
        );
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn top_level_variables_are_never_moved() {
        let found = sites("a = [[1]]\nb = a[0]\n");
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn a_whole_variable_moves_when_nothing_of_it_is_read_again() {
        let found = sites(
            "loop\n    level = [1]\n    loop\n        up = [2]\n        level = up\n        if level[0] = 2, break\n    break\n",
        );
        assert_eq!(found, ["level <- up"]);
    }

    #[test]
    fn an_emit_target_is_a_read() {
        let found = sites("Start { } =>\n    a = { k = 1 }\n    app = a\n    emit Wake { } to a\n");
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn two_reads_in_one_statement_never_move() {
        let found = sites("loop\n    x = { a = [1] }\n    y = [x.a, x.a]\n    break\n");
        assert!(found.is_empty(), "{found:?}");
    }
}
