// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
use std::borrow::Cow;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use crate::ast::{BinOp, IsTest, NativeFormat, Program, UnOp, ValueKind};
#[path = "interpreter/bytecode.rs"]
mod bytecode;
#[path = "interpreter/expression.rs"]
mod expression;
#[path = "interpreter/numeric.rs"]
mod numeric;
#[path = "interpreter_tree.rs"]
mod tree;
use crate::debug::{Debugging, Emitted};
use crate::links::written;
#[cfg(feature = "native-modules")]
use crate::native::NativeModule;
use crate::value::Value;
use tree::{
    Binding, Block, EmitResult, EmitTarget, Expr, Field, FieldKey, Layout, NumberExpr, NumberOp,
    Stmt,
};

/// A linked module's live dispatch entry point — what `send ... to <alias>`
/// calls. Closure-based rather than a trait `Environment` is generic over:
/// a `.so` module (`native.rs`, `NativeFormat::Dynamic`) and a
/// `crates/code-wasm` JS callback (`NativeFormat::JsBridge`) wrap their very
/// different underlying mechanisms into the exact same shape. Exported *variables*, unlike dispatch,
/// need no such abstraction — they're read once at `link` time and stored
/// as an ordinary `Value` binding (see `link_module`), the same for every
/// format.
pub type ModuleDispatch = Rc<dyn Fn(&Value) -> Result<Value, String>>;

/// How many invocations of one handler may be live at once. An ordinary
/// exchange nests a handful deep — a base module asks a linked module,
/// which asks back, which asks on — and the runtime's stack carries
/// thousands; this sits where a program that is looping is caught long
/// before it can overflow, and a program that is merely deep never notices.
/// `runtime.c`'s `CODE_MOST_LIVE` is the same number, on purpose.
pub const MOST_LIVE: usize = 64;

/// The field an address value carries. Underscore-prefixed for the same
/// reason `_class` is: it names something the runtime put there, not
/// something the program wrote, and the prefix is what keeps the two from
/// ever being confused for each other.
pub const MODULE_FIELD: &str = "_module";

/// One module opened by a `link` inside a handler — see
/// `ast::Stmt::LinkRuntime`.
///
/// Unloading is not a method here: it happens when the row holding this is
/// dropped, because that is when the last `Rc` to the underlying module
/// goes. `release` is the *other* half, and has to run first — the module's
/// own "you may let go now" point, while its code is still mapped.
struct RuntimeModule {
    /// The file it is of, for the next `link` of it to find. `None` for one a
    /// `link new` opened, which is that link's alone.
    file: Option<std::path::PathBuf>,
    #[cfg(feature = "native-modules")]
    native: Rc<NativeModule>,
    /// How many links it has: the last `unlink` closes it.
    links: usize,
    dispatch: ModuleDispatch,
    release: Rc<dyn Fn()>,
    /// Hands it a turn to deliver whatever its own modules pushed. A
    /// library has queues but no loop of its own — see `NativeModule::drain`.
    drain: Rc<dyn Fn()>,
    /// Whether anything it holds is still working — what decides if it can
    /// be unloaded at all.
    serving: Rc<dyn Fn() -> bool>,
    /// Which guest row this program keeps for it, or `None` for a module
    /// that cannot be hosted (one built before `code_abi.h` item 10). A row,
    /// not a pointer — see `native.rs`'s hosting tables.
    #[cfg(feature = "native-modules")]
    guest: Option<usize>,
    /// Which `Environment::inbound` row listens to it, for a module that
    /// speaks first — `None` for the rest, which is most of them.
    inbound: Option<usize>,
    /// The traces it finished since last asked, when this program defines
    /// `Trace` and asked it to record (see `crate::flows`).
    flows_take: FlowsTake,
    /// Has it record nothing while this program's `Trace` runs.
    flows_quiet: Rc<dyn Fn(bool)>,
    /// The path it was linked from — what a trace calls it.
    program: Value,
}

/// The value a `link` inside a handler binds: an ordinary object, so
/// nothing about the language's six value kinds changes.
fn module_address(row: usize) -> Value {
    Value::Object(Rc::new(
        vec![(MODULE_FIELD.to_string(), Value::Number(row as f64))].into(),
    ))
}

/// The row an address names, or an error naming what was passed instead.
/// Deliberately strict about the shape: an address is something the runtime
/// minted, so anything else is a program mistake worth reporting precisely
/// rather than a lookup that quietly finds nothing.
fn address_row(value: &Value) -> Result<usize, String> {
    let Value::Object(fields) = value else {
        return Err(format!(
            "expected a module address (from a 'link' inside a handler), found {}",
            a_type_name(value)
        ));
    };
    match fields.iter().find(|(k, _)| k == MODULE_FIELD) {
        Some((_, Value::Number(n))) if *n >= 0.0 && n.fract() == 0.0 => Ok(*n as usize),
        // What `link "file" as name` binds (`runtime.c` says the same).
        None if fields.is_empty() => Err(
            "expected a module address (from a 'link' inside a handler), found an empty object \
             — a linked .code file's handlers are this program's own: send to `this`"
                .to_string(),
        ),
        _ => Err(
            "expected a module address (from a 'link' inside a handler), found an \
             ordinary object"
                .to_string(),
        ),
    }
}

/// One function frame. Name metadata serves the public inspection API only;
/// execution reaches values by the resolved index directly.
#[derive(Debug, Default)]
struct Scope {
    values: Vec<Option<Value>>,
    numbers: Vec<Option<f64>>,
    number_slots: Rc<HashMap<usize, usize>>,
    names: tree::Names,
    blocks: Vec<tree::Names>,
}
impl Scope {
    /// What this scope holds, in a scope of `layout`: a name keeps its value
    /// wherever the layout has put it, and one the layout does not know is
    /// kept too.
    fn laid_out(self, layout: &Layout) -> Self {
        let mut scope = Scope::new(layout);
        for (name, slot) in self.names.iter() {
            let new_slot = match scope.names.get(name) {
                Some(slot) => *slot,
                None => {
                    let slot = scope.values.len();
                    Rc::make_mut(&mut scope.names).insert(name.clone(), slot);
                    scope.values.push(None);
                    slot
                }
            };
            if let Some(value) = self.read(*slot) {
                let number = scope.number_slots.get(&new_slot).copied();
                scope.set(new_slot, number, value);
            }
        }
        scope
    }

    fn new(layout: &Layout) -> Self {
        Self {
            values: vec![None; layout.size],
            numbers: vec![None; layout.numbers.len()],
            number_slots: Rc::clone(&layout.numbers),
            names: Rc::clone(&layout.names),
            blocks: Vec::new(),
        }
    }
    fn get(&self, name: &str) -> Option<Value> {
        self.blocks
            .iter()
            .rev()
            .chain(std::iter::once(&self.names))
            .find_map(|names| names.get(name))
            .and_then(|i| self.read(*i))
    }
    /// The names that hold something now, in the order of their slots.
    fn held(&self) -> Vec<(String, Value)> {
        let names = std::iter::once(&self.names).chain(&self.blocks);
        let mut slots: Vec<_> = names.flat_map(|names| names.iter()).collect();
        slots.sort_by_key(|(_, slot)| **slot);
        slots.dedup_by_key(|(_, slot)| **slot);
        let held = |(name, slot): (&String, &usize)| Some((name.clone(), self.read(*slot)?));
        slots.into_iter().filter_map(held).collect()
    }
    fn read(&self, slot: usize) -> Option<Value> {
        self.values[slot].clone().or_else(|| {
            self.number_slots
                .get(&slot)
                .and_then(|i| self.numbers[*i])
                .map(Value::Number)
        })
    }

    fn set(&mut self, slot: usize, number: Option<usize>, value: Value) {
        if let Some(number) = number {
            if let Value::Number(value) = &value {
                self.numbers[number] = Some(*value);
                self.values[slot] = None;
                return;
            }
            // A host may replace a binding through the public API. Invalidate
            // its plain slot so numeric expressions take their original path.
            self.numbers[number] = None;
        }
        let old = &mut self.values[slot];
        match (old.as_mut(), &value) {
            (Some(Value::Number(old)), Value::Number(new)) => *old = *new,
            (Some(Value::Bool(old)), Value::Bool(new)) => *old = *new,
            _ => *old = Some(value),
        }
    }
}

/// A module a top-level `link` opened.
#[derive(Clone)]
struct Opened {
    vars: Value,
    dispatch: ModuleDispatch,
    #[cfg(feature = "native-modules")]
    native: Option<Rc<NativeModule>>,
}

pub struct State {
    scopes: Vec<Scope>,
    /// Every linked file's top level, kept for as long as the program runs.
    ///
    /// A handler belongs to the file it was written in, and that file's names
    /// are its whole world — so the world has to outlive the `link` that ran
    /// it. The statements are over; the handlers are not.
    ///
    /// The file *currently running* is the exception: its scope is moved out
    /// of here and sits at the bottom of `scopes`, leaving an empty entry
    /// behind. `current_file` says which one that is. Moved rather than
    /// shared because a handler writing to `count` has to be writing to the
    /// same frame its file's top level declared.
    file_scopes: Vec<Scope>,
    /// Which file's statements are running — the index whose `file_scopes`
    /// entry is currently empty because `scopes[0]` holds it.
    current_file: usize,
    /// Linked modules' dispatch entry points, by alias — a separate
    /// namespace from `scopes`, not a `Value`: this language has no
    /// function-value kind a handler could be represented as, so a module is
    /// only ever reachable via `send ... to <alias>`, never as an ordinary
    /// binding. Always top-level, like `Stmt::ImportNative` itself. Present
    /// unconditionally (not gated on `native-modules`): `crates/code-wasm`
    /// needs it too, with that feature off.
    modules: HashMap<String, ModuleDispatch>,
    /// The file that sends a module what it is being sent, where a class is
    /// handled in several: what the module says to it later is for that one.
    asker: Rc<Cell<usize>>,
    /// Each module a top-level `link` opened, by its number: what it exports,
    /// and how it is reached. For the other links of it.
    opened: HashMap<usize, Opened>,
    /// Those of them that are given what their links are of.
    libraries: Rc<std::collections::BTreeMap<usize, crate::entry::Library>>,
    /// Modules a host (`crates/code-wasm`) made available *before* the
    /// program started, by the name it registered them under — distinct from
    /// `modules`, which is keyed by whatever alias a `link "<name>" as
    /// <alias>` statement actually bound, and those two names can differ
    /// (`.so`'s `path` and `alias` are just as decoupled). A
    /// `NativeFormat::JsBridge` `ImportNative` looks its `path` up here and
    /// promotes it into `modules`/a binding under `alias` when it runs — see
    /// `provide_module` and that `exec` arm.
    available_modules: HashMap<String, (Value, ModuleDispatch)>,
    /// Modules opened by a `link` that ran *inside a handler*
    /// (`Stmt::LinkRuntime`), indexed by the number an address value
    /// carries. Separate from `modules` because these have no alias to be
    /// found by — the program holds them as values and may pass them
    /// around, so the table is the only thing that outlives the binding.
    ///
    /// `unlink` leaves a `None` behind rather than removing the row: an
    /// address the program is still holding then names an empty row and
    /// answers with an `Exception`, instead of silently naming whichever
    /// module was opened next.
    runtime_modules: Vec<Option<RuntimeModule>>,
    /// Handlers the program defines itself (`Stmt::HandlerDef`), by class,
    /// or the name it is told apart by (`apart.rs`, which knows whose each
    /// is). Flat rather than scoped, because a definition is top-level only
    /// — and collected in one pass *before* execution
    /// starts, so a handler can emit to one defined further down the file,
    /// which is what lets a handler emit to one defined further down.
    handlers: HashMap<String, Rc<HandlerBody>>,
    /// One drain per linked module that can speak first — each returns
    /// whatever that module has queued since it was last called. A closure
    /// rather than the queue itself for the same reason `ModuleDispatch` is
    /// one: it keeps this field free of any `native-modules`-only type, so
    /// `crates/code-wasm` compiles with the feature off.
    inbound: Vec<InboundSource>,
    /// What a linked module's queue signals after pushing, and what
    /// `keep_alive` sleeps on. One per environment — see [`Wakeup`].
    wakeup: Arc<Wakeup>,
    /// What gives each library linked at the top level its turn.
    linked_drains: Vec<Rc<dyn Fn()>>,
    /// The handlers on the call stack, each with how many invocations of it
    /// are live — bounded by [`MOST_LIVE`] in `run_handler`.
    active: HashMap<String, usize>,
    /// Where crossed particle boundaries are recorded, when somebody asked
    /// for a trace (`code trace`). `None` is the ordinary path every program
    /// already takes: tracing is opt-in, so no program's meaning changes by
    /// this field existing. See `crate::trace`.
    tracer: Option<Rc<crate::trace::Recorder>>,
    /// The interaction running now, recorded for the program's own `Trace`
    /// handler. `None` unless the program defines one — see `crate::flows`.
    flows: Option<crate::flows::Flows>,
    /// The program's `type`s, for `∈`.
    types: crate::types::Types,
    /// The statement the error now on its way out came from, set where a body
    /// stops (`Environment::failed_at`) and taken by whoever turns the error
    /// into text or an `Exception`. Errors themselves stay plain `String`s,
    /// and a statement that works never touches this.
    failed: Option<Place>,
    /// The `Exception` on its way up, when the error on its way out is one
    /// that an emit was answered and nobody there asked about. Taken where
    /// `failed` is.
    going_up: Option<Value>,
    /// The error on its way out is one that `unowned` told: it ends the run.
    told: bool,
    /// It is a module that could not be linked: the program cannot start.
    unlinked: bool,
    /// What was emitted and is not handled yet, in the order it was.
    events: VecDeque<Event>,
    /// What each linked module takes, in `link` order (`entry::Listeners`).
    listeners: Rc<crate::entry::Listeners>,
    /// The classes several files handle: their handlers are in `handlers`
    /// under names of their own.
    apart: Rc<crate::apart::Apart>,
    /// The top level is still running: its events wait for its end.
    starting: bool,
    /// The run is over for a failure that was told, and hears what was emitted
    /// before it (`last_heard`).
    closing: bool,
    /// One of those asked for the end (`Exit`): nothing more is heard.
    closed: bool,
}

/// One `emit`: the particle as it was then, and who it is for.
struct Event {
    particle: Value,
    to: Heard,
    /// Said while `Trace` ran: it is no interaction of its own either, nor is
    /// what hearing it leads to.
    quiet: bool,
}

/// Who hears an event.
enum Heard {
    /// Whoever handles its class.
    Everyone,
    /// One handler of this program's, found where the event was emitted, the
    /// number of its file, and how a trace names that.
    File(Option<Rc<HandlerBody>>, usize, Rc<str>),
    Core,
    /// By its name, and the file that emits to it.
    Module(String, usize),
    /// A module a handler linked, by the address it has, and the same.
    At(Value, usize),
}

/// What becomes of a failure that nobody took, at the very top.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Unowned {
    /// It is an error of the run: whoever runs the program is told, and it
    /// ends there. For the prompt, the playground, the debugger and tests.
    /// Where the program has an `Exception … =>` of its own, an `assert` that
    /// fails still counts, and so does what ended the top level, whose other
    /// lines are not run: or a test that has one could not fail.
    #[default]
    Told,
    /// It is lost, and the program goes on: the language says nothing by
    /// itself, a program that wants to hear has an `Exception … =>`.
    Lost,
}

impl Unowned {
    /// `Told` where `CODE_TEST` is set, as whoever tests a program sets it.
    /// A built one reads it too (runtime.c's `tells_failures`).
    pub fn asked_for() -> Unowned {
        match std::env::var_os("CODE_TEST").is_some_and(|set| !set.is_empty()) {
            true => Unowned::Told,
            false => Unowned::Lost,
        }
    }
}

/// A file of the program and an offset into it.
type Place = (Rc<crate::span::Source>, u32);

/// A running program's whole world, reached through a shared reference.
///
/// **One hand on the state at a time, enforced.** Every interpreter frame
/// holds `&Environment` — never `&mut` — and takes a short `RefCell` borrow
/// for each single read or write. So a frame suspended inside a linked
/// module's dispatch holds no borrow at all, and when that module asks the
/// program a question through a furnished module (`native.rs`'s
/// `hosted_dispatch`), the handler that answers it runs on the same state
/// with nothing cached above it. Before this, the frames held `&mut` and
/// the callback derived a second one from a raw pointer — two exclusive
/// references to one `Vec` of scopes, and the outer frame's stale copy of
/// it was freed twice the first time a nested handler ran (a
/// held application logging while served).
///
/// A borrow held across a dispatch is a bug, and `RefCell` turns it into a
/// panic with a message rather than a corrupted heap.
pub struct Environment {
    state: RefCell<State>,
    /// Who is asked before each statement, when the program is debugged.
    /// Beside the state, so that a program nobody watches pays a look.
    debugging: OnceCell<Debugging>,
    unowned: std::cell::Cell<Unowned>,
    ending: OnceCell<Box<dyn Fn(u8)>>,
}

/// What `enter_file` put aside, for `leave_file` to restore.
struct EnteredFile {
    saved: Vec<Scope>,
    caller_file: usize,
    file: usize,
}

