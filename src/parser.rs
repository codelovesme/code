// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
use crate::ast::{
    names_class, BinOp, Body, EmitResult, EmitTarget, Expr, Field, FieldKey, Held, IsTest, Label,
    LabelValue, LoopOver, ObjectLiteral, Program, Span, Stmt, TypeName, UnOp, Use, ValueKind,
};
use crate::lexer::{is_word, Lexed, Step, StringPart, Token};
use crate::span::Located;
use std::collections::{HashMap, HashSet};

/// A text with what it reads: `"hi $name.first, $xs[0]"`.
fn spliced(parts: Vec<StringPart>) -> Expr {
    let read = |base: Expr, step: Step| match step {
        Step::Field(field) => Expr::Field(Box::new(base), field),
        Step::At(n) => Expr::Index(Box::new(base), Box::new(Expr::Number(n))),
        Step::AtName(name) => {
            let index = bind_length(Expr::Ident(name), &base);
            Expr::Index(Box::new(base), Box::new(index))
        }
    };
    let parts = parts.into_iter().map(|part| match part {
        StringPart::Lit(text) => Expr::Str(text),
        StringPart::Var { name, steps } => steps.into_iter().fold(Expr::Ident(name), read),
    });
    Expr::Interpolated(parts.collect())
}

pub fn parse(lexed: &Lexed) -> Result<Program, Located> {
    parsed(Parser::new(lexed))
}

/// `parse`, for one file of a program. A type belongs to the file that writes
/// it, and everything after this reads the program as one: a type whose name
/// is in `taken` already, another file's, is called `Point (map.code)` in the
/// program. Adds this file's to `taken`.
pub fn parse_file(
    lexed: &Lexed,
    file: &str,
    taken: &mut HashSet<String>,
) -> Result<Program, Located> {
    let mut p = Parser::new(lexed);
    let file = file.rsplit(['/', '\\']).next().unwrap_or(file);
    for (written, own) in &mut p.declared {
        let mut again = 1;
        while !taken.insert(own.clone()) {
            *own = match again {
                1 => format!("{written} ({file})"),
                _ => format!("{written} ({file}, {again})"),
            };
            again += 1;
        }
    }
    parsed(p)
}

/// The types `lexed` declares, each under its own name. Read before anything
/// else: a type may be used above the line that declares it.
fn declared_types(lexed: &Lexed) -> HashMap<String, String> {
    let tokens = &lexed.tokens;
    (0..tokens.len())
        .filter(|&at| at == 0 || matches!(tokens[at - 1], Token::Newline | Token::Dedent))
        .filter_map(|at| match &tokens[at..] {
            [Token::Ident(word), Token::Ident(name), Token::Equals, ..]
                if word == "type" && names_class(name) && !crate::types::is_predefined(name) =>
            {
                Some((name.clone(), name.clone()))
            }
            _ => None,
        })
        .collect()
}

fn parsed(mut p: Parser) -> Result<Program, Located> {
    // Every error site below stays a plain `String`; the position is attached
    // once, here, from wherever the parser had got to. That's what keeps
    // locations from having to be threaded through two dozen error sites.
    let mut program = p.program().map_err(|msg| p.locate(msg))?;
    crate::failures::mark(&mut program);
    Ok(program)
}

struct Parser<'a> {
    tokens: &'a [Token],
    /// See `Program::type_names`.
    type_names: Vec<TypeName>,
    /// The types this file declares, by the name written, with the name each
    /// has in the program (see `parse_file`).
    declared: HashMap<String, String>,
    /// Parallel to `tokens` — see `Lexed`. Only ever read by `locate`.
    starts: &'a [u32],
    /// Parallel to `tokens`; used to end the small set of AST spans the
    /// checker needs.
    ends: &'a [u32],
    pos: usize,
    /// Which token an error should point at. Nearly every error site here
    /// reports on a token it has just `advance()`d past, so this tracks the
    /// last token *consumed* rather than the current one; the few sites that
    /// `peek()` instead call `err_here` to correct it.
    err_pos: usize,
    /// How many `loop` bodies enclose the statement being parsed — the only
    /// piece of context this otherwise context-free parser carries. `break`
    /// is rejected here, at zero depth, rather than in a later pass so that
    /// both output modes reject it identically for free (the interpreter has
    /// no equivalent of codegen's `verify_defined` pass to hook into).
    loop_depth: usize,
    /// How many `{ }` bodies enclose the statement being parsed. `link` and
    /// `export` are module-structure declarations and are rejected anywhere
    /// but zero: a name declared inside a block is block-local, so exporting
    /// it could never mean anything, and confining `link` to the top level
    /// means `loader.rs` only has to scan one flat statement list.
    block_depth: usize,
    /// Whether the statement being parsed is inside a handler body. Like
    /// `loop_depth` for `break`, this is what lets `return` outside a
    /// handler be a parse error, rejected identically by both output modes
    /// without either needing its own pass. A flag rather than a count:
    /// handler definitions are top-level only, so they never nest.
    in_handler: bool,
    /// Whether the handler being parsed has had its final `Exception … =>`.
    ended: bool,
    /// Whether the value being parsed is the path of a `link … as name`,
    /// whose `as` is the statement's own.
    link_path: bool,
    /// How deep the expression or block being parsed sits: one for each
    /// enclosing bracket, prefix operator, block, and operand of an operator
    /// chain — the depth of the tree being built. Every pass after this one
    /// walks that tree recursively, so a program nested past `MAX_DEPTH` is
    /// refused here with a message rather than ending a later pass with a
    /// stack overflow.
    depth: usize,
}

/// Deeper than any program written by hand (serde_json and rustc stop at
/// the same 128), and inside every pass's stack even in a debug build on a
/// 2 MiB thread, the size Rust gives a spawned thread: that ran out near 200
/// nested brackets, the main thread's 8 MiB in a release build near 4,000.
const MAX_DEPTH: usize = 128;

impl<'a> Parser<'a> {
    fn new(lexed: &'a Lexed) -> Self {
        Parser {
            tokens: &lexed.tokens,
            starts: &lexed.starts,
            ends: &lexed.ends,
            pos: 0,
            err_pos: 0,
            loop_depth: 0,
            block_depth: 0,
            in_handler: false,
            ended: false,
            link_path: false,
            depth: 0,
            type_names: Vec::new(),
            declared: declared_types(lexed),
        }
    }

