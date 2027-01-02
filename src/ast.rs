// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
/// A half-open source range in character offsets.
///
/// The lexer indexes source as `Vec<char>`, so these offsets are independent of
/// UTF-8 byte width. Line and column are derived only when a CLI report is
/// rendered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub const fn new(start: u32, end: u32) -> Self {
        Self { start, end }
    }
}

/// A parsed program: a flat sequence of statements — `Stmt::If`'s `body` is
/// where nesting actually happens now (see its doc comment).
///
/// `Default` exists so a hand-built `Program` can write
/// `Program { statements, ..Default::default() }` and stay out of the
/// source-location business entirely — that is what every test and every
/// synthetic program does.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Program {
    pub statements: Vec<Stmt>,
    /// Char offset where each top-level statement begins, parallel to
    /// `statements` — or empty, meaning "no idea", which is what a
    /// hand-built program gets.
    ///
    /// With `Body::starts`, this is where a runtime error learns its line.
    /// The diagnostic checker uses the more precise spans carried only by
    /// emit/return/assignment boundaries and field-list entries below.
    pub starts: Vec<u32>,
    /// The text these offsets index into, and the name to call it by.
    /// Attached by `loader::load` for the entry module; a linked file's is on
    /// its `Stmt::Import`.
    pub origin: Option<crate::span::Origin>,
    /// Every name written where a type belongs, in this file.
    pub type_names: Vec<TypeName>,
}

impl Program {
    /// Every `ImportNative` that opens a module, in the order they run: the
    /// entry file's and those of the files it links, as deep as they go.
    pub fn native_links(&self) -> Vec<&Stmt> {
        fn gather<'a>(statements: &'a [Stmt], found: &mut Vec<&'a Stmt>) {
            for stmt in statements {
                match stmt {
                    Stmt::ImportNative { opens: true, .. } => found.push(stmt),
                    Stmt::Import { body, .. } => gather(body, found),
                    _ => {}
                }
            }
        }
        let mut found = Vec::new();
        gather(&self.statements, &mut found);
        found
    }
}

impl Program {
    /// The folder its own file is in, made whole. Empty where it has none.
    pub(crate) fn folder(&self) -> String {
        let file = self.origin.as_ref().map(|origin| &origin.file);
        let file = file.and_then(|file| crate::paths::canonical(file).ok());
        let folder = file.as_deref().and_then(std::path::Path::parent);
        folder.map_or_else(String::new, |folder| folder.display().to_string())
    }
}

/// A name written where a type belongs: after `∈`, in a label or inside one.
/// The tree does not keep where a label is written.
#[derive(Debug, Clone, PartialEq)]
pub struct TypeName {
    pub name: String,
    pub span: Span,
    /// Whether it is a type: the language's own, or one its file declares.
    /// Any other name is the class of that name.
    pub declared: bool,
}

/// The statements of an `if`, a `loop`, a handler or a linked file, and where
/// each one starts, as `Program::starts` is for the top level. It reads as
/// the list of statements it holds.
#[derive(Debug, Clone, Default)]
pub struct Body {
    pub statements: Vec<Stmt>,
    /// Char offset where each statement begins, parallel to `statements`, or
    /// empty for a body built by hand.
    pub starts: Vec<u32>,
    /// `Program::type_names`, for a linked file; empty for any other body.
    pub type_names: Vec<TypeName>,
}

impl std::ops::Deref for Body {
    type Target = [Stmt];
    fn deref(&self) -> &[Stmt] {
        &self.statements
    }
}

impl<'a> IntoIterator for &'a Body {
    type Item = &'a Stmt;
    type IntoIter = std::slice::Iter<'a, Stmt>;
    fn into_iter(self) -> Self::IntoIter {
        self.statements.iter()
    }
}

impl From<Vec<Stmt>> for Body {
    fn from(statements: Vec<Stmt>) -> Self {
        Body {
            statements,
            starts: Vec::new(),
            type_names: Vec::new(),
        }
    }
}