/// A registered handler: the fields to seed its scope with and the body to
/// run.
#[derive(Debug)]
struct HandlerBody {
    fields: Vec<Field>,
    /// A particle may carry more than `fields` names.
    open: bool,
    /// The labels looked at on the way in, by their field's position.
    asked: Rc<Vec<(usize, crate::ast::Label)>>,
    body: Block,
    /// The file this handler was written in — `Environment::file_scopes`'
    /// index, and the only world the body can see. A handler in a linked
    /// file cannot reach the names of the program that linked it, exported
    /// or not: the link has a direction, and the way back up is `send ... to
    /// base`, which reaches handlers rather than names.
    file: usize,
}

/// Derived `Debug` doesn't work once a field holds a `dyn Fn` (no `Debug`
/// impl for closures) — written by hand instead, showing `modules`' keys
/// only, not the dispatchers themselves.
impl fmt::Debug for Environment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let st = self.state.borrow();
        f.debug_struct("Environment")
            .field("scopes", &st.scopes)
            .field("modules", &st.modules.keys().collect::<Vec<_>>())
            .field(
                "available_modules",
                &st.available_modules.keys().collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl Default for Environment {
    fn default() -> Self {
        Environment {
            state: RefCell::new(State::default()),
            debugging: OnceCell::new(),
            unowned: std::cell::Cell::default(),
            ending: OnceCell::new(),
        }
    }
}

impl Default for State {
    fn default() -> Self {
        State {
            types: crate::types::Types::predefined(),
            failed: None,
            going_up: None,
            told: false,
            unlinked: false,
            scopes: vec![Scope::default()],
            file_scopes: vec![Scope::default()],
            current_file: 0,
            modules: HashMap::new(),
            asker: Rc::new(Cell::new(NOBODY)),
            opened: HashMap::new(),
            libraries: Rc::default(),
            available_modules: HashMap::new(),
            runtime_modules: Vec::new(),
            handlers: HashMap::new(),
            inbound: Vec::new(),
            linked_drains: Vec::new(),
            active: HashMap::new(),
            wakeup: Arc::new(Wakeup::default()),
            tracer: None,
            flows: None,
            events: VecDeque::new(),
            listeners: Rc::default(),
            apart: Rc::default(),
            starting: false,
            closing: false,
            closed: false,
        }
    }
}

impl Environment {
    /// A short shared borrow of the state. Never held across an emit.
    fn st(&self) -> std::cell::Ref<'_, State> {
        self.state.borrow()
    }

    /// A short exclusive borrow of the state. Never held across an emit.
    fn st_mut(&self) -> std::cell::RefMut<'_, State> {
        self.state.borrow_mut()
    }

    /// Notes where the error now on its way out came from. The innermost
    /// body it leaves says so first, and that one is kept.
    fn failed_at(&self, source: Option<&Rc<crate::span::Source>>, at: Option<u32>) {
        if let (Some(source), Some(at)) = (source, at) {
            self.st_mut()
                .failed
                .get_or_insert_with(|| (Rc::clone(source), at));
        }
    }

    /// What `Exit` does. Without it the program is one that something else
    /// holds, and may not end it.
    pub fn ends_with(&self, end: impl Fn(u8) + 'static) {
        let _ = self.ending.set(Box::new(end));
    }

    /// What becomes of a failure nobody takes, from here on.
    pub fn set_unowned(&self, unowned: Unowned) {
        self.unowned.set(unowned);
    }

    /// The error now on its way out as the value it is, which ends here: the
    /// `Exception` that was going up, or a new one of `message`. One that
    /// says no place of its own, a module's, gets this one's.
    fn failure(&self, message: String, handler: Option<&str>) -> Value {
        let at = self.take_position();
        let Some(value) = self.st_mut().going_up.take() else {
            return exception(message, at, handler);
        };
        let Value::Object(fields) = &value else {
            return value;
        };
        if fields.iter().any(|(key, _)| key == "at") {
            return value;
        }
        let mut fields: Vec<(String, Value)> = fields.to_vec();
        for (name, text) in [("at", at.as_deref()), ("handler", handler)] {
            if let (Some(text), false) = (text, fields.iter().any(|(key, _)| key == name)) {
                fields.push((name.to_string(), Value::Str(text.into())));
            }
        }
        Value::Object(Rc::new(fields.into()))
    }

    /// The noted place as `file:line:col`, forgotten once read.
    fn take_position(&self) -> Option<String> {
        let (source, at) = self.st_mut().failed.take()?;
        Some(source.position(at))
    }

    /// This environment's own wakeup, for a host wiring a module's queue to
    /// it. Cloned rather than borrowed: the queue outlives the call and is
    /// signalled from the module's thread.
    pub fn wakeup(&self) -> Arc<Wakeup> {
        Arc::clone(&self.st().wakeup)
    }

    /// Records every particle boundary this environment crosses into
    /// `recorder`. Attached before the program runs (`code trace`), and
    /// nothing else about execution changes — a traced run and an untraced
    /// one take exactly the same path through dispatch.
    pub fn record_trace(&self, recorder: Rc<crate::trace::Recorder>) {
        self.st_mut().tracer = Some(recorder);
    }

    /// Has `watcher` asked before each statement. Said before the program is
    /// run: it is compiled for it.
    pub fn debug(&self, watcher: Box<dyn crate::debug::Watcher>) {
        let _ = self.debugging.set(Debugging::new(watcher));
    }

    /// The names of the handler that is running that hold something; none
    /// between handlers, where a name is the file's.
    pub(crate) fn own_names(&self) -> Vec<(String, Value)> {
        let st = self.st();
        let own = st.scopes.iter().skip(1);
        own.flat_map(Scope::held).collect()
    }

    /// And those of a file.
    pub(crate) fn file_names(&self, file: usize) -> Vec<(String, Value)> {
        let st = self.st();
        match (file == st.current_file, st.scopes.first()) {
            (true, Some(scope)) => scope.held(),
            _ => st
                .file_scopes
                .get(file)
                .map(Scope::held)
                .unwrap_or_default(),
        }
    }

    /// The value bound to `name`, innermost scope first. A clone rather
    /// than a borrow: values are `Rc` inside, and a borrow into the state
    /// would have to outlive the cell's.
    pub fn get(&self, name: &str) -> Option<Value> {
        self.st()
            .scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name))
    }

    /// Links a module under `alias`: binds `alias` to `vars` (an ordinary
    /// field-accessible value, exactly like `Import`'s alias — see
    /// `Stmt::ImportNative`'s doc comment) and registers `dispatch` as what
    /// `send ... to <alias>` calls. What every module format's `exec` arm
    /// calls once it has resolved its own way (`.so` via `NativeModule::open`;
    /// `JsBridge` via `available_modules`, below) — the one place an alias
    /// actually becomes usable.
    pub fn link_module(&self, alias: &str, vars: Value, dispatch: ModuleDispatch) {
        let mut st = self.st_mut();
        let scope = st.scopes.last_mut().unwrap();
        let slot = match scope.names.get(alias) {
            Some(slot) => *slot,
            None => {
                let slot = scope.values.len();
                Rc::make_mut(&mut scope.names).insert(alias.into(), slot);
                scope.values.push(None);
                slot
            }
        };
        let number = scope.number_slots.get(&slot).copied();
        scope.set(slot, number, vars);
        drop(st);
        self.st_mut().modules.insert(alias.to_string(), dispatch);
    }

    fn link_resolved(&self, alias: &Binding, module: usize, vars: Value, dispatch: ModuleDispatch) {
        self.set(alias, vars.clone());
        let mut st = self.st_mut();
        let opened = Opened {
            vars,
            dispatch: Rc::clone(&dispatch),
            #[cfg(feature = "native-modules")]
            native: None,
        };
        st.opened.entry(module).or_insert(opened);
        st.modules.insert(alias.name.clone(), dispatch);
    }

    #[cfg(feature = "native-modules")]
    /// Files a runtime-linked module and hands back the address value
    /// naming it — see `ast::Stmt::LinkRuntime`.
    ///
    /// Rows are appended and never reused, even after `unlink` empties one.
    /// Reuse would make a stale address a *live* one pointing at an
    /// unrelated module, which is the one failure this table exists to
    /// prevent; an ever-growing `Vec` of `None`s is the cheaper problem.
    fn open_module(&self, module: RuntimeModule) -> Value {
        let mut st = self.st_mut();
        st.runtime_modules.push(Some(module));
        module_address(st.runtime_modules.len() - 1)
    }

    /// One more link of the module `file` is open as, by its address.
    #[cfg(feature = "native-modules")]
    fn linked_again(&self, file: &std::path::Path) -> Option<(Value, Rc<NativeModule>)> {
        let mut st = self.st_mut();
        let of = |one: &Option<RuntimeModule>| {
            one.as_ref().and_then(|one| one.file.as_deref()) == Some(file)
        };
        let row = st.runtime_modules.iter().position(of)?;
        let module = st.runtime_modules[row].as_mut()?;
        module.links += 1;
        Some((module_address(row), Rc::clone(&module.native)))
    }

    /// Releases and drops a module. Dropping the row is what unloads it:
    /// the module's `Drop` runs when the last `Rc` inside goes, and the
    /// release point has to have run before that, while its code is still
    /// mapped.
    fn release_module(&self, row: usize) {
        // Taken out of the table, then released with no borrow held: the
        // module's release point may run its handlers, which reach this
        // environment again.
        let taken = self
            .st_mut()
            .runtime_modules
            .get_mut(row)
            .and_then(|slot| slot.take());
        let Some(module) = taken else {
            return;
        };
        // Empty this guest's rows first: its stand-ins must stop answering
        // before it is told to let go of everything, not after.
        #[cfg(feature = "native-modules")]
        if let Some(guest) = module.guest {
            crate::native::close_hosted_guest(guest);
        }
        // And stop listening to it, for the same reason and one more: the
        // row holds the `Rc`s that keep the module loaded, so a row left
        // behind is a module that never unloads.
        if let Some(row) = module.inbound {
            self.drop_inbound(row);
        }
        (module.release)();
    }

    /// Closes whatever is still linked when the program ends — the same
    /// rule `runtime.c`'s `code_runtime_unlink_all` follows, and for the
    /// same reason: a guest still holding its world at exit is a guest whose
    /// release point never ran, which is exactly what `unlink` exists to
    /// guarantee.
    fn unlink_all(&self) {
        let rows = self.st().runtime_modules.len();
        for row in 0..rows {
            while self.st().runtime_modules[row].is_some() {
                self.release_module(row);
            }
        }
    }

    /// The dispatcher an address names, or an error saying why not.
    fn module_at(&self, address: &Value) -> Result<ModuleDispatch, String> {
        let row = address_row(address)?;
        match self.st().runtime_modules.get(row) {
            Some(Some(module)) => Ok(Rc::clone(&module.dispatch)),
            // Both readings of "nothing here" are the same mistake from the
            // program's side — an address that named something once and
            // does not now — so they read the same.
            Some(None) | None => Err("this module has been unlinked".to_string()),
        }
    }

    /// Releases and drops a runtime-linked module. Dropping the row is
    /// what unloads it: the module's `Drop` runs once the last `Rc` inside
    /// the row goes, and the release point has to have run before that,
    /// while its code is still mapped.
    fn close_module(&self, address: &Value) -> Result<(), String> {
        let row = address_row(address)?;
        if let Some(Some(module)) = self.st_mut().runtime_modules.get_mut(row) {
            if module.links > 1 {
                module.links -= 1;
                return Ok(());
            }
        }
        // The serving check runs the module's own code, so the borrow is
        // let go of first.
        let serving = match self.st().runtime_modules.get(row) {
            Some(Some(module)) => Rc::clone(&module.serving),
            Some(None) | None => return Err("this module has already been unlinked".to_string()),
        };
        // Refused while anything it holds is still working — unmapping
        // code a thread is running in is a crash, not a risk. See
        // `runtime.c`'s `code_runtime_unlink`, which this must match: a
        // failure rather than a silent skip, so a host can say the
        // application is still running instead of marking something
        // stopped that is still answering.
        if serving() {
            return Err("this module is still working — stop what it holds before \
                 unlinking it"
                .to_string());
        }
        self.release_module(row);
        Ok(())
    }

    /// Makes a module available under `name` for a *later* `link "<name>" as
    /// <alias>"` to promote into a real binding via `link_module` — what a
    /// host (`crates/code-wasm`) calls, once per JS-provided module, before
    /// the program itself runs at all. `name` is deliberately a separate
    /// namespace from any alias a script chooses: exactly like a `.so`'s
    /// file path and its `as` alias can differ, `link "mymath" as m"` is
    /// free to rename whatever the host called `"mymath"`.
    /// Registers a linked module's inbound queue, so `drain_inbound` will
    /// pick up whatever it pushes. Separate from `link_module` because most
    /// modules never speak first — `code_module_set_inbound` is optional.
    pub fn link_inbound(
        &self,
        name: &str,
        drain: InboundDrain,
        reply: InboundReply,
        serving: Rc<dyn Fn() -> bool>,
    ) -> usize {
        let mut st = self.st_mut();
        st.inbound.push(InboundSource {
            name: name.into(),
            drain,
            reply,
            serving,
        });
        st.inbound.len() - 1
    }

    /// Stops listening to one source, without disturbing the rows around it.
    ///
    /// A module linked while the program runs can also be unlinked while
    /// it runs, and then this program must stop draining it — and, just as
    /// importantly, stop holding the `Rc`s inside its row, which are what
    /// keep the module loaded. Overwritten rather than removed because every
    /// other row's index is an identity that outlives it.
    fn drop_inbound(&self, row: usize) {
        if let Some(slot) = self.st_mut().inbound.get_mut(row) {
            *slot = InboundSource {
                name: Rc::from(""),
                drain: Rc::new(Vec::new),
                reply: Rc::new(|_, _, _| false),
                serving: Rc::new(|| false),
            };
        }
    }

    pub fn provide_module(&self, name: &str, vars: Value, dispatch: ModuleDispatch) {
        self.st_mut()
            .available_modules
            .insert(name.to_string(), (vars, dispatch));
    }

    /// Null for a name whose line has not run: a handler may be asked before
    /// its file's top level gets there. That it is a name at all was settled
    /// before the run (`verify.rs`).
    fn read(&self, binding: &Binding) -> Value {
        self.st().scopes[binding.frame]
            .read(binding.slot)
            .unwrap_or(Value::Null)
    }

    fn set(&self, binding: &Binding, value: Value) {
        self.st_mut().scopes[binding.frame].set(binding.slot, binding.number, value);
    }

    fn take(&self, binding: &Binding) -> Value {
        let mut state = self.st_mut();
        let scope = &mut state.scopes[binding.frame];
        scope.values[binding.slot]
            .take()
            .or_else(|| {
                binding
                    .number
                    .and_then(|i| scope.numbers[i].take())
                    .map(Value::Number)
            })
            .unwrap_or(Value::Null)
    }

    fn enter_block(&self, body: &Block) {
        if !body.layout.names.is_empty() {
            self.st_mut().scopes[body.frame]
                .blocks
                .push(Rc::clone(&body.layout.names));
        }
    }

    fn clear_block(&self, body: &Block) {
        if body.locals.is_empty() {
            return;
        }
        let mut st = self.st_mut();
        let scope = &mut st.scopes[body.frame];
        if !body.layout.names.is_empty() {
            scope.blocks.pop();
        }
        for slot in body.locals.clone() {
            scope.values[slot] = None;
            if let Some(number) = scope.number_slots.get(&slot) {
                scope.numbers[*number] = None;
            }
        }
    }

    /// Step into `file`'s world: the caller's whole scope stack goes home
    /// (its file scope back into `file_scopes`, the rest kept aside) and
    /// the file's own top level comes out as the one scope. Returns what
    /// `leave_file` needs to undo it. One borrow, nothing held after.
    fn enter_file(&self, file: usize) -> EnteredFile {
        let mut st = self.st_mut();
        let mut saved = std::mem::take(&mut st.scopes);
        let caller_file = st.current_file;
        if !saved.is_empty() {
            let home = saved.remove(0);
            st.file_scopes[caller_file] = home;
        }
        st.current_file = file;
        let own = std::mem::take(&mut st.file_scopes[file]);
        st.scopes.push(own);
        EnteredFile {
            saved,
            caller_file,
            file,
        }
    }

    /// The other half of `enter_file`: the file keeps whatever ran changed,
    /// and the caller gets its own world back.
    fn leave_file(&self, entered: EnteredFile) {
        let mut st = self.st_mut();
        let own = st.scopes.pop().unwrap_or_default();
        st.file_scopes[entered.file] = own;
        st.current_file = entered.caller_file;
        let home = std::mem::take(&mut st.file_scopes[entered.caller_file]);
        st.scopes.push(home);
        st.scopes.extend(entered.saved);
    }

    /// The handler `file` has for `particle`: who a `send` to that file is for.
    fn handler_of(&self, file: usize, particle: &Value) -> Option<Rc<HandlerBody>> {
        let st = self.st();
        let key = st.apart.of_file(file, class_of(particle))?;
        st.handlers.get(key).cloned()
    }

    /// The module of this program that asked for what is heard, through what
    /// it is given, if it takes the `class`. Must match `codegen.rs`'s
    /// `gen_for_library`.
    fn library_for(&self, asker: usize, class: &str) -> Option<ModuleDispatch> {
        let st = self.st();
        let number = asker.checked_sub(crate::entry::LIBRARY_ASKS)?;
        let library = st.libraries.get(&number)?;
        let takes = library.takes.iter().any(|one| one == class);
        takes.then(|| Rc::clone(&st.modules[&library.alias]))
    }

    /// What a library this program links emitted to its base, for `file`.
    pub(crate) fn hears_from_below(&self, file: usize, particle: &Value) {
        let Some(handler) = self.handler_of(file, particle) else {
            return;
        };
        let to = Heard::File(Some(handler), file, "base".into());
        let particle = particle.clone();
        self.say(particle, to);
    }

    /// An event waits for its turn.
    fn say(&self, particle: Value, to: Heard) {
        let mut st = self.st_mut();
        let quiet = st.flows.as_ref().is_some_and(|flows| flows.delivering());
        st.events.push_back(Event {
            particle,
            to,
            quiet,
        });
    }

    /// `file` is about to send a module something.
    fn asks(&self, file: usize) {
        let st = self.st();
        if !st.apart.shared.is_empty() || !st.libraries.is_empty() {
            st.asker.set(file);
        }
    }

    /// The one that answers for the program what comes from outside it.
    fn first_handler(&self, class: &str) -> Option<Rc<HandlerBody>> {
        let st = self.st();
        let key = st.apart.first(class).map_or(class, |place| &place.key);
        st.handlers.get(key).cloned()
    }

    /// Every one there is, in the order they hear an event.
    fn handlers_of(&self, class: &str) -> Vec<Rc<HandlerBody>> {
        let st = self.st();
        match st.apart.shared.get(class) {
            Some(places) => {
                let handlers = places.iter().map(|place| st.handlers.get(&place.key));
                handlers.flatten().cloned().collect()
            }
            None => st.handlers.get(class).cloned().into_iter().collect(),
        }
    }

    fn pop_scope(&self) {
        self.st_mut().scopes.pop();
    }
}

