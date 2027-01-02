// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! What an editor asks about a place in a program: what may be written there,
//! what is written there, where else it is, and what renaming it changes.
//!
//! A class is looked for in every file, or in the one it is sent to, and a
//! variable in one. What a linked native
//! module takes and answers is what its manifest says.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use code::ast::{Label, Program, Stmt};
use code::diagnostics::ModuleContract;
use code::infer::{name_kinds, UNKNOWN};
use code::introspection::HandlerDescription;
use code::lexer::{tokenize, Token};
use code::types::Types;
use tower_lsp::lsp_types::*;

use crate::analysis::{self, Document, File};
use crate::index::{Emit, FieldGiven, Given, Handler, Index, Named, Particle, Place, Target};

pub struct Project {
    files: Vec<File>,
    /// The file asked about.
    here: usize,
    /// By file, and by what its `link` says.
    modules: HashMap<(usize, String), Option<ModuleContract>>,
    /// The `.code` files each links, by what its `link` says.
    sources: HashMap<(usize, String), usize>,
}

/// A place, in one of the files.
type At = (usize, Place);

/// What is written somewhere.
#[derive(Debug, Clone, PartialEq)]
enum Symbol {
    /// A variable: its file and its place in `bindings`.
    Variable(usize, usize),
    /// A handler or particle of the program.
    Class(String),
    /// A `type`, by the file it belongs to.
    Type(usize, String),
    /// A field of what a handler of the program takes.
    Field(String, String),
    /// A particle for a module, by file and `link` path.
    Theirs(usize, String, String),
    /// A field of one.
    TheirField(usize, String, String, String),
    /// A link, by file and place in `links`.
    Link(usize, usize),
}

/// One field a particle may have.
struct Taken {
    name: String,
    label: Option<String>,
}

/// The types of the language.
const LABELS: [&str; 8] = [
    "Any", "Array", "Boolean", "Null", "Number", "Object", "Particle", "String",
];

/// What the language itself answers.
const CORE: [&str; 4] = code::diagnostics::CORE_HANDLERS;

impl Project {
    pub fn of(documents: &HashMap<Url, Document>, uri: &Url) -> Option<Project> {
        let (files, here) = analysis::project(documents, uri)?;
        let mut modules = HashMap::new();
        let mut sources = HashMap::new();
        for (at, file) in files.iter().enumerate() {
            let Ok(path) = file.uri.to_file_path() else {
                continue;
            };
            for link in &file.index.links {
                let name = &link.path.name;
                let source = analysis::linked_file(&file.uri, name);
                if let Some(of) = files
                    .iter()
                    .position(|one| Some(&one.uri) == source.as_ref())
                {
                    sources.insert((at, name.clone()), of);
                    continue;
                }
                if link.alias.is_none() {
                    continue;
                }
                let contract = code::module_install::linked_contract(&path, name);
                modules.insert((at, name.clone()), contract);
            }
        }
        let mut project = Project {
            files,
            here,
            modules,
            sources,
        };
        project.settle();
        Some(project)
    }

    /// Finds the sends to a `.code` file by its name.
    fn settle(&mut self) {
        for at in 0..self.files.len() {
            let found = |target: &Option<Target>| match target {
                Some(Target::Module(alias)) => self.source(at, alias).map(Target::File),
                _ => None,
            };
            let index = &self.files[at].index;
            let particles: Vec<_> = index.particles.iter().map(|p| found(&p.target)).collect();
            let emits: Vec<_> = index.emits.iter().map(|emit| found(&emit.target)).collect();
            let index = &mut self.files[at].index;
            for (particle, target) in index.particles.iter_mut().zip(particles) {
                particle.target = target.or(particle.target.take());
            }
            for (emit, target) in index.emits.iter_mut().zip(emits) {
                emit.target = target.or(emit.target.take());
            }
        }
    }

    /// The `.code` file that `file` links as `alias`.
    fn source(&self, file: usize, alias: &str) -> Option<usize> {
        let (at, path) = self.linked(file, alias)?;
        self.sources.get(&(at, path.to_string())).copied()
    }