/// What a body does, not where it was written.
impl PartialEq for Body {
    fn eq(&self, other: &Self) -> bool {
        self.statements == other.statements
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    /// `name = expr` — the only assignment form, and the only way a name
    /// comes into being.
    ///
    /// It searches outward for a visible binding and updates it; finding
    /// none, it introduces one in the current scope. There is no keyword to
    /// choose between the two because there is nothing to choose: **a
    /// declaration may never use a name that is already visible** (no
    /// shadowing, anywhere), so at most one of the two readings is ever
    /// available.
    ///
    /// That rule is why there is no `let`, and it is checked before either
    /// backend runs (`verify.rs`) so both refuse the same programs.
    Assign {
        name: String,
        /// Optional label from `name ∈ Label`. Runtime assignment remains
        /// dynamic; `code check` is the strict consumer of this contract.
        annotation: Option<Label>,
        value: Expr,
        /// Source extent of the assignment boundary, when parsed from source.
        span: Option<Span>,
    },
    /// `assert expr` — `expr` must evaluate to a `Bool`; `false` or any
    /// other kind aborts the program (interpreter: `Err`; compiled binary:
    /// `code_runtime_error` + exit 1). Silent on success — no output, no
    /// binding. `assert` is a reserved word, not a callable/expression.
    Assert(Expr),
    /// `if condition { body }` — no `else`, ever (deliberate language
    /// decision, not a missing feature). `condition` must be `Bool`.
    /// `body` runs in its own scope (see memory `new-code-if-scoping` and
    /// `new-code-let-keyword`): a `let` inside always creates a binding
    /// local to `body`, even shadowing a same-named outer one; a bare
    /// (`let`-less) assignment always mutates an existing outer binding
    /// (visible after the `if`, whether or not the branch actually ran —
    /// an untaken branch simply leaves it unchanged), and is an error if
    /// no such outer binding exists.
    If { condition: Expr, body: Body },
    /// `loop [var[, index] over iterable] [get name [= init]] { body }` —
    /// the language's only iteration construct.
    ///
    /// Both clauses are independent and optional, which is what makes one
    /// statement cover every form:
    ///
    /// ```text
    /// loop v over xs { }                 -- iterate
    /// loop k, v over xs { }              -- iterate with key
    /// loop { }                           -- until `break`
    /// loop v over xs get sum = 0 { }     -- accumulate
    /// loop v over xs get out = [] { }    -- ... which is also how you collect
    /// ```
    ///
    /// **The law: `loop k, v over X` guarantees `X[k] = v`**, for both
    /// containers `over` accepts — an `Array` or an `Object` (see
    /// `Expr::Index`'s doc comment). An array's key is its `Number` position; an object's key is
    /// its `Str` field name. `[]` and `loop` are therefore the same lookup
    /// viewed two ways, which is the whole reason to tie them together: one
    /// rule to learn, one place each backend can get it wrong.
    ///
    /// Loop variable names **right-align** against `(key, value)`: one name
    /// binds the value (`loop v over xs`), two bind key then value (`loop k,
    /// v over xs`), so the common one-name case never has to say `loop _, item
    /// over xs` and a lone name always means the same slot.
    ///
    /// There is no `while`; a bare `loop` is how an unbounded loop is written,
    /// and one whose `break` is never reached hangs.
    ///
    /// Domain enumeration (`loop x { }` over a variable's possibility space)
    /// is *not* coming back: it enumerated a constraint domain, and this
    /// language has none.
    Loop {
        /// `None` is the bare `loop { }`. Grouped into one struct rather
        /// than three fields that would have to agree: there is no such
        /// thing as an iterable without a variable, or vice versa.
        over: Option<LoopOver>,
        body: Body,
    },
    /// `continue` — skips the rest of this iteration and starts the next
    /// one. In a `loop ... over`, that means the next element; in a bare
    /// `loop { }`, it re-enters the body immediately. Rejected outside a
    /// loop at *parse* time, exactly like `Break`.
    Continue,
    /// `link "path"` / `link "path" as alias` — names what the program has
    /// one of: the first link of a file or a module opens it, and every other
    /// one is of the same. `link new "path"` opens one of its own. Top-level
    /// only.
    ///
    /// `loader.rs` settles which is which before either backend sees the
    /// program: the link that opens something becomes an `Import` or an
    /// `ImportNative` where it stands, and what is left here is a link of a
    /// `.code` file that another one opened (`opened`).
    ///
    /// The path is a quoted string rather than a bare `a/b` path, matching
    /// how object keys must also be quoted. It also keeps working when the
    /// target is a native module, whose names carry extensions (`.so`,
    /// `.wasm`) that a bare-path lexer rule would have to special-case.
    Link {
        path: String,
        alias: Option<String>,
        new: bool,
        uses: Vec<Use>,
        /// The number of the file it is of (`Import::file`), put here by
        /// `loader.rs`.
        opened: Option<usize>,
    },
    /// A resolved `Link`, produced only by `loader.rs`.
    ///
    /// Runs `body` in its own scope, then binds the names in `exports`:
    /// with an alias, gathered into an object (so `alias.name` is ordinary
    /// field access, needing no new lookup rule); without one, defined in
    /// the enclosing scope, where a collision is an error rather than
    /// silent shadowing across a module boundary.
    ///
    /// A module's names never leave it — `export` was removed
    ///  — so an `alias` binds an empty object and a link without
    /// one introduces nothing. What a link reaches is the module's
    /// handlers, by that name (`EmitTarget::File`).
    Import {
        alias: Option<String>,
        body: Body,
        /// Which linked file this is, numbered by the loader — the entry is
        /// 0 and every folded-in file gets the next number.
        ///
        /// A file's top level is a world of its own and its handlers live in
        /// it, so that world has to outlive the `link` that ran it: the
        /// statements are over, the handlers are not. This is the name the
        /// interpreter keeps it under (`Environment::file_scopes`). A `link
        /// new` of a file linked elsewhere is a number and a world of its own.
        file: usize,
        /// Whether it is a `link new`.
        new: bool,
        /// The source text and display name for spans in `body`.
        origin: crate::span::Origin,
    },
    /// A resolved native-module `Link` (`link "x.so" as x`), produced only
    /// by `loader.rs`. Unlike `Import`, there is no `body` to run — a
    /// native module's values come from its `code_module_vars` export, read
    /// at runtime by whichever backend is running, not from statements to
    /// execute.
    ///
    /// **The name is the module.** Everything that reads a program after
    /// `links.rs` knows a module by `alias`: every link of one module has the
    /// same, and no two modules do. Each that is opened is loaded from its
    /// own image of the file (`native.rs`'s `module_image`).
    ///
    /// `alias` is mandatory (unlike `Link`'s optional one): with no name,
    /// nothing could ever refer to the module again. It is bound to an
    /// *object* of the module's exported variables (so `alias.name` is
    /// ordinary field access, exactly like `Import`'s alias binding), and
    /// it is also the target `send ... to x` dispatches to. A module with
    /// no `code_module_vars` export binds `alias` to an empty object.
    ImportNative {
        alias: String,
        path: String,
        format: NativeFormat,
        /// Which of the program's modules it is, numbered by the loader.
        module: usize,
        /// Whether this is the link that opens it. Another only names it.
        opens: bool,
        /// Whether it is a `link new`.
        new: bool,
        /// What this link uses for links of a module written in Code: its
        /// name for one, and what of this program that is then.
        uses: Vec<(String, EmitTarget)>,
    },
    /// `link <expr> as <alias>` written **inside a handler body** — an
    /// module bound while the program is already running.
    ///
    /// Kept separate from `Link`/`ImportNative` rather than folded into
    /// them, because the two differ in what is knowable and when.
    /// `loader.rs` resolves a top-level `link` before either backend sees
    /// the program: it maps the tidy spelling to a real file, recurses into
    /// `.code` sources, and detects cycles. None of that can happen here —
    /// the path is an arbitrary expression whose value does not exist until
    /// the handler runs. So the path is taken **as written**, with no search
    /// and no mapping, and only a `.so` is accepted: a `.code` source would
    /// mean adding handlers mid-run, and a `.a` is baked into the binary at
    /// link time and has nothing to open.
    ///
    /// `alias` is bound to an **address value** — an ordinary object
    /// `{ "_module": <n> }` naming a row in the runtime's table of open
    /// modules. Deliberately an ordinary value rather than a seventh
    /// value kind: the language has six JSON-shaped kinds and this changes
    /// none of them. The address is what `send ... to <alias>` dispatches
    /// through (`EmitTarget::Address`), and what `Unlink` closes.
    ///
    /// Without `new` it is the one opened from that path by such a link and
    /// not closed since, or else it opens it.
    LinkRuntime {
        alias: String,
        path: Expr,
        new: bool,
    },
    /// `unlink <expr>` — the symmetric half of `LinkRuntime`. Calls the
    /// module's release point (`code_module_release`, `code_abi.h` item
    /// 10) when it has one, unloads it, and invalidates the address, so a
    /// later `send` through the same value is a clean `Exception` rather
    /// than a call into unmapped code.
    ///
    /// Only ever closes a module opened by `LinkRuntime`. A top-level
    /// `link`'s module has no address to name it by and stays for the life
    /// of the process, exactly as before.
    Unlink(Expr),
    /// `send <particle> to <target> [get <name>]` — invokes a handler.
    /// Which one is chosen at **runtime**, by reading the particle's own
    /// `"_class"` field — never resolved at parse or compile time, even
    /// when `particle` is a literal `ClassName { ... }` written right here,
    /// so a particle built earlier, stored, and passed around dispatches
    /// exactly the same way a literal one does (see memory
    /// `new-code-particle`: that's the reason particles carry `_class` with
    /// them in the first place). Consistent with every other operand-type
    /// rule in this language: always a runtime check, never special-cased
    /// for the literal case (see ast.rs's `BinOp` doc comment).
    ///
    /// `get <name>` always **declares** a new binding, shadowing like
    /// `let` — never a reassignment, the same rule `Stmt::Import`'s alias
    /// follows. Omitting it runs the handler and discards the result.
    Send {
        particle: Expr,
        target: EmitTarget,
        result: Option<EmitResult>,
        /// Whether the lines straight under it ask its answer about
        /// `Exception` (`failures.rs`). Where none does, a failure is not an
        /// answer: it goes up from here.
        asked: bool,
        /// Source extent of the complete `send` boundary, when parsed from
        /// source.
        span: Option<Span>,
    },
    /// `emit <particle> [to <target>]` — an event. The code after it goes on:
    /// it is handled when the whole job at hand is done, in the order things
    /// were emitted, and nothing comes back. Without a target everyone who
    /// handles the class gets it, which may be nobody.
    Emit {
        particle: Expr,
        target: Option<EmitTarget>,
        span: Option<Span>,
    },
    /// `Exception { message ∈ String, … } =>` at the end of a handler's body:
    /// takes whatever went wrong above it in that handler. The last statement
    /// of the body, at most one, which the parser sees to.
    ///
    /// It runs in the handler's own scope, so it reads what the body had
    /// worked out by then; a name the body had not come to is null. What it
    /// returns is the handler's answer.
    OnFailure {
        fields: Vec<Field>,
        open: bool,
        body: Body,
    },
    /// `pass` — does nothing: `if r ∈ Exception, pass`.
    Pass,
    /// `break` — exits the innermost enclosing `Loop` immediately, skipping
    /// the rest of that iteration's body. `break` outside any loop is a
    /// *parse* error rather than a later check, so the interpreter and the
    /// compiler reject it identically without either needing its own rule.
    Break,
    /// `ClassName { fields } =>` and a body — a handler written in the
    /// language itself, rather than in C (core) or a native module.
    ///
    /// **Top level only**, like `Link`: what a file handles is not
    /// something a block can add to conditionally. A second definition of the
    /// same class in one file is an error rather than a silent override — the
    /// same rule duplicate `link`s follow. Another file may handle it too
    /// (`apart.rs`).
    ///
    /// `fields` gives the body's names a declaration site. An optional `∈ Type`
    /// annotation records a gradual contract for the field; the runtime still
    /// permits missing or dynamically typed values, while `code check` can
    /// validate statically known calls. Listing the fields mirrors the literal
    /// that constructs the particle, so an implicit binding would not be the
    /// one name in the language that appears from nowhere.
    ///
    /// A listed field the particle doesn't carry is null, the same answer
    /// `.field` gives for an absent member. Everything *not* listed is
    /// simply unreachable from the body; the particle itself is never bound
    /// to a name.
    ///
    /// The body's *enclosing* scope is the top level, so it reads and
    /// reassigns top-level bindings and linked module aliases (a handler
    /// with no access to an alias could never print, since `link` is
    /// top-level too). Ordinary `let` rules apply inside: `let` declares a
    /// local, bare `name = ...` reaches outward.
    HandlerDef {
        class_name: String,
        fields: Vec<Field>,
        /// `…` ends the list: a particle may carry more than it names. Without
        /// it one that does is refused, as by an object label.
        open: bool,
        body: Body,
    },
    /// `return <particle>` — ends a handler body early with that result.
    ///
    /// The value must be a **particle** (an object carrying `_class`), so
    /// every `get` result has a class to test with `∈`. That is the same
    /// reason core handlers were changed to return particles rather than
    /// bare values. A body that never returns yields null, which is not an
    /// error: plenty of handlers exist for their effect, `Print` among them.
    ///
    /// Outside a handler it is a *parse* error, exactly like `Break` outside
    /// a loop, so both backends reject it without either needing a rule.
    Return {
        value: Expr,
        /// Source extent of the complete `return` boundary, when parsed from
        /// source.
        span: Option<Span>,
    },
    /// `type Color = "red" ∪ "green" ∪ "blue"` — a name for a set of values,
    /// for labels and `∈`. Top level only; it runs nothing.
    TypeDef { name: String, label: Label },
}

/// One entry in a field list — a handler's `Class { a, b as c }` and an
/// `send`'s `get { a, b as c }` share this shape, because they are the same
/// question asked of the same kind of value: which of a particle's fields
/// does this scope want, and under what names.
///
/// `as` exists because the two names answer to different people. `field` is
/// the sender's — it has to match what the particle carries. `name` is the
/// reader's, and a body is entitled to a word that fits it: a handler taking
/// `current` and `password` reads far better as `current_password` and
/// `new_password` inside, and before `as` the only ways to get that were to
/// rename the wire field or to open the body with a row of `let`s.
///
/// Without `as` the two are the same string, which is every field list
/// written before this existed.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    /// The particle's own field name — what is looked up.
    pub field: String,
    /// What this scope calls it.
    pub name: String,
    /// Optional label from `field ∈ Label`. `code check` reports a missing
    /// typed field at a statically known handler boundary.
    pub annotation: Option<Label>,
    /// Source range of the field declaration or `get` field, when parsed from
    /// source.
    pub span: Option<Span>,
}