/// Hands every particle a linked module has queued to the program's own
/// handlers, and keeps going until nothing new appears — a handler that
/// causes further pushes has them picked up by the next round.
///
/// Runs after each *top-level* statement, which is what makes it
/// deterministic and testable: a fixture can assert on exactly what has been
/// handled by a given line. A continuously-draining keep-alive loop, which
/// is what an interactive daemon needs, is the next phase.
///
/// Queued particles go to the *program's* handlers (`EmitTarget::This`),
/// never back to the module that pushed them: the module supplies events,
/// the program decides what they mean. A class nothing handles is an error,
/// the same answer `send ... to this` gives.
/// A loop iteration is a statement boundary too.
///
/// Queued particles have been handed over between *top-level statements*
/// since inbound emissions shipped, which was enough while a program was a
/// straight line. It is not enough for a program that stays up: everything a
/// module pushed inside `loop { … }` sat in the queue until the loop ended,
/// so the one shape an event loop has to take was the one shape that did not
/// work.
///
/// Only outside a handler, which `env.active` already answers: it holds the
/// handlers currently on the call stack, so empty means top level. A drain
/// inside a handler's own loop would dispatch a particle into a handler while
/// one is running, and re-entry is exactly what the language forbids —
/// the loop would quietly fill with `Exception`s. `codegen.rs`'s `gen_loop`
/// makes the same test with `handler_frame`.
fn drain_between_iterations(env: &Environment) -> Result<(), String> {
    let quiet = {
        let st = env.st();
        // Nothing linked that could have queued anything, nothing emitted, and
        // no traces being kept: a loop with nobody to hear from goes straight on.
        !st.active.is_empty()
            || (st.inbound.is_empty()
                && st.runtime_modules.is_empty()
                && st.flows.is_none()
                && st.events.is_empty())
    };
    if !quiet {
        // A round of a loop at the top level is a job of its own, or what a
        // program that never leaves it emits would wait forever.
        let starting = std::mem::replace(&mut env.st_mut().starting, false);
        let drained = drain_inbound(env);
        env.st_mut().starting = starting;
        drained?;
    }
    Ok(())
}

fn drain_inbound(env: &Environment) -> Result<usize, String> {
    let mut handled = 0usize;
    loop {
        // Guests first, and here rather than anywhere of their own: a
        // library has queues but no loop to empty them, so this program's
        // drain is where they get their turn. An idle program never reaches
        // this, because nothing woke it.
        #[cfg(feature = "native-modules")]
        {
            let drains: Vec<Rc<dyn Fn()>> = {
                let st = env.st();
                let held = st.runtime_modules.iter().flatten().map(|held| &held.drain);
                held.chain(&st.linked_drains).map(Rc::clone).collect()
            };
            for drain in drains {
                drain();
            }
            // What they did on their own — a timer of theirs firing — are
            // interactions of their own, handed to `Trace` now.
            absorb_guests(env, None, None);
            deliver_pending(env)?;
        }
        let sources = env.st().inbound.clone();
        // Kept per source rather than pooled: the answer has to go back to
        // the module that asked, and once the particles are in one list
        // there is nothing left to say which module that was.
        let mut queued: Vec<(usize, Pushed)> = Vec::new();
        for (i, source) in sources.iter().enumerate() {
            queued.extend((source.drain)().into_iter().map(|pushed| (i, pushed)));
        }
        let heard = hear_events(env)?;
        if queued.is_empty() && heard == 0 {
            return Ok(handled);
        }
        handled += queued.len() + heard;
        for (source, pushed) in queued {
            let Pushed {
                to,
                asker,
                particle,
            } = pushed;
            // A pushed class the program has no handler for is *dropped*,
            // not an error. A module speaks first on its own
            // initiative; a diagnostic nobody asked to hear is not a
            // mistake by the program, and making it fatal would mean every
            // program that links a module which *might* report something
            // has to handle it. `send ... to this` is unchanged: that is
            // the program addressing itself, and a class it does not handle
            // there is still a bug. The cost of this, taken knowingly: a
            // module pushing a mistyped class now goes unnoticed.
            // Null when nothing handled it, which the module is told as
            // plainly as it is told an answer: "nobody replied" is an answer
            // an HTTP server has to turn into a status.
            let library = env.library_for(asker, class_of(&particle));
            let handled_here =
                library.is_some() || env.first_handler(class_of(&particle)).is_some();
            let answer = if handled_here {
                // A pushed particle is an interaction of its own: the root
                // of a trace, from the module that pushed it.
                let from = Rc::clone(&sources[source].name);
                let flow = env
                    .st_mut()
                    .flows
                    .as_mut()
                    .and_then(|flows| flows.begin("this", &particle, Some(&from)));
                // The file that asked for it, if it takes it, and it alone.
                let answer = match (library, env.handler_of(asker, &particle)) {
                    (Some(library), _) => library(&particle),
                    (None, Some(own)) => run_handler(&particle, env, Some(own), false),
                    (None, None) => dispatch_to_all(&particle, env),
                };
                if let Some(opened) = flow {
                    let failure = crate::flows::failure_of(&answer);
                    finish_flow(env, opened, failure)?;
                }
                answer?
            } else {
                Value::Null
            };
            let heard = (sources[source].reply)(to, &particle, &answer);
            // An `Exception … =>` that fails is not sent its own failure.
            if !heard && class_of(&particle) != "Exception" {
                nobody_took(&particle, &answer, env)?;
            }
        }
    }
}

/// Hands on each event there is now to whoever it is for. What those emit
/// waits for the next round, behind what modules pushed meanwhile. Must agree
/// with `codegen.rs`'s `gen_events`.
fn hear_events(env: &Environment) -> Result<usize, String> {
    let round = {
        let st = env.st();
        match st.starting || !st.active.is_empty() {
            true => 0,
            false => st.events.len(),
        }
    };
    for _ in 0..round {
        let Some(event) = env.st_mut().events.pop_front() else {
            break;
        };
        let quiet = event.quiet;
        if quiet {
            set_delivering(env, true);
        }
        let heard = hear(event, env);
        if quiet {
            set_delivering(env, false);
        }
        heard?;
    }
    Ok(round)
}

fn hear(Event { particle, to, .. }: Event, env: &Environment) -> Result<(), String> {
    let class = class_of(&particle).to_string();
    let listeners = Rc::clone(&env.st().listeners);
    match &to {
        Heard::Everyone => {
            for one in listeners.iter().filter(|one| one.opens) {
                if one.takes.iter().any(|taken| taken.class == class) {
                    let to = Heard::Module(one.alias.clone(), NOBODY);
                    tell(&particle, &class, &to, false, env)?;
                }
            }
            for handler in env.handlers_of(&class) {
                let file = handler.file;
                let one = Heard::File(Some(handler), file, "this".into());
                tell(&particle, &class, &one, false, env)?;
            }
            Ok(())
        }
        to => tell(&particle, &class, to, true, env),
    }
}

/// Gives an event to one listener. Its answer is nobody's, unless it is a
/// failure (`nobody_took`): the others hear the event all the same. Where it
/// was sent by name (`named`), not being taken is one too.
fn tell(
    particle: &Value,
    class: &str,
    to: &Heard,
    named: bool,
    env: &Environment,
) -> Result<(), String> {
    let name = match to {
        Heard::Everyone => "this".to_string(),
        Heard::File(_, _, name) => name.to_string(),
        Heard::Core => "core".to_string(),
        Heard::Module(alias, _) => format!("module:{}", written(alias)),
        Heard::At(..) => "module".to_string(),
    };
    let traced = env.st().tracer.clone().map(|recorder| {
        let target = match to {
            Heard::File(_, file, _) => recorder.file(*file),
            _ => name.clone(),
        };
        let sequence = recorder.begin(0, target, particle);
        (recorder, sequence)
    });
    let flow = match to {
        Heard::Core => None,
        _ => {
            let mut st = env.st_mut();
            let flows = st.flows.as_mut();
            flows.and_then(|flows| flows.begin(&name, particle, Some("this")))
        }
    };
    let by_alias = |alias: &str| {
        let st = env.st();
        let listener = st.listeners.iter().find(|one| one.alias == alias);
        let takes = listener.map(|one| Rc::clone(&one.takes));
        (st.modules.get(alias).cloned(), takes)
    };
    let output = match to {
        Heard::Everyone => Ok(Value::Null),
        Heard::File(handler, ..) => run_handler(particle, env, handler.clone(), false),
        Heard::Core => dispatch_core(particle, env),
        Heard::Module(alias, file) => {
            env.asks(*file);
            let (dispatch, takes) = by_alias(alias);
            let refused = takes.and_then(|takes| module_refuses(&takes, particle, env));
            match (refused, dispatch) {
                (Some(refused), _) => Ok(refused),
                (None, Some(dispatch)) => dispatch(particle),
                (None, None) => Err(format!("no linked module named '{}'", written(alias))),
            }
        }
        Heard::At(address, file) => {
            env.asks(*file);
            let dispatch = env.module_at(address);
            dispatch.and_then(|dispatch| dispatch(particle))
        }
    };
    let answer = match output {
        Ok(Value::Null) if named => {
            let from = crate::trace::named(&name);
            let message = format!("'{class}' got no answer from {from}");
            exception(message, None, None)
        }
        Ok(answer) => answer,
        Err(message) => env.failure(message, None),
    };
    if let Some((recorder, sequence)) = traced {
        recorder.finish(sequence, &answer);
    }
    if let Heard::At(address, _) = to {
        absorb_guests(env, Some(address), flow);
    }
    if let Some(opened) = flow {
        let failure = crate::flows::failure_of(&Ok(answer.clone()));
        finish_flow(env, opened, failure)?;
    }
    // An `Exception … =>` that fails is not sent its own failure.
    match class {
        "Exception" => Ok(()),
        _ => nobody_took(particle, &answer, env),
    }
}

/// An answer nobody waits for, when it is a failure: it is the program's own
/// `Exception … =>` that hears of it. One that says no place (`exception`) has
/// no `send` to get it from either, and says whose the particle was. Must agree
/// with runtime.c's `code_nobody_took`.
fn nobody_took(particle: &Value, answer: &Value, env: &Environment) -> Result<(), String> {
    if !crate::flows::is_exception(answer) {
        return Ok(());
    }
    let says = |name| text_of(answer, name);
    match (says("source"), says("at"), says("handler"), says("message")) {
        (Some("core"), None, None, Some(message)) => {
            let of = Some(class_of(particle));
            unowned(&exception(message.to_string(), None, of), None, env)
        }
        _ => unowned(answer, None, env),
    }
}

/// A failure at the end of its way: to the program's `Exception … =>`, or
/// else lost, unless whoever runs the program wants to be told (`Unowned`).
/// `block` is the top-level statement it came out of, with its line.
fn unowned(failure: &Value, block: Option<String>, env: &Environment) -> Result<(), String> {
    if env.st().closed {
        return Ok(());
    }
    let told = env.unowned.get() == Unowned::Told && !env.st().closing;
    let mut failure = failure.clone();
    if env.first_handler("Exception").is_some() && !(told && is_failed_assert(&failure)) {
        let answer = dispatch_handler(&failure, env)?;
        if crate::flows::is_exception(&answer) {
            failure = answer;
        } else if block.is_none() {
            return Ok(());
        }
    }
    match told {
        true => {
            last_heard(env);
            env.st_mut().told = true;
            Err(told_of(&failure, block))
        }
        false => Ok(()),
    }
}

/// After this many events a run that is ending starts no further round of them.
/// Must match runtime.c's.
const MOST_LAST: usize = 10_000;

/// What was emitted before a failure that ends the run is heard first, as it is
/// where the failure is lost and the program goes on. What fails there, or
/// `Exit`s, does not take the place of that failure. A program that always emits
/// again has to end all the same (`MOST_LAST`). Must agree with runtime.c's
/// `last_heard`.
fn last_heard(env: &Environment) {
    let starting = {
        let mut st = env.st_mut();
        st.closing = true;
        std::mem::replace(&mut st.starting, false)
    };
    let mut all = 0;
    while let Ok(heard @ 1..) = hear_events(env) {
        all += heard;
        if all >= MOST_LAST {
            break;
        }
    }
    let mut st = env.st_mut();
    st.starting = starting;
    st.closing = false;
    st.closed = false;
}

/// Whether `failure` is an `assert` that did not hold. Must agree with
/// runtime.c's `code_unowned`.
fn is_failed_assert(failure: &Value) -> bool {
    text_of(failure, "source") == Some("core")
        && text_of(failure, "message") == Some("assertion failed")
}

fn text_of<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    let Value::Object(fields) = value else {
        return None;
    };
    fields.iter().find_map(|(key, value)| match value {
        Value::Str(text) if key == name => Some(&**text),
        _ => None,
    })
}

/// A failure in words: what it says, where in which handler it happened, when
/// that is not the top-level statement of `block`, and that one.
fn told_of(failure: &Value, block: Option<String>) -> String {
    let mut told = text_of(failure, "message").unwrap_or("").to_string();
    if let Some(at) = text_of(failure, "at") {
        match text_of(failure, "handler") {
            Some(handler) => told.push_str(&format!("\n  at {at}, in '{handler}'")),
            None if block.is_none() => told.push_str(&format!("\n  at {at}")),
            None => {}
        }
    }
    if let Some(block) = block {
        told.push('\n');
        told.push_str(&block);
    }
    told
}

/// Whether *any* linked module still expects to speak — the condition that
/// keeps the program up after its last statement. See [`keep_alive`].
///
/// Two tables, because a module can hold this program open two different
/// ways. `inbound` is modules that speak *first* — a queue this program
/// drains — and every one of those is asked here regardless of anything
/// else. `runtime_modules` is what `link` inside a handler opened, which is
/// most of what a held guest is: an `Attach { path }` that does `link path as opened`
/// gives the guest no reason to speak first at all when it owns a door of
/// its own and answers callers directly rather than through this program —
/// see `host`'s own README. Asking only `inbound` (as this did until now)
/// meant a runtime-linked guest with a working door but no message for its
/// host was never checked at all, and a program whose sole reason to stay
/// open was exactly that guest ended under it — while the compiled backend,
/// whose `code_runtime_any_serving` asks every runtime-linked module
/// unconditionally, did not. `close_module`'s own refusal-to-unlink check
/// already reads `runtime_modules` this same way; this is that made to
/// agree.
fn any_module_serving(env: &Environment) -> bool {
    // Both lists cloned out before anything is asked: a module's `serving`
    // is its own code, which may reach this environment.
    type Serving = Vec<Rc<dyn Fn() -> bool>>;
    let (sources, modules): (Serving, Serving) = {
        let st = env.st();
        (
            st.inbound.iter().map(|s| Rc::clone(&s.serving)).collect(),
            st.runtime_modules
                .iter()
                .flatten()
                .map(|o| Rc::clone(&o.serving))
                .collect(),
        )
    };
    sources.iter().any(|serving| serving()) || modules.iter().any(|serving| serving())
}

