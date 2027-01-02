// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! What one file says, read from its tokens: its handlers, links and types,
//! where every name is given and used, and every particle written out.
//!
//! Tokens and not the tree, for two reasons. The tree keeps no place for a
//! name, and it does not exist while somebody is in the middle of a line,
//! which is when an editor asks. So this reads on over what makes no sense
//! and never fails: a line that does not even lex is left out.

use code::lexer::{tokenize, Lexed, Token};
use tower_lsp::lsp_types::{Position, Range};

/// Char offsets, from and up to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Place {
    pub start: usize,
    pub end: usize,
}

impl Place {
    /// Whether the cursor is in it, or right after it.
    pub fn touches(self, at: usize) -> bool {
        self.start <= at && at <= self.end
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub name: String,
    pub place: Place,
}

/// `field [∈ label] [as name]`, in a handler's list or a `get { … }`.
#[derive(Debug, Clone)]
pub struct FieldGiven {
    pub field: Named,
    /// The name after `as`.
    pub renamed: Option<Named>,
    pub label: Option<String>,
    pub end: usize,
}

impl FieldGiven {
    /// The name it goes by here.
    pub fn name(&self) -> &Named {
        self.renamed.as_ref().unwrap_or(&self.field)
    }
}

#[derive(Debug, Clone)]
pub struct Handler {
    pub class: Named,
    pub fields: Vec<FieldGiven>,
    /// From the first brace of its field list to the last.
    pub header: Option<Place>,
    /// From its class to where its body ends.
    pub whole: Place,
    /// The comment above it.
    pub comment: String,
}

#[derive(Debug, Clone)]
pub struct Link {
    pub path: Named,
    pub alias: Option<Named>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    This,
    Core,
    Base,
    Module(String),
    /// A `.code` file linked by that name, by its place among the project's
    /// (`features::Project::of`).
    File(usize),
    /// Whoever handles it: an `emit` with no `to`.
    Everyone,
}

/// What a name holds, as far as how it is given says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Given {
    Value,
    Loop,
    /// A handler's field: the handler, by its place in `handlers`.
    Field(usize),
    /// What `send` answers, by its place in `emits`.
    Answer(usize),
    /// One field of that.
    AnswerField(usize, String),
    Module,
}

/// A variable: where it is first given, and where it can be seen.
#[derive(Debug, Clone)]
pub struct Binding {
    pub name: String,
    pub place: Place,
    pub given: Given,
    /// The handler it is in, by its place in `handlers`.
    pub handler: Option<usize>,
    /// Where what gives it ends: `y` is not known in `y = …` itself.
    pub from: usize,
    pub until: usize,
}

/// Each place a variable is written, its first included.
#[derive(Debug, Clone)]
pub struct Use {
    pub place: Place,
    pub binding: Option<usize>,
}

/// `Class { … }`, or a `Class` alone.
#[derive(Debug, Clone)]
pub struct Particle {
    pub class: Named,
    pub keys: Vec<Named>,
    /// Where it is sent, when that is where it is written.
    pub target: Option<Target>,
    /// Whether it is what a `return` answers.
    pub returned: bool,
    /// Between its braces.
    pub inside: Option<Place>,
}

#[derive(Debug, Clone)]
pub struct Emit {
    pub class: Option<String>,
    pub target: Option<Target>,
    pub answer: Vec<FieldGiven>,
    /// Between the braces of its `get { … }`.
    pub inside: Option<Place>,
}

pub struct Index {
    pub chars: Vec<char>,
    lines: Vec<usize>,
    pub lexed: Lexed,
    pub handlers: Vec<Handler>,
    pub links: Vec<Link>,
    /// `type Name = …`, with the text after the `=`.
    pub types: Vec<(Named, String)>,
    pub bindings: Vec<Binding>,
    pub uses: Vec<Use>,
    pub particles: Vec<Particle>,
    pub emits: Vec<Emit>,
    /// Every class or type written after `∈`.
    pub asked: Vec<Named>,
    /// `{ kod }`, short for `{ kod = kod }`: a field's name and a variable's
    /// in one place.
    pub short: Vec<Place>,
    /// The texts, without what they splice in.
    pub texts: Vec<Named>,
}

/// The tokens of `source`. A line that cannot be read is blanked and the rest
/// read again, so that one unfinished text does not hide a file.
fn read(source: &str) -> Lexed {
    let mut chars: Vec<char> = source.chars().collect();
    for _ in 0..16 {
        let text: String = chars.iter().collect();
        match tokenize(&text) {
            Ok(lexed) => return lexed,
            Err(error) => {
                let at = (error.at.unwrap_or(0) as usize).min(chars.len());
                let start = chars[..at].iter().rposition(|c| *c == '\n');
                let start = start.map_or(0, |newline| newline + 1);
                let end = chars[at..].iter().position(|c| *c == '\n');
                let end = end.map_or(chars.len(), |length| at + length);
                if chars[start..end].iter().all(|c| *c == ' ') {
                    break;
                }
                chars[start..end].fill(' ');
            }
        }
    }
    tokenize("").expect("nothing is read as nothing")
}