/// What a `∈` label says a value is: what a handler's field
/// list promises about what arrives, to the last leaf, and what a variable's
/// label promises about what it holds.
#[derive(Debug, Clone, PartialEq, Hash)]
pub enum Label {
    /// One of the six types, `Any`, `Particle`, a `type`'s name, or a
    /// particle class: `Number`, `Color`, `Point`. A capitalised name no
    /// `type` declares is the particles of that class.
    Named(String),
    /// `{ x ∈ Number, y ∈ Number }` — an object with these fields, each
    /// labelled in turn. A field the label does not name is not part of it.
    Fields(Vec<(String, Label)>),
    /// `{ _class ∈ String, … }` — an object with at least these fields; it
    /// may have others.
    Open(Vec<(String, Label)>),
    /// `Array of Label` — a list whose every element fits.
    ArrayOf(Box<Label>),
    /// `Object of Label` — a map: any names, every value fits.
    ObjectOf(Box<Label>),
    /// `String ∪ Element` — a value that fits any one of these.
    Union(Vec<Label>),
    /// `"red"`, `3`, `true` — the set of just that value.
    Value(LabelValue),
}

/// A value written in a label (`Label::Value`).
#[derive(Debug, Clone, PartialEq)]
pub enum LabelValue {
    Str(String),
    Number(f64),
    Bool(bool),
}