/// Raised by every push, waited on by [`keep_alive`].
///
/// **One signal for every module**, not one per queue: the program waits for
/// *something* to arrive, not for a particular module to speak, and a condvar
/// per queue would mean choosing which one to sleep on. `runtime.c` keeps a
/// single global for exactly the same reason.
///
/// A **count**, not a bare notification, because the two sides race by
/// design: a push can land between the drain that emptied the queues and the
/// wait that follows it. A signal sent in that window would be sent to
/// nobody, and the particle would sit there until the next re-check. A count
/// survives the gap — the waiter sees it is already non-zero and returns
/// without sleeping at all.
///
/// **One per `Environment`, not one per process.** A host that runs several
/// programs at once — a runtime holding an app each in its own environment —
/// gives every one of them its own. Shared, a push meant for one program
/// would wake all of them, and whichever woke first would consume the count
/// and leave the rest to sleep until the next re-check: a particle delivered
/// a second late for no reason its sender could see.
#[derive(Default)]
pub struct Wakeup {
    pending: Mutex<u64>,
    arrived: Condvar,
}

impl Wakeup {
    /// Called by a module's queue after it has pushed.
    pub fn signal(&self) {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        *pending += 1;
        self.arrived.notify_all();
    }

    /// Sleep until something is pushed, or for a second, for a host that waits
    /// for something else as well and signals when it comes.
    pub fn rest(&self) {
        self.wait(SERVING_RECHECK);
    }

    /// Sleep until something is pushed, or until it is time to re-ask who is
    /// still serving. Consumes the count whole: the drain that follows hands
    /// over everything queued in one pass, so one wait answers every push
    /// that led to it.
    fn wait(&self, timeout: Duration) {
        let pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let (mut pending, _) = self
            .arrived
            .wait_timeout_while(pending, timeout, |pending| *pending == 0)
            .unwrap_or_else(|e| e.into_inner());
        *pending = 0;
    }
}

/// How long a wait sleeps before re-asking whether anything is still serving.
///
/// **Not a poll interval** — delivery is exact, since every push signals. This
/// only bounds how long it takes to notice a module that *stopped* serving
/// without pushing anything on its way out (an `http_server` told to `Stop`).
/// One wakeup a second, and only while the program is otherwise idle.
const SERVING_RECHECK: Duration = Duration::from_secs(1);

/// Keeps the program up after its last statement, for as long as any linked
/// module is still expecting to speak.
///
/// This is the whole reason an app does not write a keep-alive loop of its
/// own. It is the same rule a JVM follows for non-daemon threads: `Listen`
/// starts a thread, that thread holds the program open, and the program ends
/// on its own once nothing holds it any more.
///
/// It cannot be a plain join. A pushed particle is dispatched to the
/// program's *own* handlers, which run here, on this thread, between
/// statements — a thread blocked in `join` is not between statements, and
/// every request would time out unanswered one frame below the handler that
/// should have answered it. So this parks, wakes on a push, drains, and parks
/// again: a join with a dispatch pump in it. `codegen.rs` emits the same loop
/// around `code_host_wait`.
pub fn keep_alive(env: &Environment) -> Result<(), String> {
    while any_module_serving(env) {
        env.wakeup().wait(SERVING_RECHECK);
        drain_inbound(env)?;
    }
    Ok(())
}

/// Hand one particle to this environment's own handlers and give back what
/// they answered — `Value::Null` when nothing handled its class.
///
/// This is what lets a host keep a program *resident*: run it once, hold the
/// environment, and push work into it afterwards. Without it a program is a
/// script that runs and ends, which is fine for a program that owns its
/// process and useless for one being hosted alongside others.
pub fn deliver(particle: &Value, env: &Environment) -> Result<Value, String> {
    let answer = dispatch_handler(particle, env)?;
    while hear_events(env)? > 0 {}
    Ok(answer)
}

/// Hand over everything the environment's linked modules have queued, and
/// answer each. Returns how many were dispatched.
///
/// A host driving several programs calls this instead of `keep_alive`: it
/// decides when each one gets a turn, rather than each one parking on its own
/// thread forever.
pub fn drain(env: &Environment) -> Result<usize, String> {
    drain_inbound(env)
}

/// One linked module's half of the inbound conversation: what it has queued,
/// where the program's answer goes, and whether it is still expecting to
/// speak at all.
#[derive(Clone)]
struct InboundSource {
    /// The alias it was linked under — where a trace says a pushed particle
    /// came from.
    name: Rc<str>,
    drain: InboundDrain,
    reply: InboundReply,
    /// `code_module_serving` behind a closure, so this stays free of any
    /// `native-modules`-only type — the same reason `drain` and `reply` are
    /// closures rather than a module handle.
    serving: Rc<dyn Fn() -> bool>,
}

/// Hands one module the answer to a particle it pushed — the pushed particle
/// and the handler's return value, which is null when nothing handled it,
/// after the number the module pushed it under (0 for none). Whether the
/// module was waiting for it.
pub type InboundReply = Rc<dyn Fn(u64, &Value, &Value) -> bool>;

/// Takes what one module has pushed so far.
pub type InboundDrain = Rc<dyn Fn() -> Vec<Pushed>>;

/// A particle a module pushed.
pub struct Pushed {
    /// The number the module pushed it under, 0 for none.
    pub to: u64,
    /// The file that had asked the module for something when it did, or
    /// [`NOBODY`].
    pub asker: usize,
    pub particle: Value,
}

/// No file: what a module says by itself, for everyone who handles it.
pub const NOBODY: usize = usize::MAX;

/// Collects every `Stmt::HandlerDef` into `env.handlers` before a single
/// statement runs. Hoisting is what lets a handler emit to one defined later
/// in the file — without it, which handlers a body could reach would depend
/// on definition order.
///
/// A handler may reach itself, directly or through others:
/// depth is bounded at run time, by `MOST_LIVE`, not refused up front.
///
/// Descends into `Stmt::Import` bodies (a linked module's top level is a top
/// level too) and nothing
/// else: the parser already rejects a definition inside an `if`, a block, or
/// a loop.
fn register_handlers(stmts: &[Stmt], env: &Environment, file: usize) -> Result<(), String> {
    for stmt in stmts {
        match stmt {
            Stmt::HandlerDef {
                class_name,
                fields,
                open,
                asked,
                body,
            } => {
                if env.st().handlers.contains_key(class_name) {
                    return Err(format!(
                        "duplicate handler for '{class_name}': only one handler per class in a file"
                    ));
                }
                let handler = Rc::new(HandlerBody {
                    fields: fields.clone(),
                    open: *open,
                    asked: Rc::clone(asked),
                    body: body.clone(),
                    file,
                });
                // One table for the program: who a `to this` or a name's
                // is for is `apart.rs`'s to say.
                env.st_mut().handlers.insert(class_name.clone(), handler);
            }
            Stmt::Import { body, file, .. } => {
                // Room for the file's world, made before anything can run:
                // handlers are hoisted, so one may be reached before the
                // `link` that would otherwise create it.
                {
                    let mut st = env.st_mut();
                    if st.file_scopes.len() <= *file {
                        st.file_scopes.resize_with(file + 1, Scope::default);
                    }
                }
                register_handlers(body, env, *file)?
            }
            _ => {}
        }
    }
    Ok(())
}

pub fn run(program: &Program) -> Result<Environment, String> {
    run_with(program, Environment::default())
}

/// Everything that happens before a program is *open for business*: its
/// handlers registered, the pre-run checks passed, its top-level
/// statements executed. What comes back is an environment that answers
/// `ask_program` — a program as a thing to be talked to rather than one
/// that runs to its end.
///
/// `run_with` is this followed by `keep_alive` and the unlinking; the
/// `interpreter` module is this alone, keeping the environment and
/// dispatching into it as the base module asks.
///
/// In place, through a shared reference, and the environment must not move
/// afterwards: a linked module that this program hosts keeps the address
/// (`native.rs`'s `HOSTING`) for as long as it may ask the program a
/// question. `run_with` boxes the environment for that reason; a caller
/// that keeps one itself must keep it where it is.
pub fn prepare(program: &Program, env: &Environment) -> Result<(), String> {
    go_on(program, 0, env).map_err(|(_, message)| message)
}

/// `prepare`, for a program whose first `done` statements this environment
/// has run already: only those after them run, and what every file's names
/// hold stays. A session (`repl.rs`) grows its program this way.
///
/// An error comes with how many statements of the program have run.
pub fn go_on(program: &Program, done: usize, env: &Environment) -> Result<(), (usize, String)> {
    let ran = top_level(program, done, env);
    env.st_mut().starting = false;
    ran?;
    // The top level is done, and what it emitted is heard now.
    drain_inbound(env)
        .map(|_| ())
        .map_err(|message| (program.statements.len(), message))
}

fn top_level(program: &Program, done: usize, env: &Environment) -> Result<(), (usize, String)> {
    let before = |message| (done, message);
    // The same pre-run check `code build` has always run (`verify.rs`, which
    // both backends share). An error inside a handler body is an `Exception`
    // value, so an undefined name found only on reaching it would leave the
    // interpreted program running to completion while `code build` refused it
    // outright — the two modes disagreeing about which programs fail, which is
    // the one thing they may not do.
    crate::verify::verify_defined(program).map_err(before)?;
    env.st_mut().types = crate::types::Types::of(program);
    let debugging = env.debugging.get();
    let resolved = tree::resolve(program, debugging.is_some());
    #[cfg(feature = "native-modules")]
    crate::native::set_program_folder(program.folder());
    {
        let mut st = env.st_mut();
        let old = std::mem::take(&mut st.scopes[0]);
        st.scopes[0] = old.laid_out(&resolved.files[0]);
        // Files are numbered as they are linked, so those linked before keep
        // their number.
        let mut old = std::mem::take(&mut st.file_scopes).into_iter();
        let files = resolved.files.iter();
        st.file_scopes = files
            .map(|layout| old.next().unwrap_or_default().laid_out(layout))
            .collect();
        st.handlers.clear();
        st.listeners = Rc::new(resolved.listeners.clone());
        st.libraries = Rc::new(resolved.libraries);
        st.apart = Rc::new(resolved.apart.clone());
        st.starting = true;
    }
    register_handlers(&resolved.body, env, 0).map_err(before)?;
    // A program that answers `Trace` is given one after each interaction;
    // one that does not records nothing. Decided once, here, because the
    // handlers are all known by now and never change while it runs.
    if env.first_handler(crate::flows::HANDLER).is_none() {
        env.st_mut().flows = None;
    } else if env.st().flows.is_none() {
        env.st_mut().flows = Some(crate::flows::Flows::new());
    }

    if let Some(debugging) = debugging {
        debugging.enter(None, None, 0, env);
    }
    for (i, stmt) in resolved.body.iter().enumerate().skip(done) {
        // Can only ever be `Flow::Normal` out here: the parser rejects a
        // `break` that isn't inside a loop, so nothing can propagate one up
        // to the top level.
        //
        // The one place an error that ends the program is given its
        // position. Every error site below stays a plain `String`. One nested
        // in an `if`, a `loop` or a linked file has already left its own
        // statement in `State::failed`; anything else is this statement's.
        if let (Some(debugging), Some(at), Some(source)) = (
            debugging,
            resolved.body.starts.get(i),
            &resolved.body.source,
        ) {
            if !matches!(stmt, Stmt::HandlerDef { .. } | Stmt::TypeDef) {
                let source = Rc::clone(source);
                debugging.before(crate::debug::Place { source, at: *at }, env);
            }
        }
        let ran = exec(stmt, env)
            .map(|_| ())
            .inspect_err(|message| {
                if let Some(debugging) = debugging {
                    debugging.failed(message, env);
                }
            })
            .and_then(|_| drain_inbound(env).map(|_| ()));
        let Err(message) = ran else {
            continue;
        };
        if std::mem::take(&mut env.st_mut().told) {
            return Err((i, message));
        }
        env.failed_at(
            resolved.body.source.as_ref(),
            resolved.body.starts.get(i).copied(),
        );
        let failed = env.st().failed.clone();
        let block = failed.map(|(source, at)| source.block(at));
        // Without a module it links it is not a program that failed, but no
        // program: whoever starts it is told, as a built one tells it.
        if std::mem::take(&mut env.st_mut().unlinked) {
            return Err((i, format!("{message}\n{}", block.unwrap_or_default())));
        }
        let failure = env.failure(message, None);
        let ended = unowned(&failure, block, env);
        env.st_mut().told = false;
        // Whoever took it, what is under it at the top level does not run.
        // The handlers do: a module that serves keeps the program up.
        return ended.map_err(|message| (i, message));
    }
    Ok(())
}

/// The last a program does: whatever it linked as it ran is released.
pub fn close(env: &Environment) {
    env.unlink_all();
}

/// Like `run`, but against a caller-supplied `Environment` rather than
/// always starting from `Environment::default()` — the hook
/// `crates/code-wasm` needs to pre-link its JS-callback modules
/// (`Environment::link_module`) before the program itself ever runs, since
/// a `JsBridge`-formatted `ImportNative` only ever checks an alias is
/// already present, never resolves one itself (see that arm below).
pub fn run_with(program: &Program, env: Environment) -> Result<Environment, String> {
    // Boxed so its address holds for the whole run: a hosted module keeps
    // it (see `prepare`). Moving it out of a frame that returned it — which
    // is what an earlier `prepare` did — left every such module pointing at
    // a dead stack slot, and the next question it asked ran handlers on a
    // stale copy of the state whose buffers the live one still owned.
    let env = Box::new(env);
    prepare(program, &env)?;
    // The last statement is not the end of the program: a module that is
    // still serving holds it open, and pushed particles keep reaching their
    // handlers until nothing does. See `keep_alive`.
    keep_alive(&env)?;
    // Last, once nothing can reach them again: anything still linked at
    // runtime is closed, so a guest that was never `unlink`ed still reaches
    // its own release point. `codegen.rs`'s `emit_cleanup` does the same.
    env.unlink_all();
    Ok(*env)
}

/// Whether a statement finished normally or hit a `break` that the innermost
/// enclosing `Stmt::Loop` still has to act on. Nested `if`/block bodies just
/// pass it straight through — a `break` inside an `if` inside a loop breaks
/// the loop, not the `if`.
#[derive(Debug, Clone, PartialEq)]
enum Flow {
    Normal,
    Break,
    /// `return <particle>` — unwinds to the enclosing handler body, which is
    /// the only thing that ever consumes it. Propagates outward through
    /// `if`/block/loop bodies like `Break`, but no loop absorbs it.
    Return(Value),
    /// Like `Break`, but the enclosing loop starts its next iteration
    /// instead of stopping. Propagates outward through `if`/block bodies
    /// exactly the same way.
    Continue,
}

/// A snapshotted `Stmt::Loop` container — an `Array` or an `Object`, indexed
/// uniformly as `len()` positions each yielding `(key, value)`. Shaped as
/// exactly this pair because it is what `runtime.c`'s `code_iter_len` /
/// `code_iter_at` / `code_iter_key` already expose, so the interpreter and
/// the compiled backend read as the same algorithm — see `Stmt::Loop`'s doc
/// comment for the law (`X[k] = v`) this exists to satisfy.
enum LoopIter {
    Array(Rc<Vec<Value>>),
    Object(Rc<crate::value::ObjectFields>),
}

impl LoopIter {
    fn len(&self) -> usize {
        match self {
            LoopIter::Array(items) => items.len(),
            LoopIter::Object(fields) => fields.len(),
        }
    }

    /// `i` is always in range — the only caller is the loop above, which
    /// only ever asks for `0..self.len()`.
    fn at(&self, i: usize) -> (Value, Value) {
        match self {
            LoopIter::Array(items) => (Value::Number(i as f64), items[i].clone()),
            LoopIter::Object(fields) => {
                let (key, value) = &fields[i];
                (Value::Str(key.as_str().into()), value.clone())
            }
        }
    }
}

/// Runs a lexical block and clears its local slots on every exit, errors
/// included — hence the explicit `result` binding
/// rather than `?` mid-function.
fn exec_scoped_body(body: &Block, env: &Environment) -> Result<Flow, String> {
    env.enter_block(body);
    let result = exec_body(body, env);
    env.clear_block(body);
    result
}

fn exec_body(body: &Block, env: &Environment) -> Result<Flow, String> {
    body.code
        .as_ref()
        .expect("block lowered before execution")
        .run(env)
}

/// What a link in `file` of the module numbered `module` is of for both: the
/// file hears what the module emits to its base, and the module's own links
/// are of what this one `uses` for them. Must match `codegen.rs`'s `gen_uses`.
fn below(
    module: usize,
    uses: &[(String, EmitTarget)],
    file: usize,
    env: &Environment,
) -> Result<(), String> {
    #[cfg(feature = "native-modules")]
    {
        let Some(native) = env.st().opened[&module].native.clone() else {
            return Ok(());
        };
        native.heard_by(env, file);
        for (its, mine) in uses {
            let mine = match mine {
                EmitTarget::Module(alias, binding, _) => {
                    let asks = crate::entry::LIBRARY_ASKS + module;
                    EmitTarget::Module(alias.clone(), binding.clone(), asks)
                }
                mine => mine.clone(),
            };
            native.given(its, env, move |particle, env| {
                match emit_to(&mine, particle, env, false) {
                    Ok(answer) => answer,
                    Err(message) => exception(message, env.take_position(), None),
                }
            })?;
        }
    }
    #[cfg(not(feature = "native-modules"))]
    let _ = (module, uses, file, env);
    Ok(())
}