    /// One level deeper (see `depth`); the caller steps back out with
    /// `self.depth -= 1` once the level is parsed.
    fn enter(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            self.err_here();
            return Err(format!(
                "this is nested more than {MAX_DEPTH} levels deep — name some of its parts \
                 and build it in steps"
            ));
        }
        Ok(())
    }

    /// Turns one of this parser's plain-`String` errors into a located one,
    /// using wherever `err_pos` last pointed. The single place a position is
    /// attached — see `parse`.
    fn locate(&self, msg: String) -> Located {
        Located {
            at: self.starts.get(self.err_pos).copied(),
            msg,
        }
    }

    /// Points the next error at the *current* token rather than the last
    /// consumed one — for the handful of sites that `peek()` and reject
    /// without consuming.
    fn err_here(&mut self) {
        self.err_pos = self.pos;
    }

    fn span(&self, start_pos: usize) -> Span {
        Span::new(
            self.starts[start_pos],
            self.ends
                .get(self.err_pos)
                .copied()
                .unwrap_or(self.starts[start_pos]),
        )
    }

    fn peek(&self) -> &Token {
        &self.tokens[self.pos]
    }

    /// Whether the next tokens are `type Name =` — see `statement`.
    fn at_type_definition(&self) -> bool {
        matches!(self.tokens.get(self.pos), Some(Token::Ident(word)) if word == "type")
            && matches!(self.tokens.get(self.pos + 1), Some(Token::Ident(name)) if names_class(name))
            && matches!(self.tokens.get(self.pos + 2), Some(Token::Equals))
    }

    fn advance(&mut self) -> Token {
        let t = self.tokens[self.pos].clone();
        self.err_pos = self.pos;
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        t
    }

    /// Refuses a `,` that a newline already separates.
    ///
    /// The comma exists for exactly one job — keeping two things on one line
    /// — so one with a line break behind it is a second spelling of the
    /// separator that is already there. Called wherever a comma is accepted,
    /// which is the four places a list of things appears (see
    /// `list_separator` and `expect_end_of_statement`).
    fn reject_redundant_comma(&mut self) -> Result<(), String> {
        if matches!(self.tokens.get(self.pos + 1), Some(Token::Newline)) {
            self.err_here();
            return Err(
                "this ',' is not needed — the newline after it already separates. \
                        A comma is only for keeping two things on one line"
                    .to_string(),
            );
        }
        Ok(())
    }

    fn skip_newlines(&mut self) {
        while matches!(self.peek(), Token::Newline) {
            self.advance();
        }
    }

    /// Skips both spellings of a statement separator: a newline, and the
    /// comma that stands in for one when two statements share a line.
    fn skip_statement_separators(&mut self) {
        while matches!(self.peek(), Token::Newline | Token::Comma) {
            self.advance();
        }
    }

    /// The separator between two items of a bracketed list — an array's
    /// elements, an object's fields, a field list's names.
    ///
    /// A newline is one, exactly as it is between statements; the comma is
    /// only what you write to keep two on one line. `Ok(true)` means the
    /// closer was consumed and the list is done.
    ///
    /// A trailing comma stays an error: the comma joins two items, so one
    /// with nothing after it is a line someone did not finish.
    fn list_separator(&mut self, closer: &Token, what: &str) -> Result<bool, String> {
        let mut newline = false;
        while matches!(self.peek(), Token::Newline) {
            self.advance();
            newline = true;
        }
        if self.peek() == closer {
            self.advance();
            return Ok(true);
        }
        if matches!(self.peek(), Token::Comma) {
            self.reject_redundant_comma()?;
            self.advance();
            self.skip_newlines();
            return Ok(false);
        }
        if newline {
            return Ok(false);
        }
        Err(format!(
            "expected a newline, ',' or '{what}', found {}",
            self.peek()
        ))
    }

    fn program(&mut self) -> Result<Program, String> {
        let mut statements = Vec::new();
        // Recorded before `statement()` runs, so it is the offset of the
        // statement's *first* token rather than wherever parsing it ended
        // up. `block_body` does the same for what is nested.
        let mut starts = Vec::new();
        self.skip_statement_separators();
        while !matches!(self.peek(), Token::Eof) {
            starts.push(self.starts[self.pos]);
            statements.push(self.statement()?);
            self.skip_statement_separators();
        }
        Ok(Program {
            statements,
            starts,
            type_names: std::mem::take(&mut self.type_names),
            // Filled in by `loader::load`, the only place that knows which
            // text and name these offsets belong to.
            origin: None,
        })
    }

    fn statement(&mut self) -> Result<Stmt, String> {
        let statement_start = self.pos;
        if self.ended && self.block_depth == 1 {
            self.err_here();
            return Err(
                "nothing follows the `Exception … =>` of a handler: it is the \
                        handler's last part"
                    .to_string(),
            );
        }
        // `type Name = <label>`. `type` is a word only here — followed by a
        // capitalised name and `=` — because it is a field and variable name
        // in hundreds of places (`type = "button"`).
        if self.at_type_definition() {
            self.advance();
            let Token::Ident(name) = self.advance() else {
                unreachable!("at_type_definition saw a name");
            };
            if self.block_depth > 0 {
                return Err(format!(
                    "type '{name}' is defined inside a block — a type is the whole file's, \
                     so it is defined at the top level"
                ));
            }
            if ValueKind::parse(&name).is_some() || name == "Any" {
                return Err(format!("'{name}' is one of the built-in types already"));
            }
            self.advance(); // `=`
            self.skip_newlines();
            let label = self.label()?;
            self.expect_end_of_statement()?;
            let name = self.declared.get(&name).cloned().unwrap_or(name);
            return Ok(Stmt::TypeDef { name, label });
        }
        if matches!(self.peek(), Token::Assert) {
            self.advance();
            let value = self.expr()?;
            self.expect_end_of_statement()?;
            return Ok(Stmt::Assert(value));
        }

        if matches!(self.peek(), Token::If) {
            self.advance();
            let condition = self.expr()?;
            // No `expect_end_of_statement`: a block ends itself. The
            // indented form consumed its `Dedent`, and the same-line form's
            // one statement already ended on the newline that follows it.
            let body = self.block(false)?;
            return Ok(Stmt::If { condition, body });
        }

        if matches!(self.peek(), Token::Loop) {
            self.advance();
            return self.loop_statement();
        }

        if matches!(self.peek(), Token::Emit) {
            self.advance();
            let particle = self.expr()?;
            let target = match self.peek() {
                Token::To => {
                    self.advance();
                    Some(self.target()?)
                }
                _ => None,
            };
            if matches!(self.peek(), Token::Get) {
                return Err("an event is not answered, so 'emit' has no 'get' — \
                            `send … to … get …` asks and waits"
                    .to_string());
            }
            self.expect_end_of_statement()?;
            return Ok(Stmt::Emit {
                particle,
                target,
                span: Some(self.span(statement_start)),
            });
        }

        if matches!(self.peek(), Token::Send) {
            self.advance();
            let particle = self.expr()?;
            match self.advance() {
                Token::To => {}
                other => {
                    return Err(format!(
                        "expected 'to' after send's argument, found {other}"
                    ))
                }
            }
            if matches!(self.peek(), Token::Base) {
                self.err_here();
                return Err(
                    "`base` is whoever links this file, which may be several or nobody, so only \
                     an `emit` goes there. Who is to answer is linked here: `link \"…\" as name`, \
                     and `send … to name`"
                        .to_string(),
                );
            }
            let target = self.target()?;
            // `get name` takes the answer whole; `get { … }` takes it apart,
            // through the very same field list a handler declares (see
            // `ast::Field`) — the two sides of an emit ask the same question
            // of the same particle, so they ask it in the same words.
            let result = if matches!(self.peek(), Token::Get) {
                self.advance();
                if matches!(self.peek(), Token::LBrace) {
                    let (fields, open) = self.field_list()?;
                    if open {
                        return Err("'…' has no place after 'get': the answer's other fields \
                                    are left where they are"
                            .to_string());
                    }
                    Some(EmitResult::Fields(fields))
                } else {
                    match self.advance() {
                        Token::Ident(name) => {
                            reject_uppercase_binding(&name, "`get`")?;
                            reject_length_binding(&name, "`get`")?;
                            Some(EmitResult::Whole(name))
                        }
                        other => {
                            return Err(format!(
                                "expected a name or '{{' after 'get', found {other}"
                            ))
                        }
                    }
                }
            } else {
                None
            };
            self.expect_end_of_statement()?;
            let span = self.span(statement_start);
            return Ok(Stmt::Send {
                particle,
                target,
                result,
                asked: false,
                span: Some(span),
            });
        }

        if matches!(self.peek(), Token::Break) {
            self.advance();
            if self.loop_depth == 0 {
                return Err("'break' outside of a loop".to_string());
            }
            self.expect_end_of_statement()?;
            return Ok(Stmt::Break);
        }

        if matches!(self.peek(), Token::Continue) {
            self.advance();
            if self.loop_depth == 0 {
                return Err("'continue' outside of a loop".to_string());
            }
            self.expect_end_of_statement()?;
            return Ok(Stmt::Continue);
        }

        if matches!(self.peek(), Token::Return) {
            self.advance();
            if !self.in_handler {
                return Err("'return' outside of a handler body".to_string());
            }
            let value = self.expr()?;
            self.expect_end_of_statement()?;
            let span = self.span(statement_start);
            return Ok(Stmt::Return {
                value,
                span: Some(span),
            });
        }

        if matches!(self.peek(), Token::Unlink) {
            self.advance();
            let address = self.expr()?;
            self.expect_end_of_statement()?;
            return Ok(Stmt::Unlink(address));
        }

        if matches!(self.peek(), Token::Link) {
            self.advance();
            let new = self.new_link();
            // Inside a block, `link` is the runtime form: the path is an
            // expression, not a quoted literal, because the whole point is a
            // module named by something the program worked out. `as` is
            // mandatory here — a runtime link with no name would open a
            // module nothing could ever reach, and unlike the top-level form
            // there are no exports to fall back on binding.
            if self.block_depth > 0 {
                self.link_path = true;
                let path = self.expr();
                self.link_path = false;
                let path = path?;
                if !matches!(self.peek(), Token::As) {
                    return Err(
                        "a 'link' inside a handler must say 'as <name>' — the name is the \
                         only way to reach what it opened"
                            .to_string(),
                    );
                }
                self.advance();
                let alias = match self.advance() {
                    Token::Ident(name) => name,
                    other => return Err(format!("expected a name after 'as', found {other}")),
                };
                self.expect_end_of_statement()?;
                return Ok(Stmt::LinkRuntime { alias, path, new });
            }
            let path = match self.advance() {
                Token::Str(path) => path,
                other => {
                    return Err(format!(
                        "expected a quoted module path after 'link', found {other}"
                    ))
                }
            };
            let alias = if matches!(self.peek(), Token::As) {
                self.advance();
                match self.advance() {
                    Token::Ident(name) => Some(name),
                    other => return Err(format!("expected a name after 'as', found {other}")),
                }
            } else {
                None
            };
            self.expect_end_of_statement()?;
            let uses = self.uses()?;
            return Ok(Stmt::Link {
                path,
                alias,
                new,
                uses,
                opened: None,
            });
        }

        // `ClassName { fields } =>` and a body — a handler definition. An
        // uppercase name at statement position is otherwise only ever an
        // assignment (`X = 5`, see particle_uppercase_var_not_special.code),
        // so one token of lookahead separates them: `{` or `=>` means a
        // handler, `=` means a reassignment. A particle *expression* can't
        // appear here at all — no statement begins with a bare expression.
        if let Token::Ident(name) = self.peek() {
            if names_class(name)
                && matches!(
                    self.tokens.get(self.pos + 1),
                    Some(Token::LBrace) | Some(Token::Arrow)
                )
            {
                let class_name = name.clone();
                reject_kind_as_class(&class_name)?;
                self.advance();
                if self.block_depth > 0 && class_name == "Exception" {
                    return self.on_failure();
                }
                if self.block_depth > 0 {
                    return Err(format!(
                        "handler '{class_name}' is only allowed at the top level of a file, and \
                         not in a block"
                    ));
                }
                let (fields, open) = if matches!(self.peek(), Token::LBrace) {
                    self.field_list()?
                } else {
                    (Vec::new(), false)
                };
                match self.advance() {
                    Token::Arrow => {}
                    other => {
                        return Err(format!(
                            "expected '=>' after handler '{class_name}', found {other}"
                        ))
                    }
                }
                if self.in_handler {
                    return Err("handlers cannot be defined inside a handler body".to_string());
                }
                self.in_handler = true;
                let body = self.block(true);
                self.in_handler = false;
                self.ended = false;
                let body = body?;
                return Ok(Stmt::HandlerDef {
                    class_name,
                    fields,
                    open,
                    body,
                });
            }
        }

        // `pass` alone on its line or after a comma. Anywhere else it is a
        // name like another.
        if matches!(self.peek(), Token::Ident(word) if word == "pass")
            && matches!(
                self.tokens.get(self.pos + 1),
                None | Some(Token::Newline | Token::Dedent | Token::Comma | Token::Eof)
            )
        {
            self.advance();
            self.expect_end_of_statement()?;
            return Ok(Stmt::Pass);
        }

        // The only remaining statement form is `name = expr`, which both
        // assigns and declares — see `ast::Stmt::Assign`.
        let name = match self.advance() {
            Token::Ident(name) => name,
            other => {
                return Err(format!(
                    "expected a variable name, 'assert', 'if', 'loop', 'send', 'emit' or \
                     'return', found {other}"
                ))
            }
        };
        // Where the name itself sits, so an `absent_construct` message can
        // point at the word someone typed rather than at whatever followed
        // it — `advance` will have moved `err_pos` on by then.
        let name_pos = self.err_pos;
        reject_uppercase_binding(&name, "a variable")?;
        reject_length_binding(&name, "a variable")?;
        // `fishes[5].x = v`: the steps after the name, each kept twice — as
        // the key it writes, and as the read it continues from, which is
        // what a `length` inside the next index and a `+=` both mean.
        let mut path = Vec::new();
        let mut part = Expr::Ident(name.clone());
        loop {
            match self.peek() {
                Token::Dot => {
                    self.advance();
                    let field = match self.advance() {
                        Token::Ident(field) => field,
                        other => {
                            return Err(format!("expected a field name after '.', found {other}"))
                        }
                    };
                    path.push(Expr::Str(field.clone()));
                    part = Expr::Field(Box::new(part), field);
                }
                Token::LBracket => {
                    self.advance();
                    self.skip_newlines();
                    let index = bind_length(self.expr()?, &part);
                    self.skip_newlines();
                    match self.advance() {
                        Token::RBracket => {}
                        Token::Comma => {
                            return Err("a range cannot be assigned to — set one element at a \
                                        time, `xs[i] = value`"
                                .to_string())
                        }
                        other => return Err(format!("expected ']', found {other}")),
                    }
                    path.push(index.clone());
                    part = Expr::Index(Box::new(part), Box::new(index));
                }
                _ => break,
            }
        }
        // `+=` is the one compound form. It is pure sugar, rewritten here
        // into `name = name + expr` so that neither backend — nor anything
        // else downstream — learns it exists. Whatever `+` means for the two
        // operands is therefore exactly what `+=` means, including appending
        // to an array (see `ast::BinOp`).
        // Preserve the existing annotation syntax in the AST. Runtime
        // assignment stays dynamic; `code check` is its strict consumer.
        let annotation = if path.is_empty() {
            self.parse_annotation()?
        } else if matches!(self.peek(), Token::In) {
            return Err(format!(
                "'∈' gives a variable its type, not one of its parts — write it on \
                 '{name}' itself"
            ));
        } else {
            None
        };
        let compound = match self.advance() {
            Token::Equals => false,
            Token::PlusEq => true,
            other => {
                // A lowercase word starting a statement can only be a
                // reassignment target, so the generic message here is that
                // the `=` is missing. For the handful of words that name a
                // construct this language does not have, that is actively
                // misleading: it says the *assignment* is malformed and
                // leaves the reader to discover on their own that there are
                // no functions. Answer those by name instead, the way `!`
                // and `<=` are answered in `lexer.rs` and `comparison`.
                if let Some(hint) = absent_construct(&name) {
                    self.err_pos = name_pos;
                    return Err(hint);
                }
                return Err(format!(
                    "expected '=' or '+=' after '{name}', found {other}"
                ));
            }
        };
        let value = self.expr()?;
        self.expect_end_of_statement()?;
        let value = if compound {
            Expr::Binary(Box::new(part), BinOp::Add, Box::new(value))
        } else {
            value
        };
        let value = if path.is_empty() {
            value
        } else {
            Expr::SetAt {
                base: Box::new(Expr::Ident(name.clone())),
                path,
                value: Box::new(value),
            }
        };
        Ok(Stmt::Assign {
            name,
            annotation,
            value,
            span: Some(self.span(statement_start)),
        })
    }

    /// Everything after the `Exception` of a handler's last part.
    fn on_failure(&mut self) -> Result<Stmt, String> {
        if self.block_depth > 1 || !self.in_handler {
            return Err(
                "an `Exception … =>` stands at the end of a handler's body, not inside \
                        a block — it takes what went wrong anywhere in the handler"
                    .to_string(),
            );
        }
        let (fields, open) = match self.peek() {
            Token::LBrace => self.field_list()?,
            _ => (Vec::new(), false),
        };
        match self.advance() {
            Token::Arrow => {}
            other => {
                return Err(format!(
                    "expected '=>' after 'Exception', found {other} — in a handler's body it \
                     begins the part that takes what went wrong"
                ))
            }
        }
        let body = self.block(true)?;
        self.ended = true;
        Ok(Stmt::OnFailure { fields, open, body })
    }

    /// Everything after the `loop` keyword:
    /// `[key, ] value over iterable] [get name [= init]] { body }`.
    ///
    /// Both clauses are optional and independent — see `Stmt::Loop`. The
    /// `over` clause is recognised by a leading identifier, which is
    /// unambiguous: the only other things that can follow `loop` are `get`
    /// and `{`, both of which are their own token.
    ///
    /// The first identifier is provisionally `value`; if a `,` follows, that
    /// identifier demotes to `key` and the name after the comma becomes the
    /// real `value` — this is what makes `loop v over xs` bind the value
    /// with no comma at all, per the right-alignment rule on `Stmt::Loop`.
    fn loop_statement(&mut self) -> Result<Stmt, String> {
        let over = if matches!(self.peek(), Token::Ident(_)) {
            let Token::Ident(first) = self.advance() else {
                unreachable!("just peeked an Ident")
            };
            let (key, value) = if matches!(self.peek(), Token::Comma) {
                self.advance();
                match self.advance() {
                    Token::Ident(name) => (Some(first), name),
                    other => {
                        return Err(format!(
                            "expected a value variable name after ',', found {other}"
                        ))
                    }
                }
            } else {
                (None, first)
            };
            for bound in [key.as_deref(), Some(value.as_str())].into_iter().flatten() {
                reject_uppercase_binding(bound, "a loop's variable")?;
                reject_length_binding(bound, "a loop's variable")?;
            }
            match self.advance() {
                Token::Over => {}
                other => {
                    return Err(format!(
                        "expected 'over' after 'loop {value}', found {other} \
                         (a bare infinite loop is written `loop`, with no variable)"
                    ))
                }
            }
            // The `{` that opens the body can't be mistaken for an object
            // literal here for the same reason as `if`'s condition: `{` is
            // not an operator, so the expression grammar always stops before
            // it (see `primary`'s LBrace case, only reachable in operand
            // position).
            let iterable = self.expr()?;
            Some(LoopOver {
                key,
                value,
                iterable,
            })
        } else {
            None
        };

        // `loop … get out = init` means exactly a declaration on the line
        // above — same scope, same body assignment, same nesting — so it is
        // one spelling too many. Named here rather than left to the generic
        // "expected a body".
        if matches!(self.peek(), Token::Get) {
            self.err_here();
            return Err(
                "a loop has no `get`: declare what survives it on the line before, and \
                 assign it in the body"
                    .to_string(),
            );
        }

        self.loop_depth += 1;
        let body = self.block(false);
        self.loop_depth -= 1;
        let body = body?;

        Ok(Stmt::Loop { over, body })
    }

    /// Who a `send` or an `emit` is for, after its `to`.
    fn target(&mut self) -> Result<EmitTarget, String> {
        Ok(match self.advance() {
            Token::Core => EmitTarget::Core,
            Token::This => EmitTarget::This,
            Token::Base => EmitTarget::Base,
            Token::Ident(name) => EmitTarget::Module(name),
            other => {
                return Err(format!(
                    "expected 'core', 'this', 'base', or a linked module's name after 'to', \
                     found {other}"
                ))
            }
        })
    }

    /// `{ stmt* }` — shared by `if`, `loop`, and the bare-block statement:
    /// "brace, statements separated/terminated by newlines, brace".
    /// `{ }`, `{ a }`, `{ a, b }` — a handler's field list. Bare
    /// identifiers rather than the quoted keys a particle *literal* uses:
    /// these are the names being declared, not the strings being looked up,
    /// and every other binding form in the language (`let`, `loop`'s
    /// variables, `get`) declares with a bare name too.
    ///
    /// Whether it ends with `…` comes with the names: other fields too.
    fn field_list(&mut self) -> Result<(Vec<Field>, bool), String> {
        match self.advance() {
            Token::LBrace => {}
            other => {
                return Err(format!(
                    "expected '{{' to start a field list, found {other}"
                ))
            }
        }
        let mut fields: Vec<Field> = Vec::new();
        self.skip_newlines();
        if matches!(self.peek(), Token::RBrace) {
            self.advance();
            return Ok((fields, false));
        }
        loop {
            self.skip_newlines();
            if matches!(self.peek(), Token::Ellipsis) {
                self.advance();
                self.skip_newlines();
                return match self.advance() {
                    Token::RBrace => Ok((fields, true)),
                    other => Err(format!(
                        "'…' is the last thing in a field list — expected '}}', found {other}"
                    )),
                };
            }
            let field_start = self.pos;
            let field = match self.advance() {
                Token::Ident(field) => field,
                other => return Err(format!("expected a field name, found {other}")),
            };
            // The annotation belongs to the field, so it comes before the
            // rename: `current ∈ String as current_password` reads left to
            // right as what arrives, then what it is called here.
            let annotation = self.parse_annotation()?;
            let name = if matches!(self.peek(), Token::As) {
                self.advance();
                match self.advance() {
                    Token::Ident(name) => name,
                    other => return Err(format!("expected a name after 'as', found {other}")),
                }
            } else if is_word(&field) {
                return Err(format!(
                    "'{field}' is a word of the language, so it cannot be read by that name \
                     here — give it another after 'as', like `{field} as {field}_field`"
                ));
            } else {
                field.clone()
            };
            // Both halves have to stay unique, and for different reasons: two
            // entries reading the same field is a typo, and two entries
            // binding the same name is one silently winning.
            if fields.iter().any(|f| f.field == field) {
                return Err(format!("field '{field}' is listed twice"));
            }
            if fields.iter().any(|f| f.name == name) {
                return Err(format!("'{name}' is bound twice in one field list"));
            }
            reject_uppercase_binding(&name, "a field list")?;
            reject_length_binding(&name, "a field list")?;
            let span = self.span(field_start);
            fields.push(Field {
                field,
                name,
                annotation,
                span: Some(span),
            });
            if self.list_separator(&Token::RBrace, "}")? {
                break;
            }
        }
        Ok((fields, false))
    }

    /// A block's body: the indented run of lines under its header, or one
    /// statement on the header's own line.
    ///
    /// `after_arrow` is what tells the two same-line forms apart. A handler's
    /// `=>` already separates the header from the body, so the statement
    /// follows it directly; `if` and `loop` end in an expression with nothing
    /// after it, so they take a comma — the same comma that separates two
    /// statements written on one line. That is what keeps the guard run
    /// writable, and with no `else` in the language a run of guards *is* the
    /// multi-way conditional (see docs/reference/control-flow.md).
    fn block(&mut self, after_arrow: bool) -> Result<Body, String> {
        let same_line = if matches!(self.peek(), Token::Comma) {
            self.advance();
            true
        } else {
            after_arrow && !matches!(self.peek(), Token::Newline)
        };
        self.enter()?;
        let body = self.block_body(same_line);
        self.depth -= 1;
        body
    }

    fn block_body(&mut self, same_line: bool) -> Result<Body, String> {
        if same_line {
            let start = self.starts[self.pos];
            self.block_depth += 1;
            let stmt = self.statement();
            self.block_depth -= 1;
            let stmt = stmt?;
            // A second one would read as part of the block and run outside
            // it. A comma with nothing after it is `reject_redundant_comma`'s.
            let next = self.tokens.get(self.pos + 1);
            if matches!(self.peek(), Token::Comma)
                && !matches!(
                    next,
                    None | Some(Token::Newline | Token::Dedent | Token::Eof)
                )
            {
                self.advance();
                self.err_here();
                return Err(
                    "a block on its header's line takes one statement, and this is a second — \
                     to have both in the block, indent them on lines below the header; to have \
                     this one after it, start a new line"
                        .to_string(),
                );
            }
            return Ok(Body {
                statements: vec![stmt],
                starts: vec![start],
                type_names: Vec::new(),
            });
        }

        match self.advance() {
            Token::Newline => {}
            other => {
                return Err(format!(
                    "expected a body — an indented line below, or ',' and one statement on \
                     this one — found {other}"
                ))
            }
        }
        match self.advance() {
            Token::Indent => {}
            other => {
                return Err(format!(
                    "expected the body to be indented further than its header, found {other}"
                ))
            }
        }
        let mut statements = Vec::new();
        let mut starts = Vec::new();
        self.block_depth += 1;
        while !matches!(self.peek(), Token::Dedent | Token::Eof) {
            starts.push(self.starts[self.pos]);
            match self.statement() {
                Ok(stmt) => statements.push(stmt),
                Err(e) => {
                    self.block_depth -= 1;
                    return Err(e);
                }
            }
            self.skip_statement_separators();
        }
        self.block_depth -= 1;
        self.advance(); // Dedent (or Eof, which the lexer always dedents before)
        Ok(Body {
            statements,
            starts,
            type_names: Vec::new(),
        })
    }

    /// The `new` of `link new "x" as n`, when it is there. It is a word of
    /// that place alone: `link new as n` opens the path a variable of that
    /// name holds.
    fn new_link(&mut self) -> bool {
        let word = matches!(self.peek(), Token::Ident(name) if name == "new");
        let path = matches!(
            self.tokens.get(self.pos + 1),
            Some(Token::Ident(_) | Token::Str(_) | Token::InterpStr(_) | Token::LParen)
        );
        if word && path {
            self.advance();
        }
        word && path
    }

    /// The `use mine for its` lines indented under a link.
    fn uses(&mut self) -> Result<Vec<Use>, String> {
        let mut uses = Vec::new();
        let under = self.tokens.get(self.pos + 1);
        if !matches!(self.peek(), Token::Newline) || !matches!(under, Some(Token::Indent)) {
            return Ok(uses);
        }
        self.advance();
        self.advance();
        let wanted = |found: Token| {
            format!(
                "what stands under a `link` is `use mine for its` — what the linked file \
                 calls `its` is then what this file calls `mine` — found {found}"
            )
        };
        while !matches!(self.peek(), Token::Dedent | Token::Eof) {
            let at = self.starts[self.pos];
            let mut word = |known: Option<&str>| match (self.advance(), known) {
                (Token::Ident(name), None) => Ok(name),
                (Token::Ident(name), Some(known)) if name == known => Ok(name),
                (other, _) => Err(wanted(other)),
            };
            word(Some("use"))?;
            let mine = word(None)?;
            word(Some("for"))?;
            let its = word(None)?;
            uses.push(Use { mine, its, at });
            self.block_depth += 1;
            let ended = self.expect_end_of_statement();
            self.block_depth -= 1;
            ended?;
            self.skip_statement_separators();
        }
        self.advance();
        Ok(uses)
    }

    /// A statement ends at a separator, at end of input, or at the `Dedent`
    /// that closes the block it sits in.
    ///
    /// The `Dedent` is not consumed — `block` is what closes a block, and it
    /// decides it is finished by peeking the same token.
    ///
    /// Only *inside* a block, hence `block_depth`. At the top level there is
    /// nothing to close, so a stray `Dedent` cannot arrive there at all.
    fn expect_end_of_statement(&mut self) -> Result<(), String> {
        match self.peek() {
            Token::Newline | Token::Eof => Ok(()),
            // Two statements on one line, joined by the same comma that
            // joins two of an object's fields. After a block written this
            // way there is no second one: `block_body` refuses it.
            Token::Comma => self.reject_redundant_comma(),
            Token::Dedent if self.block_depth > 0 => Ok(()),
            // `else` lands here rather than at the start of a statement,
            // because the dedent it follows has already closed the `if` body.
            // Worth naming for the same reason the others are: the reference
            // says to write a second `if`, and nothing at the point of the
            // mistake said so.
            Token::Ident(name) if name == "else" => {
                let msg = absent_construct(name).unwrap_or_default();
                self.err_here();
                Err(msg)
            }
            other => {
                let mut msg = format!("expected end of statement, found {other}");
                if matches!(other, Token::Ident(word) if word == "in") {
                    let how = crate::symbols::how("\\in", '∈');
                    msg = format!("{msg} — {how}");
                }
                self.err_here();
                Err(msg)
            }
        }
    }

    // Precedence, loosest to tightest binding: `or` < `and` < `not` <
    // comparison (`= ≠ < > ≤ ≥`) < `∈` < `+ -` < `* /` < unary `-` < postfix
    // (`.field` / `[index]`) < primary. Standard recursive-descent
    // precedence climbing, one method per tier. Comparison is the one
    // non-looping tier: it matches at most one operator, so a chain like
    // `1 < 2 < 3` is a parse error ("expected end of statement") rather than
    // grouping as `(1 < 2) < 3`. `a < b = c` is refused
    // the same way.
    fn expr(&mut self) -> Result<Expr, String> {
        self.enter()?;
        let e = self.or_expr();
        self.depth -= 1;
        e
    }

    /// The operands of a left-leaning chain (`a + b + c …`): each one is a
    /// level of the tree, so each counts towards `depth` until the chain ends.
    fn chain(
        &mut self,
        mut e: Expr,
        op: impl Fn(&Token) -> Option<BinOp>,
        operand: fn(&mut Self) -> Result<Expr, String>,
    ) -> Result<Expr, String> {
        let outer = self.depth;
        while let Some(op) = op(self.peek()) {
            self.advance();
            self.enter()?;
            let rhs = operand(self)?;
            e = Expr::Binary(Box::new(e), op, Box::new(rhs));
        }
        self.depth = outer;
        Ok(e)
    }

    fn or_expr(&mut self) -> Result<Expr, String> {
        let e = self.and_expr()?;
        self.chain(
            e,
            |t| matches!(t, Token::Or).then_some(BinOp::Or),
            Self::and_expr,
        )
    }

    fn and_expr(&mut self) -> Result<Expr, String> {
        let e = self.not_expr()?;
        self.chain(
            e,
            |t| matches!(t, Token::And).then_some(BinOp::And),
            Self::not_expr,
        )
    }

    fn not_expr(&mut self) -> Result<Expr, String> {
        if matches!(self.peek(), Token::Not) {
            self.advance();
            self.enter()?;
            let e = self.not_expr()?;
            self.depth -= 1;
            return Ok(Expr::Unary(UnOp::Not, Box::new(e)));
        }
        self.comparison()
    }

    fn comparison(&mut self) -> Result<Expr, String> {
        let e = self.is_expr()?;
        let op = match self.peek() {
            // The same `=` that separates a name from its value in a
            // statement. See `lexer::Token::Equals` for why the two uses
            // can't collide.
            Token::Equals => BinOp::Eq,
            Token::NotEq => BinOp::Ne,
            Token::Lt => BinOp::Lt,
            Token::Gt => BinOp::Gt,
            Token::Le => BinOp::Le,
            Token::Ge => BinOp::Ge,
            _ => return Ok(e),
        };
        self.advance();
        let rhs = self.is_expr()?;
        Ok(Expr::Binary(Box::new(e), op, Box::new(rhs)))
    }

    /// `value ∈ Label` (see `Expr::Is`). Sits between comparison and additive
    /// on the ladder, so `t ∈ Reply and t.value ≥ 0` reads left-to-right
    /// without parentheses, and `1 + x ∈ Number` groups as
    /// `(1 + x) ∈ Number`. Non-looping, like comparison: `a ∈ B ∈ C` falls out
    /// as "expected end of statement".
    fn is_expr(&mut self) -> Result<Expr, String> {
        let e = self.additive()?;
        let negated = match self.peek() {
            Token::In => false,
            Token::NotIn => true,
            Token::Is => {
                self.err_here();
                let not = matches!(self.tokens.get(self.pos + 1), Some(Token::Not));
                let (is, sign) = if not {
                    ("is not", '∉')
                } else {
                    ("is", '∈')
                };
                return Err(format!("'{is}' is written '{sign}': `r {sign} Exception`"));
            }
            _ => return Ok(e),
        };
        // `∉` is `not (…)` and nothing more, built here so both backends
        // inherit the answer instead of carrying a second rule that could
        // drift from it.
        let test = Expr::Is(Box::new(e), self.asked(negated)?);
        Ok(if negated {
            Expr::Unary(UnOp::Not, Box::new(test))
        } else {
            test
        })
    }

    /// The set after a `∈` or `∉`.
    fn asked(&mut self, negated: bool) -> Result<IsTest, String> {
        self.advance();
        let spelling = if negated { '∉' } else { '∈' };
        let label = self
            .label()
            .map_err(|e| e.replace("after '∈'", &format!("after '{spelling}'")))?;
        Ok(match &label {
            Label::Named(name) => match ValueKind::parse(name) {
                Some(kind) => IsTest::Kind(kind),
                None if name == "Exception" => IsTest::Class(name.clone()),
                None if name == "Null" => IsTest::Kind(ValueKind::Null),
                None => IsTest::Label(label),
            },
            Label::Open(fields) => match &fields[..] {
                [(field, Label::Value(LabelValue::Str(class)))] if field == "_class" => {
                    IsTest::Class(class.clone())
                }
                _ => IsTest::Label(label),
            },
            _ => IsTest::Label(label),
        })
    }

    fn additive(&mut self) -> Result<Expr, String> {
        let e = self.multiplicative()?;
        self.chain(
            e,
            |t| match t {
                Token::Plus => Some(BinOp::Add),
                Token::Minus => Some(BinOp::Sub),
                _ => None,
            },
            Self::multiplicative,
        )
    }

    fn multiplicative(&mut self) -> Result<Expr, String> {
        let e = self.unary()?;
        self.chain(
            e,
            |t| match t {
                Token::Star => Some(BinOp::Mul),
                Token::Slash => Some(BinOp::Div),
                _ => None,
            },
            Self::unary,
        )
    }

    fn unary(&mut self) -> Result<Expr, String> {
        if matches!(self.peek(), Token::Minus) {
            self.advance();
            self.enter()?;
            let e = self.unary()?;
            self.depth -= 1;
            // `-1` is a number written out, as `1` is: a label may name it.
            return Ok(match e {
                Expr::Number(n) => Expr::Number(-n),
                e => Expr::Unary(UnOp::Neg, Box::new(e)),
            });
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<Expr, String> {
        let mut e = self.primary()?;
        // `a.b[0].c …` is a chain too (see `chain`).
        let outer = self.depth;
        loop {
            if matches!(self.peek(), Token::Dot | Token::LBracket | Token::LParen) {
                self.enter()?;
            }
            match self.peek() {
                Token::Dot => {
                    self.advance();
                    let field = match self.advance() {
                        Token::Ident(name) => name,
                        other => {
                            return Err(format!("expected a field name after '.', found {other}"))
                        }
                    };
                    e = Expr::Field(Box::new(e), field);
                }
                // `xs[i]` reads one element. With a second bound it is a
                // range, and the brackets say which ends are included — the
                // interval notation, so `[a, b]` takes both and `[a, b)`
                // leaves `b` out. A `(` opener can only mean this: there are
                // no calls in this language, so nothing else can follow an
                // operand with one.
                Token::LBracket | Token::LParen => {
                    let from_open = matches!(self.peek(), Token::LParen);
                    self.advance();
                    self.skip_newlines();
                    let first = bind_length(self.expr()?, &e);
                    self.skip_newlines();
                    let second = if matches!(self.peek(), Token::Comma) {
                        self.advance();
                        self.skip_newlines();
                        let to = bind_length(self.expr()?, &e);
                        self.skip_newlines();
                        Some(to)
                    } else {
                        None
                    };
                    let to_open = match self.advance() {
                        Token::RBracket => false,
                        Token::RParen => true,
                        other => return Err(format!("expected ']' or ')', found {other}")),
                    };
                    e = match second {
                        // Normalised here to one half-open pair, so the AST
                        // and both backends carry a single rule rather than
                        // four. `(a` starts one later; `b]` ends one later.
                        Some(to) => Expr::Slice {
                            value: Box::new(e),
                            from: Box::new(shift_bound(first, from_open)),
                            to: Box::new(shift_bound(to, !to_open)),
                        },
                        None if from_open || to_open => {
                            return Err(
                                "a single index is written `xs[i]` — the round brackets are \
                                 for a range, where they say which end is left out"
                                    .to_string(),
                            )
                        }
                        None => Expr::Index(Box::new(e), Box::new(first)),
                    };
                }
                _ => break,
            }
        }
        self.depth = outer;
        if matches!(self.peek(), Token::As) && !self.link_path {
            return self.taken_as(e);
        }
        Ok(e)
    }

    /// `value as Label`: the value, which has to be in the label where it
    /// stands. It changes nothing to fit. Binds as tight as a field read, so
    /// `r.width as Number * 2` is twice the width.
    fn taken_as(&mut self, value: Expr) -> Result<Expr, String> {
        self.advance();
        let label = self
            .label()
            .map_err(|e| e.replace("after '∈'", "after 'as'"))?;
        if matches!(self.peek(), Token::As) {
            return Err("a value is taken `as` one type — write `∪` between two".to_string());
        }
        let named = crate::diagnostics::spelled(&value);
        let says = crate::ast::in_a_sentence(&label.spelling());
        let says = match named.as_str() {
            "…" => format!("a value is taken as {says}"),
            named => format!("'{named}' is taken as {says}"),
        };
        let kind = match &label {
            Label::Named(name) => ValueKind::parse(name),
            _ => None,
        };
        let held = Held {
            label,
            kind,
            says,
            named,
            written: true,
        };
        Ok(Expr::Labelled(Box::new(value), std::rc::Rc::new(held)))
    }

    fn primary(&mut self) -> Result<Expr, String> {
        match self.peek() {
            Token::LBracket => self.array(),
            Token::LBrace => self.object(),
            // `(expr)` is pure grouping — no AST node of its own, just
            // however `expr` composed while parsing inside the parens (the
            // full precedence chain again, so `(a + b) * c` groups exactly
            // as written).
            Token::LParen => {
                self.advance();
                self.skip_newlines();
                let outside = std::mem::take(&mut self.link_path);
                let e = self.expr()?;
                self.link_path = outside;
                self.skip_newlines();
                match self.advance() {
                    Token::RParen => Ok(e),
                    other => Err(format!("expected ')', found {other}")),
                }
            }
            _ => match self.advance() {
                Token::Number(n) => Ok(Expr::Number(n)),
                Token::Str(s) => Ok(Expr::Str(s)),
                // Nothing to split here — the lexer hands the parts over
                // already separated, since it is the quote-scanning loop that
                // owns string internals.
                Token::InterpStr(parts) => Ok(spliced(parts)),
                Token::True => Ok(Expr::Bool(true)),
                Token::False => Ok(Expr::Bool(false)),
                Token::Null => Ok(Expr::Null),
                // `ClassName` or `ClassName { fields }` — particle
                // construction. Pure sugar, resolved entirely here: it
                // desugars into the exact same `Expr::Object` a plain
                // `{ ... }` literal would produce, with a `"_class"` field
                // holding the name prepended. No new AST node, no new Value
                // kind — see memory `new-code-particle`.
                //
                // **The rule is lexical and total: an uppercase-first name
                // is a particle, everywhere.** With no brace it is the empty
                // one of that class, so `return Checked` and
                // `return Checked {}` are the same value. That is only
                // unambiguous because an uppercase name can no longer be a
                // *binding* either — see `reject_uppercase_binding`.
                Token::Ident(name) if names_class(&name) => {
                    reject_kind_as_class(&name)?;
                    let mut fields = if matches!(self.peek(), Token::LBrace) {
                        self.object_fields()?
                    } else {
                        ObjectLiteral::default()
                    };
                    for (at, _) in &mut fields.labels {
                        *at += 1;
                    }
                    // The short form states the class: `Circle { }` is
                    // `{ _class ∈ "Circle" = "Circle" }`.
                    let class = Label::Value(LabelValue::Str(name.clone()));
                    fields.labels.insert(0, (0, class));
                    fields.fields.insert(
                        0,
                        (FieldKey::Literal("_class".to_string()), Expr::Str(name)),
                    );
                    refuse_repeated_field(&fields)?;
                    Ok(Expr::Object(fields))
                }
                Token::Ident(name) => Ok(Expr::Ident(name)),
                // A stray `=` where a value belongs is what `==`, `<=` and
                // `>=` all decay into now that each comparison operator is
                // a single character — the first character is consumed as
                // its own operator and the `=` is left stranded here. Worth
                // naming explicitly: every program written before the
                // operators changed hits exactly this.
                Token::Equals => {
                    let how = match self.tokens.get(self.pos.wrapping_sub(2)) {
                        Some(Token::Lt) => crate::symbols::how("<=", '≤'),
                        Some(Token::Gt) => crate::symbols::how(">=", '≥'),
                        _ => "equality is one '='".to_string(),
                    };
                    Err(format!(
                        "expected an expression, found '='. The comparison operators are '=' '≠' \
                         '<' '>' '≤' '≥' — {how}"
                    ))
                }
                other => Err(format!("expected an expression, found {other}")),
            },
        }
    }

    fn array(&mut self) -> Result<Expr, String> {
        self.advance(); // '['
        self.skip_newlines();
        let mut items = Vec::new();
        if matches!(self.peek(), Token::RBracket) {
            self.advance();
            return Ok(Expr::Array(items));
        }
        loop {
            items.push(self.expr()?);
            if self.list_separator(&Token::RBracket, "]")? {
                break;
            }
        }
        Ok(Expr::Array(items))
    }

    fn object(&mut self) -> Result<Expr, String> {
        let fields = self.object_fields()?;
        refuse_repeated_field(&fields)?;
        Ok(Expr::Object(fields))
    }

    /// `{ name = expr, ... }`'s body, from just after the `{` — shared by
    /// `object()` and particle construction (see `primary`'s `Token::Ident`
    /// case), which is why particle fields accept exactly the same syntax
    /// and reject exactly the same malformed input (a trailing comma, a
    /// missing `=`, ...) as a plain object literal does.
    ///
    /// Three spellings of a key, and they are one rule rather than three: a
    /// key is a *name*, and a name can be written bare when it looks like an
    /// identifier, quoted when it does not (`"Content-Type"`), and built
    /// while the program runs when the quotes contain an interpolation
    /// (`"$header"`). The last is why a key is a `FieldKey` rather than a
    /// `String`.
    ///
    /// A bare key with nothing after it is short for itself: `{ kod }` is
    /// `{ kod = kod }`. Only a bare one: a quoted key need not be a name.
    fn object_fields(&mut self) -> Result<ObjectLiteral, String> {
        self.advance(); // '{'
        self.skip_newlines();
        let mut literal = ObjectLiteral::default();
        if matches!(self.peek(), Token::RBrace) {
            self.advance();
            return Ok(literal);
        }
        loop {
            let key = match self.advance() {
                Token::Ident(name) => {
                    if matches!(self.peek(), Token::Comma | Token::Newline | Token::RBrace) {
                        if is_word(&name) {
                            return Err(format!(
                                "'{name}' is a word of the language, so no variable is called \
                                 that — give the field its value: `{name} = …`"
                            ));
                        }
                        let value = Expr::Ident(name.clone());
                        literal.fields.push((FieldKey::Literal(name), value));
                        if self.list_separator(&Token::RBrace, "}")? {
                            break;
                        }
                        continue;
                    }
                    FieldKey::Literal(name)
                }
                Token::Str(s) => FieldKey::Literal(s),
                Token::InterpStr(parts) => FieldKey::Computed(spliced(parts)),
                other => {
                    return Err(format!(
                        "expected a field name, found {other} (a key is a name: `a`, \
                         `\"Content-Type\"`, or `\"$variable\"`)"
                    ))
                }
            };
            if let Some(label) = self.parse_annotation()? {
                literal.labels.push((literal.fields.len(), label));
            }
            match self.advance() {
                Token::Equals => {}
                // What JSON writes: it says what to do rather than what it found.
                Token::Colon => {
                    return Err(
                        "expected '=' after a field name, found ':'. An object field is \
                         written `name = value`"
                            .to_string(),
                    )
                }
                other => return Err(format!("expected '=' after a field name, found {other}")),
            }
            self.skip_newlines();
            let value = self.expr()?;
            literal.fields.push((key, value));
            if self.list_separator(&Token::RBrace, "}")? {
                break;
            }
        }
        Ok(literal)
    }
}

/// An object has each field once: a name written twice in one literal is a
/// mistake, refused here for both `run` and `build`. Names built while the
/// program runs (`"$name"`) cannot be checked here; when two meet, the later
/// value takes the earlier one's place, as `+` would put it.
fn refuse_repeated_field(fields: &[(FieldKey, Expr)]) -> Result<(), String> {
    for (at, (key, _)) in fields.iter().enumerate() {
        if let FieldKey::Literal(name) = key {
            let again = fields[..at]
                .iter()
                .any(|(earlier, _)| earlier.as_literal() == Some(name.as_str()));
            if again {
                return Err(format!(
                    "the field '{name}' is given twice — an object has each field once"
                ));
            }
        }
    }
    Ok(())
}

/// The six kind names are not available as particle classes.
///
/// `x ∈ Number` has to mean one thing. If a program could tag a particle
/// `Number`, the same expression would ask which of the six kinds a value is
/// *and* what it is tagged — and since a particle is an Object, the kind
/// answer would win for every particle ever built. Refusing the name is a
/// rule someone can read; a silent precedence is one they would have to
/// discover.
/// The message for a word that names a construct this language does not
/// have, or `None` for an ordinary identifier.
///
/// These are the absences `docs/reference/left-out.md` lists under "What the
/// language deliberately does not have" — argued for there, and until now answered at
/// the point of use by a message about a missing `=`. Someone who reads the
/// reference start to finish is well served; someone who scaffolds a project and
/// starts typing was told they mistyped an assignment.
///
/// A list of English words in a parser is a real if small ugliness. It is the
/// same one `!`'s error already accepted, for the same reason: these are not
/// hypothetical strings, they are what people type first.
fn absent_construct(name: &str) -> Option<String> {
    let (hint, section) = match name {
        "fn" | "func" | "fun" | "def" | "function" | "lambda" => (
            "there are no functions — a handler answers a particle, and is the only \
             call-like thing here:\n  Name { field } =>\n      return Result { ... }\n\
             reached with `send Name { field = x } to this get r`",
            "a-function",
        ),
        // `else` reads as a statement now that a block is an indented run
        // rather than something a `}` closes, so it arrives here with the
        // rest of them instead of at the end of the `if` it followed.
        "else" => (
            "there is no `else` — write a second `if`, or fall through to what follows \
             the first",
            "if-and-else",
        ),
        // Words of other languages, each with what to write instead.
        "let" | "var" | "const" => (
            "there is no `let` — `name = value` both assigns and declares, and cannot \
             be ambiguous because nothing may shadow a name already in scope",
            "smaller-things",
        ),
        "export" => (
            "there is no `export` — a module answers particles, and its names are its \
             own. Reach it with `send ... to this`, or through the handlers it defines",
            "import",
        ),
        "while" => (
            "there is no `while` — a bare `loop` with `break` is the unbounded loop",
            "while",
        ),
        "for" | "foreach" => (
            "there is no `for` — `loop item over container` iterates an Array or an Object",
            "for-over-a-list-or-an-object",
        ),
        "try" | "catch" | "except" => (
            "there is no `try` — a handler that fails answers an `Exception`, and the \
             program goes on:\n  send Name { ... } to this get r\n  \
             if r ∈ Exception, ...",
            "try-and-catch",
        ),
        "class" | "struct" | "interface" | "enum" => (
            "there are no class declarations — a particle is an Object with a `_class` \
             field, written `Name { field = value }`; a data type is named with \
             `type Name = <label>`",
            "a-function",
        ),
        "import" | "require" | "use" | "include" => (
            "there is no `import` — `link \"module\" as name` is how a module is reached",
            "import",
        ),
        "print" | "println" | "echo" | "puts" => (
            "there is no print statement — writing output is a module's job:\n  \
             code install console\n  link \"console\" as term\n  \
             send Print { value = \"hello\" } to term",
            "print",
        ),
        _ => return None,
    };
    Some(format!("{hint}\nsee {FROM_ANOTHER_LANGUAGE}#{section}"))
}

/// The page that shows each familiar form beside its Code:
/// `docs/reference/from-another-language.md`.
const FROM_ANOTHER_LANGUAGE: &str =
    "https://code.codeloves.me/reference/from-another-language.html";

/// An uppercase-first name is a particle wherever it is read, so binding one
/// would create a name nothing could ever name back. Refused at each binder
/// rather than left as a silent dead end.
/// Replaces every bare `length` inside an index with the length of the
/// container being indexed.
///
/// `length` is not a reserved word — it is an ordinary field name in a dozen
/// module contracts (`RandomCode { length = 12 }`), and taking the token would
/// have broken all of them. It is only *meaningful* here, so it is only
/// substituted here; `reject_length_binding` stops a variable of that name
/// making the two readings collide.
///
/// Naming the container twice is safe: expressions are pure — there are no
/// calls, and `send` is a statement — so the second read cannot differ from
/// the first.
fn bind_length(index: Expr, container: &Expr) -> Expr {
    match index {
        Expr::Ident(name) if name == "length" => Expr::LengthOf(Box::new(container.clone())),
        Expr::Unary(op, e) => Expr::Unary(op, Box::new(bind_length(*e, container))),
        Expr::Binary(l, op, r) => Expr::Binary(
            Box::new(bind_length(*l, container)),
            op,
            Box::new(bind_length(*r, container)),
        ),
        other => other,
    }
}

/// Moves a range bound one along, for the ends the interval notation leaves
/// out. Folded here so the AST carries one half-open rule instead of four
/// combinations — the same reason `∉` is built as `not (x ∈ …)`.
fn shift_bound(bound: Expr, shift: bool) -> Expr {
    if !shift {
        return bound;
    }
    Expr::Binary(Box::new(bound), BinOp::Add, Box::new(Expr::Number(1.0)))
}

/// `length` means the container's length inside an index, so a variable of
/// that name would make one spelling mean two things depending on where it
/// stood. Refused at the binder, the same way an uppercase name is.
fn reject_length_binding(name: &str, what: &str) -> Result<(), String> {
    if name == "length" {
        return Err(format!(
            "'length' means the length of what is being indexed, so it cannot also be a \
             variable — {what} needs another name"
        ));
    }
    Ok(())
}

fn reject_uppercase_binding(name: &str, what: &str) -> Result<(), String> {
    if names_class(name) {
        return Err(format!(
            "'{name}' starts with a capital, so it names a particle class, not a \
             variable — {what} needs a lowercase name"
        ));
    }
    Ok(())
}

fn reject_kind_as_class(name: &str) -> Result<(), String> {
    if ValueKind::parse(name).is_some() {
        return Err(format!(
            "'{name}' is one of the six value kinds, so it cannot name a particle — \
             `∈ {name}` asks what kind a value is"
        ));
    }
    // `Exception` is both: a type, and the class of every failure.
    if name != "Exception" && crate::types::is_predefined(name) {
        return Err(format!(
            "'{name}' is one of the language's own types, so it cannot name a particle — \
             `∈ {name}` asks whether a value is in that type"
        ));
    }
    Ok(())
}

/// A variable where a type belongs: `3 ∈ xs`, or `x ∈ number`.
fn not_a_type(name: &str) -> String {
    let mut letters = name.chars();
    let capital: String = letters
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .chain(letters)
        .collect();
    let meant = if ValueKind::parse(&capital).is_some() || capital == "Any" {
        format!(" (try '{capital}')")
    } else {
        String::new()
    };
    format!(
        "'{name}' is not a type{meant} — '∈' asks whether a value is in a type, and a type's \
         name starts with a capital. Whether a list holds a value is `Contains` of the \
         arrays module; whether an object has a field is `obj.name ≠ null`"
    )
}

/// A label written on its own, `Array of { x ∈ Number }` — what
/// `code check --write-types --observed` reads back from `CODE_OBSERVE`.
pub fn parse_label(text: &str) -> Result<Label, String> {
    let lexed = crate::lexer::tokenize(text).map_err(|e| e.msg)?;
    let mut parser = Parser::new(&lexed);
    parser.label()
}

impl Parser<'_> {
    /// Reads an optional `∈ Label` annotation (see `ast::Label`).
    ///
    /// Runtime values remain dynamic. `code check` consumes the annotation to
    /// validate statically knowable assignments and handler boundaries.
    fn parse_annotation(&mut self) -> Result<Option<Label>, String> {
        if !matches!(self.peek(), Token::In) {
            return Ok(None);
        }
        self.advance();
        self.label().map(Some)
    }

    /// `Number`, `Point`, `Any`, `null`; `{ x ∈ Label, … }` with every field
    /// labelled; `Array of Label`, `Object of Label`. `of` is a word only
    /// here — it stays an ordinary name everywhere else.
    /// A label: one part, or several joined by `∪` (`String ∪ Element`).
    fn label(&mut self) -> Result<Label, String> {
        let first = self.label_part()?;
        if !matches!(self.peek(), Token::Union) {
            return Ok(first);
        }
        let mut members = vec![first];
        while matches!(self.peek(), Token::Union) {
            self.advance();
            self.skip_newlines();
            match self.label_part()? {
                // `(A ∪ B) ∪ C` is one union of three.
                Label::Union(more) => members.extend(more),
                part => members.push(part),
            }
        }
        Ok(Label::Union(members))
    }

    /// One part of a label: a name, `Array of`/`Object of` a part, an object
    /// label, a written value, or a label in brackets. `Array of` takes one
    /// part, so `Array of (String ∪ Element)` needs its brackets.
    fn label_part(&mut self) -> Result<Label, String> {
        match self.advance() {
            Token::Ident(name) => {
                let container = name == "Array" || name == "Object";
                if container && matches!(self.peek(), Token::Ident(word) if word == "of") {
                    self.advance();
                    let inner = Box::new(self.label_part()?);
                    return Ok(if name == "Array" {
                        Label::ArrayOf(inner)
                    } else {
                        Label::ObjectOf(inner)
                    });
                }
                if !names_class(&name) {
                    return Err(not_a_type(&name));
                }
                let at = self.pos - 1;
                let span = Span::new(self.starts[at], self.ends[at]);
                let own = self.declared.get(&name).cloned();
                let label = match own {
                    Some(own) => Some(Label::Named(own)),
                    None if crate::types::is_predefined(&name) => Some(Label::Named(name.clone())),
                    None => None,
                };
                self.type_names.push(TypeName {
                    name: name.clone(),
                    span,
                    declared: label.is_some(),
                });
                // No type of this file: the particles of that class.
                Ok(label.unwrap_or_else(|| {
                    let class = Label::Value(LabelValue::Str(name));
                    Label::Open(vec![("_class".to_string(), class)])
                }))
            }
            Token::Null => Ok(Label::Named("Null".to_string())),
            Token::Str(text) => Ok(Label::Value(LabelValue::Str(text))),
            Token::Number(n) => Ok(Label::Value(LabelValue::Number(n))),
            Token::Minus => match self.advance() {
                Token::Number(n) => Ok(Label::Value(LabelValue::Number(-n))),
                other => Err(format!(
                    "expected a number after '-' in a label, found {other}"
                )),
            },
            Token::True => Ok(Label::Value(LabelValue::Bool(true))),
            Token::False => Ok(Label::Value(LabelValue::Bool(false))),
            Token::LParen => {
                self.skip_newlines();
                let inner = self.label()?;
                self.skip_newlines();
                match self.advance() {
                    Token::RParen => Ok(inner),
                    other => Err(format!("expected ')' to close a label, found {other}")),
                }
            }
            Token::LBrace => {
                let mut fields: Vec<(String, Label)> = Vec::new();
                let mut open = false;
                self.skip_newlines();
                if matches!(self.peek(), Token::RBrace) {
                    self.advance();
                    return Ok(Label::Fields(fields));
                }
                loop {
                    self.skip_newlines();
                    // `…` — and other fields too. Last, so it reads as the
                    // rest of the object.
                    if matches!(self.peek(), Token::Ellipsis) {
                        self.advance();
                        open = true;
                        self.skip_newlines();
                        match self.advance() {
                            Token::RBrace => break,
                            other => {
                                return Err(format!(
                                    "'…' is the last thing in a label — expected '}}', found \
                                     {other}"
                                ))
                            }
                        }
                    }
                    let name = match self.advance() {
                        Token::Ident(name) | Token::Str(name) => name,
                        other => {
                            return Err(format!("expected a field name in a label, found {other}"))
                        }
                    };
                    // With no label it may hold anything, as a handler's may.
                    let label = match self.peek() {
                        Token::In => {
                            self.advance();
                            self.label()?
                        }
                        _ => Label::Named("Any".to_string()),
                    };
                    if fields.iter().any(|(existing, _)| *existing == name) {
                        return Err(format!("field '{name}' is listed twice in a label"));
                    }
                    fields.push((name, label));
                    if self.list_separator(&Token::RBrace, "}")? {
                        break;
                    }
                }
                Ok(if open {
                    Label::Open(fields)
                } else {
                    Label::Fields(fields)
                })
            }
            other => Err(format!(
                "expected a type, `{{`, `Array of`, a value or `(` after '∈', found {other}"
            )),
        }
    }
}