impl std::hash::Hash for LabelValue {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        match self {
            LabelValue::Str(text) => text.hash(state),
            // -0 and 0 are equal.
            LabelValue::Number(n) => (n + 0.0).to_bits().hash(state),
            LabelValue::Bool(b) => b.hash(state),
        }
    }
}

impl LabelValue {
    /// The type the value is one of.
    pub fn kind(&self) -> ValueKind {
        match self {
            LabelValue::Str(_) => ValueKind::String,
            LabelValue::Number(_) => ValueKind::Number,
            LabelValue::Bool(_) => ValueKind::Boolean,
        }
    }

    fn spelling(&self) -> String {
        match self {
            LabelValue::Str(text) => written(text),
            LabelValue::Number(n) => crate::value::Value::Number(*n).to_string(),
            LabelValue::Bool(b) => b.to_string(),
        }
    }
}

/// Whether `name` is a class's or a type's: it starts with a capital, in any
/// alphabet that has them. Every other name is a variable's.
pub fn names_class(name: &str) -> bool {
    name.starts_with(char::is_uppercase)
}

/// The class, where that is all `fields` say and a label can name it.
fn only_class(fields: &[(String, Label)]) -> Option<&str> {
    let [(field, Label::Value(LabelValue::Str(class)))] = fields else {
        return None;
    };
    let named = names_class(class)
        && class.chars().all(|c| c.is_alphanumeric() || c == '_')
        && !crate::types::is_predefined(class);
    (field == "_class" && named).then_some(class)
}

/// A label's spelling, short enough to read in a message: a long one with how
/// many fields each `{ … }` names in the place of the fields.
pub fn in_a_sentence(spelling: &str) -> String {
    if spelling.chars().count() <= 120 {
        return spelling.to_string();
    }
    let mut out = String::new();
    let mut depth = 0;
    let mut fields = 0;
    for c in spelling.chars() {
        match c {
            '{' => {
                if depth == 0 {
                    fields = 0;
                }
                depth += 1;
            }
            '}' => {
                depth -= 1;
                if depth == 0 {
                    let s = if fields == 1 { "" } else { "s" };
                    out.push_str(&format!("{{ {fields} field{s} }}"));
                }
            }
            '∈' if depth == 1 => fields += 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

impl Label {
    /// The label as it is written, one canonical way.
    pub fn spelling(&self) -> String {
        match self {
            Label::Named(name) => name.clone(),
            // The particles of a class go by its name.
            Label::Open(fields) if only_class(fields).is_some() => {
                only_class(fields).unwrap_or_default().to_string()
            }
            Label::Fields(fields) | Label::Open(fields) => {
                let mut inner: Vec<String> = fields
                    .iter()
                    .map(|(name, label)| format!("{} ∈ {}", field_name(name), label.spelling()))
                    .collect();
                if matches!(self, Label::Open(_)) {
                    inner.push("…".to_string());
                }
                if inner.is_empty() {
                    "{}".to_string()
                } else {
                    format!("{{ {} }}", inner.join(", "))
                }
            }
            Label::ArrayOf(inner) => format!("Array of {}", inner.spelling_as_part()),
            Label::ObjectOf(inner) => format!("Object of {}", inner.spelling_as_part()),
            Label::Union(members) => members
                .iter()
                .map(|member| member.spelling())
                .collect::<Vec<_>>()
                .join(" ∪ "),
            Label::Value(value) => value.spelling(),
        }
    }

    /// The spelling where a union must be bracketed to stay one part:
    /// `Array of (String ∪ Element)`.
    fn spelling_as_part(&self) -> String {
        match self {
            Label::Union(_) => format!("({})", self.spelling()),
            _ => self.spelling(),
        }
    }
}

impl Label {
    /// `self`, or null: `String ∪ Null`. `Any` has null in it.
    pub fn or_null(self) -> Label {
        let null = Label::Named("Null".to_string());
        match self {
            Label::Named(name) if name == "Any" || name == "Null" => Label::Named(name),
            Label::Union(members) if members.contains(&null) => Label::Union(members),
            Label::Union(mut members) => {
                members.push(null);
                Label::Union(members)
            }
            one => Label::Union(vec![one, null]),
        }
    }

    /// `self` without null, and whether it had it. `None` when null is all
    /// there is.
    pub fn without_null(self) -> (Option<Label>, bool) {
        let null = Label::Named("Null".to_string());
        match self {
            one if one == null => (None, true),
            Label::Union(mut members) if members.contains(&null) => {
                members.retain(|member| *member != null);
                match members.len() {
                    0 => (None, true),
                    1 => (members.pop(), true),
                    _ => (Some(Label::Union(members)), true),
                }
            }
            one => (Some(one), false),
        }
    }

    /// One label that both `self` and `other` fit, as narrow as that can be:
    /// the same kind stays itself, two objects take every field either has
    /// (`∪ Null` when the other lacks it), two lists merge their elements,
    /// null adds `∪ Null`; anything else is `Any`.
    pub fn merge(self, other: Label) -> Label {
        let any = || Label::Named("Any".to_string());
        let (a, null_a) = self.without_null();
        let (b, null_b) = other.without_null();
        if null_a || null_b {
            return match (a, b) {
                (Some(a), Some(b)) => a.merge(b).or_null(),
                (Some(one), None) | (None, Some(one)) => one.or_null(),
                (None, None) => Label::Named("Null".to_string()),
            };
        }
        let (Some(a), Some(b)) = (a, b) else {
            return any();
        };
        match (a, b) {
            (a, b) if a == b => a,
            (Label::Named(a), _) | (_, Label::Named(a)) if a == "Any" => any(),
            (Label::ArrayOf(a), Label::ArrayOf(b)) => Label::ArrayOf(Box::new(a.merge(*b))),
            (Label::ObjectOf(a), Label::ObjectOf(b)) => Label::ObjectOf(Box::new(a.merge(*b))),
            (Label::Fields(mut a), Label::Fields(b)) => {
                for (name, label) in &mut a {
                    if !b.iter().any(|(other, _)| other == name) {
                        *label = label.clone().or_null();
                    }
                }
                for (name, label) in b {
                    match a.iter().position(|(existing, _)| *existing == name) {
                        Some(at) => {
                            let merged = a[at].1.clone().merge(label);
                            a[at].1 = merged;
                        }
                        None => a.push((name, label.or_null())),
                    }
                }
                Label::Fields(a)
            }
            (Label::Value(a), Label::Value(b)) if a.kind() == b.kind() => {
                Label::Named(a.kind().name().to_string())
            }
            (Label::Fields(fields), Label::ObjectOf(values))
            | (Label::ObjectOf(values), Label::Fields(fields)) => Label::ObjectOf(Box::new(
                fields
                    .into_iter()
                    .fold(*values, |acc, (_, label)| acc.merge(label)),
            )),
            _ => any(),
        }
    }
}

/// A field name as a label writes it: bare when it reads back as that one
/// name, quoted otherwise (`"aria-label"`, `"$ref"`, a word like `to`) — the
/// way an object literal writes such a key.
pub fn field_name(name: &str) -> String {
    let bare = crate::lexer::tokenize(name).is_ok_and(|lexed| {
        matches!(lexed.tokens.first(), Some(crate::lexer::Token::Ident(word)) if word == name)
            && lexed.tokens[1..]
                .iter()
                .all(|t| matches!(t, crate::lexer::Token::Newline | crate::lexer::Token::Eof))
    });
    if bare {
        return name.to_string();
    }
    written(name)
}

/// `text` as a string literal: a character that would not be seen in the
/// source is spelled out.
pub(crate) fn written(text: &str) -> String {
    let mut quoted = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '$' => quoted.push_str("\\$"),
            '\n' => quoted.push_str("\\n"),
            '\t' => quoted.push_str("\\t"),
            '\r' => quoted.push_str("\\r"),
            other if other.is_control() => {
                quoted.push_str(&format!("\\u{{{:x}}}", other as u32));
            }
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    quoted
}

impl std::fmt::Display for Label {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.spelling())
    }
}

/// What a `send`'s `get` clause binds.
///
/// `get` itself stays optional (`Stmt::Send`'s `result` is an `Option`): an
/// emit whose answer nobody wants names nothing at all, and the handler still
/// runs.
#[derive(Debug, Clone, PartialEq)]
pub enum EmitResult {
    /// `get name` — the whole answer, under one name.
    Whole(String),
    /// `get { field [as name], ... }` — fields of the answer, each under its
    /// own name, and nothing holding the answer itself.
    ///
    /// Reading one is exactly `.field`, deliberately: an absent field is
    /// null, and an answer that is not an object is an error. That means
    /// `get { value }` is `get r` followed by `let value = r.value` in every
    /// respect including how it fails — and, since an `Exception` *is* an
    /// object, that a failed emit destructures into nulls rather than
    /// announcing itself. Ask for the answer whole when you mean to look at
    /// it (`assert`, or `∈ Exception`).
    Fields(Vec<Field>),
}

/// The `[key,] value over iterable` half of a `Stmt::Loop`. Field order
/// mirrors source order — `key` (when present) comes first in both.
#[derive(Debug, Clone, PartialEq)]
pub struct LoopOver {
    /// `loop key, value over ...` — each container's key, per the law on
    /// `Stmt::Loop`: a `Number` position for an `Array`, a `Str` field name
    /// for an `Object`. `None` when only one name was written (`loop value
    /// over ...`), in which case the key is computed and discarded, not
    /// omitted from the container.
    pub key: Option<String>,
    /// Scoped and shadowing exactly like `key`.
    pub value: String,
    /// Evaluated *once*, before the first iteration, and must be an `Array`
    /// or an `Object` — any other kind is a runtime type error, the same
    /// rule `Field`/`Index` follow.
    pub iterable: Expr,
}

/// `use mine for its`, under a link: the linked file's own link named `its`
/// is of what this file calls `mine`, instead of what it says itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Use {
    pub mine: String,
    pub its: String,
    /// Where the line starts.
    pub at: u32,
}