fn is_class(name: &str) -> bool {
    name.chars().next().is_some_and(char::is_uppercase)
}

impl Index {
    pub fn of(source: &str) -> Index {
        let lexed = read(source);
        let chars: Vec<char> = source.chars().collect();
        let lines = std::iter::once(0)
            .chain(
                chars
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| **c == '\n')
                    .map(|(at, _)| at + 1),
            )
            .collect();
        let mut index = Index {
            chars,
            lines,
            lexed,
            handlers: Vec::new(),
            links: Vec::new(),
            types: Vec::new(),
            bindings: Vec::new(),
            uses: Vec::new(),
            particles: Vec::new(),
            emits: Vec::new(),
            asked: Vec::new(),
            short: Vec::new(),
            texts: Vec::new(),
        };
        Reader::new(&mut index).file();
        index.uses.sort_by_key(|used| used.place);
        index
    }

    pub fn offset(&self, position: Position) -> usize {
        let line = position.line as usize;
        let Some(&start) = self.lines.get(line) else {
            return self.chars.len();
        };
        let mut units = 0;
        let mut at = start;
        while at < self.chars.len() && self.chars[at] != '\n' && units < position.character {
            units += self.chars[at].len_utf16() as u32;
            at += 1;
        }
        at
    }

    pub fn position(&self, offset: usize) -> Position {
        let offset = offset.min(self.chars.len());
        let line = self.lines.partition_point(|start| *start <= offset) - 1;
        let units: usize = self.chars[self.lines[line]..offset]
            .iter()
            .map(|c| c.len_utf16())
            .sum();
        Position::new(line as u32, units as u32)
    }

    pub fn range(&self, place: Place) -> Range {
        Range::new(self.position(place.start), self.position(place.end))
    }

    pub fn text(&self, place: Place) -> String {
        let end = place.end.min(self.chars.len());
        self.chars[place.start.min(end)..end].iter().collect()
    }

    /// The handler the cursor is in: a line that is not indented is in none
    /// but the one it starts.
    pub fn handler_at(&self, at: usize) -> Option<usize> {
        let line = self.lines[self.lines.partition_point(|start| *start <= at) - 1];
        let indented = line < at && self.chars[line] == ' ';
        self.handlers.iter().position(|handler| {
            let whole = handler.whole;
            whole.start <= at && at < whole.end && (indented || line <= whole.start)
        })
    }

    /// The variables that can be seen at `at`.
    pub fn visible(&self, at: usize) -> impl Iterator<Item = &Binding> {
        let handler = self.handler_at(at);
        self.bindings.iter().filter(move |binding| {
            // A handler sees its file's names wherever they stand.
            let whole_file = binding.until >= self.chars.len();
            let outside = binding.handler.is_none() && handler.is_some() && whole_file;
            let same = binding.handler == handler;
            outside || (same && binding.from < at && at <= binding.until)
        })
    }

    /// Whether `at` is in a comment, or in a text outside a `$name`.
    pub fn is_prose(&self, at: usize) -> bool {
        let token = self.token_before(at);
        if let Some(token) = token {
            let (start, end) = (self.start(token), self.end(token));
            if start < at && at < end {
                return matches!(
                    self.lexed.tokens[token],
                    Token::Str(_) | Token::InterpStr(_)
                );
            }
        }
        let from = token.map_or(0, |token| self.end(token));
        let line = self.lines[self.lines.partition_point(|start| *start <= at) - 1];
        self.chars[from.max(line).min(at)..at].contains(&'|')
    }

    pub fn start(&self, token: usize) -> usize {
        self.lexed.starts[token] as usize
    }

    pub fn end(&self, token: usize) -> usize {
        self.lexed.ends[token] as usize
    }

    /// The last token with any text that starts before `at`.
    pub fn token_before(&self, at: usize) -> Option<usize> {
        let up_to = self
            .lexed
            .starts
            .partition_point(|start| (*start as usize) < at);
        (0..up_to)
            .rev()
            .find(|token| self.end(*token) > self.start(*token))
    }

    /// Whether what follows the `as` that is that token is the type a value is
    /// taken as. After what is linked, and in a list of fields, it is a name.
    pub fn takes_a_type(&self, token: usize) -> bool {
        let at = self.start(token);
        let mut headers = self.handlers.iter().filter_map(|handler| handler.header);
        if headers.any(|header| header.start <= at && at <= header.end) {
            return false;
        }
        let mut closed = 0usize;
        for before in (0..token).rev() {
            match &self.lexed.tokens[before] {
                Token::RBrace | Token::RBracket | Token::RParen => closed += 1,
                Token::LBrace if closed == 0 => {
                    let of = before.checked_sub(1).map(|of| &self.lexed.tokens[of]);
                    if matches!(of, Some(Token::Get)) {
                        return false;
                    }
                }
                Token::LBrace | Token::LBracket | Token::LParen => {
                    closed = closed.saturating_sub(1);
                }
                Token::Link => return false,
                Token::Newline if closed == 0 => return true,
                _ => {}
            }
        }
        true
    }
}