    /// The files that link `file`.
    fn bases(&self, file: usize) -> impl Iterator<Item = usize> + '_ {
        let sources = self.sources.iter();
        sources.filter_map(move |((by, _), of)| (*of == file).then_some(*by))
    }

    fn index(&self) -> &Index {
        &self.files[self.here].index
    }

    // ---- what is known ----

    fn handlers(&self, class: &str) -> impl Iterator<Item = (usize, &Handler)> {
        let class = class.to_string();
        self.files.iter().enumerate().flat_map(move |(at, file)| {
            let class = class.clone();
            file.index
                .handlers
                .iter()
                .filter(move |handler| handler.class.name == class)
                .map(move |handler| (at, handler))
        })
    }

    /// Whether `handler`'s file is one that what `file` sends `to` comes to.
    fn reaches(&self, file: usize, to: Option<&Target>, handler: usize) -> bool {
        match to {
            Some(Target::This) => handler == file,
            Some(Target::File(of)) => handler == *of,
            Some(Target::Base) => self.bases(file).any(|base| base == handler),
            Some(Target::Core | Target::Module(_)) => false,
            None | Some(Target::Everyone) => true,
        }
    }

    /// Which link gives a file the module it calls `alias`: one of its own.
    fn linked(&self, file: usize, alias: &str) -> Option<(usize, &str)> {
        let bindings = &self.files[file].index.bindings;
        let mut named = bindings.iter().filter(|one| one.name == alias);
        if named.any(|one| one.given != Given::Module) {
            return None;
        }
        let mut links = self.files[file].index.links.iter();
        let link = links.find(|l| l.alias.as_ref().is_some_and(|a| a.name == alias))?;
        Some((file, link.path.name.as_str()))
    }

    /// Every module of the program, those the file links itself first.
    fn linked_here(&self) -> impl Iterator<Item = (usize, &str, &str)> {
        let own = std::iter::once(self.here);
        let files = own.chain((0..self.files.len()).filter(|at| *at != self.here));
        files.flat_map(|at| {
            let links = self.files[at].index.links.iter();
            links.filter_map(move |link| {
                let alias = link.alias.as_ref()?;
                Some((at, link.path.name.as_str(), alias.name.as_str()))
            })
        })
    }

    fn contract(&self, file: usize, path: &str) -> Option<&[HandlerDescription]> {
        let contract = self.modules.get(&(file, path.to_string()))?.as_ref()?;
        contract.handlers.as_deref()
    }

    fn their_handler(&self, file: usize, path: &str, class: &str) -> Option<&HandlerDescription> {
        let handlers = self.contract(file, path)?;
        handlers.iter().find(|handler| handler.name == class)
    }

    /// The fields a particle may have, going by who takes it.
    fn fields_of(&self, file: usize, class: &str, target: Option<&Target>) -> Vec<Taken> {
        match target {
            Some(Target::Core) => return Vec::new(),
            Some(Target::Module(alias)) => {
                let handler = self
                    .linked(file, alias)
                    .and_then(|(at, path)| self.their_handler(at, path, class));
                return handler
                    .map(|handler| taken(&handler.fields))
                    .unwrap_or_default();
            }
            _ => {}
        }
        let mut fields: Vec<Taken> = Vec::new();
        let handlers = self.handlers(class);
        for (_, handler) in handlers.filter(|(at, _)| self.reaches(file, target, *at)) {
            for given in &handler.fields {
                add(&mut fields, &given.field.name, given.label.as_deref());
            }
        }
        if target == Some(&Target::Everyone) {
            for (at, path, _) in self.linked_here() {
                let handler = self.their_handler(at, path, class);
                for given in handler.map(|h| taken(&h.fields)).unwrap_or_default() {
                    add(&mut fields, &given.name, given.label.as_deref());
                }
            }
        }
        if fields.is_empty() {
            // Nothing takes it: what the others of its class have.
            for particle in self.particles(class) {
                for key in &particle.1.keys {
                    add(&mut fields, &key.name, None);
                }
            }
        }
        fields
    }

    /// The particles of a class that stay in the program.
    fn particles<'p>(&'p self, class: &'p str) -> impl Iterator<Item = (usize, &'p Particle)> {
        self.files.iter().enumerate().flat_map(move |(at, file)| {
            file.index
                .particles
                .iter()
                .filter(move |particle| {
                    particle.class.name == class && ours(particle.target.as_ref())
                })
                .map(move |particle| (at, particle))
        })
    }

    /// The fields of what is answered to `send`.
    fn answered(&self, file: usize, emit: &Emit) -> Vec<Taken> {
        let Some(class) = &emit.class else {
            return Vec::new();
        };
        if let Some(Target::Module(alias)) = &emit.target {
            let handler = self
                .linked(file, alias)
                .and_then(|(at, path)| self.their_handler(at, path, class));
            let mut fields = Vec::new();
            for answer in handler.into_iter().flat_map(|handler| &handler.answers) {
                for given in taken(&answer.fields) {
                    add(&mut fields, &given.name, given.label.as_deref());
                }
            }
            return fields;
        }
        let mut fields = Vec::new();
        let handlers = self.handlers(class);
        for (at, handler) in
            handlers.filter(|(at, _)| self.reaches(file, emit.target.as_ref(), *at))
        {
            for particle in &self.files[at].index.particles {
                let whole = handler.whole;
                if particle.returned
                    && whole.start <= particle.class.place.start
                    && particle.class.place.end <= whole.end
                {
                    for key in &particle.keys {
                        add(&mut fields, &key.name, None);
                    }
                }
            }
        }
        fields
    }

    /// The types this file declares, which are all it can name.
    fn types(&self) -> Types {
        let program = parsed(&self.index().chars.iter().collect::<String>());
        let mut program = program.unwrap_or_default();
        program
            .statements
            .retain(|statement| matches!(statement, Stmt::TypeDef { .. }));
        program.starts = vec![0; program.statements.len()];
        Types::of(&program)
    }

    /// What a variable of a file holds. `source` is what to read the file as,
    /// when it is not what is in it.
    fn label_of(index: &Index, source: &str, wanted: usize, types: &Types) -> Option<Label> {
        let binding = &index.bindings[wanted];
        let program = parsed(source)?;
        let same =
            |handler: Option<usize>, name: &str| handler == binding.handler && name == binding.name;
        let nth = index.bindings[..wanted]
            .iter()
            .filter(|other| same(other.handler, &other.name))
            .count();
        let all = index.bindings.iter();
        let given = all.filter(|b| same(b.handler, &b.name)).count();
        let mut kinds: Vec<_> = name_kinds(&program, types)
            .into_iter()
            .filter(|kind| same(kind.handler, &kind.name))
            .collect();
        // Two names of one spelling, told apart by their order: only when
        // both readings saw as many.
        (kinds.len() == given).then(|| kinds.swap_remove(nth).label)
    }

    /// `name ∈ Label`, as far as it is known.
    fn spelled(&self, file: usize, binding: usize) -> Option<String> {
        let index = &self.files[file].index;
        match &index.bindings[binding].given {
            Given::Field(handler) => {
                let fields = &index.handlers[*handler].fields;
                let place = index.bindings[binding].place;
                let given = fields.iter().find(|given| given.name().place == place)?;
                if given.label.is_some() {
                    return given.label.clone();
                }
            }
            Given::Answer(emit) => {
                let emit = &index.emits[*emit];
                if let Some(Target::Module(alias)) = &emit.target {
                    let (at, path) = self.linked(file, alias)?;
                    let handler = self.their_handler(at, path, emit.class.as_ref()?)?;
                    let mut classes: Vec<&str> = handler
                        .answers
                        .iter()
                        .map(|one| one.name.as_str())
                        .collect();
                    if handler.other_answers {
                        classes.push("Particle");
                    }
                    return Some(classes.join(" ∪ "));
                }
            }
            Given::AnswerField(emit, field) => {
                let emit = &index.emits[*emit];
                let known = self.answered(file, emit);
                let taken = known.into_iter().find(|taken| taken.name == *field);
                if let Some(label) = taken.and_then(|taken| taken.label) {
                    return Some(label);
                }
            }
            Given::Module | Given::Value | Given::Loop => {}
        }
        let source: String = index.chars.iter().collect();
        known_label(&Self::label_of(index, &source, binding, &self.types())?)
    }

    // ---- completion ----

    /// Whether the space at `position` is where one thing goes: after `send`,
    /// `to` or `∈`, and where a field does.
    pub fn expects(&self, position: Position) -> bool {
        let index = self.index();
        let start = word_start(&index.chars, index.offset(position));
        let token = index.token_before(start);
        match token.map(|token| &index.lexed.tokens[token]) {
            Some(
                Token::Send | Token::Emit | Token::To | Token::In | Token::NotIn | Token::Union,
            ) => true,
            Some(Token::LBrace | Token::Comma) => {
                let mut items = self.complete(position).into_iter();
                items.all(|item| item.kind == Some(CompletionItemKind::FIELD))
            }
            _ => false,
        }
    }

    pub fn complete(&self, position: Position) -> Vec<CompletionItem> {
        let index = self.index();
        let at = index.offset(position);
        if index.is_prose(at) {
            return Vec::new();
        }
        let start = word_start(&index.chars, at);
        let before = index.token_before(start);
        let token = before.map(|token| &index.lexed.tokens[token]);
        // Who links a file is told, and never asked.
        let tells = || {
            let mut before = index.lexed.tokens[..before.unwrap_or(0)].iter().rev();
            let word = before.find(|token| matches!(token, Token::Send | Token::Emit));
            matches!(word, Some(Token::Emit))
        };
        match token {
            Some(Token::Dot) => return self.parts(start),
            Some(Token::To) => return self.targets(start, tells()),
            // A name of its own for what is linked; a type after a value.
            Some(Token::As) => match before.is_some_and(|at| index.takes_a_type(at)) {
                true => return self.classes(true),
                false => return Vec::new(),
            },
            Some(Token::Link | Token::Get | Token::Loop) => return Vec::new(),
            Some(Token::In | Token::NotIn | Token::Union) => return self.classes(true),
            Some(Token::Ident(word)) if word == "of" => return self.classes(true),
            _ => {}
        }
        let within = |place: Option<Place>| {
            place.is_some_and(|place| place.start <= start && start <= place.end)
        };
        if index.handlers.iter().any(|handler| within(handler.header)) {
            return Vec::new();
        }
        if let Some(emit) = index.emits.iter().find(|emit| within(emit.inside)) {
            let given = emit.answer.iter();
            let used = given
                .filter(|given| !given.field.place.touches(at))
                .map(|given| given.field.name.as_str())
                .collect();
            return fields(self.answered(self.here, emit), &used, "");
        }
        if let Some(particle) = index
            .particles
            .iter()
            .filter(|particle| within(particle.inside))
            .max_by_key(|particle| particle.inside.map(|place| place.start))
        {
            let inside = particle.inside.expect("within it").start;
            if self.at_key(inside, start) {
                let keys = particle.keys.iter();
                let used = keys
                    .filter(|key| !key.place.touches(at))
                    .map(|key| key.name.as_str())
                    .collect();
                let class = &particle.class.name;
                let known = self.fields_of(self.here, class, particle.target.as_ref());
                let written = particle.keys.iter().any(|key| key.place.touches(at))
                    && self.follows_equals(at);
                return fields(known, &used, if written { "" } else { " = " });
            }
        }
        if let Some(Token::Send | Token::Emit) = token {
            let everyone = matches!(token, Some(Token::Emit)).then_some(Target::Everyone);
            return self.sent(at, everyone);
        }
        let mut items: Vec<_> = index
            .visible(start)
            .map(|binding| {
                item(
                    &binding.name,
                    match binding.given {
                        Given::Module => CompletionItemKind::MODULE,
                        _ => CompletionItemKind::VARIABLE,
                    },
                    None,
                )
            })
            .collect();
        items.extend(self.classes(false));
        let line = index.chars[..start].iter().rposition(|c| *c == '\n');
        let line = &index.chars[line.map_or(0, |newline| newline + 1)..start];
        let words: &[&str] = if line.iter().all(|c| c.is_whitespace()) {
            match index.handler_at(start) {
                Some(_) => &[
                    "assert", "break", "continue", "emit", "if", "loop", "pass", "return",
                ],
                None => &[
                    "assert", "break", "continue", "emit", "if", "link", "loop", "pass", "type",
                ],
            }
        } else {
            &["and", "false", "not", "null", "or", "over", "true"]
        };
        items.extend(
            words
                .iter()
                .map(|word| item(word, CompletionItemKind::KEYWORD, None)),
        );
        once(items)
    }

    fn follows_equals(&self, at: usize) -> bool {
        let chars = &self.index().chars;
        let rest = chars[at..]
            .iter()
            .skip_while(|c| c.is_alphanumeric() || **c == '_');
        let next = rest.copied().find(|c| *c != ' ');
        matches!(next, Some('=' | '∈'))
    }

    /// Whether a field's name goes at `at`, in the braces that open at `from`.
    fn at_key(&self, from: usize, at: usize) -> bool {
        let index = self.index();
        let mut depth = 0;
        let mut last = &Token::LBrace;
        for (token, start) in index.lexed.tokens.iter().zip(&index.lexed.starts) {
            let start = *start as usize;
            if start < from {
                continue;
            }
            if start >= at {
                break;
            }
            match token {
                Token::LBrace | Token::LBracket | Token::LParen => depth += 1,
                Token::RBrace | Token::RBracket | Token::RParen => depth -= 1,
                _ => {}
            }
            last = token;
        }
        depth == 0 && matches!(last, Token::LBrace | Token::Comma | Token::Newline)
    }

    /// After `send` or `emit`: what somebody takes. `unsaid` is whom it goes
    /// to where the rest of the statement does not say.
    fn sent(&self, at: usize, unsaid: Option<Target>) -> Vec<CompletionItem> {
        let index = self.index();
        let target = index
            .particles
            .iter()
            .find(|particle| particle.class.place.touches(at))
            .and_then(|particle| particle.target.clone())
            .or(unsaid);
        let mut items = Vec::new();
        for (at, path, alias) in self.linked_here() {
            let wanted = match &target {
                Some(Target::Module(name)) => at == self.here && name == alias,
                None | Some(Target::Everyone) => true,
                Some(_) => false,
            };
            let handlers = self.contract(at, path).unwrap_or(&[]);
            items.extend(handlers.iter().filter(|_| wanted).map(|handler| {
                let mut item = item(
                    &handler.name,
                    CompletionItemKind::FUNCTION,
                    Some(their_signature(handler)),
                );
                item.label_details = Some(CompletionItemLabelDetails {
                    detail: None,
                    description: Some(format!("to {alias}")),
                });
                item
            }));
        }
        if !matches!(target, Some(Target::Core | Target::Module(_))) {
            items.extend(self.own_handlers(target.as_ref()));
        }
        if matches!(target, None | Some(Target::Core)) {
            items
                .extend(CORE.iter().map(|class| {
                    item(class, CompletionItemKind::FUNCTION, Some("to core".into()))
                }));
        }
        once(items)
    }

    /// The handlers of the program that what is sent `to` may come to.
    fn own_handlers(&self, to: Option<&Target>) -> Vec<CompletionItem> {
        let mut items = Vec::new();
        for (at, file) in self.files.iter().enumerate() {
            if !self.reaches(self.here, to, at) {
                continue;
            }
            for handler in &file.index.handlers {
                let signature = Some(signature(handler));
                let mut item = item(&handler.class.name, CompletionItemKind::FUNCTION, signature);
                if !handler.comment.is_empty() {
                    item.documentation = Some(Documentation::String(handler.comment.clone()));
                }
                items.push(item);
            }
        }
        items
    }

    /// Every particle and `type` of the program and, where a `label` goes, the
    /// types of the language.
    fn classes(&self, label: bool) -> Vec<CompletionItem> {
        let mut items = self.own_handlers(None);
        // A type is its file's own: another file's cannot be named here.
        for (name, text) in &self.index().types {
            items.push(item(
                &name.name,
                CompletionItemKind::STRUCT,
                Some(text.clone()),
            ));
        }
        let particles = self.files.iter().flat_map(|file| &file.index.particles);
        for particle in particles.filter(|particle| ours(particle.target.as_ref())) {
            // Not the one being written.
            if !particle.class.place.touches(self.index().chars.len()) {
                items.push(item(&particle.class.name, CompletionItemKind::CLASS, None));
            }
        }
        if label {
            items.extend(
                LABELS
                    .iter()
                    .map(|kind| item(kind, CompletionItemKind::KEYWORD, None)),
            );
        }
        once(items)
    }

    /// After `to`: those who take what is sent, first.
    fn targets(&self, at: usize, tells: bool) -> Vec<CompletionItem> {
        let index = self.index();
        let sent = index
            .particles
            .iter()
            .rfind(|particle| particle.class.place.end <= at)
            .map(|particle| particle.class.name.as_str())
            .unwrap_or_default();
        let mut items = Vec::new();
        let mut offer = |name: &str, kind, takes: bool| {
            let mut item = item(name, kind, None);
            item.sort_text = Some(format!("{}{name}", if takes { 0 } else { 1 }));
            item.preselect = takes.then_some(true);
            items.push(item);
        };
        let takes = |to: Target| {
            let mut handlers = self.handlers(sent);
            handlers.any(|(at, _)| self.reaches(self.here, Some(&to), at))
        };
        let this = takes(Target::This);
        offer("this", CompletionItemKind::KEYWORD, this);
        offer(
            "core",
            CompletionItemKind::KEYWORD,
            CORE.contains(&sent) && !this,
        );
        let mut offered = HashSet::new();
        for (at, path, alias) in self.linked_here() {
            if at == self.here && offered.insert(alias) {
                let source = self.source(self.here, alias);
                let theirs = || self.their_handler(at, path, sent).is_some();
                let taken = source.map_or_else(theirs, |of| takes(Target::File(of)));
                offer(alias, CompletionItemKind::MODULE, taken);
            }
        }
        if tells {
            let base = !this && takes(Target::Base);
            offer("base", CompletionItemKind::KEYWORD, base);
        }
        items
    }

    /// After `name.`, `name.part.`: the fields of what that holds.
    fn parts(&self, at: usize) -> Vec<CompletionItem> {
        let index = self.index();
        // `.` and what follows it, taken out: `if a.` is no statement, and a
        // file that is not one says nothing of its names.
        let mut chars = index.chars.clone();
        let mut dot = at;
        while dot > 0 && chars[dot - 1] != '.' {
            dot -= 1;
        }
        let mut end = at;
        while end < chars.len() && is_word(chars[end]) {
            end += 1;
        }
        chars[dot.saturating_sub(1)..end].fill(' ');
        let source: String = chars.into_iter().collect();
        let Some((name, path)) = chain(&index.chars, dot.saturating_sub(1)) else {
            return Vec::new();
        };
        let read = Index::of(&source);
        let used = read.uses.iter().find(|used| used.place == name);
        let Some(binding) = used.and_then(|used| used.binding) else {
            return Vec::new();
        };
        let types = self.types();
        if let Given::Answer(emit) = read.bindings[binding].given {
            if path.is_empty() {
                let known = self.answered(self.here, &read.emits[emit]);
                if !known.is_empty() {
                    return fields(known, &HashSet::new(), "");
                }
            }
        }
        let Some(mut label) = Self::label_of(&read, &source, binding, &types) else {
            return Vec::new();
        };
        for part in &path {
            let inner = self.fields_in(&label, &types).into_iter();
            match inner.into_iter().find(|(name, _)| name == part) {
                Some((_, found)) => label = found,
                None => return Vec::new(),
            }
        }
        let known = self.fields_in(&label, &types).into_iter();
        let known = known.map(|(name, label)| Taken {
            name,
            label: known_label(&label),
        });
        fields(known.collect(), &HashSet::new(), "")
    }

    fn fields_in(&self, label: &Label, types: &Types) -> Vec<(String, Label)> {
        match types.resolve(label) {
            Label::Fields(fields) | Label::Open(fields) => fields.clone(),
            Label::Union(parts) => {
                let parts = parts.iter().map(|part| self.fields_in(part, types));
                parts.max_by_key(Vec::len).unwrap_or_default()
            }
            Label::Named(class) => {
                let unknown = || Label::Named(UNKNOWN.to_string());
                let fields = self.fields_of(self.here, class, None).into_iter();
                fields.map(|taken| (taken.name, unknown())).collect()
            }
            _ => Vec::new(),
        }
    }

    // ---- what is written somewhere ----

    fn symbol(&self, at: usize) -> Option<(Symbol, Place)> {
        let here = self.here;
        let index = self.index();
        for (link, linked) in index.links.iter().enumerate() {
            if linked.path.place.touches(at) {
                return Some((Symbol::Link(here, link), linked.path.place));
            }
        }
        for handler in &index.handlers {
            if handler.class.place.touches(at) {
                let class = Symbol::Class(handler.class.name.clone());
                return Some((class, handler.class.place));
            }
            for given in &handler.fields {
                if given.field.place.touches(at) {
                    let class = handler.class.name.clone();
                    let field = Symbol::Field(class, given.field.name.clone());
                    return Some((field, given.field.place));
                }
            }
        }
        for particle in &index.particles {
            let class = particle.class.name.clone();
            let theirs = match &particle.target {
                // A module nothing here links is somebody else's all the same.
                Some(Target::Module(alias)) => {
                    let (at, path) = self.linked(here, alias).unwrap_or((here, alias));
                    Some((at, path.to_string()))
                }
                Some(Target::Core) => Some((here, "core".to_string())),
                _ => None,
            };
            if particle.class.place.touches(at) {
                let symbol = match theirs {
                    Some((at, path)) => Symbol::Theirs(at, path, class),
                    None => Symbol::Class(class),
                };
                return Some((symbol, particle.class.place));
            }
            if let Some(key) = particle.keys.iter().find(|key| key.place.touches(at)) {
                let field = key.name.clone();
                let symbol = match theirs {
                    Some((at, path)) => Symbol::TheirField(at, path, class, field),
                    None => Symbol::Field(class, field),
                };
                return Some((symbol, key.place));
            }
        }
        let types = index.types.iter().map(|(name, _)| name);
        if let Some(class) = types
            .chain(&index.asked)
            .find(|class| class.place.touches(at))
        {
            let name = class.name.clone();
            let symbol = match self.type_of(here, &name) {
                Some(_) => Symbol::Type(here, name),
                None => Symbol::Class(name),
            };
            return Some((symbol, class.place));
        }
        let used = index.uses.iter().find(|used| used.place.touches(at))?;
        Some((Symbol::Variable(here, used.binding?), used.place))
    }

    pub fn hover(&self, position: Position) -> Option<Hover> {
        let (symbol, place) = self.symbol(self.index().offset(position))?;
        let (code, note) = self.said_of(&symbol)?;
        let mut value = format!("```code\n{code}\n```");
        if !note.is_empty() {
            value.push_str("\n\n");
            value.push_str(&note);
        }
        Some(Hover {
            contents: HoverContents::Markup(MarkupContent {
                kind: MarkupKind::Markdown,
                value,
            }),
            range: Some(self.index().range(place)),
        })
    }

    fn said_of(&self, symbol: &Symbol) -> Option<(String, String)> {
        let plain = |code: String| Some((code, String::new()));
        match symbol {
            Symbol::Variable(file, binding) => {
                let given = &self.files[*file].index.bindings[*binding];
                if given.given == Given::Module {
                    let (at, path) = self.linked(*file, &given.name)?;
                    return self.module(at, path, &given.name);
                }
                match self.spelled(*file, *binding) {
                    Some(label) => plain(format!("{} ∈ {label}", given.name)),
                    None => plain(given.name.clone()),
                }
            }
            Symbol::Class(class) => {
                let handlers: Vec<_> = self.handlers(class).map(|(_, handler)| handler).collect();
                if !handlers.is_empty() {
                    let mut signatures: Vec<_> = handlers.iter().map(|h| signature(h)).collect();
                    signatures.dedup();
                    let comments = handlers.iter().map(|handler| handler.comment.as_str());
                    let comments: Vec<_> = comments.filter(|text| !text.is_empty()).collect();
                    return Some((signatures.join("\n"), comments.join("\n\n")));
                }
                let answers = self.modules.iter().filter_map(|((_, path), contract)| {
                    let handlers = contract.as_ref()?.handlers.as_ref()?;
                    let mut answers = handlers.iter().flat_map(|handler| &handler.answers);
                    Some((path.clone(), answers.find(|one| one.name == *class)?))
                });
                let fields = self.fields_of(self.here, class, None);
                match answers.min_by_key(|(path, _)| path.clone()) {
                    Some((path, answer)) if fields.is_empty() => Some((
                        particle_text(class, &answer.fields),
                        format!("What the module `{}` answers.", module_name(&path)),
                    )),
                    _ if fields.is_empty() => None,
                    _ => {
                        let names: Vec<_> = fields.into_iter().map(|taken| taken.name).collect();
                        plain(format!("{class} {{ {} }}", names.join(", ")))
                    }
                }
            }
            Symbol::Type(file, name) => {
                let (_, text) = self.type_of(*file, name)?;
                plain(format!("type {name} = {text}"))
            }
            Symbol::Field(class, field) => {
                let known = self.fields_of(self.here, class, None);
                let label = known.into_iter().find(|taken| taken.name == *field);
                let label = label.and_then(|taken| taken.label).or_else(|| {
                    let (file, handler) = self.handlers(class).next()?;
                    let place = handler.fields.iter().find(|g| g.field.name == *field)?;
                    let place = place.name().place;
                    let mut all = self.files[file].index.bindings.iter();
                    self.spelled(file, all.position(|binding| binding.place == place)?)
                });
                let label = label.map(|label| format!(" ∈ {label}")).unwrap_or_default();
                Some((format!("{field}{label}"), format!("A field of `{class}`.")))
            }
            Symbol::Theirs(file, path, class) => {
                let handler = self.their_handler(*file, path, class)?;
                let name = module_name(path);
                Some((
                    their_signature(handler),
                    format!("Handled by the module `{name}`."),
                ))
            }
            Symbol::TheirField(file, path, class, field) => {
                let handler = self.their_handler(*file, path, class)?;
                let known = handler
                    .fields
                    .iter()
                    .find(|known| known.wire_name == *field)?;
                let label = known.type_name.as_deref().unwrap_or("Any");
                Some((
                    format!("{field} ∈ {label}"),
                    format!("A field of `{class}`."),
                ))
            }
            Symbol::Link(file, link) => {
                let link = &self.files[*file].index.links[*link];
                let alias = link.alias.as_ref()?;
                self.module(*file, &link.path.name, &alias.name)
            }
        }
    }

    fn module(&self, file: usize, path: &str, alias: &str) -> Option<(String, String)> {
        let code = format!("link \"{path}\" as {alias}");
        let source = self.sources.get(&(file, path.to_string()));
        let names: Vec<_> = if let Some(source) = source {
            let own = self.files[*source].index.handlers.iter();
            own.map(|h| format!("`{}`", h.class.name)).collect()
        } else if let Some(handlers) = self.contract(file, path) {
            handlers.iter().map(|h| format!("`{}`", h.name)).collect()
        } else {
            return Some((code, String::new()));
        };
        Some((code, format!("Takes {}.", names.join(", "))))
    }

    // ---- where it is ----

    pub fn definition(&self, position: Position) -> Vec<Location> {
        let Some((symbol, place)) = self.symbol(self.index().offset(position)) else {
            return Vec::new();
        };
        // Who it is sent to, where that is written beside it.
        let mut particles = self.index().particles.iter();
        let sent = particles.find(|one| one.class.place == place);
        let to = sent.and_then(|one| one.target.as_ref());
        let places = match &symbol {
            Symbol::Variable(file, binding) => {
                vec![(*file, self.files[*file].index.bindings[*binding].place)]
            }
            Symbol::Class(class) => {
                let handlers = self.handlers(class);
                let handlers = handlers.filter(|(at, _)| self.reaches(self.here, to, *at));
                handlers.map(|(at, h)| (at, h.class.place)).collect()
            }
            Symbol::Type(file, name) => {
                let named = self.type_of(*file, name);
                named
                    .map(|(name, _)| (*file, name.place))
                    .into_iter()
                    .collect()
            }
            Symbol::Field(class, field) => self.field_places(class, field, true),
            Symbol::Theirs(file, path, _) | Symbol::TheirField(file, path, ..) => {
                let links = self.files[*file].index.links.iter();
                let linked = links.filter(|link| link.path.name == *path);
                linked.map(|link| (*file, link.path.place)).collect()
            }
            Symbol::Link(file, link) => {
                let from = &self.files[*file];
                let reference = &from.index.links[*link].path.name;
                let target = analysis::linked_file(&from.uri, reference);
                let found = target.and_then(|uri| self.files.iter().position(|f| f.uri == uri));
                found
                    .map(|at| (at, Place { start: 0, end: 0 }))
                    .into_iter()
                    .collect()
            }
        };
        self.locations(places)
    }

    pub fn references(&self, position: Position, declaration: bool) -> Vec<Location> {
        let Some((symbol, _)) = self.symbol(self.index().offset(position)) else {
            return Vec::new();
        };
        let mut places = self.everywhere(&symbol);
        if !declaration {
            let declared = self.definition(position);
            let locations = self.locations(places);
            return locations
                .into_iter()
                .filter(|at| !declared.contains(at))
                .collect();
        }
        places.sort();
        places.dedup();
        self.locations(places)
    }

    fn locations(&self, places: Vec<At>) -> Vec<Location> {
        let places = places.into_iter();
        places
            .map(|(file, place)| {
                let file = &self.files[file];
                Location::new(file.uri.clone(), file.index.range(place))
            })
            .collect()
    }

    fn everywhere(&self, symbol: &Symbol) -> Vec<At> {
        let mut places = Vec::new();
        match symbol {
            Symbol::Variable(file, binding) => {
                let uses = self.files[*file].index.uses.iter();
                let uses = uses.filter(|used| used.binding == Some(*binding));
                places.extend(uses.map(|used| (*file, used.place)));
            }
            Symbol::Class(class) => {
                for (at, file) in self.files.iter().enumerate() {
                    let handlers = file.index.handlers.iter().map(|handler| &handler.class);
                    // A file with a type of that name asks for the type.
                    let asked = match self.type_of(at, class) {
                        Some(_) => &[][..],
                        None => &file.index.asked[..],
                    };
                    let named = handlers.chain(asked);
                    let named = named.filter(|named| named.name == *class);
                    places.extend(named.map(|named| (at, named.place)));
                }
                places.extend(self.particles(class).map(|(at, p)| (at, p.class.place)));
            }
            Symbol::Type(file, name) => {
                let index = &self.files[*file].index;
                let named = index.types.iter().map(|(name, _)| name);
                let named = named.chain(&index.asked).filter(|n| n.name == *name);
                places.extend(named.map(|named| (*file, named.place)));
            }
            Symbol::Field(class, field) => {
                places = self.field_places(class, field, true);
                places.extend(self.field_places(class, field, false));
            }
            Symbol::Theirs(file, path, class) => {
                let sent = self.sent_there(*file, path, class);
                places.extend(sent.map(|(at, particle)| (at, particle.class.place)));
            }
            Symbol::TheirField(file, path, class, field) => {
                for (at, particle) in self.sent_there(*file, path, class) {
                    let keys = particle.keys.iter().filter(|key| key.name == *field);
                    places.extend(keys.map(|key| (at, key.place)));
                }
            }
            Symbol::Link(file, link) => {
                places.push((*file, self.files[*file].index.links[*link].path.place));
            }
        }
        places
    }

    /// The particles of a class sent to a module, by the link that names it.
    fn sent_there<'p>(
        &'p self,
        file: usize,
        path: &'p str,
        class: &'p str,
    ) -> impl Iterator<Item = (usize, &'p Particle)> {
        let files = self.files.iter().enumerate();
        let all = files.flat_map(|(at, file)| file.index.particles.iter().map(move |p| (at, p)));
        all.filter(move |(at, particle)| {
            let there = match &particle.target {
                Some(Target::Module(alias)) => self.linked(*at, alias) == Some((file, path)),
                Some(Target::Core) => path == "core",
                _ => false,
            };
            there && particle.class.name == class
        })
    }

    /// Where a field is taken, or where it is given.
    fn field_places(&self, class: &str, field: &str, taken: bool) -> Vec<At> {
        if taken {
            let handlers = self.handlers(class);
            return handlers
                .flat_map(|(at, handler)| handler.fields.iter().map(move |given| (at, given)))
                .filter(|(_, given)| given.field.name == field)
                .map(|(at, given)| (at, given.field.place))
                .collect();
        }
        self.particles(class)
            .flat_map(|(at, particle)| particle.keys.iter().map(move |key| (at, key)))
            .filter(|(_, key)| key.name == field)
            .map(|(at, key)| (at, key.place))
            .collect()
    }

    // ---- renaming ----

    /// What would be renamed, or why it cannot be.
    pub fn renamable(&self, position: Position) -> Result<Range, String> {
        let at = self.index().offset(position);
        let (symbol, place) = self.symbol(at).ok_or("there is no name here")?;
        self.refusal(&self.own(symbol, place))?;
        Ok(self.index().range(place))
    }

    /// Every edit that calls it `to`. All of them or none: what cannot be
    /// followed everywhere is refused, with the reason.
    pub fn rename(&self, position: Position, to: &str) -> Result<WorkspaceEdit, String> {
        let at = self.index().offset(position);
        let (symbol, place) = self.symbol(at).ok_or("there is no name here")?;
        let symbol = self.own(symbol, place);
        self.refusal(&symbol)?;
        let class = matches!(symbol, Symbol::Class(_) | Symbol::Type(..));
        let lexed = tokenize(to).ok();
        let named = lexed.is_some_and(
            |lexed| matches!(&lexed.tokens[..], [Token::Ident(name), ..] if name == to),
        );
        let upper = to.chars().next().is_some_and(char::is_uppercase);
        if !named || to == "type" {
            return Err(format!("'{to}' is not a name"));
        }
        if upper != class {
            let (what, how) = match class {
                true if matches!(symbol, Symbol::Type(..)) => ("a type", "an uppercase"),
                true => ("a particle", "an uppercase"),
                false => ("this", "a lowercase"),
            };
            return Err(format!("the name of {what} starts with {how} letter"));
        }
        self.clash(&symbol, to)?;

        // Each place, and what goes there.
        let mut edits: BTreeMap<At, String> = BTreeMap::new();
        for at in self.everywhere(&symbol) {
            edits.insert(at, to.to_string());
        }
        match &symbol {
            // Taken off a particle under its own name: the particle's field
            // stays, and this is what it is called here.
            Symbol::Variable(file, binding) => {
                let index = &self.files[*file].index;
                let place = index.bindings[*binding].place;
                let given = all_given(index).find(|given| given.field.place == place);
                if let Some(given) = given {
                    edits.remove(&(*file, place));
                    let end = Place {
                        start: given.end,
                        end: given.end,
                    };
                    edits.insert((*file, end), format!(" as {to}"));
                }
            }
            // And the other way round: a field with no other name is called
            // that in the handler too.
            Symbol::Field(class, field) => {
                for (file, handler) in self.handlers(class) {
                    let given = handler
                        .fields
                        .iter()
                        .find(|given| given.field.name == *field);
                    let Some(given) = given.filter(|given| given.renamed.is_none()) else {
                        continue;
                    };
                    let index = &self.files[file].index;
                    let mut all = index.bindings.iter();
                    let binding = all.position(|binding| binding.place == given.field.place);
                    for used in index.uses.iter().filter(|used| used.binding == binding) {
                        edits.insert((file, used.place), to.to_string());
                    }
                }
            }
            _ => {}
        }
        // `{ kod }` names a field and a variable at once: when only one of
        // them is called something else, it is written out.
        let keys: BTreeSet<At> = match &symbol {
            Symbol::Field(..) | Symbol::TheirField(..) => {
                self.everywhere(&symbol).into_iter().collect()
            }
            _ => BTreeSet::new(),
        };
        for ((file, place), text) in &mut edits {
            let index = &self.files[*file].index;
            if !index.short.contains(place) {
                continue;
            }
            let was = index.text(*place);
            let used = index.uses.iter().find(|used| used.place == *place);
            let variable = used.and_then(|used| used.binding);
            let variable = variable.is_some_and(|binding| {
                let named = index.bindings[binding].place;
                match &symbol {
                    Symbol::Variable(_, renamed) => binding == *renamed,
                    _ => keys.contains(&(*file, named)),
                }
            });
            match (keys.contains(&(*file, *place)), variable) {
                (true, true) => {}
                (true, false) => *text = format!("{to} = {was}"),
                (false, _) => *text = format!("{was} = {to}"),
            }
        }
        let mut changes: HashMap<Url, Vec<TextEdit>> = HashMap::new();
        for ((file, place), text) in edits {
            let file = &self.files[file];
            if file.uri.path().contains("/.code/") {
                return Err(format!(
                    "it is also in {}, which is an installed file",
                    file_name(&file.uri)
                ));
            }
            let edit = TextEdit::new(file.index.range(place), text);
            changes.entry(file.uri.clone()).or_default().push(edit);
        }
        Ok(WorkspaceEdit::new(changes))
    }

    /// A field of what nothing here sends is called what its sender calls it,
    /// a module perhaps: only what it is called in the handler can change.
    fn own(&self, symbol: Symbol, place: Place) -> Symbol {
        if let Symbol::Field(class, _) = &symbol {
            let mut all = self.index().bindings.iter();
            let binding = all.position(|binding| binding.place == place);
            if let (None, Some(binding)) = (self.particles(class).next(), binding) {
                return Symbol::Variable(self.here, binding);
            }
        }
        symbol
    }

    fn refusal(&self, symbol: &Symbol) -> Result<(), String> {
        let place = |file: usize, place: Place| {
            let file = &self.files[file];
            let line = file.index.position(place.start).line + 1;
            format!("{}:{line}", file_name(&file.uri))
        };
        match symbol {
            Symbol::Variable(..) | Symbol::Type(..) => Ok(()),
            Symbol::Link(..) => Err("a link names a file or a module".into()),
            Symbol::Theirs(_, path, class) | Symbol::TheirField(_, path, class, _) => {
                let name = module_name(path);
                Err(format!("'{class}' is a particle of the module '{name}'"))
            }
            Symbol::Class(class) => {
                self.reserved(class)?;
                let made =
                    self.handlers(class).next().is_some() || self.particles(class).next().is_some();
                if !made {
                    return Err(format!(
                        "nothing in this program makes or takes '{class}': its name comes from elsewhere"
                    ));
                }
                for (at, file) in self.files.iter().enumerate() {
                    let mut texts = file.index.texts.iter();
                    if let Some(text) = texts.find(|text| text.name == *class) {
                        let at = place(at, text.place);
                        return Err(format!(
                            "\"{class}\" is written as a text at {at}, and that may be its name"
                        ));
                    }
                }
                Ok(())
            }
            Symbol::Field(class, _) => {
                if self.particles(class).next().is_none() {
                    return Err(format!(
                        "nothing in this program sends '{class}', so its fields are named elsewhere"
                    ));
                }
                if self.handlers(class).next().is_none() {
                    return Err(format!(
                        "no handler takes '{class}', so who reads it is not known"
                    ));
                }
                let everyone = |p: &Particle| p.target == Some(Target::Everyone);
                if self
                    .particles(class)
                    .any(|(_, particle)| everyone(particle))
                {
                    self.reserved(class)?;
                }
                let mut kept = self.particles(class).filter(|(_, p)| p.target.is_none());
                if let Some((file, particle)) = kept.next() {
                    let at = place(file, particle.class.place);
                    return Err(format!(
                        "a '{class}' is kept in a value at {at}, and who reads it is not known"
                    ));
                }
                Ok(())
            }
        }
    }

    /// The type a file declares by that name, and what it is.
    fn type_of(&self, file: usize, name: &str) -> Option<&(Named, String)> {
        let mut types = self.files[file].index.types.iter();
        types.find(|(named, _)| named.name == name)
    }

    /// Whether a class is the language's or a module's.
    fn reserved(&self, class: &str) -> Result<(), String> {
        let more = ["Exception", "Element"];
        if LABELS.contains(&class) || more.contains(&class) {
            return Err(format!("'{class}' is a word of the language"));
        }
        for ((_, path), contract) in &self.modules {
            let handlers = contract.as_ref().and_then(|known| known.handlers.as_ref());
            let mut handlers = handlers.into_iter().flatten();
            let theirs = handlers.any(|handler| {
                handler.name == class || handler.answers.iter().any(|one| one.name == class)
            });
            if theirs {
                let name = module_name(path);
                return Err(format!(
                    "'{class}' is a particle of the module '{name}' too"
                ));
            }
        }
        Ok(())
    }

    /// Whether `to` is something else already.
    fn clash(&self, symbol: &Symbol, to: &str) -> Result<(), String> {
        let taken = || Err(format!("there is a '{to}' already"));
        // A handler's names and its file's may not be told apart if they meet.
        let seen = |file: usize, handler: Option<usize>| {
            self.files[file].index.bindings.iter().any(|binding| {
                let meet = handler.is_none() || binding.handler.is_none();
                binding.name == to && (meet || binding.handler == handler)
            })
        };
        match symbol {
            Symbol::Variable(file, binding) => {
                if seen(*file, self.files[*file].index.bindings[*binding].handler) {
                    return taken();
                }
            }
            Symbol::Class(_) => {
                let class = Symbol::Class(to.to_string());
                let typed = (0..self.files.len()).any(|file| self.type_of(file, to).is_some());
                if typed || !self.everywhere(&class).is_empty() || self.reserved(to).is_err() {
                    return taken();
                }
            }
            // The other files may have one of that name; this one may not
            // name a class so, which would turn into the type.
            Symbol::Type(file, _) => {
                let index = &self.files[*file].index;
                let asked = index.asked.iter().any(|asked| asked.name == to);
                if asked || self.type_of(*file, to).is_some() || LABELS.contains(&to) {
                    return taken();
                }
            }
            Symbol::Field(class, field) => {
                let kept = |handler: &Handler| {
                    let mut fields = handler.fields.iter();
                    let given = fields.find(|given| given.field.name == *field);
                    given.is_some_and(|given| given.renamed.is_none())
                };
                for (file, handler) in self.handlers(class) {
                    let listed = handler.fields.iter().any(|given| given.field.name == to);
                    let index = &self.files[file].index;
                    let at = index.handler_at(handler.class.place.start);
                    if listed || (kept(handler) && seen(file, at)) {
                        return taken();
                    }
                }
                if !self.field_places(class, to, false).is_empty() {
                    return taken();
                }
            }
            _ => {}
        }
        Ok(())
    }

    // ---- the file at a glance ----

    #[allow(deprecated)] // `deprecated` itself is, and the struct wants it.
    pub fn outline(&self) -> Vec<DocumentSymbol> {
        let index = self.index();
        let symbol = |name: &str, detail: String, kind, whole: Place, own: Place| DocumentSymbol {
            name: name.to_string(),
            detail: Some(detail).filter(|detail| !detail.is_empty()),
            kind,
            tags: None,
            deprecated: None,
            range: index.range(whole),
            selection_range: index.range(own),
            children: None,
        };
        let handlers = index.handlers.iter().map(|handler| {
            let fields: Vec<_> = handler
                .fields
                .iter()
                .map(|g| g.field.name.as_str())
                .collect();
            // Without the empty lines after it.
            let mut whole = handler.whole;
            whole.end = whole.end.min(index.chars.len());
            while index.chars[whole.start..whole.end]
                .last()
                .is_some_and(|c| c.is_whitespace())
            {
                whole.end -= 1;
            }
            let (class, kind) = (&handler.class, SymbolKind::FUNCTION);
            symbol(&class.name, fields.join(", "), kind, whole, class.place)
        });
        let types = index.types.iter().map(|(name, _)| {
            symbol(
                &name.name,
                "type".into(),
                SymbolKind::STRUCT,
                name.place,
                name.place,
            )
        });
        let mut symbols: Vec<_> = types.chain(handlers).collect();
        symbols.sort_by_key(|symbol| symbol.range.start);
        symbols
    }
}

