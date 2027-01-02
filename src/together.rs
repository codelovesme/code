// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! Puts a program together: its file, and everything the links in it reach.
//!
//! A `link` is of the one the program has: the first that reaches a file or a
//! module opens it, where it stands, and the others are of the same. Files may
//! link each other so. A `link new` opens one of its own, and it does so for
//! each of the file it is written in, when the program has several of that.
//!
//! What stands under a link, `use mine for its`, says what the linked file's
//! own link named `its` is of. All links of one file are of one file, so what
//! one of them says holds for the others, also for one that comes before it.
//! That is why this goes round: what is given is known once everything is
//! linked, and what is linked follows from what is given. The rounds end when
//! one says what the one before it did.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use crate::ast::{Body, EmitTarget, NativeFormat, Program, Span, Stmt, Use};
use crate::loader::{display_path, LoadError, ModuleResolver, ResolvedModule};
use crate::{lexer, parser, span};

/// A file, read once however many of it the program has.
struct Source {
    identity: String,
    shown: String,
    text: Rc<str>,
    program: Program,
}

impl Source {
    fn origin(&self) -> span::Origin {
        span::Origin {
            file: self.shown.clone(),
            source: (&*self.text).into(),
        }
    }

    /// `message`, about the place `at`.
    fn refuse(&self, at: Option<u32>, message: &str) -> LoadError {
        LoadError {
            message: span::render(&self.text, &self.shown, at, message),
            place: at.map(|at| {
                // The character there, unless the line or the file ends first.
                let ends = matches!(self.text.chars().nth(at as usize), None | Some('\n'));
                (Span::new(at, at + u32::from(!ends)), self.origin())
            }),
        }
    }

    fn line(&self, at: u32) -> usize {
        span::line_col(&self.text, at).0
    }

    /// The link this file calls `name`, by where it stands in it.
    fn named(&self, name: &str) -> Option<usize> {
        self.program
            .statements
            .iter()
            .position(|one| matches!(one, Stmt::Link { alias: Some(alias), .. } if alias == name))
    }

    /// The classes written out in what this file sends to what it calls `name`.
    fn sends(&self, name: &str) -> Vec<String> {
        fn each(statements: &[Stmt], name: &str, found: &mut Vec<String>) {
            for statement in statements {
                match statement {
                    Stmt::Send {
                        particle,
                        target: EmitTarget::Module(to),
                        ..
                    } if to == name => {
                        let class = crate::entry::class_sent(particle);
                        found.extend(class.map(str::to_string));
                    }
                    Stmt::If { body, .. }
                    | Stmt::Loop { body, .. }
                    | Stmt::OnFailure { body, .. }
                    | Stmt::HandlerDef { body, .. } => each(body, name, found),
                    _ => {}
                }
            }
        }
        let mut found = Vec::new();
        each(&self.program.statements, name, &mut found);
        found.sort();
        found.dedup();
        found
    }

    fn handles(&self, class: &str) -> bool {
        let mut statements = self.program.statements.iter();
        statements
            .any(|one| matches!(one, Stmt::HandlerDef { class_name, .. } if class_name == class))
    }
}

/// What a link reaches, before it is known which of it.
#[derive(Clone)]
enum Reached {
    File(Rc<Source>),
    Module { path: String, format: NativeFormat },
}

/// One file or module of the program: its path, or for one a `link new` opens
/// which of it did and where that link stands.
type Key = String;

/// Who says what a link of a file is of: the file that links that file, by
/// where its own link of it stands.
#[derive(Clone)]
struct Given {
    by: Key,
    source: Rc<Source>,
    link: usize,
    at: u32,
}

impl PartialEq for Given {
    fn eq(&self, other: &Given) -> bool {
        self.by == other.by && self.link == other.link
    }
}

type Gives = BTreeMap<(Key, String), Given>;

/// What a link is of.
struct Meant {
    key: Key,
    what: Reached,
    /// Who says so, when its own file does not.
    given: Option<Given>,
}

/// A file or a module that is open, by its number.
#[derive(Clone, Copy)]
enum Open {
    File(usize),
    Module(usize),
}