/// Reads one file, statement by statement.
struct Reader<'i> {
    index: &'i mut Index,
    at: usize,
    /// The names of each body around, by their place in `bindings`.
    scopes: Vec<Vec<usize>>,
    handler: Option<usize>,
}

impl<'i> Reader<'i> {
    fn new(index: &'i mut Index) -> Self {
        Reader {
            index,
            at: 0,
            scopes: vec![Vec::new()],
            handler: None,
        }
    }

    fn peek(&self) -> &Token {
        self.ahead(0)
    }

    fn ahead(&self, by: usize) -> &Token {
        let tokens = &self.index.lexed.tokens;
        tokens.get(self.at + by).unwrap_or(&Token::Eof)
    }

    fn done(&self) -> bool {
        self.at >= self.index.lexed.tokens.len() || matches!(self.peek(), Token::Eof)
    }

    fn place(&self, token: usize) -> Place {
        Place {
            start: self.index.start(token),
            end: self.index.end(token),
        }
    }

    /// The name at the token being read, if it is one.
    fn named(&self) -> Option<Named> {
        match self.peek() {
            Token::Ident(name) => Some(Named {
                name: name.clone(),
                place: self.place(self.at),
            }),
            _ => None,
        }
    }

    /// The top level first, handlers after: a handler sees the names of the
    /// file it is in, and those stand anywhere above it.
    fn file(&mut self) {
        let mut bodies = Vec::new();
        while !self.done() {
            let Some(arrow) = self.handler_header() else {
                self.statement();
                continue;
            };
            let from = self.at;
            self.at = arrow + 1;
            self.skip_body();
            bodies.push((from, self.at));
        }
        let end = self.index.chars.len();
        for binding in self.scopes[0].clone() {
            self.index.bindings[binding].until = end;
        }
        for (from, to) in bodies {
            self.at = from;
            self.handler(to);
        }
    }

    /// Where the `=>` is, when a handler starts here.
    fn handler_header(&self) -> Option<usize> {
        if !matches!(self.peek(), Token::Ident(name) if is_class(name)) {
            return None;
        }
        let tokens = &self.index.lexed.tokens;
        let mut at = self.at + 1;
        if matches!(tokens.get(at), Some(Token::LBrace)) {
            let mut depth = 0;
            loop {
                match tokens.get(at)? {
                    Token::LBrace | Token::LBracket | Token::LParen => depth += 1,
                    Token::RBrace | Token::RBracket | Token::RParen => depth -= 1,
                    Token::Eof | Token::Arrow => return None,
                    _ => {}
                }
                at += 1;
                if depth == 0 {
                    break;
                }
            }
        }
        matches!(tokens.get(at), Some(Token::Arrow)).then_some(at)
    }

    /// Past an indented body, or to the end of the line.
    fn skip_body(&mut self) {
        while !self.done() && !matches!(self.peek(), Token::Newline) {
            self.at += 1;
        }
        while matches!(self.peek(), Token::Newline) {
            self.at += 1;
        }
        if !matches!(self.peek(), Token::Indent) {
            return;
        }
        let mut depth = 0;
        while !self.done() {
            match self.peek() {
                Token::Indent => depth += 1,
                Token::Dedent => depth -= 1,
                _ => {}
            }
            self.at += 1;
            if depth == 0 {
                break;
            }
        }
    }

    fn handler(&mut self, to: usize) {
        let Some(class) = self.named() else { return };
        let comment = code::introspection::comment_above(&self.index.chars, class.place.start);
        self.at += 1;
        let (fields, header) = self.fields();
        let last = (self.at..to)
            .rev()
            .find(|token| self.index.end(*token) > self.index.start(*token));
        // Down to the next statement, so that an empty line at its end, where
        // the next one is being written, is still inside.
        let end = match self.index.lexed.tokens.get(to) {
            Some(Token::Eof) | None => self.index.chars.len() + 1,
            Some(_) => self.index.start(to),
        };
        self.handler = Some(self.index.handlers.len());
        let whole = Place {
            start: class.place.start,
            end: end.max(last.map_or(0, |last| self.index.end(last))),
        };
        self.scopes.push(Vec::new());
        for given in &fields {
            let name = given.name().clone();
            self.bind(name, Given::Field(self.index.handlers.len()));
        }
        self.index.handlers.push(Handler {
            class,
            fields,
            header,
            whole,
            comment,
        });
        self.at += 1; // `=>`
        while self.at < to && !self.done() {
            match self.handler_header() {
                Some(_) => self.on_failure(to, whole.end),
                None => self.statement(),
            }
        }
        self.close(whole.end);
        self.handler = None;
        self.at = to;
    }