/// Which format a resolved `Stmt::ImportNative` came from — produced by
/// `loader.rs` (`Dynamic`/`Static`) or, for `crates/code-wasm`, its own
/// resolver (`JsBridge`) — consumed differently by each backend
/// (interpreter.rs refuses `Static` outright; codegen.rs is the only one
/// that can act on it; `JsBridge` never reaches codegen.rs at all).
#[derive(Debug, Clone, PartialEq)]
pub enum NativeFormat {
    /// `.so` — `dlopen`/`dlsym` at runtime, in both `code run` and `code
    /// build`. The module is self-contained (its own copy of the runtime),
    /// so a call across the boundary needs a deep copy both ways — see
    /// `code_abi.h`.
    Dynamic,
    /// `.a` — linked straight into the host binary by `cc`, `code build`
    /// only (there is no `dlopen` for a static archive). The module shares
    /// the host's own runtime, so no copy is needed either way; `prefix` is
    /// what `loader.rs` found by running `nm` on the archive, the module
    /// author's chosen unique name for `<prefix>_code_module_dispatch` /
    /// `_code_module_abi_version` / (optionally) `_code_module_vars`. See
    /// `code_abi.h`'s "`.a` static modules" section.
    Static {
        prefix: String,
        has_vars: bool,
        /// Whether the archive exports `<prefix>_code_module_set_inbound` —
        /// optional, exactly like `has_vars`, and the thing that lets a `.a`
        /// speak first rather than only answer.
        has_inbound: bool,
        /// Whether it exports `<prefix>_code_module_inbound_reply` — the
        /// other half of speaking first: hearing what the program answered.
        has_reply: bool,
        /// Whether it exports `<prefix>_code_module_set_inbound_to` and
        /// `_inbound_reply_to`: it pushes with a number of its own beside the
        /// particle, and hears the answer with it (`code_abi.h` item 15).
        has_reply_to: bool,
        /// Whether it exports `<prefix>_code_module_instance_new` and
        /// `_instance_dispatch` (`code_abi.h` item 13): then every alias
        /// linking it gets an instance of its own.
        has_instances: bool,
        /// Whether it exports `<prefix>_code_module_instance_set_inbound`:
        /// then each alias's queue is handed to its own instance.
        has_instance_inbound: bool,
        /// Whether it exports `<prefix>_code_module_stateless` (item 12):
        /// then two aliases may share it as it is.
        stateless: bool,
        /// Whether it exports `<prefix>_code_module_serving`: a module that
        /// holds the program open while it works, as a `.so` does.
        has_serving: bool,
    },
    /// A `crates/code-wasm`-only format: the alias dispatches to a plain
    /// synchronous JS callback (JSON string in, JSON string out) that the
    /// embedding JS host must have already registered — via
    /// `Environment::link_module` — before the program ever starts running.
    /// There is no file to open and nothing to resolve at the point this
    /// statement executes; the interpreter only checks the alias is present.
    /// Carries no payload — the alias on `Stmt::ImportNative` itself is the
    /// only thing needed to look it up. Never produced by `loader.rs`'s own
    /// `FilesystemResolver`/`NoModules`, and never reaches codegen.rs (there
    /// is no `code build` in a browser).
    JsBridge,
}