/// What a file links, in a sentence.
fn those(mut links: Vec<&str>) -> String {
    links.sort_unstable();
    match links.is_empty() {
        true => "it links nothing by a name".to_string(),
        false => format!("it links {}", links.join(", ")),
    }
}

struct Together<'a> {
    resolver: &'a dyn ModuleResolver,
    /// The names of the types read so far (see `parser::parse_file`).
    types: HashSet<String>,
    sources: HashMap<String, Rc<Source>>,
    reached: HashMap<(String, String), Reached>,
    /// What the last round found given.
    gives: Gives,

    /// Of this round: what is open, and what its links say of it.
    open: HashMap<Key, Open>,
    files: usize,
    modules: usize,
    found: Vec<(Key, String, Given)>,
    /// What each file that is open was read from.
    of: HashMap<Key, Rc<Source>>,
    /// The `link new`s that are being followed, outermost first.
    following: Vec<(String, usize)>,
    /// The first thing wrong with a link. It is for the last round to say: a
    /// link that something else is used for is nobody's to follow.
    refused: Option<LoadError>,
}

/// `entry` and everything it links, as one program.
pub(crate) fn program(entry: &str, resolver: &dyn ModuleResolver) -> Result<Program, LoadError> {
    // The program being run is always `.code` source — a native module can
    // only ever be a `link` target, never the entry point.
    let ResolvedModule::Source { identity, text } = resolver.resolve_entry(entry)? else {
        return Err(format!("'{entry}' is a native module — it cannot be run directly").into());
    };
    let mut together = Together {
        resolver,
        types: HashSet::new(),
        sources: HashMap::new(),
        reached: HashMap::new(),
        gives: Gives::new(),
        open: HashMap::new(),
        files: 0,
        modules: 0,
        found: Vec::new(),
        of: HashMap::new(),
        following: Vec::new(),
        refused: None,
    };
    let main = together.read(identity, text)?;
    let furnished = resolver.furnished();
    // Each round that is not the last has found something given that the one
    // before it had not, or the other way round.
    for _ in 0..100 {
        let statements = together.round(&main, &furnished)?;
        let gives = together.given()?;
        if gives == together.gives {
            if let Some(refused) = together.refused.take() {
                return Err(refused);
            }
            together.fits()?;
            return Ok(Program {
                starts: [vec![0; furnished.len()], main.program.starts.clone()].concat(),
                statements,
                type_names: main.program.type_names.clone(),
                origin: Some(main.origin()),
            });
        }
        together.gives = gives;
    }
    let message = "what the links of this program `use` changes which files it has, and which \
                   files it has changes what is used: there is no end to it";
    Err(main.refuse(None, message))
}