    /// `Exception { message ∈ String, … } =>`, the last part of a handler: its fields are
    /// names of that part.
    fn on_failure(&mut self, to: usize, end: usize) {
        self.at += 1;
        let (fields, _) = self.fields();
        self.scopes.push(Vec::new());
        for given in &fields {
            self.bind(given.name().clone(), Given::Value);
        }
        self.at += 1; // `=>`
        while self.at < to && !self.done() {
            self.statement();
        }
        self.close(end);
    }

    /// `{ a, b as c ∈ T }`, and what is between the braces.
    fn fields(&mut self) -> (Vec<FieldGiven>, Option<Place>) {
        let mut fields = Vec::new();
        if !matches!(self.peek(), Token::LBrace) {
            return (fields, None);
        }
        let start = self.index.end(self.at);
        self.at += 1;
        let mut end = start;
        while !self.done() {
            match self.peek() {
                Token::RBrace => {
                    end = self.index.start(self.at);
                    self.at += 1;
                    break;
                }
                Token::Ident(_) => {
                    let field = self.named().expect("just seen");
                    self.at += 1;
                    let mut label = None;
                    if matches!(self.peek(), Token::In) {
                        self.at += 1;
                        let from = self.at;
                        self.label();
                        label = (self.at > from).then(|| {
                            self.index.text(Place {
                                start: self.index.start(from),
                                end: self.index.end(self.at - 1),
                            })
                        });
                    }
                    let mut renamed = None;
                    if matches!(self.peek(), Token::As) {
                        self.at += 1;
                        renamed = self.named();
                        self.at += usize::from(renamed.is_some());
                    }
                    let end = self.index.end(self.at - 1);
                    fields.push(FieldGiven {
                        field,
                        renamed,
                        label,
                        end,
                    });
                }
                // Not closed: the rest is not a list of fields.
                Token::Arrow | Token::Dedent | Token::Send | Token::Emit | Token::Return => break,
                _ => self.at += 1,
            }
        }
        (fields, Some(Place { start, end }))
    }

    /// A type: to where the thing it is on goes on.
    fn label(&mut self) {
        let mut depth = 0usize;
        while !self.done() {
            match self.peek() {
                Token::LBrace | Token::LParen => depth += 1,
                Token::RBrace | Token::RParen if depth > 0 => depth -= 1,
                Token::RBrace | Token::RParen | Token::RBracket => return,
                Token::Ident(name) if is_class(name) => {
                    let named = self.named().expect("just seen");
                    self.index.asked.push(named);
                }
                Token::Ident(name) if depth == 0 && name != "of" => return,
                Token::Ident(_)
                | Token::Str(_)
                | Token::Number(_)
                | Token::True
                | Token::False
                | Token::Null
                | Token::Union
                | Token::Minus => {}
                Token::In | Token::Comma | Token::Ellipsis | Token::Newline if depth > 0 => {}
                _ => return,
            }
            self.at += 1;
        }
    }

    /// Where the token being read starts.
    fn here(&self) -> usize {
        let last = self.index.lexed.starts.len() - 1;
        self.index.start(self.at.min(last))
    }

    fn bind(&mut self, named: Named, given: Given) -> usize {
        let binding = self.index.bindings.len();
        self.index.bindings.push(Binding {
            name: named.name,
            place: named.place,
            given,
            handler: self.handler,
            from: self.here(),
            until: self.index.chars.len(),
        });
        self.scopes.last_mut().expect("a scope").push(binding);
        self.index.uses.push(Use {
            place: named.place,
            binding: Some(binding),
        });
        binding
    }

    fn find(&self, name: &str) -> Option<usize> {
        self.scopes
            .iter()
            .rev()
            .flatten()
            .copied()
            .find(|binding| self.index.bindings[*binding].name == name)
    }

    fn use_of(&mut self, named: &Named) {
        let binding = self.find(&named.name);
        self.index.uses.push(Use {
            place: named.place,
            binding,
        });
    }

    fn close(&mut self, until: usize) {
        for binding in self.scopes.pop().unwrap_or_default() {
            self.index.bindings[binding].until = until;
        }
    }