/// `send`'s `to` clause. `Core` is the compiled-in handler set (`core` is
/// its own reserved word — see `Stmt::Send`'s doc comment). `Module` names a
/// `link`ed native module by its (mandatory) alias — resolved against
/// whatever `link "....so" as <alias>` bound, at runtime, not parse time
/// (an undefined alias is a runtime error, matching every other name lookup
/// in this language).
#[derive(Debug, Clone, PartialEq)]
pub enum EmitTarget {
    Core,
    /// A name after `to`, as it is written: of what the file links, or of a
    /// variable holding the **address** a `link` inside a handler answered
    /// (`Stmt::LinkRuntime`). The file's own links come first, then its
    /// variables, and then the links of the file that links it (`links.rs`).
    /// Nothing of these is refused before the run.
    ///
    /// One that is a linked `.code` file's is `File` once the program is put
    /// together; what is left here is a native module's, or a variable.
    Module(String),
    /// `to this`, the file it is written in, as the parser leaves it. `File`
    /// once the program is put together.
    This,
    /// `emit … to base`, the files that link the one it is written in, as the
    /// parser leaves it: every file is parsed on its own. Who they are is in
    /// `entry::Entries` once the program is put together.
    Base,
    /// One of the program's own files: what `to this` and the name
    /// of a linked `.code` file all come to (`links::settle`). Only its own
    /// handlers are in reach there, and none of a file it links.
    File(ToFile),
}

/// See `EmitTarget::File`.
#[derive(Debug, Clone, PartialEq)]
pub struct ToFile {
    pub file: usize,
    /// As it is written: `this`, `base` or the link's name.
    pub to: String,
    /// The handler there of what is sent, where its class is written out: its
    /// class, or the name it is told apart by (`apart.rs`).
    pub handler: Option<String>,
}

impl EmitTarget {
    /// Whether this is a file of the program, and no module.
    pub fn is_file(&self) -> bool {
        matches!(
            self,
            EmitTarget::This | EmitTarget::Base | EmitTarget::File(_)
        )
    }

    /// The program's own handler that `particle` goes to, where that is known.
    pub fn handler<'a>(&'a self, particle: &'a Expr) -> Option<&'a str> {
        match self {
            EmitTarget::File(to) => to.handler.as_deref(),
            EmitTarget::This => crate::entry::class_sent(particle),
            _ => None,
        }
    }