impl Together<'_> {
    fn read(&mut self, identity: String, text: String) -> Result<Rc<Source>, LoadError> {
        if let Some(source) = self.sources.get(&identity) {
            return Ok(Rc::clone(source));
        }
        let mut source = Source {
            shown: display_path(&identity).to_string(),
            identity: identity.clone(),
            text: text.into(),
            program: Program::default(),
        };
        // The only place that holds a module's source text *and* the name to
        // call it by, so it is where a located error becomes a rendered one.
        // Both backends see plain strings from here on — see `span`'s doc
        // comment.
        let locate = |e: span::Located| source.refuse(e.at, &e.msg);
        let lexed = lexer::tokenize(&source.text).map_err(locate)?;
        let program = parser::parse_file(&lexed, &source.shown, &mut self.types).map_err(locate)?;
        source.program = program;
        let source = Rc::new(source);
        self.sources.insert(identity, Rc::clone(&source));
        Ok(source)
    }

    fn round(&mut self, main: &Rc<Source>, furnished: &[String]) -> Result<Vec<Stmt>, LoadError> {
        self.open = HashMap::from([(main.identity.clone(), Open::File(0))]);
        self.of = HashMap::from([(main.identity.clone(), Rc::clone(main))]);
        self.files = 1;
        self.modules = 0;
        self.found.clear();
        self.refused = None;
        let mut statements = Vec::new();
        for name in furnished {
            let Reached::Module { path, format } = self.reach(main, name, None)? else {
                return Err(main.refuse(None, &format!("'{name}' is furnished and is no module")));
            };
            self.modules += 1;
            self.open.insert(path.clone(), Open::Module(self.modules));
            statements.push(Stmt::ImportNative {
                alias: name.clone(),
                path,
                format,
                module: self.modules,
                opens: true,
                new: false,
                uses: Vec::new(),
            });
        }
        statements.extend(self.statements(&main.identity, main));
        Ok(statements)
    }

    /// The statements of the file `key`, with its links followed. One
    /// statement in, one statement out, so the parser's offsets stay parallel.
    fn statements(&mut self, key: &Key, source: &Rc<Source>) -> Vec<Stmt> {
        let mut statements = Vec::with_capacity(source.program.statements.len());
        for (i, statement) in source.program.statements.iter().enumerate() {
            // Only the top level is scanned, never inside a block — the
            // parser guarantees a `Link` appears nowhere else.
            statements.push(match statement {
                Stmt::Link { .. } => self.link(key, source, i).unwrap_or_else(|refused| {
                    self.refused.get_or_insert(refused);
                    Stmt::Pass
                }),
                other => other.clone(),
            });
        }
        statements
    }

    /// What the link `i` of the file `key` is of.
    fn meant(&mut self, key: &Key, source: &Rc<Source>, i: usize) -> Result<Meant, LoadError> {
        let (mut key, mut source, mut i) = (key.clone(), Rc::clone(source), i);
        let mut given: Option<Given> = None;
        let mut asked = HashSet::new();
        loop {
            let Stmt::Link {
                path, alias, new, ..
            } = &source.program.statements[i]
            else {
                unreachable!("only links are asked about");
            };
            let by = alias
                .as_ref()
                .and_then(|alias| self.gives.get(&(key.clone(), alias.clone())));
            if let Some(by) = by.cloned() {
                if !asked.insert((key.clone(), i)) {
                    let message = "this is given in a circle: each of these files uses what \
                                   another gives it, and none of them links it itself";
                    return Err(by.source.refuse(Some(by.at), message));
                }
                (key, source, i) = (by.by.clone(), Rc::clone(&by.source), by.link);
                given.get_or_insert(by);
                continue;
            }
            let at = source.program.starts.get(i).copied();
            let what = self.reach(&source, path, at)?;
            let key = match (new, &what) {
                (true, _) => format!("{key}\n{i}"),
                (false, Reached::File(source)) => source.identity.clone(),
                (false, Reached::Module { path, .. }) => path.clone(),
            };
            return Ok(Meant { key, what, given });
        }
    }

    fn reach(
        &mut self,
        from: &Rc<Source>,
        path: &str,
        at: Option<u32>,
    ) -> Result<Reached, LoadError> {
        let asked = (from.identity.clone(), path.to_string());
        if let Some(known) = self.reached.get(&asked) {
            return Ok(known.clone());
        }
        let resolved = self.resolver.resolve(&from.identity, path);
        let reached = match resolved.map_err(|message| from.refuse(at, &message))? {
            ResolvedModule::Source { identity, text } => Reached::File(self.read(identity, text)?),
            ResolvedModule::Native { path, format, .. } => Reached::Module { path, format },
        };
        self.reached.insert(asked, reached.clone());
        Ok(reached)
    }

    fn link(&mut self, key: &Key, source: &Rc<Source>, i: usize) -> Result<Stmt, LoadError> {
        let at = source.program.starts.get(i).copied();
        let Stmt::Link {
            path,
            alias,
            new,
            uses,
            ..
        } = source.program.statements[i].clone()
        else {
            unreachable!("only links are followed");
        };
        let meant = self.meant(key, source, i)?;
        if matches!(meant.what, Reached::Module { .. }) && alias.is_none() {
            let message = format!(
                "link \"{path}\" needs an alias (e.g. link \"{path}\" as m) — \
                 nothing else could name it in 'send ... to <name>'"
            );
            return Err(source.refuse(at, &message));
        }
        // What is used for a file that is not linked after all is for nobody.
        if meant.given.is_none() {
            for one in &uses {
                let Some(link) = source.named(&one.mine) else {
                    let message = format!("this file links nothing as '{}'", one.mine);
                    return Err(source.refuse(Some(one.at), &message));
                };
                let given = Given {
                    by: key.clone(),
                    source: Rc::clone(source),
                    link,
                    at: one.at,
                };
                let found = &self.found;
                if found.iter().any(|(_, its, other)| {
                    *its == one.its && other.by == *key && other.at == one.at
                }) {
                    continue;
                }
                self.found.push((meant.key.clone(), one.its.clone(), given));
            }
        }
        let opened = self.open.get(&meant.key).copied();
        if let (None, Some(given)) = (opened, &meant.given) {
            let name = alias.as_deref().unwrap_or_default();
            let message = format!(
                "what is used for '{name}' is not linked yet when '{}' asks for it, on its \
                 line {}: link it further up",
                source.shown,
                at.map_or(1, |at| source.line(at))
            );
            return Err(given.source.refuse(Some(given.at), &message));
        }
        match meant.what {
            Reached::Module { path, format } => {
                for one in &uses {
                    self.fits_module(source, i, one, &path, &format)?;
                }
                let uses = uses.into_iter();
                let uses = uses.map(|one| (one.its, EmitTarget::Module(one.mine)));
                let uses = uses.collect();
                let module = match opened {
                    Some(Open::Module(module)) => module,
                    _ => {
                        self.modules += 1;
                        self.open.insert(meant.key, Open::Module(self.modules));
                        self.modules
                    }
                };
                Ok(Stmt::ImportNative {
                    alias: alias.expect("asked for above"),
                    path,
                    format,
                    module,
                    opens: opened.is_none(),
                    new,
                    uses,
                })
            }
            Reached::File(of) => {
                if let Some(Open::File(number)) = opened {
                    return Ok(Stmt::Link {
                        path,
                        alias,
                        new,
                        uses,
                        opened: Some(number),
                    });
                }
                let through = (source.identity.clone(), i);
                if new && self.following.contains(&through) {
                    let message = format!(
                        "this opens a '{}' in each '{}', and one of those in each of the \
                         first: there is no end to it",
                        of.shown, source.shown
                    );
                    return Err(source.refuse(at, &message));
                }
                let file = self.files;
                self.files += 1;
                self.open.insert(meant.key.clone(), Open::File(file));
                self.of.insert(meant.key.clone(), Rc::clone(&of));
                // One the program shares is opened once, whatever leads to it.
                let before = match new {
                    true => self.following.clone(),
                    false => Vec::new(),
                };
                let before = std::mem::replace(&mut self.following, before);
                if new {
                    self.following.push(through);
                }
                let statements = self.statements(&meant.key, &of);
                self.following = before;
                Ok(Stmt::Import {
                    alias,
                    body: Body {
                        statements,
                        starts: of.program.starts.clone(),
                        type_names: of.program.type_names.clone(),
                    },
                    file,
                    new,
                    origin: of.origin(),
                })
            }
        }
    }

    /// What this round's links give, each to one.
    fn given(&mut self) -> Result<Gives, LoadError> {
        let mut gives = Gives::new();
        for (key, its, given) in std::mem::take(&mut self.found) {
            let other = gives
                .entry((key.clone(), its.clone()))
                .or_insert(given.clone());
            if other.at == given.at && other.by == given.by {
                continue;
            }
            let other = other.clone();
            let one = self.meant(&other.by, &other.source, other.link)?.key;
            let two = self.meant(&given.by, &given.source, given.link)?.key;
            if one == two {
                continue;
            }
            let of = self.of.get(&key).map_or("it", |of| of.shown.as_str());
            let message = format!(
                "'{its}' of '{of}' is given twice: also in '{}', on line {}. The program has \
                 one '{of}' — `link new` opens another, with what is used for it alone",
                other.source.shown,
                other.source.line(other.at)
            );
            let refused = given.source.refuse(Some(given.at), &message);
            self.refused.get_or_insert(refused);
        }
        Ok(gives)
    }

    /// Whether what link `i` of `source` uses can be used for a link of the
    /// module at `path`, by what the module's manifest says of its links.
    fn fits_module(
        &mut self,
        source: &Rc<Source>,
        i: usize,
        one: &Use,
        path: &str,
        format: &NativeFormat,
    ) -> Result<(), LoadError> {
        let refuse = |message: String| Err(source.refuse(Some(one.at), &message));
        let (mine, its) = (&one.mine, &one.its);
        let name = std::path::Path::new(path).file_name();
        let name = name.map_or(path.into(), |name| name.to_string_lossy());
        if matches!(format, NativeFormat::Static { .. }) {
            return refuse(format!(
                "nothing can be used for '{its}' here: '{name}' is built into the program with \
                 its links in it. Link it as a `.so`, or its `.code` file"
            ));
        }
        let contract = crate::diagnostics::contract_of(&source.identity, path);
        let Some(links) = contract.and_then(|contract| contract.links) else {
            return refuse(format!(
                "nothing can be used for '{its}' here: '{name}' is a module that says of no \
                 links of its own"
            ));
        };
        let Some(link) = links.iter().find(|link| link.name == *its) else {
            let links = those(links.iter().map(|link| link.name.as_str()).collect());
            return refuse(format!("'{name}' links nothing as '{its}': {links}"));
        };
        // That it links it at all has been asked already.
        let Some(at) = source.named(mine) else {
            return Ok(());
        };
        if at > i {
            return refuse(format!(
                "'{mine}' is not linked yet here: link it further up"
            ));
        }
        let meant = self.meant(&source.identity, source, at)?;
        let (shown, missing): (String, Vec<&str>) = match &meant.what {
            Reached::File(mine) => {
                let missing = link.sends.iter().filter(|class| !mine.handles(class));
                (mine.shown.clone(), missing.map(String::as_str).collect())
            }
            Reached::Module { path, .. } => {
                let Some(takes) = crate::diagnostics::contract_of(&source.identity, path) else {
                    return Ok(());
                };
                let any = takes.handlers.is_none() || takes.other_classes;
                let missing = link
                    .sends
                    .iter()
                    .filter(|class| !any && !takes.takes(class));
                (takes.name.clone(), missing.map(String::as_str).collect())
            }
        };
        if missing.is_empty() {
            return Ok(());
        }
        refuse(format!(
            "'{shown}' cannot be used for '{its}': '{name}' sends it {}, which it does not handle",
            missing.join(", ")
        ))
    }

    /// Whether each thing given is for something, and can stand for it.
    fn fits(&mut self) -> Result<(), LoadError> {
        for ((key, its), given) in self.gives.clone() {
            let refuse = |message: String| Err(given.source.refuse(Some(given.at), &message));
            // A module's: `fits_module` has looked.
            let Some(of) = self.of.get(&key).cloned() else {
                continue;
            };
            let Some(link) = of.named(&its) else {
                let links = of.program.statements.iter().filter_map(|one| match one {
                    Stmt::Link { alias, .. } => alias.as_deref(),
                    _ => None,
                });
                let links = those(links.collect());
                return refuse(format!("'{}' links nothing as '{its}': {links}", of.shown));
            };
            if matches!(of.program.statements[link], Stmt::Link { new: true, .. }) {
                return refuse(format!(
                    "'{}' opens its own '{its}', with `link new`: another cannot be used for it",
                    of.shown
                ));
            }
            let meant = self.meant(&given.by, &given.source, given.link)?;
            let Reached::File(mine) = meant.what else {
                // A module's contract is held to where the file sends to it.
                continue;
            };
            let sends = of.sends(&its);
            let missing = sends.iter().filter(|class| !mine.handles(class));
            let missing: Vec<&str> = missing.map(String::as_str).collect();
            if !missing.is_empty() {
                return refuse(format!(
                    "'{}' cannot be used for '{its}': '{}' sends it {}, which it does not handle",
                    mine.shown,
                    of.shown,
                    missing.join(", ")
                ));
            }
        }
        Ok(())
    }
}