fn exec(stmt: &Stmt, env: &Environment) -> Result<Flow, String> {
    match stmt {
        // `exported` is a module-boundary marker consumed by `loader.rs`; a
        // declaration behaves identically either way.
        Stmt::ImportNative {
            alias,
            module,
            opens: false,
            uses,
            file,
            ..
        } => {
            let opened = env.st().opened[module].clone();
            env.link_resolved(alias, *module, opened.vars, opened.dispatch);
            below(*module, uses, *file, env)?;
            Ok(Flow::Normal)
        }
        Stmt::Linked(alias) => {
            env.set(alias, Value::Object(Rc::new(Vec::new().into())));
            Ok(Flow::Normal)
        }
        Stmt::ImportNative {
            alias,
            path,
            format,
            module: number,
            uses,
            file,
            ..
        } => match format {
            NativeFormat::Static { .. } => {
                env.st_mut().unlinked = true;
                Err(format!(
                    "link \"{path}\": .a modules only work with 'code build', not 'code run'"
                ))
            }
            // The host (`crates/code-wasm`) must have already called
            // `Environment::provide_module(path, ...)` before the program
            // started running at all — `path` is the name the host
            // registered it under, which `alias` (this `link ... as
            // <alias>`) may rename. See `ast::NativeFormat::JsBridge`.
            NativeFormat::JsBridge => {
                let (vars, dispatch) =
                    env.st()
                        .available_modules
                        .get(path)
                        .cloned()
                        .ok_or_else(|| {
                            format!(
                            "link \"{path}\": no module named '{path}' was provided before running"
                        )
                        })?;
                env.link_resolved(alias, *number, vars, dispatch);
                Ok(Flow::Normal)
            }
            NativeFormat::Dynamic => {
                #[cfg(feature = "native-modules")]
                {
                    let module =
                        NativeModule::open(path).inspect_err(|_| env.st_mut().unlinked = true)?;
                    // This program is the module's base (`code_abi.h` item
                    // 14): what it asks with `code_base_ask` reaches these
                    // handlers.
                    let env_ptr: *const Environment = env;
                    unsafe { module.be_base(env_ptr) };
                    // The module's exported variables (constants) become an
                    // object bound under `alias`, so `alias.name` is ordinary
                    // field access — the same binding `Import`'s alias uses.
                    // A module with no `code_module_vars` export yields an
                    // empty object.
                    let vars = module.vars()?;
                    // Taken before the module moves into the closure below;
                    // the queue outlives both (it was leaked at `open`).
                    let inbound = module.inbound_handle();
                    // Which environment to wake: this one. Set here rather
                    // than when the queue was built, because the queue is
                    // handed to the module before there is an environment for
                    // it to belong to.
                    inbound.wake(env.wakeup());
                    let module = Rc::new(module);
                    let dispatching = Rc::clone(&module);
                    let asker = Rc::clone(&env.st().asker);
                    let dispatch: ModuleDispatch = Rc::new(move |v| {
                        dispatching.asked_by(asker.replace(NOBODY));
                        dispatching.dispatch(v)
                    });
                    let asking = Rc::clone(&module);
                    if module.drains() {
                        let draining = Rc::clone(&module);
                        let drain = Rc::new(move || draining.drain());
                        env.st_mut().linked_drains.push(drain);
                    }
                    let vars = Value::Object(Rc::new(vars.into()));
                    env.link_resolved(alias, *number, vars, dispatch);
                    if let Some(opened) = env.st_mut().opened.get_mut(number) {
                        opened.native = Some(Rc::clone(&module));
                    }
                    below(*number, uses, *file, env)?;
                    env.link_inbound(
                        alias,
                        Rc::new(move || inbound.take()),
                        Rc::new(move |to, particle, answer| module.reply(to, particle, answer)),
                        Rc::new(move || asking.serving()),
                    );
                    Ok(Flow::Normal)
                }
                #[cfg(not(feature = "native-modules"))]
                {
                    let _ = (alias, path, uses, file);
                    Err("native modules aren't supported in this build".to_string())
                }
            }
        },
        Stmt::LinkRuntime {
            alias,
            path,
            new,
            file: by,
        } => {
            let path = eval(path, env)?;
            let Value::Str(ref path) = path else {
                return Err(format!("'link' needs a path, found {}", a_type_name(&path)));
            };
            #[cfg(feature = "native-modules")]
            {
                // Only a `.so`. A `.code` source would mean adding handlers
                // while the program runs — deliberately out of scope — and a
                // `.a` is linked into the binary at build time and has
                // nothing to open. Checked on the value rather than in the
                // parser because there is no value until now.
                if !path.ends_with(".so") {
                    return Err(format!(
                        "'link {path}' inside a handler can only open a module ('.so') \
                         — a '.code' source would add handlers while the program runs, and \
                         a '.a' is already part of this binary"
                    ));
                }
                // `dlopen` only treats its argument as a *path* when it
                // contains a slash; a bare name it looks for the way it
                // looks for a shared library, along the loader's search
                // paths — so `link "guest.so"` would quietly miss the file
                // sitting right there and report it as absent. A top-level
                // `link` never runs into this because `loader.rs` has
                // already turned the spelling into a real path before either
                // backend sees it. Here there is no such pass, so "taken as
                // written" has to be made to mean "as a path", which is what
                // a program that just built one out of a directory and a
                // name meant by it. Must match `runtime.c`.
                let path: &str = &if path.contains('/') {
                    path.to_string()
                } else {
                    format!("./{path}")
                };
                let file = std::fs::canonicalize(path).ok().filter(|_| !new);
                if let Some((address, native)) =
                    file.as_ref().and_then(|file| env.linked_again(file))
                {
                    native.heard_by(env, *by);
                    env.set(alias, address);
                    return Ok(Flow::Normal);
                }
                let module = NativeModule::open(path)?;
                // A module that speaks first used to be refused here,
                // because the drain ran only over the modules known when the
                // program started. It is listened to now: its queue joins
                // the same list a top-level `link` adds to, and leaves it
                // again on `unlink`. So a door can be chosen while the
                // program runs — which is the point, since an application
                // that may be held cannot know at build time whether it is
                // opening a port or being given a membrane. Must match
                // `runtime.c`'s `code_runtime_link`.
                let inbound = module.has_inbound().then(|| {
                    let queue = module.inbound_handle();
                    // Which environment to wake: this one, the same as for a
                    // top-level link, so one park covers everything.
                    queue.wake(env.wakeup());
                    queue
                });
                // Become its host before anything else touches it: from
                // here on every `link` inside this module asks this
                // program's handlers instead of the filesystem, which is
                // what lets a guest share what the host already has rather
                // than opening its own.
                let env_ptr: *const Environment = env;
                unsafe { module.be_base(env_ptr) };
                let guest = unsafe { module.host(path, env_ptr) };
                // How its modules wake this program: the same wakeup
                // this program's own modules signal, so one park covers
                // both and nothing polls.
                crate::native::set_host_wakeup(env.wakeup());
                let module = Rc::new(module);
                module.heard_by(env, *by);
                let native = Rc::clone(&module);
                let dispatching = Rc::clone(&module);
                let draining = Rc::clone(&module);
                let asking = Rc::clone(&module);
                let inbound = inbound.map(|queue| {
                    let replying = Rc::clone(&module);
                    let serving = Rc::clone(&module);
                    env.link_inbound(
                        alias,
                        Rc::new(move || queue.take()),
                        Rc::new(move |to, particle, answer| replying.reply(to, particle, answer)),
                        Rc::new(move || serving.serving()),
                    )
                });
                // A program that answers `Trace` wants to see inside what
                // it holds too: asked once, before anything runs in it.
                if let Some(flows) = &env.st().flows {
                    module.flows_on();
                    module.flows_quiet(flows.delivering());
                }
                let taking = Rc::clone(&module);
                let quieting = Rc::clone(&module);
                let asker = Rc::clone(&env.st().asker);
                let module = RuntimeModule {
                    file,
                    native,
                    links: 1,
                    dispatch: Rc::new(move |v| {
                        dispatching.asked_by(asker.replace(NOBODY));
                        dispatching.dispatch(v)
                    }),
                    release: Rc::new(move || module.release()),
                    drain: Rc::new(move || draining.drain()),
                    serving: Rc::new(move || asking.serving()),
                    guest,
                    inbound,
                    flows_take: Rc::new(move || taking.flows_take()),
                    flows_quiet: Rc::new(move |on| quieting.flows_quiet(on)),
                    program: Value::Str(path.into()),
                };
                let address = env.open_module(module);
                env.set(alias, address);
                Ok(Flow::Normal)
            }
            #[cfg(not(feature = "native-modules"))]
            {
                let _ = (alias, path, new, by);
                Err("native modules aren't supported in this build".to_string())
            }
        }
        Stmt::Unlink(address) => {
            let address = eval(address, env)?;
            env.close_module(&address)?;
            Ok(Flow::Normal)
        }
        Stmt::Import {
            alias, body, file, ..
        } => {
            // The linking file's world goes home first and the linked one
            // starts empty. That is the direction, and since `export` was
            // removed nothing travels back up either: a `.code` module
            // answers particles, and its names are its own. `link` is
            // top-level only, so there is exactly one frame to put away.
            let debugging = env.debugging.get();
            if let Some(debugging) = debugging {
                debugging.enter(None, None, *file, env);
            }
            let entered = env.enter_file(*file);
            let result = exec_body(body, env);
            if let Some(debugging) = debugging {
                debugging.leave();
            }
            // Kept rather than dropped: the file's handlers are still to
            // run, and this is the world they run in.
            env.leave_file(entered);
            result?;

            // An alias on a `.code` link binds an empty object. There is
            // nothing for it to hold now that a module exports no names —
            // but `as` still reads as one thing everywhere, and a field off
            // it answers null, which is exactly what a name the module had
            // not exported already answered.
            if let Some(alias) = alias {
                env.set(alias, Value::Object(Rc::new(Vec::new().into())));
            }
            Ok(Flow::Normal)
        }
        // `fishes[5].x = v` sets the part on the variable's own value, taken
        // out while it is changed, so a level nothing else holds is changed
        // where it stands (`Rc::make_mut`) — `code_set_at` is the compiled
        // half.
        Stmt::Assign {
            name,
            value: Expr::SetAt { base, path, value },
            ..
        } if matches!(&**base, Expr::Ident(read) if read == name) => {
            let keys = path
                .iter()
                .map(|key| eval(key, env))
                .collect::<Result<Vec<_>, _>>()?;
            let new = eval(value, env)?;
            let mut whole = env.take(name);
            let answer = set_at(&mut whole, &keys, new);
            env.set(name, whole);
            answer.map(|()| Flow::Normal)
        }
        Stmt::Assign {
            name,
            value: Expr::Binary(lhs, BinOp::Add, rhs),
        } if matches!(&**lhs, Expr::Ident(read) if read == name) => {
            // Expressions are pure: evaluate all reads/errors before changing
            // the binding, including self-append and interpolations using it.
            let left = env.read(name);
            let right = eval(rhs, env)?;
            if matches!(&left, Value::Array(_)) {
                // Only the temporary read dies here. RHS/self/iteration
                // snapshots still own the old list and force detachment.
                drop(left);
                let mut state = env.st_mut();
                let Some(Value::Array(items)) = state.scopes[name.frame].values[name.slot].as_mut()
                else {
                    unreachable!("pure expression changed its binding")
                };
                let items = Rc::make_mut(items);
                if let Value::Array(suffix) = &right {
                    items.extend(suffix.iter().cloned());
                } else {
                    items.push(right);
                }
                return Ok(Flow::Normal);
            }
            if let (Value::Object(_), Value::Object(updates)) = (&left, &right) {
                drop(left);
                let mut state = env.st_mut();
                let Some(Value::Object(fields)) =
                    state.scopes[name.frame].values[name.slot].as_mut()
                else {
                    unreachable!("pure expression changed its binding")
                };
                merge_object_into(fields, updates);
                return Ok(Flow::Normal);
            }
            if matches!(&left, Value::Str(_))
                && !matches!(&right, Value::Array(_) | Value::Object(_) | Value::Null)
            {
                // Release only our temporary read. Any real aliases (including
                // right itself) continue to force a copy before the write.
                drop(left);
                let mut state = env.st_mut();
                let scope = &mut state.scopes[name.frame];
                let Some(Value::Str(text)) = scope.values[name.slot].as_mut() else {
                    unreachable!("pure expression changed its binding")
                };
                match &right {
                    Value::Str(suffix) => text.push_str(suffix),
                    value => text.push_str(&value.to_string()),
                }
                return Ok(Flow::Normal);
            }
            let value = apply_binop(BinOp::Add, &left, &right)?;
            env.set(name, value);
            Ok(Flow::Normal)
        }
        // `stack = stack[0, length - 1)`, and any `name = name[from, to)` on
        // a list: the variable's own list cut where it stands when nothing
        // else holds it (`Rc::make_mut`), rather than the kept part copied —
        // one pop at a time was n² work. `code_slice_into` is the compiled
        // half. Reads and bounds first, in the order the slice makes them.
        Stmt::Assign {
            name,
            value:
                Expr::Slice {
                    value: whole,
                    from,
                    to,
                },
        } if matches!(&**whole, Expr::Ident(read) if read == name) => {
            let left = env.read(name);
            let start = range_bound(&eval(from, env)?, "start")?;
            let end = range_bound(&eval(to, env)?, "end")?;
            let Value::Array(items) = &left else {
                let cut = slice_operand(&left, start, end)?;
                env.set(name, cut);
                return Ok(Flow::Normal);
            };
            let len = items.len() as f64;
            let lo = start.max(0.0).min(len) as usize;
            let hi = (end.max(0.0).min(len) as usize).max(lo);
            drop(left);
            let mut state = env.st_mut();
            let Some(Value::Array(items)) = state.scopes[name.frame].values[name.slot].as_mut()
            else {
                unreachable!("pure expression changed its binding")
            };
            let items = Rc::make_mut(items);
            items.truncate(hi);
            items.drain(..lo);
            Ok(Flow::Normal)
        }
        Stmt::Assign { name, value, .. } => {
            let v = eval(value, env)?;
            env.set(name, v);
            Ok(Flow::Normal)
        }
        Stmt::Assert(expr) => {
            if boolean(expr, env, "assert")? {
                Ok(Flow::Normal)
            } else {
                Err("assertion failed".to_string())
            }
        }
        Stmt::If { condition, body } => {
            if boolean(condition, env, "if")? {
                exec_scoped_body(body, env)
            } else {
                Ok(Flow::Normal)
            }
        }
        Stmt::Loop { over, body } => {
            match over {
                Some(over) => {
                    // Evaluated once, up front. Holding the `Rc` here is what
                    // makes that a real snapshot: the body may reassign
                    // whatever binding the container came from without
                    // disturbing the iteration (and since no value is ever
                    // mutated in place, the snapshot can't go stale either
                    // way — see memory `new-code-memory-management`).
                    // Matched by reference, not by move: `Value` has a
                    // manual `Drop` (see value.rs), and Rust forbids moving a
                    // field out of such a type. `Rc::clone` is the O(1)
                    // equivalent anyway.
                    let evaluated = eval(&over.iterable, env)?;
                    let container = match &evaluated {
                        Value::Array(items) => LoopIter::Array(Rc::clone(items)),
                        Value::Object(fields) => LoopIter::Object(Rc::clone(fields)),
                        v => {
                            return Err(format!(
                                "loop requires an array or object, found {}",
                                a_type_name(v)
                            ))
                        }
                    };
                    for i in 0..container.len() {
                        let (key, value) = container.at(i);
                        env.enter_block(body);
                        if let Some(key_name) = &over.key {
                            env.set(key_name, key);
                        }
                        env.set(&over.value, value);
                        let flow = exec_body(body, env);
                        env.clear_block(body);
                        drain_between_iterations(env)?;
                        // `Continue` needs no action beyond ending this
                        // iteration, which returning from the body already
                        // did — only `Break` changes what happens next.
                        // `Return` belongs to the enclosing handler, so it
                        // passes straight through rather than being absorbed.
                        match flow? {
                            Flow::Break => break,
                            Flow::Return(value) => return Ok(Flow::Return(value)),
                            _ => {}
                        }
                    }
                }
                // `loop { }` — nothing bounds this but `break`. See
                // `Stmt::Loop`'s doc comment on the guarantee that gives up.
                None => loop {
                    env.enter_block(body);
                    let flow = exec_body(body, env);
                    env.clear_block(body);
                    drain_between_iterations(env)?;
                    match flow? {
                        Flow::Break => break,
                        Flow::Return(value) => return Ok(Flow::Return(value)),
                        _ => {}
                    }
                },
            }
            Ok(Flow::Normal)
        }
        Stmt::Send {
            particle,
            target,
            result,
            certain,
            asked,
            takes,
            answers,
        } => {
            let value = eval(particle, env)?;
            // Asked once, here, before the target is even looked at: whether
            // something is a particle has nothing to do with where it was
            // being sent. And the module path could not ask at all: a module reads `_class`,
            // finds none, and cannot tell "not a particle" from "a class I
            // don't handle", so it answered null to both. `send 5 to math`
            // therefore did nothing while `send 5 to this` failed.
            //
            // A non-particle `send` is the *emitting* frame's own mistake, not
            // something a recipient did, so it fails here and the frame
            // returns an `Exception` — no target is dispatched to at all.
            // Must match codegen.rs's `gen_emit`.
            check_emittable(&value)?;
            // Opened before the target is dispatched to, so a trace reads in
            // call order: a boundary is numbered before the boundaries it
            // causes. `depth` is how many handlers were already running, which
            // is what tells a replay which boundaries are roots.
            let traced = {
                let st = env.st();
                st.tracer.as_ref().map(|recorder| {
                    (
                        Rc::clone(recorder),
                        recorder.begin(st.active.values().sum(), trace_target(target), &value),
                    )
                })
            };
            // The program's own record of this interaction, when it asked for
            // one: opened before the target runs, closed whatever it answers.
            // At the top of the program an emit *is* an interaction — the
            // root — and nothing to `core` is ever one of its steps.
            let flow = if matches!(target, EmitTarget::Core) {
                None
            } else {
                let top = env.st().active.is_empty();
                let target_name = trace_target(target);
                env.st_mut()
                    .flows
                    .as_mut()
                    .and_then(|flows| flows.begin(&target_name, &value, top.then_some("this")))
            };
            let refused = takes
                .as_deref()
                .and_then(|takes| module_refuses(takes, &value, env));
            let output = match refused {
                Some(answer) => Ok(answer),
                None => emit_to(target, &value, env, *certain),
            };
            // Whoever it was sent to had nothing to say to it.
            let output = output.map(|answer| match answer {
                Value::Null => {
                    let class = class_of(&value);
                    let from = trace_target(target);
                    let from = crate::trace::named(&from);
                    let message = format!("'{class}' got no answer from {from}");
                    exception(message, None, None)
                }
                // Or it is not what a module says it answers.
                answer if !answers.is_empty() => {
                    let class = class_of(&value);
                    let said = answers.iter().find(|one| one.class == class);
                    let fault = said.and_then(|said| said.fault(&answer, &env.st().types));
                    fault.map_or(answer, |fault| exception(fault, None, None))
                }
                answer => answer,
            });
            // A call into a program this one holds: what it did inside is
            // part of this interaction, under this step.
            // Collected even when this call was not recorded (the `Trace`
            // handler's own work): a held library records every call from
            // its host, and one left behind would be spliced under whatever
            // call came next.
            if let EmitTarget::Module(alias, binding, _) = target {
                if !env.st().modules.contains_key(alias) {
                    if let Some(address) = binding.as_ref().map(|b| env.read(b)) {
                        absorb_guests(env, Some(&address), flow);
                    }
                }
            }
            if let Some(opened) = flow {
                let failure = crate::flows::failure_of(&output);
                finish_flow(env, opened, failure)?;
            }
            let output = output?;
            if let Some(debugging) = env.debugging.get() {
                debugging.emitted(Emitted {
                    to: trace_target(target),
                    particle: value,
                    answer: output.clone(),
                });
            }
            if let Some((recorder, sequence)) = traced {
                recorder.finish(sequence, &output);
            }
            // Nothing under this emit asks about a failure, so it is no
            // answer here: it goes up as it is.
            if !asked && crate::flows::is_exception(&output) {
                let message = text_of(&output, "message").unwrap_or("").to_string();
                env.st_mut().going_up = Some(output);
                return Err(message);
            }
            match result {
                Some(EmitResult::Whole(name)) => env.set(name, output),
                // Each field read exactly as `.field` reads it — an absent
                // one is null, and an answer that is not an object is this
                // frame's error. `codegen.rs` reaches the same two rules by
                // calling the same `code_field` a `.` compiles to.
                Some(EmitResult::Fields(fields)) => {
                    for entry in fields {
                        let bound = match &output {
                            Value::Object(answer) => answer
                                .iter()
                                .find(|(k, _)| *k == entry.field)
                                .map(|(_, v)| v.clone())
                                .unwrap_or(Value::Null),
                            other => {
                                return Err(format!(
                                    "cannot read field '{}' of {} — '.' requires an object",
                                    entry.field,
                                    a_type_name(other)
                                ))
                            }
                        };
                        if let Some(label) = &entry.label {
                            let st = env.st();
                            if !st.types.contains(label, &bound) {
                                let says = crate::held::expects(&entry.field, label);
                                let answer = Some(&output);
                                return Err(crate::held::refusal(
                                    &says,
                                    &entry.field,
                                    label,
                                    &bound,
                                    answer,
                                    &st.types,
                                ));
                            }
                        }
                        env.set(&entry.name, bound);
                    }
                }
                None => {}
            }
            Ok(Flow::Normal)
        }
        Stmt::Emit { particle, target } => {
            let particle = eval(particle, env)?;
            check_emittable(&particle)?;
            let to = match target {
                None => Heard::Everyone,
                // Where this runs, and not where the event is heard.
                Some(EmitTarget::File(file, name)) => {
                    let handler = env.handler_of(*file, &particle);
                    // Who links a file need not take what it says.
                    if handler.is_none() && **name == *"base" {
                        return Ok(Flow::Normal);
                    }
                    Heard::File(handler, *file, Rc::clone(name))
                }
                Some(EmitTarget::Core) => Heard::Core,
                Some(EmitTarget::Module(alias, binding, file)) => {
                    let linked = env.st().modules.contains_key(alias);
                    let address = binding.as_ref().filter(|_| !linked);
                    match address.map(|binding| env.read(binding)) {
                        Some(Value::Null) | None if !linked => {
                            return Err(format!("no linked module named '{}'", written(alias)))
                        }
                        Some(address) => {
                            env.module_at(&address)?;
                            Heard::At(address, *file)
                        }
                        None => Heard::Module(alias.clone(), *file),
                    }
                }
            };
            env.say(particle, to);
            Ok(Flow::Normal)
        }
        Stmt::Break => Ok(Flow::Break),
        Stmt::Continue => Ok(Flow::Continue),
        // A name for a set of values: `code check`'s, nothing to run.
        Stmt::TypeDef => Ok(Flow::Normal),
        Stmt::Pause(place) => {
            if let Some(debugging) = env.debugging.get() {
                debugging.before(place.clone(), env);
            }
            Ok(Flow::Normal)
        }
        // Already collected by `register_handlers` before execution began —
        // reaching the definition in statement order does nothing.
        Stmt::HandlerDef { .. } => Ok(Flow::Normal),
        // Run by `run_handler`, when the body it ends fails.
        Stmt::OnFailure { .. } | Stmt::Pass => Ok(Flow::Normal),
        Stmt::Return { value, .. } => {
            let value = eval(value, env)?;
            match &value {
                Value::Object(fields) if fields.iter().any(|(k, _)| k == "_class") => {
                    if crate::flows::is_exception(&value) {
                        check_exception(&value)?;
                    }
                    Ok(Flow::Return(value))
                }
                other => Err(format!(
                    "a handler must return a particle — an object with a '_class' field — found {}",
                    a_type_name(other)
                )),
            }
        }
    }
}