    /// How a trace names it: a file of the program by its name is
    /// `file:<name>`, and a native module `module:<name>`.
    pub fn traced(&self) -> String {
        match self {
            EmitTarget::Core => "core".to_string(),
            EmitTarget::This => "this".to_string(),
            EmitTarget::Base => "base".to_string(),
            EmitTarget::File(to) if to.to == "this" || to.to == "base" => to.to.clone(),
            EmitTarget::File(to) => format!("file:{}", to.to),
            EmitTarget::Module(name) => format!("module:{}", crate::links::written(name)),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Number(f64),
    Str(String),
    /// `"hi $name"` — the parts of an interpolated string in source order,
    /// alternating `Expr::Str` literals and `Expr::Ident` splices. Parts are
    /// `Expr`s rather than a bespoke part type so there is exactly one thing
    /// to evaluate: an interpolated name is an ordinary variable reference,
    /// and gets `verify_defined`'s undefined check and both backends' name
    /// lookup for free.
    ///
    /// Only built when the string actually contains a `$` — a plain literal
    /// stays `Str`, so the common case gains no node and no allocation.
    ///
    /// Rendering is *not* uniform across kinds, deliberately: a `Str` part
    /// splices in bare, since quoting it would make `"$s"` read `"hi"`
    /// instead of `hi`, and that is the whole point of interpolation. Every
    /// other kind renders as the compact JSON `Value`'s `Display` produces —
    /// which means a string *nested* inside an interpolated array or object
    /// does keep its quotes. Interpolation is therefore total: no value is
    /// uninterpolable.
    Interpolated(Vec<Expr>),
    Bool(bool),
    Null,
    /// A reference to a previously-bound name.
    Ident(String),
    Array(Vec<Expr>),
    /// Insertion-ordered `key: value` pairs — keys are always string
    /// literals, values are any expression (which may itself reference a
    /// variable, unlike strict JSON).
    Object(ObjectLiteral),
    /// `expr.field` — reading a field. Writing one (`fish.x = 1`) is
    /// `Expr::SetAt`.
    ///
    /// `.` **requires an object** and `[]` **requires an array or an
    /// object** (`obj[key]` is a *computed*
    /// field read, which `.` can never offer since its name is always a
    /// bare identifier): anything else is a runtime error, so a mistake
    /// like `"abc".length` is not hidden.
    ///
    /// A member that is merely *absent* is still null, though: `obj.nope`,
    /// `obj["nope"]` and `arr[99]` (and a non-integer or negative array index)
    /// evaluate to null rather than erroring (a key of the wrong type, null
    /// too, is an error) — the operand *kind* is
    /// right, the lookup simply found nothing. That half is load-bearing —
    /// reading a name a module did not export goes through an alias object
    /// as a missing field, and `link_default_private.code` asserts it is
    /// null.
    Field(Box<Expr>, String),
    /// `expr[index]` — same read-only scope, and the same
    /// wrong-kind-errors / absent-member-is-null split as `Field`. `index`
    /// is itself an expression, not restricted to a literal: against an
    /// `Array` it must be a `Number` (the same rule `Stmt::Loop`'s `key`
    /// produces), against an `Object` a `Str` (an object's field name) —
    /// see `Stmt::Loop`'s doc comment for the law tying this to `loop k, v
    /// over X`.
    Index(Box<Expr>, Box<Expr>),
    /// `value[from, to]` — the elements from `from` up to but not including
    /// `to`, as a new array. Half-open so that `xs[0, length]` is the whole
    /// of it and `xs[0, length - 1]` is everything but the last.
    ///
    /// Both bounds are clamped rather than refused: an index past the end
    /// already answers null (see `Index`), so a slice past the end answers
    /// the part that is there. `from` at or after `to` is the empty array.
    Slice {
        value: Box<Expr>,
        from: Box<Expr>,
        to: Box<Expr>,
    },
    /// How many elements the value has — the `length` an index may name.
    ///
    /// Not spellable on its own. The parser builds it only where `length`
    /// appears **inside** an index, substituting the container being indexed
    /// as the operand: `pending[length - 1]` becomes
    /// `pending[LengthOf(pending) - 1]`. That works because expressions here
    /// are pure — there are no calls and `send` is a statement — so naming
    /// the container twice cannot mean anything different the second time.
    LengthOf(Box<Expr>),
    /// `base` with one part replaced: what `fishes[5].x = v`, `xs[i] = v`
    /// and `fish.x += 1` mean. Not spellable as an
    /// expression — the parser builds it only as the value of an assignment
    /// to the same name, so `fishes[5].x = v` is `fishes = SetAt(fishes,
    /// [5, "x"], v)` and every rule about assignment applies unchanged.
    ///
    /// `path` holds each step's key: a `.field` step is its name as a
    /// string, an `[i]` step is the index expression. Each step but the last
    /// must find an array element or an object field that is there; the last
    /// sets an element that exists or a field, adding it on the end when it
    /// is new. An array's index must be a whole number below its length —
    /// unlike a read, a write past the end is an error, since `+=` is how a
    /// list grows.
    ///
    /// Values still never change under anyone: the result is a new value,
    /// and only when nothing else holds a level is it changed where it
    /// stands (`code_set_at`).
    SetAt {
        base: Box<Expr>,
        path: Vec<Expr>,
        value: Box<Expr>,
    },
    Binary(Box<Expr>, BinOp, Box<Expr>),
    Unary(UnOp, Box<Expr>),
    /// `value ∈ Label` (see [`IsTest`]). It cannot fail: a value of another
    /// kind is a plain false, as with `=`. What stands on the right is a name
    /// or a label, never a variable.
    Is(Box<Expr>, IsTest),
    /// A value that has to be in a label: `value as Label`, and one looked at
    /// on its way to a place with a label, which `held.rs` puts where a value
    /// is not proven to fit, in the program the two backends run.
    Labelled(Box<Expr>, std::rc::Rc<Held>),
}

/// What a value is held to on its way to a place with a label.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    pub label: Label,
    /// The one type all of `label` is of, when there is one.
    pub kind: Option<ValueKind>,
    /// What the place says it takes: `'p.x' expects Number`.
    pub says: String,
    /// The place: `p.x`.
    pub named: String,
    /// Whether the program says so itself, with `as`.
    pub written: bool,
}

impl Expr {
    /// The expressions directly inside this one, in the order written.
    pub fn each_part<'a>(&'a self, see: &mut impl FnMut(&'a Expr)) {
        match self {
            Expr::Object(literal) => {
                for (key, value) in literal {
                    if let FieldKey::Computed(name) = key {
                        see(name);
                    }
                    see(value);
                }
            }
            Expr::Array(items) | Expr::Interpolated(items) => items.iter().for_each(see),
            Expr::Field(of, _)
            | Expr::LengthOf(of)
            | Expr::Unary(_, of)
            | Expr::Is(of, _)
            | Expr::Labelled(of, _) => see(of),
            Expr::Index(left, right) | Expr::Binary(left, _, right) => {
                see(left);
                see(right);
            }
            Expr::Slice { value, from, to } => {
                see(value);
                see(from);
                see(to);
            }
            Expr::SetAt { base, path, value } => {
                see(base);
                path.iter().for_each(&mut *see);
                see(value);
            }
            Expr::Number(_) | Expr::Str(_) | Expr::Bool(_) | Expr::Null | Expr::Ident(_) => {}
        }
    }
}

/// Whether every way through `body`, a handler's, comes to a `return`, in the
/// part that takes its failures as well. Past an `if` it goes on; past a
/// `loop` that only a `break` ends, only where there is one.
pub(crate) fn always_answers(body: &[Stmt]) -> bool {
    fn breaks(body: &[Stmt]) -> bool {
        body.iter().any(|statement| match statement {
            Stmt::Break => true,
            Stmt::If { body, .. } => breaks(body),
            _ => false,
        })
    }
    let (body, last) = match body.split_last() {
        Some((Stmt::OnFailure { body: last, .. }, body)) => (body, Some(last)),
        _ => (body, None),
    };
    let returns = |body: &[Stmt]| {
        body.iter().any(|statement| match statement {
            Stmt::Return { .. } => true,
            Stmt::Loop {
                over: None, body, ..
            } => !breaks(body),
            _ => false,
        })
    };
    returns(body) && last.is_none_or(|last| returns(last))
}

impl Stmt {
    /// The expressions this statement evaluates itself, not those in the
    /// statements under it.
    pub fn each_expr<'a>(&'a self, see: &mut impl FnMut(&'a Expr)) {
        match self {
            Stmt::Assign { value, .. } | Stmt::Return { value, .. } => see(value),
            Stmt::Send { particle, .. } | Stmt::Emit { particle, .. } => see(particle),
            Stmt::Assert(value) | Stmt::Unlink(value) => see(value),
            Stmt::If { condition, .. } => see(condition),
            Stmt::Loop {
                over: Some(over), ..
            } => see(&over.iterable),
            _ => {}
        }
    }
}

/// What `∈` asks: whether the value is in a set. The parser settles which
/// kind of set, by the types the file declares.
#[derive(Debug, Clone, PartialEq)]
pub enum IsTest {
    /// One of the six value kinds: `x ∈ String`.
    Kind(ValueKind),
    /// `r ∈ Exception`, a name that is no type here: an object whose `_class`
    /// is that name.
    Class(String),
    /// Any other type: `c ∈ Color`, `c ∈ "red" ∪ "green"`,
    /// `p ∈ { x ∈ Number, … }`.
    Label(Label),
}

/// The six kinds a value can be — exactly JSON's, which is a commitment
/// rather than a coincidence (see docs/reference/values.md).
///
/// Named as the error messages already name them, so the language has one
/// vocabulary for a kind rather than two: what `∈` tests, what a type
/// mismatch reports, and what the reference lists are the same six words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    Number,
    String,
    Boolean,
    Null,
    Array,
    Object,
}