    /// One statement, with the body under it.
    fn statement(&mut self) {
        let start = self.at;
        match self.peek() {
            Token::Newline | Token::Comma | Token::Indent | Token::Dedent => self.at += 1,
            Token::Ident(word)
                if word == "pass"
                    && matches!(
                        self.ahead(1),
                        Token::Newline | Token::Dedent | Token::Comma | Token::Eof
                    ) =>
            {
                self.at += 1;
            }
            Token::Link => self.link(),
            Token::Send | Token::Emit => self.emit(),
            Token::Loop => {
                self.at += 1;
                self.scopes.push(Vec::new());
                self.loop_names();
                self.body();
            }
            Token::If => {
                self.at += 1;
                self.expression();
                self.scopes.push(Vec::new());
                self.body();
            }
            Token::Ident(word)
                if word == "type"
                    && matches!(self.ahead(1), Token::Ident(name) if is_class(name))
                    && matches!(self.ahead(2), Token::Equals) =>
            {
                self.at += 1;
                let name = self.named().expect("just seen");
                self.at += 2;
                let from = self.at;
                self.label();
                let place = Place {
                    start: self.index.start(from),
                    end: self.index.end(self.at.max(from + 1) - 1),
                };
                let text = self.index.text(place);
                self.index.types.push((name, text));
            }
            Token::Ident(name) if !is_class(name) => self.assignment(),
            Token::Return | Token::Assert | Token::Unlink => {
                self.at += 1;
                self.expression();
            }
            _ => self.expression(),
        }
        // Whatever could not be read is passed over.
        if self.at == start {
            self.at += 1;
        }
    }

    /// After a header: `, statement` on its line, or an indented body. The
    /// scope is open already.
    fn body(&mut self) {
        if matches!(self.peek(), Token::Comma) {
            self.at += 1;
            self.statement();
            self.close(self.here());
            return;
        }
        while matches!(self.peek(), Token::Newline) {
            self.at += 1;
        }
        if !matches!(self.peek(), Token::Indent) {
            return self.close(self.here());
        }
        self.at += 1;
        while !self.done() && !matches!(self.peek(), Token::Dedent) {
            self.statement();
        }
        self.close(self.here());
        self.at += 1;
    }

    fn link(&mut self) {
        self.at += 1;
        // `link new "x"`, but not `link new as n`.
        let path = matches!(
            self.ahead(1),
            Token::Ident(_) | Token::Str(_) | Token::InterpStr(_) | Token::LParen
        );
        if matches!(self.peek(), Token::Ident(word) if word == "new") && path {
            self.at += 1;
        }
        let path = match self.peek() {
            Token::Str(path) => Named {
                name: path.clone(),
                place: self.place(self.at),
            },
            // One found as the program runs: `link path as m`.
            _ => {
                while !self.done() && !matches!(self.peek(), Token::Newline | Token::As) {
                    if let Some(name) = self.named() {
                        self.use_of(&name);
                    }
                    self.at += 1;
                }
                if matches!(self.peek(), Token::As) {
                    self.at += 1;
                    if let Some(alias) = self.named() {
                        self.at += 1;
                        self.bind(alias, Given::Module);
                    }
                }
                return;
            }
        };
        self.at += 1;
        let alias = match self.peek() {
            Token::As => {
                self.at += 1;
                let alias = self.named();
                self.at += usize::from(alias.is_some());
                alias
            }
            _ => None,
        };
        if let Some(alias) = alias.clone() {
            self.bind(alias, Given::Module);
        }
        self.index.links.push(Link { path, alias });
        if matches!(
            (self.peek(), self.ahead(1)),
            (Token::Newline, Token::Indent)
        ) {
            self.at += 2;
            self.link_uses();
        }
    }

    /// `use mine for its`, a line for each, up to the end of its block. `its`
    /// is a name of the linked file.
    fn link_uses(&mut self) {
        while !self.done() && !matches!(self.peek(), Token::Dedent) {
            if matches!(self.peek(), Token::Ident(word) if word == "use") {
                self.at += 1;
                if let Some(mine) = self.named() {
                    self.use_of(&mine);
                }
            }
            while !self.done() && !matches!(self.peek(), Token::Newline | Token::Dedent) {
                self.at += 1;
            }
            self.at += usize::from(matches!(self.peek(), Token::Newline));
        }
        self.at += 1;
    }

    fn loop_names(&mut self) {
        let mut names = Vec::new();
        while let Some(name) = self.named().filter(|name| !is_class(&name.name)) {
            names.push(name);
            self.at += 1;
            if !matches!(self.peek(), Token::Comma) {
                break;
            }
            self.at += 1;
        }
        if matches!(self.peek(), Token::Over) {
            self.at += 1;
            self.expression();
        }
        for name in names {
            self.bind(name, Given::Loop);
        }
    }

    /// `name = …`, `name ∈ T = …`, `name += …`, `name.part = …`.
    fn assignment(&mut self) {
        let name = self.named().expect("a name starts it");
        let whole = matches!(self.ahead(1), Token::Equals | Token::In | Token::PlusEq);
        self.at += 1;
        if whole {
            if matches!(self.peek(), Token::In) {
                self.at += 1;
                self.label();
            }
            if matches!(self.peek(), Token::Equals | Token::PlusEq) {
                self.at += 1;
            }
            self.expression();
            // It is given after its value is worked out.
            match self.find(&name.name) {
                Some(_) => self.use_of(&name),
                None => {
                    self.bind(name, Given::Value);
                }
            }
        } else {
            self.use_of(&name);
            self.expression();
        }
    }