/// `send <particle> to this` — runs the handler registered for the
/// particle's own `_class`.
///
/// The body's enclosing scope is the **top level**, never the caller's: the
/// scope stack is temporarily cut down to its outermost frame for the
/// duration, so a handler invoked from inside a loop or another handler sees
/// exactly what one invoked from the top of the file would. Cutting rather
/// than copying keeps top-level *writes* live — a handler reassigning a
/// top-level binding is the point of `handler_outer_scope.code`.
/// A particle's `_class`, or `""` for anything that isn't a classed object
/// — which `dispatch_handler` would reject anyway, and no handler is named
/// `""`, so an unclassed *pushed* value drops like any other unhandled one.
fn class_of(particle: &Value) -> &str {
    match particle {
        Value::Object(fields) => match fields.iter().find(|(k, _)| k == "_class") {
            Some((_, Value::Str(class))) => class,
            _ => "",
        },
        _ => "",
    }
}

/// Whether `value` can be emitted at all: emitting is dispatch by `_class`,
/// so a value that carries none is not a particle and there is nothing to
/// dispatch on. Deliberately *not* the same question as "does anyone handle
/// this class" — that one answers null, because sending a particle is not a
/// demand and whether to act on it is the recipient's business.
///
/// Worded to parallel `code_check_particle`'s message for the other half of
/// the same rule, a handler's `return`. Must match `runtime.c`'s
/// `code_check_emittable` exactly — `tests/message_parity.rs` compares them.
fn check_emittable(value: &Value) -> Result<(), String> {
    if let Value::Object(fields) = value {
        if fields.iter().any(|(k, _)| k == "_class") {
            return Ok(());
        }
    }
    Err(format!(
        "send requires a particle — an object with a '_class' field — found {}",
        a_type_name(value)
    ))
}

/// An `Exception` a handler returns is what every failure is (`failures.rs`):
/// whoever takes it, near or far, relies on it. Must match `runtime.c`'s
/// `check_exception`.
fn check_exception(value: &Value) -> Result<(), String> {
    let Value::Object(given) = value else {
        return Ok(());
    };
    for field in ["message", "source", "at", "handler"] {
        let value = match given.iter().find(|(key, _)| key == field) {
            Some((_, value)) => value,
            None => &Value::Null,
        };
        let (label, may_lack) = match field {
            "message" => ("String", false),
            _ => ("String ∪ Null", true),
        };
        let but = match value {
            Value::Str(_) => continue,
            Value::Null if may_lack => continue,
            Value::Null => "this one has none".to_string(),
            other => format!("the {} it is given is not one", type_name(other)),
        };
        return Err(format!("an Exception has '{field}' ∈ {label}, and {but}"));
    }
    Ok(())
}

/// `Exception { source, message, innerException, at, handler }` — a frame's answer when it
/// could not finish. Must stay byte-identical to `runtime.c`'s
/// `code_make_exception`, field order included: it is an ordinary value the
/// program can read, so the two backends building it differently would be a
/// visible divergence rather than a cosmetic one.
///
/// `source` is `"core"` because that is the language's own name for what runs
/// a program's own statements; a module names itself instead. `inner` is null
/// here — nothing wraps a language-level failure yet.
///
/// `at` is the statement that failed, as `file:line:col`, and `handler` the
/// class of the handler it is in. Last, and each only there when it is known:
/// a module's own Exceptions have neither.
fn exception(message: String, at: Option<String>, handler: Option<&str>) -> Value {
    let mut fields = vec![
        ("_class".to_string(), Value::Str("Exception".into())),
        ("source".to_string(), Value::Str("core".into())),
        ("message".to_string(), Value::Str(message.into())),
        ("innerException".to_string(), Value::Null),
    ];
    if let Some(at) = at {
        fields.push(("at".to_string(), Value::Str(at.into())));
    }
    if let Some(handler) = handler {
        fields.push(("handler".to_string(), Value::Str(handler.into())));
    }
    Value::Object(Rc::new(fields.into()))
}

/// How a trace names an emit's recipient (`ast::EmitTarget::traced`).
/// `module:<alias>` keeps the alias, because which module answered is the
/// whole point of recording a module boundary — and keeps the three
/// language-level targets unambiguous, since no alias can contain a colon.
fn trace_target(target: &EmitTarget) -> String {
    match target {
        EmitTarget::Core => "core".to_string(),
        EmitTarget::File(_, name) => name.to_string(),
        EmitTarget::Module(alias, ..) => format!("module:{}", written(alias)),
    }
}

/// Asks this program's own handlers a question, from outside the program —
/// what a guest's `link` and its `send`s become when this program is hosting
/// it (`code_abi.h` item 10). `runtime.c`'s `ask_program` is the compiled
/// half of the same thing.
///
/// A failure comes back as an `Exception` rather than an `Err`, because
/// there is nothing above this to hand an `Err` to: the caller is a guest,
/// on the other side of an FFI boundary, and a value is the only thing that
/// can cross it. That is also the answer a handler failing inside this
/// program would already produce.
pub fn ask_program(particle: &Value, env: &Environment) -> Value {
    match dispatch_handler(particle, env) {
        Ok(answer) => answer,
        Err(message) => exception(message, env.take_position(), None),
    }
}

/// The same of one file of the program, by its number.
pub(crate) fn ask_file(particle: &Value, file: usize, env: &Environment) -> Value {
    match run_handler(particle, env, env.handler_of(file, particle), false) {
        Ok(answer) => answer,
        Err(message) => exception(message, env.take_position(), None),
    }
}

/// What a guest gets when it emits to a module its host refused. Must
/// stay word for word identical to `runtime.c`'s: the same program run both
/// ways must answer the same.
pub fn hosting_refusal(name: &str) -> Value {
    host_exception(format!("module '{name}' is not offered by the host"))
}

/// What a guest gets when it emits through a stand-in whose application has
/// been stopped — its handle still names a row, and the row is empty.
pub fn hosting_stopped() -> Value {
    host_exception("this module's application has been stopped".to_string())
}

fn host_exception(message: String) -> Value {
    Value::Object(Rc::new(
        vec![
            ("_class".to_string(), Value::Str("Exception".into())),
            ("source".to_string(), Value::Str("host".into())),
            ("message".to_string(), Value::Str(message.into())),
            ("innerException".to_string(), Value::Null),
        ]
        .into(),
    ))
}

/// Where a `send` goes, and what it answers. Split out of `exec` so the
/// statement can close its trace step whether this answers or fails.
///
/// `certain` is an emit whose particle is known to be what the handler asks.
fn emit_to(
    target: &EmitTarget,
    value: &Value,
    env: &Environment,
    certain: bool,
) -> Result<Value, String> {
    let value = value.clone();
    Ok(match target {
        EmitTarget::Core => dispatch_core(&value, env)?,
        EmitTarget::File(file, _) => {
            run_handler(&value, env, env.handler_of(*file, &value), certain)?
        }
        EmitTarget::Module(alias, binding, file) => {
            env.asks(*file);
            // A statically linked alias first — every program that
            // ran before this existed takes exactly this path. Only
            // when the name is not one does it become an ordinary
            // variable holding an address (`Stmt::LinkRuntime`),
            // which `verify_defined` has already confirmed is bound
            // somewhere. Must match codegen.rs's `gen_emit`.
            // The dispatcher is cloned out and the borrow let go
            // before it runs: a module may reach this environment
            // again while it answers (`native.rs`'s hosting).
            let linked = env.st().modules.get(alias).cloned();
            match linked {
                Some(dispatch) => dispatch(&value)?,
                None => {
                    let address = binding
                        .as_ref()
                        .map(|b| env.read(b))
                        .filter(|address| !matches!(address, Value::Null))
                        .ok_or_else(|| format!("no linked module named '{}'", written(alias)))?;
                    let dispatch = env.module_at(&address)?;
                    dispatch(&value)?
                }
            }
        }
    })
}

/// Closes a step of the program's own trace, and when it was the root,
/// hands the finished interaction to the program's `Trace` handler. Nothing
/// is recorded while that handler runs, so delivering a trace never makes
/// another; what it answers is nobody's business.
fn finish_flow(
    env: &Environment,
    opened: crate::flows::Opened,
    failure: Option<Value>,
) -> Result<(), String> {
    let finished = env
        .st_mut()
        .flows
        .as_mut()
        .and_then(|flows| flows.finish(opened, failure));
    let Some(trace) = finished else {
        return Ok(());
    };
    set_delivering(env, true);
    let delivered =
        dispatch_handler(&trace, env).and_then(|answer| nobody_took(&trace, &answer, env));
    set_delivering(env, false);
    delivered?;
    deliver_pending(env)
}

/// Hands every held program's own finished interaction to `Trace`, once
/// nothing of this program's is running.
fn deliver_pending(env: &Environment) -> Result<(), String> {
    loop {
        let next = env
            .st_mut()
            .flows
            .as_mut()
            .and_then(|flows| flows.next_pending());
        let Some(trace) = next else {
            return Ok(());
        };
        set_delivering(env, true);
        let delivered =
            dispatch_handler(&trace, env).and_then(|answer| nobody_took(&trace, &answer, env));
        set_delivering(env, false);
        delivered?;
    }
}

/// A held library's `code_module_flows_take`, behind a closure.
type FlowsTake = Rc<dyn Fn() -> Vec<Value>>;

/// Collects what the programs this one holds recorded — one of them, when
/// `address` names it, or all of them — and folds it into this program's
/// own traces. `under` is the step that called into it, when one did.
fn absorb_guests(env: &Environment, address: Option<&Value>, under: Option<crate::flows::Opened>) {
    if env.st().flows.is_none() {
        return;
    }
    // Cloned out and the borrow let go before any of them is asked: taking
    // runs the module's own code.
    let guests: Vec<(FlowsTake, Value)> = {
        let st = env.st();
        let row = address.and_then(|a| address_row(a).ok());
        st.runtime_modules
            .iter()
            .enumerate()
            .filter(|(i, _)| row.is_none_or(|r| r == *i))
            .filter_map(|(_, m)| m.as_ref())
            .map(|m| (Rc::clone(&m.flows_take), m.program.clone()))
            .collect()
    };
    for (take, program) in guests {
        let traces = take();
        if traces.is_empty() {
            continue;
        }
        if let Some(flows) = env.st_mut().flows.as_mut() {
            flows.absorb(traces, &program, under);
        }
    }
}