fn all_given(index: &Index) -> impl Iterator<Item = &FieldGiven> {
    let handlers = index.handlers.iter().flat_map(|handler| &handler.fields);
    let answers = index.emits.iter().flat_map(|emit| &emit.answer);
    handlers
        .chain(answers)
        .filter(|given| given.renamed.is_none())
}

fn parsed(source: &str) -> Option<Program> {
    tokenize(source)
        .and_then(|lexed| code::parser::parse(&lexed))
        .ok()
}

/// Whether what is sent there stays in the program.
fn ours(target: Option<&Target>) -> bool {
    !matches!(target, Some(Target::Module(_) | Target::Core))
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn word_start(chars: &[char], at: usize) -> usize {
    let before = chars[..at].iter().rposition(|c| !is_word(*c));
    before.map_or(0, |before| before + 1)
}

/// `name.part.part` that ends at `end`: the name's place, and the parts.
fn chain(chars: &[char], end: usize) -> Option<(Place, Vec<String>)> {
    let mut parts = Vec::new();
    let mut end = end;
    loop {
        let start = word_start(chars, end);
        if start == end {
            return None;
        }
        if start == 0 || chars[start - 1] != '.' {
            parts.reverse();
            return Some((Place { start, end }, parts));
        }
        parts.push(chars[start..end].iter().collect());
        end = start - 1;
    }
}

fn taken(fields: &[code::introspection::FieldDescription]) -> Vec<Taken> {
    let fields = fields.iter();
    fields
        .map(|field| Taken {
            name: field.wire_name.clone(),
            label: field.type_name.clone(),
        })
        .collect()
}

fn add(fields: &mut Vec<Taken>, name: &str, label: Option<&str>) {
    match fields.iter_mut().find(|taken| taken.name == name) {
        Some(taken) if taken.label.is_none() => taken.label = label.map(str::to_string),
        Some(_) => {}
        None => fields.push(Taken {
            name: name.to_string(),
            label: label.map(str::to_string),
        }),
    }
}

fn item(label: &str, kind: CompletionItemKind, detail: Option<String>) -> CompletionItem {
    CompletionItem {
        label: label.to_string(),
        kind: Some(kind),
        detail,
        ..Default::default()
    }
}

/// The fields not written yet, each put in with `after` behind it.
fn fields(known: Vec<Taken>, used: &HashSet<&str>, after: &str) -> Vec<CompletionItem> {
    let known = known
        .into_iter()
        .filter(|taken| !used.contains(taken.name.as_str()));
    known
        .map(|taken| {
            let mut item = item(&taken.name, CompletionItemKind::FIELD, taken.label);
            item.insert_text = Some(format!("{}{after}", taken.name));
            item
        })
        .collect()
}

/// Each name once: the first says the most.
fn once(items: Vec<CompletionItem>) -> Vec<CompletionItem> {
    let mut seen = HashSet::new();
    let items = items.into_iter();
    items
        .filter(|item| {
            let of = item
                .label_details
                .as_ref()
                .and_then(|d| d.description.clone());
            seen.insert((item.label.clone(), of))
        })
        .collect()
}

/// `label` as it is written, or nothing when nothing is known. A part that is
/// not known is `Any`.
fn known_label(label: &Label) -> Option<String> {
    fn whole(label: &Label) -> Label {
        let each = |labels: &[(String, Label)]| {
            let labels = labels.iter();
            labels
                .map(|(name, label)| (name.clone(), whole(label)))
                .collect()
        };
        match label {
            Label::Named(name) if name == UNKNOWN => Label::Named("Any".to_string()),
            Label::ArrayOf(element) => Label::ArrayOf(Box::new(whole(element))),
            Label::ObjectOf(value) => Label::ObjectOf(Box::new(whole(value))),
            Label::Fields(fields) => Label::Fields(each(fields)),
            Label::Open(fields) => Label::Open(each(fields)),
            other => other.clone(),
        }
    }
    match label {
        Label::Named(name) if name == UNKNOWN || name == "Any" => None,
        label => Some(whole(label).spelling()),
    }
}

fn given_text(given: &FieldGiven) -> String {
    let mut text = given.field.name.clone();
    if let Some(label) = &given.label {
        text.push_str(&format!(" ∈ {label}"));
    }
    if let Some(name) = &given.renamed {
        text.push_str(&format!(" as {}", name.name));
    }
    text
}

fn signature(handler: &Handler) -> String {
    let fields: Vec<_> = handler.fields.iter().map(given_text).collect();
    match fields.is_empty() {
        true => handler.class.name.clone(),
        false => format!("{} {{ {} }}", handler.class.name, fields.join(", ")),
    }
}

fn particle_text(class: &str, fields: &[code::introspection::FieldDescription]) -> String {
    let fields: Vec<_> = fields
        .iter()
        .map(|field| match &field.type_name {
            Some(label) => format!("{} ∈ {label}", field.wire_name),
            None => field.wire_name.clone(),
        })
        .collect();
    match fields.is_empty() {
        true => class.to_string(),
        false => format!("{class} {{ {} }}", fields.join(", ")),
    }
}

fn their_signature(handler: &HandlerDescription) -> String {
    let takes = particle_text(&handler.name, &handler.fields);
    let answers = handler.answers.iter();
    let mut answers: Vec<String> = answers
        .map(|one| particle_text(&one.name, &one.fields))
        .collect();
    if handler.other_answers {
        answers.push("Particle".to_string());
    }
    format!("{takes} → {}", answers.join(" ∪ "))
}

/// `arrays`, of `modules/arrays-linux-x86_64.so`.
fn module_name(path: &str) -> &str {
    let last = path.rsplit(['/', '\\']).next().unwrap_or(path);
    last.split(['.', '-']).next().unwrap_or(last)
}

fn file_name(uri: &Url) -> String {
    let name = uri.path_segments().and_then(|mut parts| parts.next_back());
    name.unwrap_or(uri.path()).to_string()
}