    fn emit(&mut self) {
        let everyone = matches!(self.peek(), Token::Emit).then_some(Target::Everyone);
        self.at += 1;
        let emit = self.index.emits.len();
        self.index.emits.push(Emit {
            class: None,
            target: everyone,
            answer: Vec::new(),
            inside: None,
        });
        let particle = matches!(self.peek(), Token::Ident(name) if is_class(name))
            .then_some(self.index.particles.len());
        self.expression();
        if matches!(self.peek(), Token::To) {
            self.at += 1;
            let target = match self.peek() {
                Token::This => Some(Target::This),
                Token::Core => Some(Target::Core),
                Token::Base => Some(Target::Base),
                Token::Ident(alias) => Some(Target::Module(alias.clone())),
                _ => None,
            };
            if let Some(alias) = self.named() {
                self.use_of(&alias);
            }
            self.at += usize::from(target.is_some());
            self.index.emits[emit].target = target;
        }
        if let Some(particle) = particle.filter(|at| *at < self.index.particles.len()) {
            let target = self.index.emits[emit].target.clone();
            let sent = &mut self.index.particles[particle];
            sent.target = target;
            self.index.emits[emit].class = Some(sent.class.name.clone());
        }
        if !matches!(self.peek(), Token::Get) {
            return;
        }
        self.at += 1;
        if let Some(name) = self.named() {
            self.at += 1;
            self.bind(name, Given::Answer(emit));
        } else if matches!(self.peek(), Token::LBrace) {
            let (fields, inside) = self.fields();
            for given in &fields {
                let name = given.name().clone();
                let field = given.field.name.clone();
                self.bind(name, Given::AnswerField(emit, field));
            }
            self.index.emits[emit].answer = fields;
            self.index.emits[emit].inside = inside;
        }
    }

    /// To the end of the statement: a line's end, `to`, `get`, or the `,`
    /// before the next statement or a body.
    fn expression(&mut self) {
        // For each brace that is open: the particle it belongs to, if any.
        let mut braces: Vec<Option<usize>> = Vec::new();
        let mut open: Vec<char> = Vec::new();
        while !self.done() {
            let before = self
                .at
                .checked_sub(1)
                .map(|at| &self.index.lexed.tokens[at]);
            match self.peek().clone() {
                Token::Newline | Token::Comma | Token::To | Token::Get if open.is_empty() => return,
                Token::Indent | Token::Dedent => return,
                Token::LBrace => {
                    let of = matches!(before, Some(Token::Ident(name)) if is_class(name))
                        .then(|| self.index.particles.len().checked_sub(1))
                        .flatten();
                    if let Some(of) = of {
                        let start = self.index.end(self.at);
                        let end = self.index.chars.len();
                        self.index.particles[of].inside = Some(Place { start, end });
                    }
                    braces.push(of);
                    open.push('{');
                }
                Token::LBracket | Token::LParen => open.push('['),
                Token::RBrace => {
                    if open.pop() == Some('{') {
                        if let Some(Some(of)) = braces.pop() {
                            let end = self.index.start(self.at);
                            if let Some(inside) = &mut self.index.particles[of].inside {
                                inside.end = end;
                            }
                        }
                    }
                }
                Token::RBracket | Token::RParen => {
                    open.pop();
                }
                Token::In | Token::NotIn | Token::As => {
                    self.at += 1;
                    self.label();
                    continue;
                }
                Token::Ident(name) => {
                    let named = self.named().expect("just seen");
                    let key = open.last() == Some(&'{')
                        && matches!(before, Some(Token::LBrace | Token::Comma | Token::Newline))
                        && matches!(self.ahead(1), Token::Equals | Token::In);
                    if matches!(before, Some(Token::Dot)) {
                        // A part, by its name.
                    } else if key || is_key_alone(&open, before, self.ahead(1)) {
                        if !key && self.find(&name).is_some() {
                            self.use_of(&named);
                            self.index.short.push(named.place);
                        }
                        if let Some(Some(of)) = braces.last() {
                            self.index.particles[*of].keys.push(named);
                        }
                    } else if is_class(&name) {
                        let returned = matches!(before, Some(Token::Return));
                        self.index.particles.push(Particle {
                            class: named,
                            keys: Vec::new(),
                            target: None,
                            returned,
                            inside: None,
                        });
                    } else if name != "length" {
                        // `xs[length - 1]`: the list's own, never a variable.
                        self.use_of(&named);
                    }
                }
                Token::Str(text) => {
                    let mut place = self.place(self.at);
                    let key = open.last() == Some(&'{')
                        && matches!(before, Some(Token::LBrace | Token::Comma | Token::Newline))
                        && matches!(self.ahead(1), Token::Equals);
                    if let (true, Some(Some(of))) = (key, braces.last()) {
                        // `{ "name" = … }` is `{ name = … }`.
                        place.start += 1;
                        place.end -= 1;
                        self.index.particles[*of]
                            .keys
                            .push(Named { name: text, place });
                    } else {
                        self.index.texts.push(Named { name: text, place });
                    }
                }
                Token::InterpStr(_) => self.spliced(),
                _ => {}
            }
            self.at += 1;
        }
    }