/// What this program holds keeps quiet with it: what the held one emits would
/// otherwise be an interaction of its own, traced, written to it again, and on.
fn set_delivering(env: &Environment, delivering: bool) {
    let held: Vec<Rc<dyn Fn(bool)>> = {
        let mut st = env.st_mut();
        if let Some(flows) = st.flows.as_mut() {
            flows.set_delivering(delivering);
        }
        let held = st.runtime_modules.iter().flatten();
        held.map(|one| Rc::clone(&one.flows_quiet)).collect()
    };
    for quiet in held {
        quiet(delivering);
    }
}

fn dispatch_handler(particle: &Value, env: &Environment) -> Result<Value, String> {
    let handler = env.first_handler(class_of(particle));
    run_handler(particle, env, handler, false)
}

/// What a module pushed, or a page did: every handler of its class hears it,
/// and the one `dispatch_handler` would have asked answers it.
fn dispatch_to_all(particle: &Value, env: &Environment) -> Result<Value, String> {
    let first = env.first_handler(class_of(particle));
    let mut answer = Value::Null;
    for handler in env.handlers_of(class_of(particle)) {
        let answers = first.as_ref().is_some_and(|one| Rc::ptr_eq(one, &handler));
        let said = run_handler(particle, env, Some(handler), false)?;
        match answers {
            true => answer = said,
            false if class_of(particle) == "Exception" => {}
            false => nobody_took(particle, &said, env)?,
        }
    }
    Ok(answer)
}

/// The first labelled field that `taker` asks for and `particle` lacks or gives
/// something else, or the first one it carries that is not `named` where the
/// list is not open, said as `runtime.c`'s `code_handler_takes`,
/// `code_handler_names` and `code_module_takes` say it.
fn not_taken<'a>(
    particle: &Value,
    taker: &str,
    mut asked: impl Iterator<Item = (&'a str, &'a crate::ast::Label)>,
    open: bool,
    named: impl Fn(&str) -> bool,
    types: &crate::types::Types,
) -> Option<String> {
    let Value::Object(given) = particle else {
        return None;
    };
    let lacking = asked.find_map(|(field, label)| {
        let value = match given.iter().find(|(key, _)| key == field) {
            Some((_, value)) => value,
            None => &Value::Null,
        };
        if types.contains(label, value) {
            return None;
        }
        let asks = crate::entry::asks(taker, field, label);
        Some(match (value, types.fault(field, label, value)) {
            (Value::Null, _) => format!("{asks}, and the particle has none"),
            (_, Some(fault)) => format!("{asks}, and {fault}"),
            (_, None) => format!(
                "{asks}, and the {} it is given is not one",
                type_name(value)
            ),
        })
    });
    lacking.or_else(|| {
        let (key, _) = given
            .iter()
            .find(|(key, _)| !open && key != "_class" && !named(key))?;
        Some(crate::entry::takes_no(taker, key))
    })
}

/// What a module answers a particle that is not what its contract says it
/// takes: it does not get it. A class the contract does not list is the
/// module's to answer.
fn module_refuses(
    takes: &[crate::entry::Taken],
    particle: &Value,
    env: &Environment,
) -> Option<Value> {
    let class = class_of(particle);
    let taken = takes.iter().find(|taken| taken.class == class)?;
    let message = not_taken(
        particle,
        &taken.taker,
        taken.fields.iter().map(|(field, label)| (&**field, label)),
        taken.open,
        |key| taken.fields.iter().any(|(field, _)| field == key),
        &env.st().types,
    )?;
    Some(exception(message, None, None))
}

/// Runs a resolved handler — the back half of `dispatch_handler`, and of a
/// particle that is for one file.
fn run_handler(
    particle: &Value,
    env: &Environment,
    handler: Option<Rc<HandlerBody>>,
    certain: bool,
) -> Result<Value, String> {
    let Some(handler) = handler else {
        return Ok(Value::Null);
    };
    observe(particle, &handler.fields);
    // Resolution succeeded, so the particle carried a real class — reading
    // it back is how the depth guard below knows what to key on.
    let class = class_of(particle);
    // A handler's field list is the type of what it takes: a particle that is
    // not in it does not reach the body.
    if !certain {
        let asked = handler.asked.iter();
        let message = not_taken(
            particle,
            &crate::entry::taker(None, class),
            asked.map(|(at, label)| (&*handler.fields[*at].field, label)),
            handler.open,
            |key| handler.fields.iter().any(|field| field.field == key),
            &env.st().types,
        );
        if let Some(message) = message {
            return Ok(exception(message, None, None));
        }
    }
    // Depth is bounded, not forbidden (a handler may call
    // itself — a tree is walked by recursion). Whatever names the handler,
    // a literal particle, one held in a variable, a linked module asking
    // its base a question that re-enters the handler that reached it, the
    // count below is the one rule. Recursion and such exchanges are
    // ordinary; what is not is a handler that keeps re-entering itself,
    // and that is caught by the count: past `MOST_LIVE` invocations of one
    // handler the emit answers an `Exception`, and the invocations already
    // running are untouched. `codegen.rs` keeps the same count in its
    // per-handler `_code_active_*` and answers the same way.
    //
    // A cycle answers rather than aborts, like every other runtime
    // failure. And it is a bound rather than
    // a ban, the same in both backends, so a program that talks back to
    // what linked it is not a special case.
    {
        let mut st = env.st_mut();
        let live = st.active.entry(class.to_string()).or_insert(0);
        if *live >= MOST_LIVE {
            return Ok(exception(
                format!(
                    "handler '{class}' is already running {MOST_LIVE} times — a handler that \
                     keeps re-entering itself is a loop"
                ),
                None,
                None,
            ));
        }
        *live += 1;
    }
    // An error may be on its way out while this runs (a loop hands over
    // queued particles as it unwinds): its place is not this handler's.
    let outer_failure = env.st_mut().failed.take();
    let outer_going_up = env.st_mut().going_up.take();

    // The caller's world steps aside entirely, and the handler's own file
    // takes its place: a handler sees the file it was written in and nothing
    // else, whoever emitted to it and from wherever. A `to base` inside the
    // body means the files that link this handler's own, for the same reason.
    let debugging = env.debugging.get();
    if let Some(debugging) = debugging {
        debugging.enter(Some(class), Some(particle), handler.file, env);
    }
    let entered = env.enter_file(handler.file);

    // A listed field the particle doesn't carry is null — the same answer
    // `.field` gives for an absent member.
    let mut seeded = Scope::new(&handler.body.layout);
    for entry in &handler.fields {
        let supplied = match particle {
            Value::Object(fields) => fields
                .iter()
                .find(|(k, _)| *k == entry.field)
                .map(|(_, v)| v.clone()),
            _ => None,
        };
        seeded.values[entry.name.slot] = Some(supplied.unwrap_or(Value::Null));
    }

    env.st_mut().scopes.push(seeded);
    let mut flow = exec_body(&handler.body, env);
    if let (Err(message), Some(Stmt::OnFailure { fields, body })) =
        (&flow, handler.body.statements.last())
    {
        let failure = env.failure(message.clone(), Some(class));
        flow = run_last(&failure, fields, body, &handler.body, env);
    }
    if let Some(debugging) = debugging {
        if let Err(message) = &flow {
            debugging.failed(message, env);
        }
        debugging.leave();
    }
    env.pop_scope();
    let result = match flow {
        // No `return` at all: the result is null. Handlers that exist for
        // their effect rather than their answer are ordinary.
        Ok(Flow::Normal) => Ok(Value::Null),
        Ok(Flow::Return(value)) => Ok(value),
        // The parser rejects `break`/`continue` outside a loop, so neither
        // can escape a body to here.
        Ok(_) => Ok(Value::Null),
        // A runtime error inside the body ends *this frame*, not the program:
        // the handler's answer becomes an Exception and the caller carries on.
        // `codegen.rs`'s `check_failed` does the same thing by branching to
        // the frame's exit with `code_take_failure` — the two backends have
        // to agree here, since the result is a value the program can see.
        //
        // Only errors raised *by the body* convert. The two above this — a
        // non-particle `send` operand and a handler past its depth — happen
        // before the body runs and belong to the caller, so they still
        // propagate.
        Err(e) => Ok(env.failure(e, Some(class))),
    };
    env.st_mut().failed = outer_failure;
    env.st_mut().going_up = outer_going_up;

    // The handler's file keeps whatever the body changed, and the caller
    // gets its own world back.
    env.leave_file(entered);
    {
        let mut st = env.st_mut();
        if let Some(live) = st.active.get_mut(class) {
            *live -= 1;
            if *live == 0 {
                st.active.remove(class);
            }
        }
    }
    result
}

/// The `Exception … =>` a handler's body ends with, for the `failure` that
/// ended the body: in the same scope, where a name the body had not come to
/// is null.
fn run_last(
    failure: &Value,
    fields: &[Field],
    last: &Block,
    body: &Block,
    env: &Environment,
) -> Result<Flow, String> {
    {
        let mut st = env.st_mut();
        let scope = st.scopes.last_mut().expect("the handler's scope");
        for slot in body.layout.names.values() {
            if scope.read(*slot).is_none() {
                scope.values[*slot] = Some(Value::Null);
            }
        }
    }
    env.enter_block(last);
    for entry in fields {
        let value = field_operand(failure, &entry.field)?.into_owned();
        env.set(&entry.name, value);
    }
    let flow = exec_body(last, env);
    env.clear_block(last);
    flow
}

/// A pure register expression borrows slots and constants until it is stored
/// or passed on. The tree exists only during resolution and lowering.
fn operand<'a>(expr: &'a Expr, state: &'a State) -> Result<Cow<'a, Value>, String> {
    let Expr::Code(code) = expr else {
        unreachable!("expression lowered before execution")
    };
    code.run(state)
}

fn field_operand<'a>(value: &'a Value, field: &str) -> Result<Cow<'a, Value>, String> {
    match value {
        Value::Object(fields) => Ok(fields
            .field(field)
            .map_or_else(|| Cow::Owned(Value::Null), Cow::Borrowed)),
        v => Err(format!(
            "cannot read field '{field}' of {} — '.' requires an object",
            a_type_name(v)
        )),
    }
}

fn index_operand<'a>(value: &'a Value, index: &Value) -> Result<Cow<'a, Value>, String> {
    match (value, index) {
        (Value::Array(items), Value::Number(n)) if *n >= 0.0 && n.fract() == 0.0 => Ok(items
            .get(*n as usize)
            .map_or_else(|| Cow::Owned(Value::Null), Cow::Borrowed)),
        (Value::Object(fields), Value::Str(key)) => Ok(fields
            .field(key)
            .map_or_else(|| Cow::Owned(Value::Null), Cow::Borrowed)),
        (Value::Str(text), Value::Number(n)) if *n >= 0.0 && n.fract() == 0.0 => Ok(Cow::Owned(
            text.chars()
                .nth(*n as usize)
                .map(|c| Value::Str(c.to_string().into()))
                .unwrap_or(Value::Null),
        )),
        (Value::Array(_) | Value::Str(_), Value::Number(n)) if n.fract() != 0.0 => Err(format!(
            "cannot read that element — an index is a whole number, and {n} is not one (round it \
             with Floor, Ceil or Round of the math module)"
        )),
        // Below zero nothing ever is, and it is a number all the same.
        (Value::Array(_) | Value::Str(_), Value::Number(_)) => Ok(Cow::Owned(Value::Null)),
        (Value::Array(_) | Value::Str(_), _) => Err(format!(
            "cannot read an element of {} by {} — an index is a number",
            a_type_name(value),
            a_type_name(index)
        )),
        (Value::Object(_), _) => Err(format!(
            "cannot read an object field by {} — a field is named by a string",
            a_type_name(index)
        )),
        (v, _) => Err(format!(
            "cannot index {} — '[]' requires an array, an object or a string",
            a_type_name(v)
        )),
    }
}

fn boolean(expr: &Expr, env: &Environment, role: &str) -> Result<bool, String> {
    let state = env.st();
    match operand(expr, &state)?.as_ref() {
        Value::Bool(value) => Ok(*value),
        value => Err(format!(
            "{role} requires a boolean, found {}",
            a_type_name(value)
        )),
    }
}

/// An expression is pure. Its one state borrow ends before a statement can
/// write a binding, dispatch a module, or run a handler that calls back here.
fn eval(expr: &Expr, env: &Environment) -> Result<Value, String> {
    Ok(operand(expr, &env.st())?.into_owned())
}

/// Runs the compiled-in "core" handler named by `particle`'s own `"_class"`
/// field. Must match `runtime.c`'s `code_core_dispatch` exactly — same
/// handler set, same operand-type rules, same error wording where it's worth
/// keeping in sync.
fn dispatch_core(particle: &Value, env: &Environment) -> Result<Value, String> {
    // Same as `dispatch_handler`: `check_emittable` ran at the emit site, so
    // anything that gets here without a Str `_class` is simply a class core
    // does not know, and core answers null like any other recipient.
    let Value::Object(fields) = particle else {
        return Ok(Value::Null);
    };
    let class = match fields.iter().find(|(k, _)| k == "_class") {
        Some((_, Value::Str(class))) => class,
        _ => return Ok(Value::Null),
    };
    match class.as_ref() {
        // Whether this run is a module another program linked, rather than a
        // program of its own.
        //
        // Always false here, and not a divergence from `runtime.c`: an
        // interpreted run is a program. Only a `--target shared` build is
        // something a linker reaches into, and it says so in its own
        // start-up.
        //
        // What it is for: the same source can be built both ways, and a few
        // things are only correct in one of them — opening a listening
        // socket of your own above all, since a thread that outlives a
        // module's release point makes it impossible to unload.
        "Linked" => Ok(Value::Object(Rc::new(
            vec![
                ("_class".to_string(), Value::Str("LinkedResult".into())),
                ("value".to_string(), Value::Bool(false)),
            ]
            .into(),
        ))),
        "Timestamp" => {
            // Whole seconds since the Unix epoch — human-readable
            // formatting belongs in a module, not core.
            Ok(core_result("TimestampResult", unix_seconds()))
        }
        "TimezoneOffset" => {
            // Minutes to add to UTC to get the reader's own clock: +120 in
            // Berlin in summer, -300 in New York, 0 in UTC.
            //
            // `Timestamp` alone cannot answer "what day is it here", and for
            // anything a person reads that is the only day that matters —
            // a task due today is in yesterday's column for a third of the
            // planet if the answer is UTC. A number of minutes is not
            // formatting, which is what keeps this in core while `Mar 3` and
            // `today` stay out of it.
            Ok(core_result("TimezoneOffsetResult", tz_offset_minutes()))
        }
        "Exit" => Ok(exit(fields.iter().find(|(key, _)| key == "code"), env)),
        // Not a core class. Null, for the same reason `dispatch_handler`
        // gives one — core is a recipient like any other.
        _ => Ok(Value::Null),
    }
}

/// `Exit { code }`: whoever runs the program ends it, and this does not come
/// back; or nobody does (`Environment::ends_with`), and it is refused. Must
/// match `runtime.c`'s `code_core_dispatch`.
fn exit(code: Option<&(String, Value)>, env: &Environment) -> Value {
    let refused = |message: &str| exception(message.to_string(), None, None);
    let code = match code {
        Some((_, Value::Number(code))) if code.fract() == 0.0 && (0.0..=255.0).contains(code) => {
            *code as u8
        }
        _ => return refused("'Exit' expects 'code', a whole number from 0 to 255"),
    };
    if env.st().closing {
        // It ends with the failure it is ending with.
        let mut st = env.st_mut();
        st.events.clear();
        st.closed = true;
        return refused("the program is ending with a failure");
    }
    if let Some(end) = env.ending.get() {
        end(code);
    }
    refused("'Exit' ends a program that runs by itself, and this one is held by another")
}

/// `{ _class = class_name, value = n }` — the shape every core handler's
/// result takes, the `<Name>Result` convention:
/// what goes into `send` is a particle, so what comes back out is one too,
/// not a bare scalar. Must match `runtime.c`'s `code_make_result` exactly.
fn core_result(class_name: &str, value: f64) -> Value {
    Value::Object(Rc::new(
        vec![
            ("_class".to_string(), Value::Str(class_name.into())),
            ("value".to_string(), Value::Number(value)),
        ]
        .into(),
    ))
}

fn slice_operand(value: &Value, start: f64, end: f64) -> Result<Value, String> {
    match value {
        Value::Array(items) => {
            let len = items.len() as f64;
            let lo = start.max(0.0).min(len) as usize;
            let hi = end.max(0.0).min(len) as usize;
            let taken = if lo >= hi {
                Vec::new()
            } else {
                items[lo..hi].to_vec()
            };
            Ok(Value::Array(Rc::new(taken)))
        }
        // Characters, not bytes — the same rule `Length` counts by,
        // and `runtime.c`'s `char_offset` is the compiled half.
        Value::Str(text) => {
            let chars: Vec<char> = text.chars().collect();
            let len = chars.len() as f64;
            let lo = start.max(0.0).min(len) as usize;
            let hi = end.max(0.0).min(len) as usize;
            let taken: String = if lo >= hi {
                String::new()
            } else {
                chars[lo..hi].iter().collect()
            };
            Ok(Value::Str(taken.into()))
        }
        v => Err(format!(
            "cannot take a range of {} — '[from, to]' requires an array or a string",
            a_type_name(v)
        )),
    }
}