impl ValueKind {
    /// The name written in source, which is also the name in an error
    /// message. `None` for anything else — that is a particle class.
    pub fn parse(name: &str) -> Option<ValueKind> {
        Some(match name {
            "Number" => ValueKind::Number,
            "String" => ValueKind::String,
            "Boolean" => ValueKind::Boolean,
            "Null" => ValueKind::Null,
            "Array" => ValueKind::Array,
            "Object" => ValueKind::Object,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            ValueKind::Number => "Number",
            ValueKind::String => "String",
            ValueKind::Boolean => "Boolean",
            ValueKind::Null => "Null",
            ValueKind::Array => "Array",
            ValueKind::Object => "Object",
        }
    }

    /// The tag `runtime.c`'s `CodeTag` gives this kind — the two are one
    /// enum in two languages, and `code_is_kind` reads this number.
    pub fn tag(self) -> u64 {
        match self {
            ValueKind::Number => 0,
            ValueKind::String => 1,
            ValueKind::Boolean => 2,
            ValueKind::Null => 3,
            ValueKind::Array => 4,
            ValueKind::Object => 5,
        }
    }
}

/// Operand type rules:
/// - `Sub`/`Mul`/`Div`: `Number` only. `Div` by zero is a runtime error,
///   not `Infinity` — the value model is JSON, which has no way to
///   represent that.
/// - `Add` is the one overloaded operator:
///   - `Number + Number` adds, `Str + Str` concatenates.
///   - A `Str` on *either* side (opposite a non-container) is string
///     concatenation: the other operand renders exactly as string
///     interpolation would render it, so `"n=" + 1` is `"n=1"`,
///     `1 + "!"` is `"1!"`. Null is not text: `"x" + null` is an error,
///     and `"$x"` writes it out. `Str` opposite an
///     `Array` or `Object` is *not* this case — the array-element rule
///     below claims the array pairing, and `Str + Object` stays a type
///     error (an object has no bare form to splice).
///   - `Array + Array` concatenates.
///   - With exactly *one* array operand, the other is a single element:
///     `[1,2] + 3` is `[1,2,3]` and `0 + [1,2]` is `[0,1,2]`. Any value
///     kind can be the element, so `[1] + [[2]]` appends an array as one
///     item (`[1,[2]]`) while `[1] + [2]` still concatenates (`[1,2]`) —
///     the two-array case is checked first, which is what keeps that
///     distinction available at all.
///   - `Object + Object` merges: the result holds every field of both. A field *both*
///     sides name takes the right operand's value in the left operand's
///     position — order is part of an object's identity here, since `Eq`
///     compares fields pairwise in order. There is no one-object-operand
///     case to match the array one: an array can absorb a bare value as an
///     element, but an object has no key to file it under, so
///     `{a = 1} + 3` stays an error. With one array operand and one
///     object, the array case above still wins and the object is a single
///     element (`[1] + {k = 2}` is `[1, {k = 2}]`).
///   - Everything else — `Number + Bool`, `Bool + Null`, `Str + Object`,
///     and so on — is a runtime type error.
///
/// `name += expr` is sugar for `name = name + expr`, rewritten by the
/// parser (see `Stmt::Assign`), so it inherits every rule above and needs
/// no support of its own anywhere downstream. It is the only compound
/// assignment operator — there is no `-=`, `*=`, or `/=`.
/// - `Eq` (`=`) / `Ne` (`≠`): well-defined for *any* two values, including
///   mismatched kinds (`1 = "1"` is simply `false`, never an error) — deep
///   structural equality.
/// - `Lt` (`<`) / `Gt` (`>`) / `Le` (`≤`) / `Ge` (`≥`): `Number` only.
///   Everything else — strings included, so no lexicographic ordering —
///   is a runtime type error.
/// - `And`/`Or`: `Bool` only, short-circuiting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    And,
    Or,
}

impl BinOp {
    /// How the operator is spelled in source — and, more to the point, in an
    /// error message. `Exception.message` is a value a program can read, so the
    /// two backends have to word the same failure identically; `runtime.c`
    /// only ever had the symbol, and this is what lets the interpreter stop
    /// printing `Debug`'s `Add` where the compiled program said `'+'`.
    /// `tests/message_parity.rs` is what actually holds them together.
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Eq => "=",
            BinOp::Ne => "≠",
            BinOp::Lt => "<",
            BinOp::Gt => ">",
            BinOp::Le => "≤",
            BinOp::Ge => "≥",
            BinOp::And => "and",
            BinOp::Or => "or",
        }
    }
}

/// `Neg` (`-x`): `Number` only. `Not`: `Bool` only. Both error on any other
/// operand type.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UnOp {
    Neg,
    Not,
}

/// `{ name = value, … }`: its fields in the order they are written, and the
/// labels some of them carry (`url ∈ String = …`), each with its field's
/// place in the list. It reads as the list of fields it holds; the labels
/// are for the checks before a program runs, and nothing looks at them after.
#[derive(Debug, Clone, Default)]
pub struct ObjectLiteral {
    pub fields: Vec<(FieldKey, Expr)>,
    pub labels: Vec<(usize, Label)>,
}

impl std::ops::Deref for ObjectLiteral {
    type Target = [(FieldKey, Expr)];
    fn deref(&self) -> &Self::Target {
        &self.fields
    }
}

impl<'a> IntoIterator for &'a ObjectLiteral {
    type Item = &'a (FieldKey, Expr);
    type IntoIter = std::slice::Iter<'a, (FieldKey, Expr)>;
    fn into_iter(self) -> Self::IntoIter {
        self.fields.iter()
    }
}

/// Fields nobody wrote a label on.
impl From<Vec<(FieldKey, Expr)>> for ObjectLiteral {
    fn from(fields: Vec<(FieldKey, Expr)>) -> Self {
        ObjectLiteral {
            fields,
            labels: Vec::new(),
        }
    }
}

/// The object it builds, not what is said of it.
impl PartialEq for ObjectLiteral {
    fn eq(&self, other: &Self) -> bool {
        self.fields == other.fields
    }
}

/// An object literal's field name: `{ a = 1 }`, `{ "a" = 1 }`, or
/// `{ "$name" = 1 }`.
///
/// Two shapes rather than one `Expr`, because the difference is what codegen
/// needs to know: a name written down is a constant the compiled program can
/// point at, and a name built from a string interpolation has to be produced
/// while the program runs. The interpreter treats them the same.
#[derive(Debug, Clone, PartialEq)]
pub enum FieldKey {
    /// Written down: a bare identifier, or a string with nothing to splice.
    Literal(String),
    /// An interpolated string — evaluated, and required to be a Str.
    Computed(Expr),
}

impl FieldKey {
    /// The name when it is known without running anything. `None` for a
    /// computed key.
    pub fn as_literal(&self) -> Option<&str> {
        match self {
            FieldKey::Literal(name) => Some(name),
            FieldKey::Computed(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::in_a_sentence;

    #[test]
    fn a_long_type_is_counted_in_a_message() {
        let point = "{ x ∈ Number, y ∈ Number }";
        assert_eq!(in_a_sentence(point), point);
        let ten = (0..10)
            .map(|i| format!("field{i} ∈ {point}"))
            .collect::<Vec<_>>();
        let long = format!("Array of {{ {} }} ∪ Null", ten.join(", "));
        assert_eq!(in_a_sentence(&long), "Array of { 10 fields } ∪ Null");
    }
}