    /// Where the word at `from` ends, no further than `end`.
    fn word_in_text(&self, from: usize, end: usize) -> usize {
        let rest = self.index.chars[from..end].iter();
        from + rest
            .take_while(|c| c.is_alphanumeric() || **c == '_')
            .count()
    }

    /// The same, for a word that is a variable's name.
    fn name_in_text(&mut self, from: usize, end: usize) -> usize {
        let place = Place {
            start: from,
            end: self.word_in_text(from, end),
        };
        let name = self.index.text(place);
        if name != "length" {
            self.use_of(&Named { name, place });
        }
        place.end
    }

    /// The names a text splices in: `"hi $name.first, $xs[i]"`.
    fn spliced(&mut self) {
        let Place { start, end } = self.place(self.at);
        let mut at = start + 1;
        while at < end {
            match self.index.chars[at] {
                '\\' => at += 2,
                '$' => {
                    at = self.name_in_text(at + 1, end);
                    // What it reads on: `.field`, `[0]`, `[i]`.
                    loop {
                        let next = self.index.chars.get(at + 1);
                        let named = next.is_some_and(|c| c.is_alphabetic() || *c == '_');
                        match self.index.chars[at] {
                            '.' if named => at = self.word_in_text(at + 1, end),
                            '[' if next.is_some_and(char::is_ascii_digit) => {
                                at = self.word_in_text(at + 1, end) + 1
                            }
                            '[' if named => at = self.name_in_text(at + 1, end) + 1,
                            _ => break,
                        }
                    }
                }
                _ => at += 1,
            }
        }
    }
}