fn range_bound(v: &Value, which: &str) -> Result<f64, String> {
    match v {
        // NaN orders with nothing, so no clamp gives it one answer; it is
        // refused here and in `runtime.c`'s `code_slice` alike.
        Value::Number(n) if n.is_nan() => Err(format!(
            "a range's {which} must be a number, found NaN (not a number)"
        )),
        // A fraction is not a place between two elements. The number itself
        // is not told: `[a, b]` arrives here as `b + 1`.
        Value::Number(n) if n.is_finite() && n.fract() != 0.0 => Err(format!(
            "a range's {which} must be a whole number, not a fraction (round it with Floor, Ceil \
             or Round of the math module)"
        )),
        Value::Number(n) => Ok(*n),
        other => Err(format!(
            "a range's {which} must be a number, found {}",
            a_type_name(other)
        )),
    }
}

fn require_bool(v: &Value, op: &str) -> Result<Value, String> {
    match v {
        Value::Bool(b) => Ok(Value::Bool(*b)),
        v => Err(format!(
            "'{op}' requires booleans, found {}",
            a_type_name(v)
        )),
    }
}

/// `type_name` with the right indefinite article — "a number", "an array".
/// Every message below reads "found {a_type_name(v)}" rather than hardcoding
/// "a {type_name(v)}", which used to produce "a array" / "a object".
/// Replaces the part of `target` at `keys` with `new` — the meaning of
/// `Expr::SetAt`. A level something else also holds is copied first and
/// only that level (`Rc::make_mut`), so no other holder sees a change. Must
/// match `runtime.c`'s `code_set_at`, messages included.
fn set_at(target: &mut Value, keys: &[Value], new: Value) -> Result<(), String> {
    let mut current = target;
    for (step, key) in keys.iter().enumerate() {
        let last = step + 1 == keys.len();
        current = match current {
            Value::Array(items) => {
                let len = items.len();
                let index = match key {
                    Value::Number(n) if n.fract() == 0.0 && *n >= 0.0 && (*n as usize) < len => {
                        *n as usize
                    }
                    Value::Number(_) => {
                        return Err(format!(
                            "cannot set that element — an index to set is a whole number \
                             below the array's length, {len}"
                        ))
                    }
                    other => {
                        return Err(format!(
                            "cannot set an array element by {} — an array's index is a number",
                            a_type_name(other)
                        ))
                    }
                };
                &mut Rc::make_mut(items)[index]
            }
            Value::Object(fields) => {
                let Value::Str(name) = key else {
                    return Err(format!(
                        "cannot set an object field by {} — a field is named by a string",
                        a_type_name(key)
                    ));
                };
                let fields = Rc::make_mut(fields);
                match fields.position(name) {
                    Some(at) => fields.value_mut(at),
                    None if last => {
                        fields.push((name.to_string(), Value::Null));
                        let at = fields.len() - 1;
                        fields.value_mut(at)
                    }
                    None => {
                        return Err(format!(
                            "cannot set inside field '{name}' — the object has no such field"
                        ))
                    }
                }
            }
            other => {
                return Err(format!(
                    "cannot set a part of {} — only an array's elements and an object's \
                     fields can be set",
                    a_type_name(other)
                ))
            }
        };
    }
    *current = new;
    Ok(())
}

/// With `CODE_OBSERVE=<file>`, records the label of every field of every
/// particle a handler receives, one line each: `Class<TAB>field<TAB>label`.
/// What `code check --write-types --observed <file>` reads to label the
/// handlers nothing in the program itself sends to. Off,
/// it costs one environment lookup per handled particle.
fn observe(particle: &Value, listed: &[Field]) {
    let Some(path) = std::env::var_os("CODE_OBSERVE") else {
        return;
    };
    let Value::Object(fields) = particle else {
        return;
    };
    let class = class_of(particle);
    let mut lines = String::new();
    for (field, value) in fields.iter() {
        if field == "_class" {
            continue;
        }
        let label = crate::value::label_of_value(value);
        lines.push_str(&format!("{class}\t{field}\t{}\n", label.spelling()));
    }
    for entry in listed {
        if !fields.iter().any(|(field, _)| *field == entry.field) {
            lines.push_str(&format!("{class}\t{}\tNull\n", entry.field));
        }
    }
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = file.write_all(lines.as_bytes());
    }
}

fn a_type_name(v: &Value) -> String {
    let name = type_name(v);
    let article = match name.chars().next() {
        Some('a' | 'e' | 'i' | 'o' | 'u') => "an",
        _ => "a",
    };
    format!("{article} {name}")
}

/// Whole seconds since the Unix epoch.
///
/// Split by target because `SystemTime::now()` *panics* on
/// `wasm32-unknown-unknown` — there is no clock in the platform, and the
/// playground is that platform. (`site/check_examples.mjs` runs the
/// examples through the engine the page loads.)
///
/// The browser has a clock and hands it over through the same `Date.now()`
/// every other page uses — see `page_clock`.
#[cfg(not(target_arch = "wasm32"))]
fn unix_seconds() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as f64
}

/// Minutes east of UTC, for the machine this is running on.
///
/// `localtime_r` rather than a calendar crate: the whole question is one
/// field of one struct the C library already fills in, and the alternative
/// is a dependency that brings a date type nothing here wants.
#[cfg(all(not(target_arch = "wasm32"), unix))]
fn tz_offset_minutes() -> f64 {
    let now = unix_seconds() as libc::time_t;
    let mut local: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: `now` is a valid time_t and `local` is a `tm` we own for the
    // duration of the call, which is all `localtime_r` asks of a caller.
    let filled = unsafe { libc::localtime_r(&now, &mut local) };
    if filled.is_null() {
        return 0.0;
    }
    (local.tm_gmtoff as f64) / 60.0
}

/// Windows has no `tm_gmtoff`: UTC's fields read back as local time, and
/// the difference is the offset. Must match `runtime.c`'s.
#[cfg(windows)]
fn tz_offset_minutes() -> f64 {
    #[repr(C)]
    #[derive(Default)]
    struct Tm {
        sec: i32,
        min: i32,
        hour: i32,
        mday: i32,
        mon: i32,
        year: i32,
        wday: i32,
        yday: i32,
        isdst: i32,
    }
    extern "C" {
        fn _gmtime64_s(tm: *mut Tm, time: *const i64) -> i32;
        fn _mktime64(tm: *mut Tm) -> i64;
    }
    let now = unix_seconds() as i64;
    let mut utc = Tm::default();
    // SAFETY: both pointers are to values this frame owns, of the C
    // library's own layouts.
    let as_local = unsafe {
        if _gmtime64_s(&mut utc, &now) != 0 {
            return 0.0;
        }
        utc.isdst = -1;
        _mktime64(&mut utc)
    };
    if as_local == -1 {
        return 0.0;
    }
    (now - as_local) as f64 / 60.0
}

/// Nothing to ask, so UTC. A platform without `localtime_r` and without a
/// browser is not one this has run on; answering 0 keeps the handler total
/// rather than making it a thing callers must feature-detect.
#[cfg(all(not(target_arch = "wasm32"), not(unix), not(windows)))]
fn tz_offset_minutes() -> f64 {
    0.0
}

/// The browser's own offset. JavaScript counts it backwards — minutes to add
/// to *local* to get UTC — so the sign is flipped to match every other
/// backend here.
#[cfg(target_arch = "wasm32")]
fn tz_offset_minutes() -> f64 {
    crate::page_clock::tz_offset_minutes()
}

#[cfg(target_arch = "wasm32")]
fn unix_seconds() -> f64 {
    // Milliseconds, and fractional across the epoch boundary the same way
    // `as_secs` truncates — floor, so the two backends agree on which second
    // it is rather than differing by rounding.
    (crate::page_clock::now_ms() / 1000.0).floor()
}

/// Which of the six kinds a value is — what `∈` compares against, and the
/// same enum the error messages name.
fn kind_of(v: &Value) -> ValueKind {
    match v {
        Value::Number(_) => ValueKind::Number,
        Value::Str(_) => ValueKind::String,
        Value::Bool(_) => ValueKind::Boolean,
        Value::Null => ValueKind::Null,
        Value::Array(_) => ValueKind::Array,
        Value::Object(_) => ValueKind::Object,
    }
}

pub(crate) fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Number(_) => "number",
        Value::Str(_) => "string",
        Value::Bool(_) => "boolean",
        Value::Null => "null",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// Preserve generic object addition's first-match replacement and original
/// positions, including duplicate keys. Newly appended keys are tested against
/// the original prefix only, so a new key repeated on the RHS stays repeated.
fn merge_object_into(
    destination: &mut Rc<crate::value::ObjectFields>,
    updates: &[(String, Value)],
) {
    let fields = Rc::make_mut(destination);
    if let [(key, value)] = updates {
        // A large unique object uses its index; small objects and duplicate
        // names retain the ordered scan and all matching left replacements.
        if !fields.replace_all(key, value) {
            fields.push((key.clone(), value.clone()));
        }
        return;
    }
    let original_len = fields.len();
    for (key, value) in fields.iter_mut() {
        if let Some((_, replacement)) = updates.iter().find(|(name, _)| name == key) {
            *value = replacement.clone();
        }
    }
    for (key, value) in updates {
        if !fields[..original_len].iter().any(|(name, _)| name == key) {
            fields.push((key.clone(), value.clone()));
        }
    }
}

/// `Add`/`Sub`/`Mul`/`Div`/`Lt`/`Gt`/`Le`/`Ge` — see `ast::BinOp`'s doc
/// comment for the exact operand-type rules this implements. `And`/`Or`/
/// `Eq`/`Ne` are handled directly in `eval` (short-circuiting / always-
/// defined, respectively) and never reach here.
fn apply_binop(op: BinOp, l: &Value, r: &Value) -> Result<Value, String> {
    use Value::*;
    let result = match (op, l, r) {
        (BinOp::Add, Number(a), Number(b)) => {
            Some(Number(numeric::arithmetic(NumberOp::Add, *a, *b)?))
        }
        (BinOp::Add, Str(a), Str(b)) => Some(Str(format!("{a}{b}").into())),
        (BinOp::Add, Array(a), Array(b)) => {
            let mut items = (**a).clone();
            items.extend(b.iter().cloned());
            Some(Array(Rc::new(items)))
        }
        // With exactly one array operand, the other is one *element* rather
        // than a sequence — appending or prepending it. Both arms sit after
        // the `Array + Array` case above, so two arrays still concatenate;
        // that is what keeps `[1] + [2]` = `[1, 2]` rather than `[1, [2]]`.
        (BinOp::Add, Array(a), item) => {
            let mut items = (**a).clone();
            items.push(item.clone());
            Some(Array(Rc::new(items)))
        }
        (BinOp::Add, item, Array(b)) => {
            let mut items = Vec::with_capacity(b.len() + 1);
            items.push(item.clone());
            items.extend(b.iter().cloned());
            Some(Array(Rc::new(items)))
        }
        // A string on either side makes `+` string concatenation: the other
        // operand is rendered exactly as string interpolation would render
        // it (`"n=" + 1` is `"n=1"`, `"ok? " + true` is `"ok? true"`,
        // but null, which is no text to put in one). The array arms above
        // have already claimed every string-and-array pairing, and
        // string-and-object stays a type error — an object has no bare form
        // to splice — so the guard on each arm excludes both container kinds.
        (BinOp::Add, Str(a), b) if !matches!(b, Array(_) | Object(_) | Null) => {
            Some(Str(format!("{a}{b}").into()))
        }
        (BinOp::Add, a, Str(b)) if !matches!(a, Array(_) | Object(_) | Null) => {
            Some(Str(format!("{a}{b}").into()))
        }
        // Two objects merge, the way two arrays concatenate. Arrays have no
        // duplicate keys to reconcile and objects do, so this arm has the
        // one extra rule: a field both sides name takes the *right* value
        // in the *left* position, which is what makes `a + b` mean "a, with
        // b's fields applied" rather than "a, then b appended". Order is
        // load-bearing for iteration and printing.
        (BinOp::Add, Object(a), Object(b)) => {
            let mut fields: Vec<(String, Value)> = Vec::with_capacity(a.len() + b.len());
            for (key, value) in a.iter() {
                let overridden = b.iter().find(|(k, _)| k == key).map(|(_, v)| v);
                fields.push((key.clone(), overridden.unwrap_or(value).clone()));
            }
            for (key, value) in b.iter() {
                if !a.iter().any(|(k, _)| k == key) {
                    fields.push((key.clone(), value.clone()));
                }
            }
            Some(Object(Rc::new(fields.into())))
        }
        (BinOp::Sub, Number(a), Number(b)) => {
            Some(Number(numeric::arithmetic(NumberOp::Sub, *a, *b)?))
        }
        (BinOp::Mul, Number(a), Number(b)) => {
            Some(Number(numeric::arithmetic(NumberOp::Mul, *a, *b)?))
        }
        (BinOp::Div, Number(a), Number(b)) => {
            Some(Number(numeric::arithmetic(NumberOp::Div, *a, *b)?))
        }
        (BinOp::Lt, Number(a), Number(b)) => Some(Bool(a < b)),
        (BinOp::Gt, Number(a), Number(b)) => Some(Bool(a > b)),
        (BinOp::Le, Number(a), Number(b)) => Some(Bool(a <= b)),
        (BinOp::Ge, Number(a), Number(b)) => Some(Bool(a >= b)),
        _ => None,
    };
    // `op.symbol()`, not `{op:?}`: this used to read "cannot apply Add to
    // number and string" while the compiled program said "cannot apply '+' to
    // these values" for the very same program. Both now say the same thing,
    // and `tests/message_parity.rs` keeps it that way.
    result.ok_or_else(|| {
        format!(
            "cannot apply '{}' to {} and {}{}",
            op.symbol(),
            a_type_name(l),
            a_type_name(r),
            instead(op, kind_of(l), kind_of(r))
        )
    })
}

/// What to do instead: for `<` and the like between two texts, and for null
/// joined to a text.
pub(crate) fn instead(op: BinOp, left: ValueKind, right: ValueKind) -> &'static str {
    use ValueKind::{Null, String as Text};
    match (op, left, right) {
        (BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge, Text, Text) => {
            " — to order two texts, use Compare of the strings module"
        }
        (BinOp::Add, Text, Null) | (BinOp::Add, Null, Text) => {
            " — ask whether it is null first, or write it inside the text: \"$name\""
        }
        _ => "",
    }
}

#[cfg(test)]
mod borrowed_tests {
    use super::*;

    #[test]
    fn growing_objects_preserves_generic_merge_order_and_duplicate_keys() {
        let mut seed = 0x0126_2026_1016_u64;
        let mut fields = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let len = (seed % 97) as usize;
            (0..len)
                .map(|i| {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                    (
                        format!("k{}", seed % 4),
                        Value::Number((seed % 97 + i as u64) as f64),
                    )
                })
                .collect::<Vec<_>>()
        };
        for _ in 0..256 {
            let original = Value::Object(Rc::new(fields().into()));
            let updates = Value::Object(Rc::new(fields().into()));
            let expected = apply_binop(BinOp::Add, &original, &updates).unwrap();
            let before = original.to_string();
            for shared in [false, true] {
                let Value::Object(source) = &original else {
                    unreachable!()
                };
                let mut destination = if shared {
                    Rc::clone(source)
                } else {
                    Rc::new((**source).clone())
                };
                let Value::Object(changes) = &updates else {
                    unreachable!()
                };
                merge_object_into(&mut destination, changes);
                // JSON preserves ordering and duplicate entries; object equality
                // intentionally ignores field order and would miss these bugs.
                assert_eq!(Value::Object(destination).to_string(), expected.to_string());
                assert_eq!(original.to_string(), before);
            }
        }
    }

    #[test]
    fn an_operand_retains_a_part_only_when_it_is_handed_on() {
        let items = Rc::new(vec![Value::Number(1.0)]);
        let env = Environment::default();
        env.link_module(
            "source",
            Value::Object(Rc::new(
                vec![("items".into(), Value::Array(Rc::clone(&items)))].into(),
            )),
            Rc::new(|_| Ok(Value::Null)),
        );
        let expr = Expr::Field(
            Box::new(Expr::Ident(Binding {
                name: "source".into(),
                frame: 0,
                slot: 0,
                number: None,
            })),
            "items".into(),
        );
        let expr = Expr::Code(Box::new(expression::Expression::lower(&expr)));
        let state = env.st();
        let read = operand(&expr, &state).unwrap();
        assert!(matches!(read, Cow::Borrowed(_)));
        assert_eq!(Rc::strong_count(&items), 2);
        let kept = read.into_owned();
        assert_eq!(Rc::strong_count(&items), 3);
        drop(kept);
        assert_eq!(Rc::strong_count(&items), 2);
    }
}