/// `{ fie` with nothing after it: short for `fie = fie`, or a key whose `=` is
/// not there yet.
fn is_key_alone(open: &[char], before: Option<&Token>, after: &Token) -> bool {
    open.last() == Some(&'{')
        && matches!(before, Some(Token::LBrace | Token::Comma | Token::Newline))
        && matches!(
            after,
            Token::RBrace | Token::Comma | Token::Newline | Token::Eof
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROGRAM: &str = "\
link \"arrays\" as arrays
link \"counter.code\" as count

type Fish = { x ∈ Number }

total = 0
fishes = [{ x = 1 }]

| Grows one.
| By a step.
Grow { fish ∈ Fish, by ∈ Number as step } =>
    fish.x = fish.x + step
    loop i, one over fishes
        if one.x > 3, big = one
        total += i
    send Length { value = fishes } to arrays get { value as n }
    return Grown { fish = fish, text = \"$n of $total\" }

send Grow { fish = fishes[0], by = 2 } to this get grown
assert grown ∈ Grown
";

    fn at(index: &Index, text: &str, nth: usize) -> usize {
        let source: String = index.chars.iter().collect();
        let (byte, _) = source.match_indices(text).nth(nth).expect(text);
        source[..byte].chars().count()
    }

    fn places(index: &Index, name: &str) -> Vec<Vec<u32>> {
        let mut found = Vec::new();
        for (at, binding) in index.bindings.iter().enumerate() {
            if binding.name == name {
                let uses = index.uses.iter().filter(|used| used.binding == Some(at));
                found.push(
                    uses.map(|used| index.position(used.place.start).line + 1)
                        .collect(),
                );
            }
        }
        found
    }

    #[test]
    fn a_file_is_read() {
        let index = Index::of(PROGRAM);
        let grow = &index.handlers[0];
        assert_eq!(grow.class.name, "Grow");
        assert_eq!(grow.comment, "Grows one.\nBy a step.");
        assert_eq!(grow.fields[0].label.as_deref(), Some("Fish"));
        assert_eq!(grow.fields[1].renamed.as_ref().unwrap().name, "step");
        assert_eq!(grow.fields[1].label.as_deref(), Some("Number"));
        assert_eq!(index.types[0].1, "{ x ∈ Number }");
        let links: Vec<_> = index.links.iter().map(|l| l.path.name.as_str()).collect();
        assert_eq!(links, ["arrays", "counter.code"]);
        let sent: Vec<_> = index
            .particles
            .iter()
            .map(|p| (p.class.name.as_str(), p.target.clone(), p.keys.len()))
            .collect();
        assert!(sent.contains(&("Length", Some(Target::Module("arrays".into())), 1)));
        assert!(sent.contains(&("Grow", Some(Target::This), 2)));
        assert!(sent.contains(&("Grown", None, 2)));
        assert_eq!(index.uses.iter().filter(|u| u.binding.is_none()).count(), 0);
    }

    #[test]
    fn a_text_is_read_through() {
        let index = Index::of(
            "xs = [{ a = 1 }]\ni = 0\nt = \"$xs[i].a, $xs[0] of $i. $i[ $xs[length]\"\n\
             mail = { to = i }\nmail.to = xs[i]\n",
        );
        assert_eq!(places(&index, "xs"), [vec![1, 3, 3, 3, 5]]);
        assert_eq!(places(&index, "i"), [vec![2, 3, 3, 3, 4, 5]]);
        assert_eq!(index.uses.iter().filter(|u| u.binding.is_none()).count(), 0);
    }

    #[test]
    fn a_name_is_followed_through_its_file() {
        let index = Index::of(PROGRAM);
        assert_eq!(places(&index, "total"), [vec![6, 15, 17]]);
        assert_eq!(places(&index, "fishes"), [vec![7, 13, 16, 19]]);
        assert_eq!(places(&index, "fish"), [vec![11, 12, 12, 17]]);
        assert_eq!(places(&index, "step"), [vec![11, 12]]);
        assert_eq!(places(&index, "n"), [vec![16, 17]]);
        assert_eq!(places(&index, "arrays"), [vec![1, 16]]);
    }

    #[test]
    fn a_name_is_seen_in_its_own_body() {
        let index = Index::of(PROGRAM);
        let seen = |at: usize| {
            let mut names: Vec<_> = index.visible(at).map(|b| b.name.as_str()).collect();
            names.sort();
            names
        };
        let grown = at(&index, "return Grown", 0);
        assert_eq!(
            seen(grown),
            ["arrays", "count", "fish", "fishes", "grown", "n", "step", "total"]
        );
        assert!(seen(at(&index, "total += i", 0)).contains(&"one"));
        assert!(!seen(at(&index, "total += i", 0)).contains(&"big"));
        assert!(!seen(at(&index, "assert", 0)).contains(&"fish"));
    }

    /// Every program of the repository's, read as the parser reads it: the
    /// same handlers, and every name used is one that was given.
    #[test]
    fn real_programs_are_read_whole() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests");
        let mut read = 0;
        for entry in std::fs::read_dir(root).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if !name.ends_with(".code") || name.starts_with("fail_") {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            let Ok(program) = tokenize(&source).and_then(|lexed| code::parser::parse(&lexed))
            else {
                continue;
            };
            read += 1;
            let index = Index::of(&source);
            let handlers: Vec<_> = program
                .statements
                .iter()
                .filter_map(|statement| match statement {
                    code::ast::Stmt::HandlerDef { class_name, .. } => Some(class_name.as_str()),
                    _ => None,
                })
                .collect();
            let found: Vec<_> = index
                .handlers
                .iter()
                .map(|h| h.class.name.as_str())
                .collect();
            assert_eq!(found, handlers, "{name}");
            for used in &index.uses {
                let line = index.position(used.place.start).line + 1;
                let word = index.text(used.place);
                assert!(used.binding.is_some(), "{name}:{line}: '{word}'");
            }
        }
        assert!(read > 200, "{read}");
    }

    /// A particle's fields may be on lines of their own.
    #[test]
    fn a_particle_over_several_lines_is_read() {
        let index = Index::of("a = Go {\n    x = 1\n    y = { z = 2 }\n    w = [a]\n}\nb = 3\n");
        let keys: Vec<_> = index.particles[0]
            .keys
            .iter()
            .map(|k| k.name.as_str())
            .collect();
        assert_eq!(keys, ["x", "y", "w"]);
        assert_eq!(
            index.position(index.particles[0].inside.unwrap().end).line,
            4
        );
        assert_eq!(places(&index, "b"), [vec![6]]);
    }

    #[test]
    fn an_unfinished_line_hides_nothing_else() {
        for unfinished in [
            "x = \"",
            "x = [",
            "send ",
            "if ",
            "loop a over ",
            "x.",
            "@#",
            "y = {",
        ] {
            let source = format!("a = 1\n\nDo {{ b }} =>\n    c = b\n    {unfinished}\n");
            let index = Index::of(&source);
            assert_eq!(index.handlers.len(), 1, "{unfinished}");
            let names: Vec<_> = index
                .visible(source.chars().count() - 1)
                .map(|b| b.name.as_str())
                .collect();
            assert!(
                names.contains(&"a") && names.contains(&"c"),
                "{unfinished}: {names:?}"
            );
        }
    }

    #[test]
    fn places_count_utf16() {
        let index = Index::of("a = \"🙂\" ≠ b\nc = 1\n");
        let b = at(&index, "b", 0);
        assert_eq!(index.position(b), Position::new(0, 11));
        assert_eq!(index.offset(Position::new(0, 11)), b);
        assert_eq!(index.offset(Position::new(9, 0)), index.chars.len());
    }
}
