// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

use inkwell::basic_block::BasicBlock;
use inkwell::builder::Builder;
use inkwell::context::Context;
use inkwell::module::{Linkage, Module};
use inkwell::passes::PassBuilderOptions;
use inkwell::targets::{
    CodeModel, FileType, InitializationConfig, RelocMode, Target, TargetMachine, TargetTriple,
};
use inkwell::types::{IntType, PointerType};
use inkwell::values::{FloatValue, FunctionValue, IntValue, PointerValue};
use inkwell::AddressSpace;
use inkwell::OptimizationLevel;
use inkwell::{FloatPredicate, IntPredicate};

use crate::ast::{
    BinOp, Body, EmitResult, EmitTarget, Expr, Field, FieldKey, IsTest, Label, LoopOver,
    NativeFormat, ObjectLiteral, Program, Stmt, UnOp,
};
use crate::interpreter::MOST_LIVE;

/// Byte size of one runtime `CodeValue` slot (`src/runtime.c`; 64 bytes on
/// x86_64, this leaves headroom). Codegen never inspects the struct's fields
/// — it only allocates opaque, 8-byte-aligned buffers of this size on
/// `main`'s stack and lets `runtime.c`'s constructors fill them in,
/// addressed purely as `i8*`. See `runtime.c`'s top-of-file comment for why
/// constructors write through an out-pointer instead of returning by value
/// (C-struct-by-value ABI matching is the thing this sidesteps), and its
/// `_Static_assert` for the check that catches the two numbers drifting.
const VALUE_SIZE: u64 = 16;
/// The bytes of a list block's head (`code_abi.h`'s `CodeList`: its count
/// and its keys) before its first slot.
const LIST_HEAD: u64 = 16;
const VALUE_ALIGN: u32 = 8;

/// The module-ABI generation a library build reports from
/// `code_module_abi_version`. `code_abi.h`'s `CODE_ABI_VERSION` is the
/// source of truth; a host refuses a module whose answer differs from its
/// own, so the end-to-end library tests are what would catch this drifting.
pub(crate) const MODULE_ABI_VERSION: u64 = 2;

/// What `code build` wraps the generated object in (the CLI flag is
/// `--target`).
///
/// **Format determines content**: `Shared` and
/// `Static` are *module-ABI libraries* — the object additionally carries
/// the exports `code_abi.h` asks for (`code_module_abi_version`,
/// `code_module_dispatch`, `code_module_vars`), so another `.code` program
/// can `link "x.so" as x` / `link "x.a" as x` and use it. There is no
/// separate `--lib` flag; asking for the container is asking for the
/// library. `Exe` is a standalone program (today's behaviour); `Wasm`
/// stays application-only until a consumer for wasm libraries exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildTarget {
    Exe,
    Shared,
    Static,
    Wasm,
}

impl BuildTarget {
    /// Parses the value of `--target <value>`; `None` is the flag-less
    /// invocation, which keeps today's behaviour.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "exe" => Some(Self::Exe),
            "shared" => Some(Self::Shared),
            "static" => Some(Self::Static),
            "wasm" => Some(Self::Wasm),
            _ => None,
        }
    }

    /// Whether this target's object must carry the module-ABI exports —
    /// `Shared` and `Static` do (see the enum's doc comment).
    fn is_library(self) -> bool {
        matches!(self, Self::Shared | Self::Static)
    }
}

/// How much of the module-ABI surface a library build emits, and under what
/// names. `Shared` exports the unprefixed `code_module_*` names — a `.so`
/// has its own symbol namespace, so nothing needs disambiguating. `Static`
/// prefixes every one of them with the source file's stem: every `.a`
/// linked into one program shares a flat symbol table, and `nm`'s
/// discovery of `<prefix>_code_module_dispatch` (`loader.rs`) depends on
/// that being the *unique* such symbol in the archive.
#[derive(Clone)]
enum LibraryMode {
    Shared,
    Static { prefix: String },
}

/// Moving a last element is safe only when the next statement drops it and
/// no event drain can observe the intermediate slot. Scan loop bodies only;
/// top-level statements have an inbound drain between them.
fn take_last_sites(statements: &[Stmt]) -> HashSet<usize> {
    fn walk(statements: &[Stmt], in_loop: bool, found: &mut HashSet<usize>) {
        if in_loop {
            for pair in statements.windows(2) {
                let [Stmt::Assign {
                    name: dest, value, ..
                }, Stmt::Assign {
                    name: source,
                    value:
                        Expr::Slice {
                            value: whole,
                            from,
                            to,
                        },
                    ..
                }] = pair
                else {
                    continue;
                };
                let Expr::Index(base, index) = value else {
                    continue;
                };
                let Expr::Ident(name) = &**base else { continue };
                let Expr::Binary(length, BinOp::Sub, one) = &**index else {
                    continue;
                };
                let Expr::LengthOf(measured) = &**length else {
                    continue;
                };
                if name == source
                    && dest != source
                    && **whole == **base
                    && **measured == **base
                    && **to == **index
                    && **from == Expr::Number(0.0)
                    && **one == Expr::Number(1.0)
                {
                    found.insert(value as *const Expr as usize);
                }
            }
        }
        for stmt in statements {
            match stmt {
                Stmt::Loop { body, .. } => walk(body, true, found),
                Stmt::If { body, .. } => walk(body, in_loop, found),
                Stmt::HandlerDef { body, .. } | Stmt::Import { body, .. } => {
                    walk(body, false, found)
                }
                _ => {}
            }
        }
    }
    let mut found = HashSet::new();
    walk(statements, false, &mut found);
    found
}

/// Everything a library defines that is not one of its ABI entry points
/// becomes internal to it.
///
/// A static module is linked into a program that already has a runtime, its
/// own top-level slots, its own dispatch chain and its own `main` — and both
/// sides generate those names the same way, `_code_slot_3_var`,
/// `_code_dispatch_this`, `_code_init`. With external linkage the archive
/// collides with its host on the first name they share, and two archives
/// collide with each other. `code_abi.h`'s prefix rule makes the *entry
/// points* unique; this is the other half of the same problem, and it is
/// also what keeps `loader.rs`'s "exactly one symbol ends in
/// `_code_module_dispatch`" true of a compiled archive.
///
/// **`Shared` too.** A `.so` has its own symbol namespace,
/// but a `.code` library would otherwise hand
/// out its whole inside by name: its initialisation guard, its handler
/// chain, one symbol per top-level slot, all generated identically in every
/// library. Two of them loaded at once is not a hypothetical; it is what a
/// program hosting more than one application *is*. Exporting a module's
/// initialisation guard under a name every other module also uses is an
/// invitation, and the fix costs nothing.
///
/// The two modes differ only in what counts as an entry point: a `.so`'s
/// carry no prefix and it keeps a runnable `main` and a release point
/// besides.
///
/// Only definitions are touched. The runtime functions the object calls —
/// `code_copy`, `code_release`, and the rest — are declarations, with no body
/// and no initializer, and they must stay external: resolving them against
/// the host's single runtime is the whole point of a `.a` module.
fn hide_internal_symbols(module: &Module<'_>, lib_mode: &LibraryMode) {
    let exports: Vec<String> = match lib_mode {
        // A `.so`'s entry points carry no prefix, and it keeps a runnable
        // `main` and a release point besides. Everything else is its own
        // business.
        LibraryMode::Shared => [
            "main",
            "code_module_abi_version",
            "code_module_dispatch",
            "code_module_vars",
            "code_module_release",
            "code_module_drain",
            "code_module_serving",
            "code_module_set_base_hears",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect(),
        LibraryMode::Static { prefix } => vec![
            format!("{prefix}_code_module_abi_version"),
            format!("{prefix}_code_module_dispatch"),
            format!("{prefix}_code_module_vars"),
            format!("{prefix}_code_module_set_base_hears"),
        ],
    };
    let exported = |name: &std::ffi::CStr| {
        name.to_str()
            .map(|name| exports.iter().any(|e| e == name))
            .unwrap_or(false)
    };

    let mut next = module.get_first_function();
    while let Some(f) = next {
        next = f.get_next_function();
        if f.count_basic_blocks() > 0 && !exported(f.get_name()) {
            f.set_linkage(Linkage::Internal);
        }
    }

    let mut next = module.get_first_global();
    while let Some(g) = next {
        next = g.get_next_global();
        if g.get_initializer().is_some() && !exported(g.get_name()) {
            g.set_linkage(Linkage::Internal);
        }
    }
}

/// Whether `stmts` contain a `link` that runs while the program does —
/// anywhere, including inside a handler, a branch or a linked module.
///
/// Asked once, up front, rather than noticed as statements are generated: a
/// `link` in a handler defined at the bottom of the file still means the
/// statements above it may run with a guest already open.
fn links_at_runtime(stmts: &[Stmt]) -> bool {
    stmts.iter().any(|stmt| match stmt {
        Stmt::LinkRuntime { .. } => true,
        Stmt::HandlerDef { body, .. }
        | Stmt::If { body, .. }
        | Stmt::Loop { body, .. }
        | Stmt::Import { body, .. } => links_at_runtime(body),
        _ => false,
    })
}

/// A class in a dispatch chain, and the name of the handler it reaches.
type Reach = (String, String);

/// Who hears an event. Must match `interpreter.rs`'s `Heard`.
#[derive(Clone, PartialEq)]
enum Heard {
    /// Whoever handles its class, which may be known.
    Everyone(Option<String>),
    /// Whoever handles it in the file with this number, and how a trace names
    /// that file.
    File(usize, String),
    /// One handler, by its name, and the same.
    Handler(String, String),
    Core,
    /// By its name, and the file that emits to it, if one does by that name.
    Module(String, Option<usize>),
    /// A module a handler linked, by the address queued with the event, and
    /// the file that emits to it.
    At(usize),
    /// What a library emitted to its base, in a file that links it: those of
    /// its classes that one handles.
    Base(usize, Vec<String>),
    /// A file this library links, unless something else is given by this name.
    Given(String, Box<Heard>),
}

/// A `.a` static module's three (`vars` optional) entry points, declared up
/// front in `compile_to_object` — see the comment there for why this has to
/// happen before `Gen` exists rather than inside one of its methods.
#[derive(Clone, Copy)]
struct StaticModuleFns<'a> {
    abi_version: FunctionValue<'a>,
    dispatch: FunctionValue<'a>,
    vars: Option<FunctionValue<'a>>,
    /// `<prefix>_code_module_set_inbound`, when the archive exports it — what
    /// lets a `.a` speak first rather than only answer.
    set_inbound: Option<FunctionValue<'a>>,
    /// `<prefix>_code_module_inbound_reply`, when the archive exports it —
    /// hearing what the program answered to what it pushed.
    inbound_reply: Option<FunctionValue<'a>>,
    /// `<prefix>_code_module_set_inbound_to` and `_inbound_reply_to`, when
    /// the archive pushes with numbers of its own (`code_abi.h` item 15).
    numbered: Option<(FunctionValue<'a>, FunctionValue<'a>)>,
    /// `<prefix>_code_module_instance_new` and `_instance_dispatch`, when
    /// the archive offers an instance per alias (`code_abi.h` item 13).
    instances: Option<(FunctionValue<'a>, FunctionValue<'a>)>,
    /// `<prefix>_code_module_set_base_hears`, when what it emits to its base
    /// is known from its manifest.
    set_base_hears: Option<FunctionValue<'a>>,
    /// `<prefix>_code_module_serving`, when the archive exports it.
    serving: Option<FunctionValue<'a>>,
    /// `<prefix>_code_module_instance_set_inbound`, when the archive takes
    /// its queue per instance.
    instance_set_inbound: Option<FunctionValue<'a>>,
}

/// A page's linear-memory stack: what `link_wasm` reserves
/// (`-z stack-size`), and so what a wasm handler's stack check measures
/// against.
pub(crate) const WASM_STACK_BYTES: u64 = 1_048_576;

/// How much stack a wasm handler wants left when it starts, for the runtime
/// calls it makes below its own frame. Under this, it answers an Exception
/// rather than run on into a trap.
const WASM_STACK_MARGIN: u64 = 64 * 1024;

/// A wasm build may link a `.a` but not a `.so`.
///
/// Not a restriction so much as the shape of the target: a `.a` is linked
/// into the program before it is a `.wasm` at all, which is exactly what
/// putting an application and its modules in **one** module means. A `.so`
/// would have to be opened while running, and wasm has no such thing — the
/// only way to reach a second wasm module is for the host to instantiate it
/// and wire the two together, which is the host's business and not a `link`.
fn reject_wasm_native_links(stmts: &[Stmt]) -> Result<(), String> {
    for stmt in stmts {
        match stmt {
            Stmt::ImportNative {
                path,
                format: NativeFormat::Dynamic,
                ..
            } => {
                return Err(format!(
                    "native module '{path}' cannot be linked into wasm: a .so is opened while \
                     the program runs, and wasm has no way to open one. Build it as a .a and it \
                     links into the same module, or supply it from the host"
                ));
            }
            Stmt::Import { body, .. } | Stmt::If { body, .. } => {
                reject_wasm_native_links(body)?;
            }
            Stmt::Loop { body, .. } => reject_wasm_native_links(body)?,
            _ => {}
        }
    }
    Ok(())
}

pub fn compile_to_object(
    program: &Program,
    target: BuildTarget,
    obj_path: &Path,
    release: bool,
) -> Result<Vec<std::path::PathBuf>, String> {
    compile_to_object_traced(program, target, obj_path, release, false)
}

pub(crate) fn compile_to_object_traced(
    program: &Program,
    target: BuildTarget,
    obj_path: &Path,
    release: bool,
    tracing: bool,
) -> Result<Vec<std::path::PathBuf>, String> {
    if tracing && target != BuildTarget::Exe {
        return Err("compiled tracing supports native executables only".into());
    }
    crate::timings::measure("checks", || -> Result<(), String> {
        crate::verify::verify_defined(program)?;
        if target == BuildTarget::Wasm {
            reject_wasm_native_links(&program.statements)?;
        }
        Ok(())
    })?;

    let ir_started = std::time::Instant::now();
    let given = match target {
        #[cfg(feature = "install")]
        BuildTarget::Shared => crate::contract::of_linked_files(program),
        _ => Vec::new(),
    };
    let given = given.into_iter().map(|(name, handlers)| {
        let said = crate::entry::answers_of(&name, &handlers);
        (name, said)
    });
    let apart = crate::apart::Apart::of(program);
    let program = &*crate::apart::named(program, &apart);
    let program = &*crate::held::looked_at(program);
    let context = Context::create();
    // Declared before `module` deliberately: locals drop in reverse, so this
    // puts the module's `Drop` *before* the builders'. `Module`'s `Drop`
    // observes its lifetime parameter, which `Gen` also borrows the builders
    // under, and dropck rejects the other order.
    let builder = context.create_builder();
    let alloca_builder = context.create_builder();
    let module = context.create_module("code");

    // `Shared`/`Static` objects carry the module-ABI exports (see
    // `BuildTarget`'s doc comment). The prefix comes from the source file's
    // name — the same name `default_output_path` calls the artifact —
    // because two archives built from two different files may be linked into
    // one program, and `nm`'s discovery of
    // `<prefix>_code_module_dispatch` requires that symbol to be unique.
    let lib_mode = match target {
        BuildTarget::Shared => Some(LibraryMode::Shared),
        BuildTarget::Static => {
            let file = program
                .origin
                .as_ref()
                .map(|o| o.file.as_str())
                .unwrap_or("module");
            let prefix = Path::new(file)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("module")
                .to_string();
            Some(LibraryMode::Static { prefix })
        }
        _ => None,
    };

    let i8_ty = context.i8_type();
    let i32_ty = context.i32_type();
    let i64_ty = context.i64_type();
    let f64_ty = context.f64_type();
    let void_ty = context.void_type();
    let i8_ptr_ty = i8_ty.ptr_type(AddressSpace::default());
    let i8_ptr_ptr_ty = i8_ptr_ty.ptr_type(AddressSpace::default());

    let fn_number = module.add_function(
        "code_number",
        void_ty.fn_type(&[i8_ptr_ty.into(), f64_ty.into()], false),
        None,
    );
    let fn_bool = module.add_function(
        "code_bool",
        void_ty.fn_type(&[i8_ptr_ty.into(), i32_ty.into()], false),
        None,
    );
    let fn_null = module.add_function(
        "code_null",
        void_ty.fn_type(&[i8_ptr_ty.into()], false),
        None,
    );
    let fn_array = module.add_function(
        "code_array",
        void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into(), i64_ty.into()], false),
        None,
    );
    let fn_object = module.add_function(
        "code_object",
        void_ty.fn_type(
            &[
                i8_ptr_ty.into(),
                i8_ptr_ptr_ty.into(),
                i8_ptr_ty.into(),
                i64_ty.into(),
            ],
            false,
        ),
        None,
    );
    let fn_object_literal = module.add_function("code_object_literal", fn_object.get_type(), None);
    let fn_object_template = module.add_function(
        "code_object_template",
        void_ty.fn_type(
            &[
                i8_ptr_ty.into(),
                i8_ptr_ptr_ty.into(),
                i8_ptr_ty.into(),
                i64_ty.into(),
            ],
            false,
        ),
        None,
    );
    let fn_copy = module.add_function(
        "code_copy",
        void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
        None,
    );
    let fn_move = module.add_function(
        "code_move",
        void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
        None,
    );
    let fn_add_into = module.add_function(
        "code_add_into",
        void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
        None,
    );
    let fn_add_take = module.add_function(
        "code_add_take",
        void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
        None,
    );
    let fn_take_last = module.add_function("code_take_last", fn_add_into.get_type(), None);
    let fn_operand_number = module.add_function(
        "code_operand_number",
        f64_ty.fn_type(
            &[
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
                context.i32_type().into(),
                i8_ptr_ty.into(),
            ],
            false,
        ),
        None,
    );
    let fn_field_ref = module.add_function(
        "code_field_ref",
        i8_ptr_ty.fn_type(
            &[
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
                context.i32_type().into(),
                i8_ptr_ty.into(),
            ],
            false,
        ),
        None,
    );
    let fn_index_ref = module.add_function(
        "code_index_ref",
        i8_ptr_ty.fn_type(
            &[i8_ptr_ty.into(), i8_ptr_ty.into(), i8_ptr_ty.into()],
            false,
        ),
        None,
    );
    let fn_slice_into = module.add_function(
        "code_slice_into",
        void_ty.fn_type(
            &[i8_ptr_ty.into(), i8_ptr_ty.into(), i8_ptr_ty.into()],
            false,
        ),
        None,
    );
    let fn_drop_last = module.add_function(
        "code_drop_last",
        void_ty.fn_type(&[i8_ptr_ty.into()], false),
        None,
    );
    let fn_slice_to_end = module.add_function(
        "code_slice_to_end",
        void_ty.fn_type(
            &[i8_ptr_ty.into(), i8_ptr_ty.into(), i8_ptr_ty.into()],
            false,
        ),
        None,
    );
    let fn_set_at = module.add_function(
        "code_set_at",
        void_ty.fn_type(
            &[
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
                i64_ty.into(),
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
            ],
            false,
        ),
        None,
    );
    let fn_add_field = module.add_function("code_add_field", fn_set_at.get_type(), None);
    let set_at_params: Vec<_> = fn_set_at
        .get_type()
        .get_param_types()
        .into_iter()
        .map(Into::into)
        .collect();
    let fn_add_at = module.add_function("code_add_at", i32_ty.fn_type(&set_at_params, false), None);
    let fn_field = module.add_function(
        "code_field",
        void_ty.fn_type(
            &[i8_ptr_ty.into(), i8_ptr_ty.into(), i8_ptr_ty.into()],
            false,
        ),
        None,
    );
    let fn_length_of = module.add_function(
        "code_length_of",
        void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
        None,
    );
    let fn_slice = module.add_function(
        "code_slice",
        void_ty.fn_type(
            &[
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
            ],
            false,
        ),
        None,
    );
    let fn_index = module.add_function(
        "code_index",
        void_ty.fn_type(
            &[i8_ptr_ty.into(), i8_ptr_ty.into(), i8_ptr_ty.into()],
            false,
        ),
        None,
    );
    let fn_iter_len = module.add_function(
        "code_iter_len",
        i64_ty.fn_type(&[i8_ptr_ty.into()], false),
        None,
    );
    let fn_iter_at = module.add_function(
        "code_iter_at",
        void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into(), i64_ty.into()], false),
        None,
    );
    let fn_iter_key = module.add_function(
        "code_iter_key",
        void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into(), i64_ty.into()], false),
        None,
    );
    let fn_release = module.add_function(
        "code_release",
        void_ty.fn_type(&[i8_ptr_ty.into()], false),
        None,
    );
    let fn_clear = module.add_function(
        "code_clear",
        void_ty.fn_type(&[i8_ptr_ty.into()], false),
        None,
    );
    let fn_core_dispatch = module.add_function(
        "code_core_dispatch",
        void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
        None,
    );
    let fn_native_open = module.add_function(
        "code_native_open",
        i8_ptr_ty.fn_type(
            &[
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
            ],
            false,
        ),
        None,
    );
    // The three runtime-linking entry points (`ast::Stmt::LinkRuntime`).
    // All three take values rather than a handle, because a runtime-linked
    // module has no compile-time alias to hold a handle for — the program
    // holds an address value instead.
    let fn_runtime_link = module.add_function(
        "code_runtime_link",
        void_ty.fn_type(
            &[
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
                i32_ty.into(),
                i8_ptr_ty.into(),
                i64_ty.into(),
            ],
            false,
        ),
        None,
    );
    let fn_runtime_unlink = module.add_function(
        "code_runtime_unlink",
        void_ty.fn_type(&[i8_ptr_ty.into()], false),
        None,
    );
    // How the runtime reaches *this program's* handlers, for the half of
    // `code_abi.h` item 10 where this program is the host: a guest's `link`
    // becomes a particle asked of the handlers below. Only codegen knows the
    // chain's name, so only codegen can hand it over.
    let fn_set_program_dispatch = module.add_function(
        "code_set_program_dispatch",
        void_ty.fn_type(&[i8_ptr_ty.into(), i32_ty.into()], false),
        None,
    );
    // `(chain, out, particle)`: the module's exported dispatch, with the
    // inbound particle copied into this module's own heap before a handler
    // sees it — see `define_library_exports`.
    let fn_dispatch_copied = module.add_function(
        "code_dispatch_copied",
        void_ty.fn_type(
            &[i8_ptr_ty.into(), i8_ptr_ty.into(), i8_ptr_ty.into()],
            false,
        ),
        None,
    );
    // What `Linked` answers. Called only from a library's start-up, which is
    // the whole of how the runtime knows which kind of build it is in.
    let fn_set_linked = module.add_function("code_set_linked", void_ty.fn_type(&[], false), None);
    // Modules linked while running: their queues, and whether one of them
    // is still working. The compile-time list cannot answer either question.
    let fn_runtime_drain_speakers = module.add_function(
        "code_runtime_drain_speakers",
        i32_ty.fn_type(&[], false),
        None,
    );
    let fn_runtime_any_serving =
        module.add_function("code_runtime_any_serving", i32_ty.fn_type(&[], false), None);
    let fn_runtime_drain_guests = module.add_function(
        "code_runtime_drain_guests",
        void_ty.fn_type(&[], false),
        None,
    );
    let fn_runtime_unlink_all =
        module.add_function("code_runtime_unlink_all", void_ty.fn_type(&[], false), None);
    let fn_runtime_dispatch = module.add_function(
        "code_runtime_dispatch",
        void_ty.fn_type(
            &[i8_ptr_ty.into(), i8_ptr_ty.into(), i8_ptr_ty.into()],
            false,
        ),
        None,
    );
    let fn_native_dispatch = module.add_function(
        "code_native_dispatch",
        void_ty.fn_type(
            &[i8_ptr_ty.into(), i8_ptr_ty.into(), i8_ptr_ty.into()],
            false,
        ),
        None,
    );
    let fn_native_vars_object = module.add_function(
        "code_native_vars_object",
        void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
        None,
    );
    let fn_native_close = module.add_function(
        "code_native_close",
        void_ty.fn_type(&[i8_ptr_ty.into()], false),
        None,
    );
    // A `.a` has no `dlopen` handle, so this allocates the one thing it still
    // needs one for: somewhere to queue what it pushes. Closed by
    // `code_native_close` like any other.
    let fn_static_open =
        module.add_function("code_static_open", i8_ptr_ty.fn_type(&[], false), None);
    // Passed *to* a module by address, never called from here — it is the
    // pusher a module holds onto and calls from its own side.
    let fn_emit_inbound = module.add_function(
        "code_emit_inbound",
        void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
        None,
    );
    let fn_emit_inbound_to = module.add_function(
        "code_emit_inbound_to",
        void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into(), i64_ty.into()], false),
        None,
    );
    let fn_inbound_answering = module.add_function(
        "code_inbound_answering",
        i64_ty.fn_type(&[i8_ptr_ty.into()], false),
        None,
    );
    let fn_static_module_check = module.add_function(
        "code_static_module_check",
        void_ty.fn_type(&[i32_ty.into(), i8_ptr_ty.into()], false),
        None,
    );
    let fn_static_vars_object = module.add_function(
        "code_static_vars_object",
        void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
        None,
    );
    let fn_check_leaks = module.add_function("code_check_leaks", void_ty.fn_type(&[], false), None);
    let arith_ty = void_ty.fn_type(
        &[i8_ptr_ty.into(), i8_ptr_ty.into(), i8_ptr_ty.into()],
        false,
    );
    let fn_add = module.add_function("code_add", arith_ty, None);
    let fn_sub = module.add_function("code_sub", arith_ty, None);
    let fn_mul = module.add_function("code_mul", arith_ty, None);
    let fn_div = module.add_function("code_div", arith_ty, None);
    let fn_neg = module.add_function(
        "code_neg",
        void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
        None,
    );
    let fn_text_parts = module.add_function(
        "code_text_parts",
        void_ty.fn_type(
            &[i8_ptr_ty.into(), i8_ptr_ptr_ty.into(), i64_ty.into()],
            false,
        ),
        None,
    );
    let fn_append_text = module.add_function("code_append_text", fn_text_parts.get_type(), None);
    // A join built once (`gen_join`).
    let fn_slice_piece = module.add_function(
        "code_slice_piece",
        void_ty.fn_type(
            &[
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
            ],
            false,
        ),
        None,
    );
    let fn_join_check = module.add_function(
        "code_join_check",
        void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into(), i32_ty.into()], false),
        None,
    );
    let fn_join = module.add_function(
        "code_join",
        void_ty.fn_type(
            &[
                i8_ptr_ty.into(),
                i8_ptr_ptr_ty.into(),
                i8_ptr_ty.into(),
                i64_ty.into(),
            ],
            false,
        ),
        None,
    );
    let fn_check_particle = module.add_function(
        "code_check_particle",
        void_ty.fn_type(&[i8_ptr_ty.into()], false),
        None,
    );
    let fn_check_emittable = module.add_function(
        "code_check_emittable",
        void_ty.fn_type(&[i8_ptr_ty.into()], false),
        None,
    );
    let fn_poll_inbound = module.add_function(
        "code_poll_inbound",
        i32_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
        None,
    );
    let fn_native_serving = module.add_function(
        "code_native_serving",
        i32_ty.fn_type(&[i8_ptr_ty.into()], false),
        None,
    );
    let fn_host_park = module.add_function("code_host_park", void_ty.fn_type(&[], false), None);
    let fn_str_text = module.add_function(
        "code_str_text",
        i8_ptr_ty.fn_type(&[i8_ptr_ty.into()], false),
        None,
    );
    let fn_native_reply = module.add_function(
        "code_native_reply",
        i32_ty.fn_type(
            &[i8_ptr_ty.into(), i8_ptr_ty.into(), i8_ptr_ty.into()],
            false,
        ),
        None,
    );
    let fn_nobody_took = module.add_function(
        "code_nobody_took",
        void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into(), i32_ty.into()], false),
        None,
    );
    // The failure channel (see `runtime.c`'s "The failure channel"). A helper
    // that cannot do its work now returns normally with `code_failed` set,
    // instead of ending the process from inside itself — so the generated
    // code has to look. `check_failed` is the one place that does, and
    // routing every fallible call through it is what makes "look after each
    // one" structural rather than a rule to remember.
    let fn_top_failed = module.add_function("code_top_failed", void_ty.fn_type(&[], false), None);
    let fn_module_answers = module.add_function(
        "code_module_answers",
        void_ty.fn_type(
            &[
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
                i32_ty.into(),
            ],
            false,
        ),
        None,
    );
    let fn_no_answer = module.add_function(
        "code_no_answer",
        void_ty.fn_type(
            &[i8_ptr_ty.into(), i8_ptr_ty.into(), i8_ptr_ty.into()],
            false,
        ),
        None,
    );
    let fn_goes_up = module.add_function(
        "code_goes_up",
        void_ty.fn_type(&[i8_ptr_ty.into()], false),
        None,
    );
    let fn_take_failure = module.add_function(
        "code_take_failure",
        void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
        None,
    );
    // Used for the one failure that doesn't travel by the flag: a re-entered
    // handler, which knows its own message and answers with it directly.
    let fn_not_finite = module.add_function("code_not_finite", void_ty.fn_type(&[], false), None);
    let fn_refuse_handler = module.add_function(
        "code_refuse_handler",
        void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
        None,
    );
    let fn_make_exception = module.add_function(
        "code_make_exception",
        void_ty.fn_type(
            &[
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
            ],
            false,
        ),
        None,
    );
    // Declared, not defined: no initializer, so this is an `extern int`
    // resolved at link time against the one `runtime.c` owns.
    let global_failed = module.add_global(i32_ty, None, "code_failed");
    global_failed.set_linkage(Linkage::External);
    let failed_flag = global_failed.as_pointer_value();
    // Where the statement that just failed is written. Also declared, not
    // defined; `runtime.c` owns it, and only a failure's way out sets it.
    let global_location = module.add_global(i8_ptr_ty, None, "code_location");
    global_location.set_linkage(Linkage::External);
    let location_slot = global_location.as_pointer_value();
    let fn_not = module.add_function(
        "code_not",
        void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
        None,
    );
    let fn_is_particle = module.add_function(
        "code_is_particle",
        i32_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
        None,
    );
    let fn_class_hash = module.add_function(
        "code_class_hash",
        i32_ty.fn_type(&[i8_ptr_ty.into()], false),
        None,
    );
    let fn_is_type = module.add_function(
        "code_is_type",
        i32_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
        None,
    );
    let fn_handler_takes = module.add_function(
        "code_handler_takes",
        i32_ty.fn_type(&[i8_ptr_ty.into(); 4], false),
        None,
    );
    let fn_module_takes = module.add_function(
        "code_module_takes",
        i32_ty.fn_type(
            &[
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
                i8_ptr_ty.into(),
                i32_ty.into(),
            ],
            false,
        ),
        None,
    );
    let fn_held = module.add_function(
        "code_held",
        i32_ty.fn_type(&[i8_ptr_ty.into(); 5], false),
        None,
    );
    let fn_handler_names = module.add_function(
        "code_handler_names",
        i32_ty.fn_type(&[i8_ptr_ty.into(); 4], false),
        None,
    );
    let fn_bool_value = module.add_function(
        "code_bool_value",
        i32_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
        None,
    );
    let fn_values_equal = module.add_function(
        "code_values_equal",
        i32_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
        None,
    );
    let fn_assert = module.add_function(
        "code_assert",
        void_ty.fn_type(&[i8_ptr_ty.into()], false),
        None,
    );

    // Every `.a` static module's `<prefix>_code_module_*` functions,
    // declared up front by alias, in this same textual region as every
    // other `module.add_function` call above — deliberately *not* done
    // inside a `Gen` method later: `Gen`'s methods never name `Module`
    // itself (only the `FunctionValue`s it returns, which — unlike
    // `Module` — carry no `Drop` impl), so `Gen`'s single lifetime
    // parameter never has to be unified with a Drop-implementing local's
    // own generic parameter, which is what a `&Module` parameter or field
    // on `Gen` ran into (rustc's dropck rejects it: `module`, `builder` and
    // `alloca_builder` are all local to this function and must be provably
    // droppable in *some* valid order, which dropck can't confirm once a
    // reference to `Module` — Drop, generic over the same lifetime as
    // everything else here — flows through a `Gen` field or method
    // signature).
    let mut static_native_fns: HashMap<String, StaticModuleFns> = HashMap::new();
    let mut static_prefix_fns: HashMap<String, StaticModuleFns> = HashMap::new();
    let contracts = crate::diagnostics::contracts_of(program);
    for stmt in program.native_links() {
        if let Stmt::ImportNative {
            alias,
            path,
            format:
                NativeFormat::Static {
                    prefix,
                    has_vars,
                    has_inbound,
                    has_reply,
                    has_reply_to,
                    has_instances,
                    has_instance_inbound,
                    has_serving,
                    ..
                },
            ..
        } = stmt
        {
            if let Some(fns) = static_prefix_fns.get(prefix) {
                static_native_fns.insert(alias.clone(), *fns);
                continue;
            }
            let abi_version = module.add_function(
                &format!("{prefix}_code_module_abi_version"),
                i32_ty.fn_type(&[], false),
                None,
            );
            let dispatch = module.add_function(
                &format!("{prefix}_code_module_dispatch"),
                void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
                None,
            );
            let vars = has_vars.then(|| {
                module.add_function(
                    &format!("{prefix}_code_module_vars"),
                    i8_ptr_ty.fn_type(&[], false),
                    None,
                )
            });
            // `(void *queue, CodeEmitFn emit)` — the same signature a `.so`
            // exports unprefixed, handed the host's queue once at link time.
            let set_inbound = has_inbound.then(|| {
                module.add_function(
                    &format!("{prefix}_code_module_set_inbound"),
                    void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
                    None,
                )
            });
            // `(const CodeValue *particle, const CodeValue *result)` — how a
            // module that pushed a question hears the program's answer.
            let inbound_reply = has_reply.then(|| {
                module.add_function(
                    &format!("{prefix}_code_module_inbound_reply"),
                    void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
                    None,
                )
            });
            let numbered = has_reply_to.then(|| {
                (
                    module.add_function(
                        &format!("{prefix}_code_module_set_inbound_to"),
                        void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
                        None,
                    ),
                    module.add_function(
                        &format!("{prefix}_code_module_inbound_reply_to"),
                        void_ty
                            .fn_type(&[i64_ty.into(), i8_ptr_ty.into(), i8_ptr_ty.into()], false),
                        None,
                    ),
                )
            });
            // `code_abi.h` item 13: an instance per alias, so two aliases of
            // one archive keep their own settings.
            let instances = has_instances.then(|| {
                (
                    module.add_function(
                        &format!("{prefix}_code_module_instance_new"),
                        i8_ptr_ty.fn_type(&[], false),
                        None,
                    ),
                    module.add_function(
                        &format!("{prefix}_code_module_instance_dispatch"),
                        void_ty.fn_type(
                            &[i8_ptr_ty.into(), i8_ptr_ty.into(), i8_ptr_ty.into()],
                            false,
                        ),
                        None,
                    ),
                )
            });
            // `int (void)`, asked by the keep-alive loop as a `.so`'s is.
            let serving = has_serving.then(|| {
                module.add_function(
                    &format!("{prefix}_code_module_serving"),
                    i32_ty.fn_type(&[], false),
                    None,
                )
            });
            // `(void *instance, void *queue, CodeEmitFn emit)` — each alias's
            // queue handed to its own instance.
            let instance_set_inbound = (*has_instances && *has_instance_inbound).then(|| {
                module.add_function(
                    &format!("{prefix}_code_module_instance_set_inbound"),
                    void_ty.fn_type(
                        &[i8_ptr_ty.into(), i8_ptr_ty.into(), i8_ptr_ty.into()],
                        false,
                    ),
                    None,
                )
            });
            // `(void *ctx, CodeBaseHearsFn hears)`, item 17.
            let emits = contracts.get(path).is_some_and(|one| !one.emits.is_empty());
            let set_base_hears = emits.then(|| {
                module.add_function(
                    &format!("{prefix}_code_module_set_base_hears"),
                    void_ty.fn_type(&[i8_ptr_ty.into(), i8_ptr_ty.into()], false),
                    None,
                )
            });
            let fns = StaticModuleFns {
                set_base_hears,
                abi_version,
                dispatch,
                vars,
                set_inbound,
                inbound_reply,
                numbered,
                instances,
                instance_set_inbound,
                serving,
            };
            static_prefix_fns.insert(prefix.clone(), fns);
            static_native_fns.insert(alias.clone(), fns);
        }
    }

    // `main` — except for a `Static` build, whose archive is linked into a
    // host that already has one (two `main`s in one binary is a link error).
    // A standalone smoke run of a `.a` is not a supported path; the `.so`
    // keeps its `main` and can be run directly.
    let main_fn: Option<FunctionValue> = match target {
        BuildTarget::Static => None,
        _ => Some(module.add_function("main", i32_ty.fn_type(&[], false), None)),
    };
    // Where the top-level statements live. For `Exe` and `Wasm` that is
    // `main` itself, exactly as before. For a library build it is a private
    // `_code_init` instead: the host never calls `main` on a module it loads
    // or links, and running the whole program twice (once here, once in the
    // host) would double-run side effects and double-free the globals at the
    // second exit. Lazy initialization — the first of `main` or
    // `code_module_dispatch` runs the stream, guarded by a global — is what
    // makes both entry points safe.
    let stream_fn = match &lib_mode {
        Some(_) => module.add_function(
            "_code_init",
            void_ty.fn_type(&[], false),
            Some(Linkage::Private),
        ),
        None => main_fn.expect("non-library targets always define main"),
    };
    // Two blocks, not one: `entry` collects *every* alloca in the program
    // (see `Gen::alloca_builder`) and nothing else, then falls through to
    // `start` where the actual statements go. Allocas have to be gathered
    // somewhere that runs exactly once — an alloca left inside a loop body
    // would be executed per iteration and LLVM reclaims none of them until
    // the function returns, which is precisely the unbounded stack growth
    // this arrangement exists to prevent.
    let entry = context.append_basic_block(stream_fn, "entry");
    let start = context.append_basic_block(stream_fn, "start");

    alloca_builder.position_at_end(entry);
    builder.position_at_end(start);

    // Before any module can start a thread. Only a program that is its own
    // process: a library leaves its host's memory settings alone.
    if target == BuildTarget::Exe {
        let begin = module.add_function("code_program_start", void_ty.fn_type(&[], false), None);
        builder
            .build_call(begin, &[], "")
            .map_err(|e| e.to_string())?;
    }

    // The page owns browser-module state. Give each linked alias a stable
    // identity without changing the module ABI or copying its wasm archive.
    let web_instance = if target == BuildTarget::Wasm {
        let slot = module.add_global(i8_ptr_ty, None, "_code_web_current_instance");
        slot.set_initializer(&i8_ptr_ty.const_null());
        let getter = module.add_function("code_web_instance", i8_ptr_ty.fn_type(&[], false), None);
        let block = context.append_basic_block(getter, "entry");
        let getter_builder = context.create_builder();
        getter_builder.position_at_end(block);
        let value = getter_builder
            .build_load(i8_ptr_ty, slot.as_pointer_value(), "instance")
            .map_err(|e| e.to_string())?;
        getter_builder
            .build_return(Some(&value))
            .map_err(|e| e.to_string())?;
        Some(slot.as_pointer_value())
    } else {
        None
    };

    let mut gen = Gen {
        context: &context,
        module: &module,
        builder: &builder,
        alloca_builder: &alloca_builder,
        i8_ty,
        i32_ty,
        i64_ty,
        f64_ty,
        i8_ptr_ty,
        fn_number,
        fn_bool,
        fn_null,
        fn_array,
        fn_object,
        fn_object_literal,
        fn_object_template,
        fn_copy,
        fn_move,
        fn_add_into,
        fn_add_take,
        fn_take_last,
        fn_set_at,
        fn_add_field,
        fn_add_at,
        fn_slice_into,
        fn_drop_last,
        fn_slice_to_end,
        fn_field_ref,
        fn_index_ref,
        fn_operand_number,
        fn_field,
        fn_index,
        fn_length_of,
        fn_slice,
        fn_add,
        fn_sub,
        fn_mul,
        fn_div,
        fn_neg,
        fn_text_parts,
        fn_append_text,
        fn_slice_piece,
        fn_join_check,
        fn_join,
        fn_not,
        fn_is_particle,
        fn_class_hash,
        fn_is_type,
        fn_handler_takes,
        fn_held,
        fn_module_takes,
        fn_handler_names,
        entries: crate::entry::Entries::of(program),
        types: Default::default(),
        type_nodes: HashMap::new(),
        type_parts: HashMap::new(),
        fn_bool_value,
        fn_values_equal,
        fn_assert,
        fn_iter_len,
        fn_iter_at,
        fn_iter_key,
        fn_release,
        fn_clear,
        fn_core_dispatch,
        fn_native_open,
        fn_runtime_link,
        fn_runtime_unlink,
        fn_runtime_unlink_all,
        fn_runtime_drain_guests,
        fn_runtime_drain_speakers,
        fn_runtime_any_serving,
        fn_set_program_dispatch,
        fn_dispatch_copied,
        fn_set_linked,
        fn_runtime_dispatch,
        fn_native_dispatch,
        fn_native_vars_object,
        fn_native_close,
        fn_static_open,
        fn_emit_inbound,
        fn_static_module_check,
        fn_static_vars_object,
        env: vec![HashMap::new()],
        loop_blocks: Vec::new(),
        slots: Vec::new(),
        temps: Vec::new(),
        temp_pool: Vec::new(),
        hashed_keys: HashMap::new(),
        native_links: BTreeMap::new(),
        folder: program.folder(),
        library: lib_mode.is_some(),
        given: given.collect(),
        gives: matches!(lib_mode, Some(LibraryMode::Shared)),
        base_slot: None,
        linked_as: HashMap::new(),
        opened: HashMap::new(),
        web_instance,
        static_native_fns,
        fn_check_particle,
        fn_check_emittable,
        fn_poll_inbound,
        fn_native_serving,
        fn_host_park,
        fn_native_reply,
        fn_nobody_took,
        fn_emit_inbound_to,
        fn_inbound_answering,
        fn_str_text,
        fn_top_failed,
        fn_module_answers,
        fn_no_answer,
        fn_goes_up,
        fn_take_failure,
        fn_refuse_handler,
        fn_make_exception,
        fn_not_finite,
        failed_flag,
        bool_offset: 8,
        wasm: target == BuildTarget::Wasm,
        kinds: Default::default(),
        layouts: Default::default(),
        shapes: HashMap::new(),
        take_last_sites: take_last_sites(&program.statements),
        str_constants: HashMap::new(),
        likely_numbers: std::collections::HashSet::new(),
        exact_indexes: HashMap::new(),
        mostly_empty: std::collections::HashSet::new(),
        version: None,
        bail: None,
        generic_entries: HashMap::new(),
        fast_temps_mark: 0,
        way_out: None,
        binding_slots: HashMap::new(),
        scalar_names: HashMap::new(),
        scalar_slots: HashMap::new(),
        location_slot,
        handler_fns: HashMap::new(),
        heard_in: HashMap::new(),
        files: HashMap::new(),
        direct_fns: HashMap::new(),
        silent: HashSet::new(),
        open_handlers: HashSet::new(),
        answer_shapes: HashMap::new(),
        split_answers: HashMap::new(),
        current_handler: None,
        null_value: None,
        flows: false,
        flows_self: false,
        tracing,
        dispatch_fn: None,
        links_at_runtime: links_at_runtime(&program.statements),
        emits: crate::entry::emits(&program.statements),
        heard: Vec::new(),
        hear_fn: None,
        apart,
        file: 0,
        chains: BTreeMap::new(),
        drain_fn: None,
        handler_frame: None,
        top_unwind: std::cell::Cell::new(None),
        top_ended: None,
        sources: Vec::new(),
        source: None,
        place: None,
        landings: Default::default(),
        not_finite: HashMap::new(),
        defer: false,
        unchecked: std::collections::HashSet::new(),
        global_count: 0,
        stream_fn,
    };

    // Handler functions are declared before any body is generated, so a
    // handler can emit to one defined further down the file — the codegen
    // half of `interpreter::register_handlers`' hoisting, and what makes
    // a chain of handler calls resolve at all, whatever order they are
    // written in.
    gen.declare_handlers(&program.statements)?;
    gen.layouts = crate::infer::field_layouts(program);
    gen.kinds = crate::kinds::of_program_reading(program, &gen.layouts.numbers);
    gen.types = crate::types::Types::of(program);
    gen.scalar_names = gen.kinds.top.clone();
    // Decide opt-in after all handlers are known. Executable and wasm
    // programs define Trace themselves; a shared library cannot know
    // whether its host will want its steps.
    //
    // A shared library is the exception: whether it records is its host's
    // choice (`code_module_flows`), not its own, so it always carries the
    // calls and they stay off until asked.
    gen.flows_self = matches!(target, BuildTarget::Exe | BuildTarget::Wasm)
        && gen.handles(crate::flows::HANDLER);
    gen.flows = gen.flows_self || target == BuildTarget::Shared;
    // After the declarations above (every handler function must exist for
    // the chains to branch to) and before any body below (a `send` calls
    // the chain of the file it is for).

    gen.declare_drain();
    // Before the first statement, because the first statement may already
    // `link` a guest — and a guest's own top level runs the moment it is
    // reached. A program with no handlers hands over nothing and so offers
    // nothing, which is the right answer for it.
    if tracing {
        gen.files = crate::links::in_reach(program, 0);
        gen.name_handlers(&program.statements, 0);
        gen.trace_call("code_trace_init", &[], false)?;
    }
    gen.gen_publish_dispatch()?;
    gen.gen_flows_on()?;
    if let Some(origin) = &program.origin {
        gen.sources.push(crate::span::Source::new(origin));
        gen.source = Some(0);
    }
    if gen.emits {
        let one = gen.context.i64_type().const_int(1, false);
        gen.trace_call("code_emitted_hold", &[one.into()], false)?;
    }
    let ended = gen.context.append_basic_block(stream_fn, "topended");
    gen.top_ended = Some(ended);
    for (i, stmt) in program.statements.iter().enumerate() {
        gen.place = gen.source.zip(program.starts.get(i).copied());
        gen.gen_stmt(stmt)?;
        gen.gen_drain_call()?;
    }
    gen.place = None;
    gen.builder
        .build_unconditional_branch(ended)
        .map_err(|e| e.to_string())?;
    gen.builder.position_at_end(ended);
    // The top level is done, and what it emitted is heard now.
    if gen.emits {
        let less = gen.context.i64_type().const_int(-1i64 as u64, true);
        gen.trace_call("code_emitted_hold", &[less.into()], false)?;
        gen.gen_drain_call()?;
    }
    gen.gen_hear_body()?;
    // Before `emit_cleanup`, which takes `native_links` — the drain body is
    // generated from exactly those handles.
    gen.gen_drain_body()?;
    // After the last statement, before the sweep: a module that is still
    // serving holds the program open, exactly as `interpreter::keep_alive`
    // does. A library never does this — its `_code_init` has to return, and
    // neither does wasm, where `main` must hand control back to the page
    // (see the sweep below for why that is not the program ending).
    if !target.is_library() && target != BuildTarget::Wasm {
        gen.gen_keep_alive()?;
    }
    // A library sweeps nothing, and this is the ABI contract rather than an
    // optimization: the sweep belongs to a *process* ending, and
    // `_code_init` returning is not that. A module's top-level names stay
    // for the same reason a handler may name one — its world outlives the
    // statements that built it. `Exe` is unchanged.
    //
    // Wasm is excluded for a different reason, and it is the one that took
    // longest to see: **in a browser, `main` returning is not the program
    // ending.** The page is still there, and the next thing it does may be to
    // fire an event back in. A program that swept on the way out of `main`
    // would answer that first click with its modules unlinked and its
    // top-level state freed. What ends a wasm program is the page going away,
    // and the browser reclaims the whole instance when it does — so there is
    // nothing here for the sweep to do that is not already done.
    if !target.is_library() && target != BuildTarget::Wasm {
        gen.emit_cleanup(fn_check_leaks)?;
    }
    // Last, once every handler function exists to be dispatched to.
    gen.gen_dispatch_body()?;
    // The stream's last act: hand back control wherever it came from. In a
    // library build the stream is `_code_init` (void, called from `main` or
    // from the lazy-init guard below); otherwise it is `main` itself, which
    // answers 0 exactly as before.
    if lib_mode.is_some() {
        builder.build_return(None).map_err(|e| e.to_string())?;
    } else {
        builder
            .build_return(Some(&i32_ty.const_int(0, false)))
            .map_err(|e| e.to_string())?;
    }

    if let Some(lib_mode) = &lib_mode {
        gen.define_library_exports(lib_mode, main_fn, fn_check_leaks)?;
    }

    // Closed only now: every alloca and its zero-init had to be appended to
    // `entry` first, and a block stops accepting instructions once it has a
    // terminator.
    alloca_builder
        .build_unconditional_branch(start)
        .map_err(|e| e.to_string())?;

    // After every definition exists, and before verification — an archive's
    // internals stop being visible to whatever links it.
    if let Some(lib_mode) = &lib_mode {
        hide_internal_symbols(&module, lib_mode);
    }

    crate::timings::record("IR generation", ir_started.elapsed());
    crate::timings::measure("IR verify", || module.verify().map_err(|e| e.to_string()))?;
    if crate::timings::enabled() {
        crate::timings::functions(ir_sizes(&module));
    }

    let triple = if target == BuildTarget::Wasm {
        Target::initialize_webassembly(&InitializationConfig::default());
        TargetTriple::create("wasm32-unknown-unknown")
    } else {
        Target::initialize_native(&InitializationConfig::default())?;
        TargetMachine::get_default_triple()
    };
    let triple = triple.as_str().to_string_lossy().into_owned();
    // Two of these arguments are deliberate, in the order they appear.
    //
    // Optimization is opt-in rather than the default for native builds:
    // `code build` is the inner loop of anyone writing a program, and `-O2`
    // on every throwaway build costs far more than it buys (41x the wall time
    // on an 8000-line program, for a 1.8% smaller artifact). `--release` asks
    // for -O2.
    //
    // Wasm needs one target-specific exception. LLVM's wasm backend at -O0
    // gives every intermediate IR value its own wasm local. A large object
    // literal can therefore cross the browser-portable 50,000-local ceiling
    // even though almost none of those values are simultaneously live. -O1
    // runs the backend's local coalescing/stackification passes without making
    // an ordinary development build pay the full -O2 cost.
    //
    // PIC, not Default: the system `cc` we link with produces PIE
    // executables by default on this target, which requires
    // position-independent object code — Default relocation produced
    // relocations `ld` rejected ("can not be used when making a PIE
    // object").
    let machine = || -> Result<TargetMachine, String> {
        let triple = TargetTriple::create(&triple);
        Target::from_triple(&triple)
            .map_err(|e| e.to_string())?
            .create_target_machine(
                &triple,
                "generic",
                "",
                if release {
                    OptimizationLevel::Default
                } else if target == BuildTarget::Wasm {
                    OptimizationLevel::Less
                } else {
                    OptimizationLevel::None
                },
                RelocMode::PIC,
                CodeModel::Default,
            )
            .ok_or_else(|| "failed to create target machine".to_string())
    };

    // The variables `kinds.rs` made plain numbers and booleans are stack
    // slots as generated; `mem2reg` puts them in registers. It is the one
    // IR pass run, on every build: it touches nothing else (every other
    // stack slot is a `CodeValue` the runtime is handed a pointer to), and
    // it costs a few milliseconds. Without it a loop's counter makes a round
    // trip through memory on every turn — half the speed.
    //
    // `--release` runs LLVM's whole -O2 pipeline as well, after telling it
    // which memory each load and store touches (`alias.rs`): with a loop's
    // fast version (`gen_loop`) that is what turns the checks of every read
    // into one per iteration. Programs are up to twice as fast for it, and a
    // release build takes about twice as long.
    if release {
        crate::alias::tag(&context, &module, target == BuildTarget::Wasm);
        mark_rare_paths(&context, &module);
    }
    let passes = if release { "default<O2>" } else { "mem2reg" };
    crate::timings::measure("IR passes", || {
        module
            .run_passes(passes, &machine()?, PassBuilderOptions::create())
            .map_err(|e| e.to_string())
    })?;

    // A Windows DLL exports only what is marked for it: the module ABI's
    // entry points this object defines (`cc_link_shared` exports the
    // runtime's own).
    if target == BuildTarget::Shared && triple.contains("windows") {
        export_from_dll(&module);
    }

    // A large program is compiled in parts, on every core
    // (`split.rs`). Not an archive: a `.a` module keeps its internals
    // internal, so two archives can never clash, and it is small anyway.
    let (parts, owner) = crate::split::plan(&module);
    crate::timings::measure("LLVM backend", || {
        if parts == 1 || target == BuildTarget::Static {
            machine()?
                .write_to_file(&module, FileType::Object, obj_path)
                .map_err(|e| e.to_string())?;
            return Ok(vec![obj_path.to_path_buf()]);
        }
        crate::split::prepare(&module);
        // Everything besides a part's IR that decides its object: the
        // settings `machine` makes the target machine with.
        let machine_key = format!(
            "{triple}|generic|{}|pic|default-code-model",
            if release {
                "O2"
            } else if target == BuildTarget::Wasm {
                "O1"
            } else {
                "O0"
            }
        );
        crate::split::compile_parts(&module, parts, &owner, obj_path, &machine, &machine_key)
    })
}

/// What the module at `path` is looked for as, where that file is not: its
/// place in `.code/modules` if it is installed, and else in `folder`, that of
/// the program. Always with `/`, which Windows takes too.
fn module_tail(path: &str, folder: &str) -> String {
    let path = path.replace('\\', "/");
    let folder = folder.replace('\\', "/");
    let installed = "/.code/modules/";
    let tail = match path.rfind(installed) {
        Some(at) => &path[at + installed.len()..],
        None => {
            let inside = path.strip_prefix(&folder);
            let inside = inside.and_then(|rest| rest.strip_prefix('/'));
            inside.unwrap_or_else(|| path.rsplit('/').next().unwrap_or(&path))
        }
    };
    tail.to_string()
}

/// Marks every module-ABI function `module` defines (`code_module_*`) for
/// export from a Windows DLL, as an ELF or Mach-O library exports them by
/// default.
fn export_from_dll(module: &Module) {
    for function in module.get_functions() {
        let global = function.as_global_value();
        if function.count_basic_blocks() > 0
            && global.get_name().to_bytes().starts_with(b"code_module_")
        {
            global.set_dll_storage_class(inkwell::DLLStorageClass::Export);
        }
    }
}

/// Each defined function's IR instruction count, for `--timings`: the
/// backend's work follows it, so it says which handlers a build pays for.
fn ir_sizes(module: &Module) -> Vec<(String, usize)> {
    let mut sizes = Vec::new();
    for function in module.get_functions() {
        let mut count = 0;
        for block in function.get_basic_blocks() {
            let mut at = block.get_first_instruction();
            while let Some(instruction) = at {
                count += 1;
                at = instruction.get_next_instruction();
            }
        }
        if count > 0 {
            sizes.push((function.get_name().to_string_lossy().into_owned(), count));
        }
    }
    sizes
}

/// What is known, where a handler is called, of fields it does not name.
enum More<'a, 'n> {
    /// There are none, or its list is open.
    None,
    /// This one is there.
    Known(&'n str),
    /// To be looked for in this particle, by the fields it does name.
    Look(PointerValue<'a>, &'n [Field]),
}

/// Codegen state for one module. Only ever used within `compile_to_object`,
/// so a single implicit lifetime tying everything to `context`/`module`/
/// `builder`'s scope is enough — no separate `'ctx` parameter needed.
struct Gen<'a, 'm> {
    /// Needed to create new basic blocks for `and`/`or` short-circuiting —
    /// the one place this codegen needs actual control flow, not just
    /// straight-line calls (see `gen_and_or`).
    context: &'a Context,
    /// Handler functions and `main`'s slot globals are added through it.
    ///
    /// Borrowed under its *own* lifetime, not `'a`: `Module`'s `Drop`
    /// observes its lifetime parameter, so `&'a Module<'a>` would make
    /// dropck demand that every other `'a` borrow here — the builders —
    /// strictly outlive `Gen`, which they don't. A reference drops nothing,
    /// so a separate `'m` sidesteps that entirely.
    module: &'m Module<'a>,
    builder: &'a Builder<'a>,
    web_instance: Option<PointerValue<'a>>,
    /// Parked permanently at the end of `main`'s `entry` block, which holds
    /// nothing but allocas and their zero-init. Every stack allocation goes
    /// through this builder rather than the main one, so none of them ever
    /// lands inside a loop body — see `gen_loop`'s comment for why that
    /// matters, and `alloc_slot` for why reusing a slot is safe.
    alloca_builder: &'a Builder<'a>,
    i8_ty: inkwell::types::IntType<'a>,
    i32_ty: IntType<'a>,
    i64_ty: IntType<'a>,
    f64_ty: inkwell::types::FloatType<'a>,
    i8_ptr_ty: PointerType<'a>,
    fn_number: FunctionValue<'a>,
    fn_bool: FunctionValue<'a>,
    fn_null: FunctionValue<'a>,
    fn_array: FunctionValue<'a>,
    fn_object: FunctionValue<'a>,
    /// `runtime.c`'s `code_object_literal` — an object literal whose keys
    /// all come with their hash in front (`hashed_key`).
    fn_object_literal: FunctionValue<'a>,
    fn_object_template: FunctionValue<'a>,
    fn_copy: FunctionValue<'a>,
    fn_move: FunctionValue<'a>,
    /// `runtime.c`'s `code_add_into` — `name += value`.
    fn_add_into: FunctionValue<'a>,
    /// `code_add_into` for a part that is this statement's temporary: it
    /// moves in rather than being retained and then cleared.
    fn_add_take: FunctionValue<'a>,
    fn_take_last: FunctionValue<'a>,
    /// `runtime.c`'s `code_set_at` — `xs[i] = v`, `fish.x = v`.
    fn_set_at: FunctionValue<'a>,
    /// `runtime.c`'s `code_add_field` — `name = name + { key = value }`.
    fn_add_field: FunctionValue<'a>,
    /// `runtime.c`'s `code_add_at` — `name[k] += value`, grown in place.
    fn_add_at: FunctionValue<'a>,
    /// `runtime.c`'s `code_slice_into` — `name = name[from, to)`.
    fn_slice_into: FunctionValue<'a>,
    /// `name = name[0, length - 1)`: `code_drop_last`.
    fn_drop_last: FunctionValue<'a>,
    /// `value[from, length)`: `code_slice_to_end`.
    fn_slice_to_end: FunctionValue<'a>,
    /// `runtime.c`'s `code_field_ref` / `code_index_ref` — reading without
    /// copying.
    fn_field_ref: FunctionValue<'a>,
    fn_index_ref: FunctionValue<'a>,
    /// `runtime.c`'s `code_operand_number` — a boxed operand of `-`, `*`,
    /// `/` or ordering, as a plain number.
    fn_operand_number: FunctionValue<'a>,
    fn_field: FunctionValue<'a>,
    fn_index: FunctionValue<'a>,
    fn_length_of: FunctionValue<'a>,
    fn_slice: FunctionValue<'a>,
    fn_add: FunctionValue<'a>,
    fn_sub: FunctionValue<'a>,
    fn_mul: FunctionValue<'a>,
    fn_div: FunctionValue<'a>,
    fn_neg: FunctionValue<'a>,
    fn_text_parts: FunctionValue<'a>,
    fn_append_text: FunctionValue<'a>,
    fn_slice_piece: FunctionValue<'a>,
    fn_join_check: FunctionValue<'a>,
    fn_join: FunctionValue<'a>,
    fn_not: FunctionValue<'a>,
    fn_is_particle: FunctionValue<'a>,
    /// `code_class_hash`: the particle's class name hashed as `key_hash`
    /// hashes it, so `_code_dispatch_this` can switch on it.
    fn_class_hash: FunctionValue<'a>,
    /// `code_is_type`: `∈` a declared type or a label.
    fn_is_type: FunctionValue<'a>,
    /// Whether a value given for a handler's labelled field is in its label.
    fn_handler_takes: FunctionValue<'a>,
    /// `code_held`: what is given to a place with a label.
    fn_held: FunctionValue<'a>,
    /// `code_module_takes`: what a module is sent as it came.
    fn_module_takes: FunctionValue<'a>,
    fn_handler_names: FunctionValue<'a>,
    /// What each handler's labels ask, and what emits are sure to give.
    entries: crate::entry::Entries,
    /// The program's `type`s.
    types: crate::types::Types,
    /// Each declared type's node (`type_node`), so a type that contains
    /// itself points back at itself.
    type_nodes: HashMap<String, PointerValue<'a>>,
    /// Every other node, its tables and its texts, by what they hold: a
    /// program's labels say the same small things over and over, and a page
    /// carries each once.
    type_parts: HashMap<String, PointerValue<'a>>,
    fn_bool_value: FunctionValue<'a>,
    fn_values_equal: FunctionValue<'a>,
    fn_assert: FunctionValue<'a>,
    fn_iter_len: FunctionValue<'a>,
    fn_iter_at: FunctionValue<'a>,
    fn_iter_key: FunctionValue<'a>,
    fn_release: FunctionValue<'a>,
    fn_clear: FunctionValue<'a>,
    fn_core_dispatch: FunctionValue<'a>,
    fn_native_open: FunctionValue<'a>,
    fn_runtime_link: FunctionValue<'a>,
    fn_runtime_unlink: FunctionValue<'a>,
    fn_runtime_unlink_all: FunctionValue<'a>,
    fn_runtime_drain_guests: FunctionValue<'a>,
    /// `runtime.c`'s `code_runtime_drain_speakers` — the inbound queues of
    /// modules linked while the program ran. See `gen_drain_body`.
    fn_runtime_drain_speakers: FunctionValue<'a>,
    /// `runtime.c`'s `code_runtime_any_serving` — whether one of those is
    /// still working. See `gen_keep_alive`.
    fn_runtime_any_serving: FunctionValue<'a>,
    fn_set_program_dispatch: FunctionValue<'a>,
    fn_dispatch_copied: FunctionValue<'a>,
    /// `runtime.c`'s `code_set_linked` — see `lazy_init_fn`, its only caller.
    fn_set_linked: FunctionValue<'a>,
    fn_runtime_dispatch: FunctionValue<'a>,
    fn_native_dispatch: FunctionValue<'a>,
    fn_native_vars_object: FunctionValue<'a>,
    fn_native_close: FunctionValue<'a>,
    fn_static_open: FunctionValue<'a>,
    fn_emit_inbound: FunctionValue<'a>,
    fn_static_module_check: FunctionValue<'a>,
    fn_static_vars_object: FunctionValue<'a>,
    /// Scope stack, innermost last — mirrors `interpreter::Environment`
    /// (see memory `new-code-if-scoping`). Each name maps to a *permanent*
    /// slot, allocated once on its first assignment and never reallocated:
    /// every assignment (first or not) `code_copy`s the computed value into
    /// that slot rather than rebinding the pointer to a fresh one. Two
    /// reasons this is always a copy, no zero-copy fast path even for a
    /// first assignment: (1) an `if` that conditionally reassigns an outer
    /// name needs the slot to keep whatever it held before when the branch
    /// doesn't run, which falls out for free *only* if reassignment always
    /// writes into the same stable memory rather than repointing; (2) if
    /// `gen_expr`'s result were ever adopted directly as a brand new name's
    /// permanent slot, `x = y` would alias `x` and `y` onto the exact same
    /// slot (`Expr::Ident` returns the existing pointer, not a copy — see
    /// `gen_expr`'s doc comment) — copying always avoids that regardless of
    /// what the right-hand side is. The slot itself lives on `main`'s stack
    /// for the whole program; what it *names* is a refcounted heap block
    /// that `code_copy` releases on the way out, so rebinding a variable
    /// drops the old value at that point rather than at exit (see
    /// memory `new-code-memory-management`).
    env: Vec<HashMap<String, PointerValue<'a>>>,
    /// The branch targets of each enclosing `loop`, innermost last — where
    /// `break` and `continue` jump to. Mirrors `interpreter::Flow::Break`
    /// and `Flow::Continue` propagating only as far as the innermost loop.
    loop_blocks: Vec<LoopBlocks<'a>>,
    /// Every `CodeValue` slot allocated in `entry`, with how many slots it
    /// spans (1 for `alloc_slot`, `len` for `alloc_buffer`). Used only by
    /// `emit_cleanup`, which releases all of them as the program's last act
    /// so that a finished program owns nothing — see `code_check_leaks` in
    /// `runtime.c` for why that is worth the extra calls. A slot that was
    /// already cleared by `gen_stmt` is swept here too, and the sweep is a
    /// no-op on it; the list stays complete so that "every slot is released
    /// exactly once at exit" needs no exceptions.
    slots: Vec<(PointerValue<'a>, u64)>,
    /// The slots allocated by the statement currently being generated that
    /// nothing reads once it ends — a stack, because statements nest.
    ///
    /// `slots` above is every slot there is, and the exit sweep is what
    /// finally releases them; this is the subset that need not wait that
    /// long. A slot only ever drops what it holds when it is *next written*,
    /// so a `let a = [1]` chain keeps every intermediate array alive at once
    /// — one per statement, each in a slot no later statement touches. The
    /// entries here are cleared at the end of the statement that allocated
    /// them instead (see `gen_stmt`), which is what bounds a chain's peak by
    /// its largest value rather than by their sum.
    ///
    /// Membership is opt-in, through `alloc_temp` rather than `alloc_slot`,
    /// because the safe answer for a slot nobody classified is the old one:
    /// hold it to the end. A binding's slot must never appear here — it is
    /// read by every later statement in its scope.
    /// The statement's temporaries: where, how many slots, and whether it is
    /// *plain* — written only by something that never makes a heap value (a
    /// number or boolean literal, null, `-`, `*`, `/`, a comparison), so
    /// clearing it would do nothing (see `alloc_plain_temp`).
    temps: Vec<(PointerValue<'a>, u64, bool)>,
    /// Temporary slots whose statement has ended, ready for the next one —
    /// per function, like `temps`, and keyed by how many slots they span.
    ///
    /// With a slot of its own for every temporary a large handler would hold
    /// thousands, every one zeroed when the handler is entered and released
    /// when it returns: in a page that draws, a third of the time. A
    /// slot goes back here only from `clear_temps_from`, after the clear
    /// that empties it has been generated, and a statement only ever runs
    /// after the statements before it have ended — so a reused slot is
    /// empty when its next user writes it, exactly as a fresh one is. (A
    /// `break` or `continue` that skips a clear leaves a value behind, as it
    /// always did; every write releases what a slot held first.)
    temp_pool: Vec<(PointerValue<'a>, u64)>,
    /// One constant per field name an object literal writes, laid out the
    /// way an object stores a key (`hashed_key`).
    hashed_keys: HashMap<String, PointerValue<'a>>,
    /// What `link "x" as x` bound `x` to for `send ... to x` dispatch, by
    /// alias. A raw SSA value either way, not a `CodeValue` slot (see
    /// `alloc_slot`'s doc comment; this never needs to survive a
    /// reassignment or a loop-body reuse the way a value slot does — it's
    /// written once at `link` time and only ever read afterward). Storing it
    /// directly relies on `link` being top-level-only: the block that opens
    /// a module always dominates every block that could `send ... to` it.
    /// Ordered by alias, so a program's code comes out the same every build
    /// (a `HashMap` here made two builds of one program differ).
    native_links: BTreeMap<String, NativeLink<'a>>,
    /// The folder of the program's own file, and whether this is a library.
    folder: String,
    library: bool,
    /// In a `.so`, the files its own file links by these names may be given by
    /// who links it (`code_abi.h` item 18): what they say they answer.
    given: HashMap<String, Vec<Rc<crate::entry::Answered>>>,
    gives: bool,
    /// Where a library keeps whom it tells what it emits to its base.
    base_slot: Option<PointerValue<'a>>,
    /// Where another link of a module has a name of its own: the one in
    /// `native_links`, by that name.
    linked_as: HashMap<String, String>,
    /// Each of them by its number: that name, and the slot of its variables.
    opened: HashMap<usize, (String, PointerValue<'a>)>,
    /// Every `.a` static module's declared entry points, by alias — built
    /// once before `Gen` exists (see `compile_to_object`), consumed (via
    /// `remove`) the one time each is `link`ed.
    static_native_fns: HashMap<String, StaticModuleFns<'a>>,
    fn_check_particle: FunctionValue<'a>,
    fn_check_emittable: FunctionValue<'a>,
    /// Where a failed runtime helper lands, and the flag that says one did.
    /// See `check_failed`.
    fn_top_failed: FunctionValue<'a>,
    fn_module_answers: FunctionValue<'a>,
    fn_no_answer: FunctionValue<'a>,
    fn_goes_up: FunctionValue<'a>,
    fn_take_failure: FunctionValue<'a>,
    fn_refuse_handler: FunctionValue<'a>,
    fn_make_exception: FunctionValue<'a>,
    fn_not_finite: FunctionValue<'a>,
    failed_flag: PointerValue<'a>,
    /// Where a `CodeValue`'s `boolean` sits: in its payload, at 8 like
    /// `number`, `str` and `list` — the same place on every target.
    bool_offset: u64,
    /// Whether this is a wasm32 build: a pointer is 4 bytes there, so a
    /// constant value slot (`str_constant`) is padded to its 16.
    wasm: bool,
    /// Which variables only ever hold a number or a boolean (`kinds.rs`),
    /// for the whole program, and for the function being generated.
    kinds: crate::kinds::Kinds,
    /// Where each `.field` read finds its field in the shape the program
    /// builds its object with (`infer::field_layouts`).
    layouts: crate::infer::Layouts,
    /// One constant key list per distinct object-literal key list — passed to
    /// `code_object_literal`, and its address is the objects' shape.
    shapes: HashMap<Vec<String>, PointerValue<'a>>,
    take_last_sites: HashSet<usize>,
    /// One read-only value slot per string literal (`str_constant`).
    str_constants: HashMap<String, PointerValue<'a>>,
    /// Slots read where the program only ever puts a number (or null):
    /// arithmetic on them checks the tag and reads the number in line.
    likely_numbers: std::collections::HashSet<usize>,
    /// Index numbers worked out a second time in integers (`gen_index_key`):
    /// the same value as an `i64`, and whether that is exact.
    exact_indexes: HashMap<FloatValue<'a>, (IntValue<'a>, IntValue<'a>)>,
    /// Temporaries that usually end a statement holding no heap value; their
    /// clear checks `heap` before calling (`clear_temps_from`).
    mostly_empty: std::collections::HashSet<usize>,
    /// Which version of an innermost loop's body is being generated (see
    /// `gen_loop`), or `None` outside one.
    version: Option<Version>,
    /// While generating a loop's fast version: where the current statement
    /// goes when an in-line check fails — its generic version — as long as
    /// it has changed nothing yet. Made when first asked for (`bail`).
    bail: Option<Bail<'a>>,
    /// The generic version's first block of each statement in the loop
    /// being versioned, by the statement's address.
    generic_entries: HashMap<usize, BasicBlock<'a>>,
    /// The temporaries live when the fast body began: a failed check clears
    /// the ones made after it before leaving for the generic version.
    fast_temps_mark: usize,
    /// The last block `bail` made on the way to a statement's shared one, and
    /// the temporaries it clears, for the next check with the same alive.
    way_out: Option<WayOut<'a>>,
    /// The slot a binding got the first time its statement was generated,
    /// by the statement's address: a loop's two versions are one variable.
    binding_slots: HashMap<(usize, usize), PointerValue<'a>>,
    scalar_names: HashMap<String, crate::kinds::Kind>,
    /// The bindings that are a plain `double` or flag, not a slot, by the
    /// stack slot that holds them.
    scalar_slots: HashMap<PointerValue<'a>, crate::kinds::Kind>,
    location_slot: PointerValue<'a>,
    fn_poll_inbound: FunctionValue<'a>,
    /// `runtime.c`'s `code_native_serving` — whether one linked module still
    /// expects to speak, which is what holds the program open past its last
    /// statement. See `gen_keep_alive`.
    fn_native_serving: FunctionValue<'a>,
    /// `runtime.c`'s `code_host_park` — sleep until a push arrives or it is
    /// time to re-ask who is serving.
    fn_host_park: FunctionValue<'a>,
    /// `runtime.c`'s `code_str_text` — the characters of a Str, for a
    /// computed object key.
    fn_str_text: FunctionValue<'a>,
    /// `runtime.c`'s `code_native_reply` — hands a `.so` the answer to a
    /// particle it pushed. A `.a`'s reply is called directly instead.
    fn_native_reply: FunctionValue<'a>,
    fn_nobody_took: FunctionValue<'a>,
    /// `code_emit_inbound_to`, handed to an archive by address, and
    /// `code_inbound_answering`: `code_abi.h` item 15.
    fn_emit_inbound_to: FunctionValue<'a>,
    fn_inbound_answering: FunctionValue<'a>,
    /// The generated `_code_drain_inbound`, called after every top-level
    /// statement. Declared up front (the calls are emitted as statements are
    /// generated) and defined last, once every module global exists.
    drain_fn: Option<FunctionValue<'a>>,
    /// Every `ClassName => { ... }` in the program, by class name, declared
    /// up front and defined as its statement is reached.
    handler_fns: HashMap<String, FunctionValue<'a>>,
    /// Where `tracing`: how a trace names the file each handler is in, and each
    /// file by its number.
    heard_in: HashMap<String, String>,
    files: HashMap<usize, String>,
    /// Each handler's direct entry, `_code_direct_<Class>(out, field…)`,
    /// and the particle fields it takes, in the order declared. The body
    /// lives here; `_code_handler_<Class>(out, particle)` reads the fields
    /// and calls it. A `send Class { … } to this` the compiler can see
    /// through calls it with the field values, no particle built.
    direct_fns: HashMap<String, (FunctionValue<'a>, Vec<String>)>,
    /// The handlers that can end without an answer, which only a program that
    /// is not checked has.
    silent: HashSet<String>,
    /// The handlers whose list ends with `…`.
    open_handlers: HashSet<String>,
    /// A handler whose every `return` writes one class with the same keys
    /// in the same order: that class and those keys. Its direct entry
    /// writes the answer's fields into slots its caller hands it and
    /// answers 1, instead of building the object (`gen_return`).
    answer_shapes: HashMap<String, (String, Vec<String>)>,
    /// `get name` bindings kept as their fields: the variable's slot, and
    /// where the fields and the flag saying they are the answer live.
    split_answers: HashMap<PointerValue<'a>, SplitAnswer<'a>>,
    /// The class whose handler body is being generated, if any.
    current_handler: Option<String>,
    /// A constant null value, for a field a kept answer does not have.
    null_value: Option<PointerValue<'a>>,
    /// Whether this program defines `Trace`, and so records what each
    /// interaction did for it (`crate::flows`, `runtime.c`'s `code_flow_*`).
    /// False for everyone else, whose objects carry none of those calls.
    flows: bool,
    /// Whether this program switches its own recording on, which only an
    /// executable that defines `Trace` does — a library is switched on by
    /// its host.
    flows_self: bool,
    /// Instrument only opt-in native executable builds.
    tracing: bool,
    /// The generated `_code_dispatch_this`: one `if code_is_particle(p, "N")`
    /// chain over `handler_fns`, ending in a runtime error. Every
    /// `send ... to this` calls it, so reaching another handler is an
    /// ordinary call rather than anything the emit site has to know about.
    dispatch_fn: Option<FunctionValue<'a>>,
    /// Whether this program contains a `link` that runs while it does. Such
    /// a program may hold modules nothing here can see, so its drain has
    /// to be called even when it linked none of its own.
    links_at_runtime: bool,
    /// Whether anything is emitted at all.
    emits: bool,
    /// Who each `emit` is for, by the number it is queued with; and the
    /// generated `_code_hear` that tells them.
    heard: Vec<Heard>,
    hear_fn: Option<FunctionValue<'a>>,
    /// The classes several files handle, the number of the file generated now,
    /// and the dispatch functions those need: one for each file, by name.
    apart: crate::apart::Apart,
    file: usize,
    chains: BTreeMap<String, (FunctionValue<'a>, Vec<Reach>)>,
    /// Set while a handler body is being generated — see `HandlerFrame`.
    /// `None` means the statement stream belongs to `main`.
    handler_frame: Option<HandlerFrame<'a>>,
    /// Outside a handler, the landing block `check_failed` shares within one
    /// function (inside one, `HandlerFrame::unwind`).
    top_unwind: std::cell::Cell<Option<(FunctionValue<'a>, BasicBlock<'a>)>>,
    /// What comes after the last top-level statement, and after one that
    /// failed.
    top_ended: Option<BasicBlock<'a>>,
    /// The program's files, each added when its statements are reached.
    sources: Vec<crate::span::Source>,
    /// The file being generated, as an index into `sources`.
    source: Option<usize>,
    /// The statement being generated: its file and where it starts there.
    place: Option<(usize, u32)>,
    /// Each statement's own way to the shared landing block, by function and
    /// place (`unwind_block`). A loop's two versions of it share one.
    landings: std::cell::RefCell<HashMap<Landing<'a>, BasicBlock<'a>>>,
    /// Where a result that is not finite goes, one block per statement
    /// (`finite`), by its way out of the function.
    not_finite: HashMap<BasicBlock<'a>, BasicBlock<'a>>,
    /// Set for the operand about to be generated when the operation around it
    /// will show that it was not finite (`gen_deferred`).
    defer: bool,
    /// The results left to the operation around them, not yet checked.
    unchecked: std::collections::HashSet<FloatValue<'a>>,
    /// Names the globals that back `main`'s slots apart. See `alloc_zeroed`.
    global_count: usize,
    /// The function the top-level statements are generated into — `main`
    /// for `Exe`/`Wasm`, the private `_code_init` for a library build (see
    /// where it is created in `compile_to_object`).
    stream_fn: FunctionValue<'a>,
}

/// A function, and a statement in it by file and offset (`Codegen::place`).
type Landing<'a> = (FunctionValue<'a>, (usize, u32));

/// What an expression came to, before anything needs it in a slot.
///
/// Every value used to be a `CodeValue` in a slot, built and read through
/// runtime calls, so `i * i` was a call, its failure check and a temporary.
/// `-`, `*`, `/` and unary `-` can only ever answer a number, and the
/// comparisons, `=`, `and`, `or`, `not` and `∈` only a boolean, so those
/// answer a plain `double` or `i1` here and stay in registers until something
/// needs a slot (`gen_expr`, `box_val`).
#[derive(Clone, Copy)]
enum Val<'a> {
    Boxed(PointerValue<'a>),
    /// A slot the runtime just wrote a number into (`a.x - 1`): read as a
    /// number where one is wanted, passed on as the slot where a slot is.
    Held(PointerValue<'a>),
    Num(FloatValue<'a>),
    /// An `i1`.
    Bool(IntValue<'a>),
}

/// What a handler body needs that `main` doesn't: somewhere to put a
/// `return`'s value, a block to branch to once it has, and its own slot list
/// to release on the way out.
///
/// A handler's slots are **allocas**, unlike `main`'s globals — that is
/// what keeps one handler's locals separate from another's along a chain,
/// where a global would be shared across every frame at once.
/// An answer kept as its fields (`Gen::split_answers`). `buf` holds one slot
/// more than there are keys: slot 0 is room for the class when the object
/// has to be built after all.
#[derive(Clone)]
struct SplitAnswer<'a> {
    flag: PointerValue<'a>,
    buf: PointerValue<'a>,
    keys: Vec<String>,
}

/// Whether `op` on finite numbers is sure to be finite, from the operands
/// that are written in the program: `n + 1`, `n * 0.5`, `n / 10`, `-n`.
fn stays_finite(op: BinOp, operands: &[FloatValue<'_>]) -> bool {
    let [lhs, rhs] = operands else {
        return true; // unary `-`
    };
    let size = |v: &FloatValue<'_>| v.get_constant().map(|(n, _)| n.abs());
    let either = |test: fn(f64) -> bool| size(lhs).is_some_and(test) || size(rhs).is_some_and(test);
    match op {
        // Under half the distance between the two largest numbers (2^971):
        // the sum rounds back to the largest.
        BinOp::Add | BinOp::Sub => either(|n| n < 1e291),
        BinOp::Mul => either(|n| n <= 1.0),
        BinOp::Div => size(rhs).is_some_and(|n| n >= 1.0 && n.is_finite()),
        _ => false,
    }
}

/// The class and keys every `return` in `body` writes, when they are all
/// the same literal particle shape. See `Gen::answer_shapes`.
/// A handler body small enough to copy into every caller, and which emits
/// to no handler (so it cannot reach itself): a few statements, no loop.
/// Its direct entry is inlined; the call, the frame and the slots it hands
/// through then disappear into the caller's code.
fn small_leaf(body: &[Stmt]) -> bool {
    fn count(stmts: &[Stmt], total: &mut usize) -> bool {
        for stmt in stmts {
            *total += 1;
            match stmt {
                Stmt::Loop { .. } | Stmt::HandlerDef { .. } | Stmt::Import { .. } => return false,
                Stmt::Send {
                    target: EmitTarget::File(_),
                    ..
                } => return false,
                Stmt::If { body, .. } if !count(body, total) => return false,
                _ => {}
            }
        }
        true
    }
    let mut total = 0;
    count(body, &mut total) && total <= 4
}

/// `CODE_NULL` in `code_abi.h`'s `CodeTag`.
const CODE_NULL_TAG: u64 = 3;

fn answer_shape(body: &[Stmt]) -> Option<(String, Vec<String>)> {
    fn walk<'s>(stmts: &'s [Stmt], found: &mut Vec<&'s Expr>) {
        for stmt in stmts {
            match stmt {
                Stmt::Return { value, .. } => found.push(value),
                Stmt::If { body, .. } | Stmt::Loop { body, .. } | Stmt::OnFailure { body, .. } => {
                    walk(body, found)
                }
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    walk(body, &mut found);
    let mut shape: Option<(String, Vec<String>)> = None;
    for value in found {
        let Expr::Object(fields) = value else {
            return None;
        };
        let class = match fields.first() {
            // An emit nobody asks about a failure under looks at its answer.
            Some((FieldKey::Literal(key), Expr::Str(class)))
                if key == "_class" && class != "Exception" =>
            {
                class.clone()
            }
            _ => return None,
        };
        let mut keys: Vec<String> = Vec::new();
        for (key, _) in fields.iter().skip(1) {
            match key {
                FieldKey::Literal(key) if key != "_class" && !keys.contains(key) => {
                    keys.push(key.clone())
                }
                _ => return None,
            }
        }
        match &shape {
            None => shape = Some((class, keys)),
            Some((c, k)) if *c == class && *k == keys => {}
            Some(_) => return None,
        }
    }
    shape
}

struct HandlerFrame<'a> {
    out: PointerValue<'a>,
    /// For a handler with an answer shape: the caller's answer slots and
    /// the flag the entry returns.
    answer: Option<(PointerValue<'a>, PointerValue<'a>)>,
    exit: BasicBlock<'a>,
    slots: Vec<(PointerValue<'a>, u64)>,
    alloca_builder: Builder<'a>,
    /// The frame's one landing block for a failed helper, made the first
    /// time a check needs it (see `check_failed`).
    unwind: std::cell::Cell<Option<BasicBlock<'a>>>,
    /// The `Exception … =>` its body ends with, until that is reached: what
    /// fails in it goes to the caller.
    last: Option<LastPart<'a>>,
}

/// Where a handler's own `Exception … =>` starts, the slot its failure is
/// in, and the names its body gives a value, which are null where the body
/// had not come to them.
struct LastPart<'a> {
    start: BasicBlock<'a>,
    failure: PointerValue<'a>,
    names: Vec<String>,
}

/// See `Gen::native_links`. A `.so` (`NativeFormat::Dynamic`) dispatches
/// through a `code_native_open` handle, looked up per-call by
/// `code_native_dispatch`; a `.a` (`NativeFormat::Static`) is linked
/// straight into this binary, so its `<prefix>_code_module_dispatch` is
/// called directly, the same shape as `EmitTarget::Core`.
/// How a `.a` hears the answer to what it pushed.
#[derive(Clone, Copy)]
enum StaticReply<'a> {
    /// `<prefix>_code_module_inbound_reply`: the particle and the answer.
    Plain(FunctionValue<'a>),
    /// `<prefix>_code_module_inbound_reply_to`: the number it was pushed
    /// under as well (`code_abi.h` item 15).
    Numbered(FunctionValue<'a>),
}

enum NativeLink<'a> {
    /// The *global* holding `code_native_open`'s handle, not the handle
    /// itself — see where it is stored for why.
    Dynamic(PointerValue<'a>),
    /// The direct dispatch call, plus the global holding this module's
    /// inbound queue when it exports one. A `.a` is linked straight in and
    /// needs no handle to *call*; the queue is the one thing it does need a
    /// handle for, and `code_static_open` allocates one for exactly that.
    Static {
        instance: PointerValue<'a>,
        dispatch: FunctionValue<'a>,
        inbound: Option<PointerValue<'a>>,
        /// How it is handed one.
        set_inbound: Option<SetInbound<'a>>,
        /// `<prefix>_code_module_inbound_reply`, when the archive exports
        /// one. A `.so`'s equivalent is a pointer the runtime dlsym'd and
        /// calls through `code_native_reply`; an archive is linked straight
        /// in, so the call is direct — the same split as `dispatch`.
        reply: Option<StaticReply<'a>>,
        /// This alias's own instance — the global holding what
        /// `<prefix>_code_module_instance_new` made when it was linked — and
        /// the dispatch that takes it, when the archive offers instances
        /// (`code_abi.h` item 13). Calls go there instead of `dispatch`.
        own: Option<(PointerValue<'a>, FunctionValue<'a>)>,
        /// Its ear (`runtime.c`), and `<prefix>_code_module_set_base_hears`,
        /// when it emits anything to its base.
        base: Option<(PointerValue<'a>, FunctionValue<'a>)>,
        /// `<prefix>_code_module_serving`, when the archive exports one: it
        /// holds the program open, as a `.so`'s does (`gen_keep_alive`).
        serving: Option<FunctionValue<'a>>,
    },
}

/// The exports a `.a` takes its queue through.
#[derive(Clone, Copy)]
struct SetInbound<'a> {
    all: FunctionValue<'a>,
    /// For this link's own instance.
    own: Option<FunctionValue<'a>>,
    numbered: Option<FunctionValue<'a>>,
}

/// Where a `break`/`continue` inside one enclosing loop branches to. Both
/// blocks always exist, including for the bare `loop { }` form — `cont` is
/// simply the back-edge with no counter to bump.
#[derive(Clone, Copy)]
struct LoopBlocks<'a> {
    exit: BasicBlock<'a>,
    cont: BasicBlock<'a>,
}

/// What `shaped_write` left to do.
enum Written<'a> {
    /// The write is done: a loop's fast version, where the slow half is the
    /// generic version's.
    Done,
    /// The builder is at the slow half, which goes on to this block.
    Slow(BasicBlock<'a>),
}

/// Where checks with these temporaries alive go, on the way to that block.
type WayOut<'a> = (BasicBlock<'a>, Vec<(PointerValue<'a>, u64)>, BasicBlock<'a>);

/// A statement's way out of a loop's fast version (`Gen::bail`).
#[derive(Clone, Copy)]
struct Bail<'a> {
    /// Made when a check first asks for it; filled in when the statement
    /// is done: clear the temporaries, go to the generic version.
    block: Option<BasicBlock<'a>>,
    /// The statement's address, which names its generic version.
    statement: usize,
}

/// The two versions of an innermost loop's body (`gen_loop`).
#[derive(Clone, Copy, PartialEq)]
enum Version {
    /// Every check in line, and a failed one leaves for `Generic`.
    Fast,
    /// Nothing in line: the runtime's own functions, which answer every
    /// case. Runs only after a check failed, to the loop's end.
    Generic,
}

/// Which of a `LoopBlocks`' two targets `gen_jump` should branch to.
enum JumpTarget {
    Break,
    Continue,
}

/// What `loop ... over` iterates with — absent entirely for `loop { }`.
/// See `Gen::gen_loop_cursor`.
struct LoopCursor<'a> {
    /// The loop's own copy of the container, so the body may reassign
    /// whatever the iterable came from without disturbing iteration.
    container_ptr: PointerValue<'a>,
    len: IntValue<'a>,
    counter: PointerValue<'a>,
    var_slot: PointerValue<'a>,
    key_slot: Option<PointerValue<'a>>,
}

impl<'a, 'm> Gen<'a, 'm> {
    /// Declares one LLVM function per `ClassName => { ... }`, plus the
    /// dispatch function for a class known only at run time, before any body is
    /// generated. Hoisting: a handler may emit to one defined later in the
    /// file, and to itself.
    ///
    /// Descends into `Stmt::Import` bodies, matching
    /// `interpreter::register_handlers` — a linked module's top level is a
    /// top level.
    fn declare_handlers(&mut self, stmts: &[Stmt]) -> Result<(), String> {
        self.collect_handler_decls(stmts)?;
        if self.handler_fns.is_empty() {
            return Ok(());
        }
        let void_ty = self.context.void_type();
        // Two parameters: both callers now want the same answer to "nothing
        // matched" — null. `send ... to this` binds it, the inbound drain
        // discards it.
        let dispatch = self.module.add_function(
            "_code_dispatch_this",
            void_ty.fn_type(&[self.i8_ptr_ty.into(), self.i8_ptr_ty.into()], false),
            None,
        );
        self.dispatch_fn = Some(dispatch);
        Ok(())
    }

    /// Fills in `heard_in`.
    fn name_handlers(&mut self, stmts: &[Stmt], file: usize) {
        for stmt in stmts {
            match stmt {
                Stmt::Import { body, file, .. } => self.name_handlers(&body.statements, *file),
                Stmt::HandlerDef { class_name, .. } => {
                    let name = crate::trace::heard_in(&self.files, file);
                    self.heard_in.insert(class_name.clone(), name);
                }
                _ => {}
            }
        }
    }

    /// Declares `_code_drain_inbound`. Separate from `declare_handlers`
    /// because a program can link a module that speaks first without
    /// defining any handler of its own — that program is still wrong (the
    /// pushed particle has nowhere to go), but it should fail with *that*
    /// error at runtime rather than a missing symbol at link time.
    fn declare_drain(&mut self) {
        let void_ty = self.context.void_type();
        self.drain_fn = Some(self.module.add_function(
            "_code_drain_inbound",
            void_ty.fn_type(&[], false),
            None,
        ));
    }

    fn collect_handler_decls(&mut self, stmts: &[Stmt]) -> Result<(), String> {
        for stmt in stmts {
            match stmt {
                Stmt::HandlerDef {
                    class_name,
                    fields,
                    open,
                    body,
                } => {
                    if *open {
                        self.open_handlers.insert(class_name.clone());
                    }
                    if self.handler_fns.contains_key(class_name) {
                        return Err(format!(
                            "duplicate handler for '{class_name}': only one handler per class"
                        ));
                    }
                    let void_ty = self.context.void_type();
                    let f = self.module.add_function(
                        &format!("_code_handler_{class_name}"),
                        void_ty.fn_type(&[self.i8_ptr_ty.into(), self.i8_ptr_ty.into()], false),
                        None,
                    );
                    self.handler_fns.insert(class_name.clone(), f);
                    // `(out, answer slots, field…)`, answering 1 when the
                    // answer is in the slots rather than in `out`.
                    let params: Vec<inkwell::types::BasicMetadataTypeEnum> =
                        vec![self.i8_ptr_ty.into(); fields.len() + 2];
                    let direct = self.module.add_function(
                        &format!("_code_direct_{class_name}"),
                        self.i32_ty.fn_type(&params, false),
                        None,
                    );
                    direct.set_linkage(inkwell::module::Linkage::Internal);
                    // Not in a page: a copy in every caller costs a module a
                    // third of its size.
                    if !self.wasm && small_leaf(body) {
                        let kind =
                            inkwell::attributes::Attribute::get_named_enum_kind_id("alwaysinline");
                        direct.add_attribute(
                            inkwell::attributes::AttributeLoc::Function,
                            self.context.create_enum_attribute(kind, 0),
                        );
                    }
                    if !crate::ast::always_answers(body) {
                        self.silent.insert(class_name.clone());
                    }
                    if let Some(shape) = answer_shape(body) {
                        self.answer_shapes.insert(class_name.clone(), shape);
                    }
                    self.direct_fns.insert(
                        class_name.clone(),
                        (direct, fields.iter().map(|f| f.field.clone()).collect()),
                    );
                }
                Stmt::Import { body, .. } => self.collect_handler_decls(body)?,
                _ => {}
            }
        }
        Ok(())
    }

    /// Fills in one handler's body.
    ///
    /// The body is generated where its definition appears, so the top-level
    /// scope it closes over holds exactly the bindings declared before it —
    /// the same names `verify_stmts` checked it against. Its enclosing scope
    /// is the top level and nothing else: the scope stack is swapped for one
    /// holding only the outermost frame, mirroring what
    /// `interpreter::dispatch_handler` does by draining its own.
    fn gen_handler(
        &mut self,
        class_name: &str,
        fields: &[Field],
        body: &Body,
    ) -> Result<(), String> {
        let wrapper = self.handler_fns[class_name];
        let function = self.direct_fns[class_name].0;
        let entry = self.context.append_basic_block(function, "entry");
        let start = self.context.append_basic_block(function, "start");
        let exit = self.context.append_basic_block(function, "exit");

        let alloca_builder = self.context.create_builder();
        alloca_builder.position_at_end(entry);

        let out = function.get_nth_param(0).unwrap().into_pointer_value();
        let answer_slots = function.get_nth_param(1).unwrap().into_pointer_value();
        let answer_flag = alloca_builder
            .build_alloca(self.i32_ty, "answered")
            .map_err(|e| e.to_string())?;
        alloca_builder
            .build_store(answer_flag, self.i32_ty.const_zero())
            .map_err(|e| e.to_string())?;
        let shape = self.answer_shapes.get(class_name).cloned();
        let handled = crate::links::written(class_name);
        let saved_handler = self.current_handler.replace(handled.to_string());

        // Everything but `main`'s builder position, scope stack, loop stack
        // and slot list steps aside for the duration.
        let saved_block = self.builder.get_insert_block();
        // A handler body is a different LLVM function, and its slots are
        // allocas in it — so the list has to be swapped out too, or the
        // enclosing statement in `main` would emit clears naming memory that
        // belongs to another frame.
        let saved_temps = std::mem::take(&mut self.temps);
        let saved_pool = std::mem::take(&mut self.temp_pool);
        let saved_env = std::mem::replace(&mut self.env, vec![HashMap::new()]);
        self.env.insert(0, saved_env[0].clone());
        self.env.truncate(2);
        let saved_loops = std::mem::take(&mut self.loop_blocks);
        let handler_names = self
            .kinds
            .handlers
            .get(class_name)
            .cloned()
            .unwrap_or_default();
        let saved_names = std::mem::replace(&mut self.scalar_names, handler_names);
        let saved_frame = self.handler_frame.replace(HandlerFrame {
            out,
            answer: shape.as_ref().map(|_| (answer_slots, answer_flag)),
            exit,
            slots: Vec::new(),
            alloca_builder,
            unwind: std::cell::Cell::new(None),
            last: None,
        });

        self.builder.position_at_end(start);

        // Depth guard, the one rule recursion has (a handler may
        // call itself). Whatever names the handler — a literal particle, one
        // in a variable, a linked module asking its base back — a handler
        // that keeps re-entering itself is caught by the count: past
        // `MOST_LIVE` live invocations the emit answers an Exception. Same
        // number and same answer as the interpreter's `run_handler`.
        let active =
            self.module
                .add_global(self.i32_ty, None, &format!("_code_active_{class_name}"));
        active.set_initializer(&self.i32_ty.const_zero());
        let active = active.as_pointer_value();
        let reenter = self.context.append_basic_block(function, "toodeep");
        let enter = self.context.append_basic_block(function, "enter");
        // In a page the stack is a fixed 1 MiB of linear memory, below the
        // data (`--stack-first`). A chain of handlers deep enough to use it
        // up used to end in a `memset` trap that said nothing about depth.
        // So a wasm handler looks first: with less than
        // `WASM_STACK_MARGIN` left above `__stack_low`, it answers an
        // Exception naming the stack, the way the depth bound answers —
        // leaving the margin for the runtime calls a handler makes.
        if self.wasm {
            let roomy = self.context.append_basic_block(function, "stackroom");
            let exhausted = self.context.append_basic_block(function, "stackgone");
            // Where this frame is: the address of a byte of its own. Not
            // `llvm.stacksave`: in a handler with no frame of its own, wasm
            // lowered that to a frame-pointer local nobody had set, which
            // read 0 and stopped every call made from a page callback.
            // An address taken makes a frame, and is
            // always inside the stack.
            let here = self
                .entry_builder()
                .build_alloca(self.i8_ty, "stack_here")
                .map_err(|e| e.to_string())?;
            let low = match self.module.get_global("__stack_low") {
                Some(low) => low,
                None => {
                    let low = self.module.add_global(self.i8_ty, None, "__stack_low");
                    low.set_linkage(inkwell::module::Linkage::External);
                    low
                }
            };
            let int_ty = self.context.i32_type();
            let here = self
                .builder
                .build_ptr_to_int(here, int_ty, "stack_at")
                .map_err(|e| e.to_string())?;
            let low = self
                .builder
                .build_ptr_to_int(low.as_pointer_value(), int_ty, "stack_low")
                .map_err(|e| e.to_string())?;
            let floor = self
                .builder
                .build_int_add(
                    low,
                    int_ty.const_int(WASM_STACK_MARGIN, false),
                    "stack_floor",
                )
                .map_err(|e| e.to_string())?;
            let short = self
                .builder
                .build_int_compare(IntPredicate::ULT, here, floor, "stack_short")
                .map_err(|e| e.to_string())?;
            self.builder
                .build_conditional_branch(short, exhausted, roomy)
                .map_err(|e| e.to_string())?;
            self.builder.position_at_end(exhausted);
            let msg = self.global_str(
                &format!(
                    "handler '{handled}' found the stack nearly used up — too deep a chain \
                     of handler calls for a page's {} KiB stack",
                    WASM_STACK_BYTES / 1024
                ),
                "stackgone",
            )?;
            let source = self.global_str("runtime", "excsource")?;
            self.builder
                .build_call(
                    self.fn_make_exception,
                    &[
                        out.into(),
                        source.into(),
                        msg.into(),
                        self.i8_ptr_ty.const_null().into(),
                    ],
                    "",
                )
                .map_err(|e| e.to_string())?;
            self.builder
                .build_return(Some(&self.i32_ty.const_zero()))
                .map_err(|e| e.to_string())?;
            self.builder.position_at_end(roomy);
        }
        let running = self
            .builder
            .build_load(self.i32_ty, active, "running")
            .map_err(|e| e.to_string())?
            .into_int_value();
        let is_running = self
            .builder
            .build_int_compare(
                IntPredicate::UGE,
                running,
                self.i32_ty.const_int(MOST_LIVE as u64, false),
                "toodeep",
            )
            .map_err(|e| e.to_string())?;
        self.builder
            .build_conditional_branch(is_running, reenter, enter)
            .map_err(|e| e.to_string())?;

        // Re-entry is the *emit's* failure, so this invocation answers with an
        // Exception and returns — the frame that tried to re-enter gets it
        // back and decides what to do (before that this
        // called `code_runtime_error` and ended the program).
        //
        // It returns straight out rather than branching to `exit`, and that is
        // the point: `exit` clears the re-entry guard, which belongs to the
        // invocation *already running* further down the stack. Nothing else
        // needs unwinding — this invocation's slots are still the zeroed
        // allocas the entry block left, and releasing a zeroed slot is a
        // no-op. `interpreter.rs`'s `dispatch_handler` mirrors this exactly.
        self.builder.position_at_end(reenter);
        let msg = self.global_str(
            &format!(
                "handler '{handled}' is already running {MOST_LIVE} times — a handler that \
                 keeps re-entering itself is a loop"
            ),
            "toodeep",
        )?;
        self.builder
            .build_call(self.fn_refuse_handler, &[out.into(), msg.into()], "")
            .map_err(|e| e.to_string())?;
        self.builder
            .build_return(Some(&self.i32_ty.const_zero()))
            .map_err(|e| e.to_string())?;

        self.builder.position_at_end(enter);
        if self.tracing {
            self.trace_call("code_trace_enter", &[], false)?;
        }
        // A count: several invocations of this handler may be live at
        // once, and each exit leaves the ones still running guarded.
        let entered = self
            .builder
            .build_int_add(running, self.i32_ty.const_int(1, false), "entered")
            .map_err(|e| e.to_string())?;
        self.builder
            .build_store(active, entered)
            .map_err(|e| e.to_string())?;

        let result = (|| -> Result<(), String> {
            // The result starts as null: a body that never returns yields
            // null, which is not an error — plenty of handlers exist for
            // their effect rather than their answer.
            self.store_null(out)?;

            // Each field arrives in a slot of its own that the handler now
            // owns — null for one the particle did not have, the answer
            // `.field` gives. It is the field's variable, and the exit clears
            // it like any other slot: nothing copied in, nothing left behind.
            for (i, entry) in fields.iter().enumerate() {
                let slot = function
                    .get_nth_param(i as u32 + 2)
                    .expect("one parameter per field")
                    .into_pointer_value();
                self.record_slot(slot, 1);
                // A number or a boolean by its label, which it was held to on
                // the way in, lives in a register like any other (`kinds.rs`).
                let slot = match self.scalar_names.get(&entry.name).copied() {
                    Some(kind) => {
                        let plain: inkwell::values::BasicValueEnum = match kind {
                            crate::kinds::Kind::Number => self.load_number(slot)?.into(),
                            crate::kinds::Kind::Boolean => self.load_flag(slot)?.into(),
                        };
                        let own = self.alloc_scalar(kind)?;
                        self.builder
                            .build_store(own, plain)
                            .map_err(|e| e.to_string())?;
                        own
                    }
                    None => slot,
                };
                self.bind(&entry.name, slot);
            }

            if let Some(Stmt::OnFailure { .. }) = body.last() {
                let given = body.iter().flat_map(crate::entry::names_given);
                let own = |name: &&str| fields.iter().all(|field| field.name != *name);
                let names = given.filter(own).map(str::to_string).collect();
                let failure = self.alloc_slot("failure")?;
                let start = self.context.append_basic_block(function, "failed");
                let frame = self.handler_frame.as_mut().expect("in a handler");
                frame.last = Some(LastPart {
                    start,
                    failure,
                    names,
                });
            }
            self.gen_body(body)
        })();

        // Falling off the end of the body is the no-`return` case.
        if result.is_ok() && self.builder.get_insert_block().is_some() {
            self.builder
                .build_unconditional_branch(exit)
                .map_err(|e| e.to_string())?;
        }

        // Release this invocation's slots, then return. Whatever `out` holds
        // has its own reference (every write to it goes through a
        // constructor or `code_copy`), so releasing the locals can't take it.
        self.builder.position_at_end(exit);
        if self.tracing {
            self.trace_call("code_trace_leave", &[], false)?;
        }
        let still = self
            .builder
            .build_load(self.i32_ty, active, "still")
            .map_err(|e| e.to_string())?
            .into_int_value();
        let left = self
            .builder
            .build_int_sub(still, self.i32_ty.const_int(1, false), "left")
            .map_err(|e| e.to_string())?;
        self.builder
            .build_store(active, left)
            .map_err(|e| e.to_string())?;
        let frame = self
            .handler_frame
            .take()
            .expect("frame was installed just above");
        // Cleared, not only released: the argument slots belong to the
        // caller's frame, which looks at them again after the call.
        for (buf, count) in &frame.slots {
            for i in 0..*count {
                let slot = self.slot_at(*buf, i, "hcleanup")?;
                // A page's module calls instead: the check in line at every
                // slot of every handler costs it 3% in size.
                if self.wasm {
                    self.builder
                        .build_call(self.fn_clear, &[slot.into()], "")
                        .map_err(|e| e.to_string())?;
                } else {
                    self.release_if_heap(slot, true)?;
                }
            }
        }
        let answered = self
            .builder
            .build_load(self.i32_ty, answer_flag, "answered")
            .map_err(|e| e.to_string())?;
        self.builder
            .build_return(Some(&answered))
            .map_err(|e| e.to_string())?;

        frame
            .alloca_builder
            .build_unconditional_branch(start)
            .map_err(|e| e.to_string())?;

        // The wrapper every dynamic caller reaches: the fields read out of
        // the particle where they are (`code_field_ref`, null when absent)
        // and handed to the direct entry, which copies them.
        if result.is_ok() {
            let particle = wrapper.get_nth_param(1).unwrap().into_pointer_value();
            let wrapper_out = wrapper.get_nth_param(0).unwrap().into_pointer_value();
            let body = self.context.append_basic_block(wrapper, "entry");
            self.builder.position_at_end(body);
            // Room for the answer's fields, and slot 0 for its class.
            let answer_buf = match &shape {
                Some((_, keys)) => {
                    let bytes = VALUE_SIZE * (keys.len() as u64 + 1);
                    let buf = self
                        .builder
                        .build_array_alloca(
                            self.i8_ty,
                            self.i64_ty.const_int(bytes, false),
                            "answer",
                        )
                        .map_err(|e| e.to_string())?;
                    self.builder
                        .build_memset(
                            buf,
                            VALUE_ALIGN,
                            self.i8_ty.const_zero(),
                            self.i64_ty.const_int(bytes, false),
                        )
                        .map_err(|e| e.to_string())?;
                    Some(buf)
                }
                None => None,
            };
            let answer_arg = match answer_buf {
                Some(buf) => self.slot_at(buf, 1, "answerslots")?,
                None => self.i8_ptr_ty.const_null(),
            };
            let mut args: Vec<inkwell::values::BasicMetadataValueEnum> =
                vec![wrapper_out.into(), answer_arg.into()];
            // The handler owns the slots it is handed, so the wrapper hands
            // it copies of the particle's fields, not the fields themselves.
            let field_bytes = VALUE_SIZE * (fields.len() as u64).max(1);
            let field_buf = self
                .builder
                .build_array_alloca(
                    self.i8_ty,
                    self.i64_ty.const_int(field_bytes, false),
                    "fields",
                )
                .map_err(|e| e.to_string())?;
            self.builder
                .build_memset(
                    field_buf,
                    VALUE_ALIGN,
                    self.i8_ty.const_zero(),
                    self.i64_ty.const_int(field_bytes, false),
                )
                .map_err(|e| e.to_string())?;
            for (at, entry) in fields.iter().enumerate() {
                let name = self.global_str(&entry.field, "fieldname")?;
                let hash = self
                    .context
                    .i32_type()
                    .const_int(u64::from(key_hash(&entry.field)), false);
                let guess = self.module.add_global(self.i64_ty, None, "fieldguess");
                guess.set_initializer(&self.i64_ty.const_zero());
                guess.set_linkage(inkwell::module::Linkage::Private);
                let found = self
                    .builder
                    .build_call(
                        self.fn_field_ref,
                        &[
                            particle.into(),
                            name.into(),
                            hash.into(),
                            guess.as_pointer_value().into(),
                        ],
                        "fieldref",
                    )
                    .map_err(|e| e.to_string())?
                    .try_as_basic_value()
                    .left()
                    .expect("code_field_ref returns a pointer")
                    .into_pointer_value();
                let own = self.slot_at(field_buf, at as u64, "field")?;
                self.copy_value(own, found)?;
                args.push(own.into());
            }
            let asked = self.entries.asked.get(class_name).cloned();
            let given: Vec<(PointerValue<'a>, Label, String)> = asked
                .unwrap_or_default()
                .into_iter()
                .map(|(at, label)| {
                    let slot = self.slot_at(field_buf, at as u64, "field")?;
                    Ok((slot, label, fields[at].field.clone()))
                })
                .collect::<Result<_, String>>()?;
            let more = match self.open_handlers.contains(class_name) {
                true => More::None,
                false => More::Look(particle, fields),
            };
            let answered =
                self.call_taken(class_name, function, &args, wrapper_out, &given, more)?;
            // Whatever the handler did not take (it returned before taking
            // its fields, when it found itself too deep).
            for at in 0..fields.len() as u64 {
                let own = self.slot_at(field_buf, at, "field")?;
                self.release_if_heap(own, true)?;
            }
            if let (Some(buf), Some((class, keys))) = (answer_buf, &shape) {
                self.answer_object_if(answered, wrapper_out, class, keys, buf)?;
            }
            self.builder.build_return(None).map_err(|e| e.to_string())?;
        }

        self.current_handler = saved_handler;
        self.handler_frame = saved_frame;
        self.scalar_names = saved_names;
        self.env = saved_env;
        self.temps = saved_temps;
        self.temp_pool = saved_pool;
        self.loop_blocks = saved_loops;
        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        result
    }

    /// Calls a handler's direct entry once each of `given` — what is given
    /// for a labelled field, the label, the field — is found to be in its
    /// label. When one is not, `out` holds the Exception that says so, the
    /// handler does not run, and the answer is the 0 of "whole, in `out`".
    /// The same goes for a field it does not name (`more`), looked for last.
    fn call_taken(
        &mut self,
        class: &str,
        function: FunctionValue<'a>,
        args: &[inkwell::values::BasicMetadataValueEnum<'a>],
        out: PointerValue<'a>,
        given: &[(PointerValue<'a>, Label, String)],
        more: More<'a, '_>,
    ) -> Result<IntValue<'a>, String> {
        let here = self.builder.get_insert_block().expect("in a block");
        let within = here.get_parent().expect("a block is in a function");
        let done = self.context.append_basic_block(within, "handled");
        let mut refused = Vec::new();
        for (slot, label, field) in given {
            let look = self.context.append_basic_block(within, "look");
            let taken = self.context.append_basic_block(within, "taken");
            // One of the six types is a look at the tag.
            match crate::entry::Entries::kinds(label, &self.types) {
                Some(kinds) => {
                    let mut is = self.context.bool_type().const_zero();
                    for kind in kinds {
                        let has = self.has_tag(*slot, kind.tag())?;
                        is = self
                            .builder
                            .build_or(is, has, "istaken")
                            .map_err(|e| e.to_string())?;
                    }
                    self.builder
                        .build_conditional_branch(is, taken, look)
                        .map_err(|e| e.to_string())?;
                }
                None => {
                    self.builder
                        .build_unconditional_branch(look)
                        .map_err(|e| e.to_string())?;
                }
            }
            self.builder.position_at_end(look);
            let node = self.type_node(label);
            let asks = self.global_str(
                &crate::entry::asks(&crate::entry::taker(None, class), field, label),
                "asks",
            )?;
            let takes = self
                .builder
                .build_call(
                    self.fn_handler_takes,
                    &[out.into(), (*slot).into(), node.into(), asks.into()],
                    "takes",
                )
                .map_err(|e| e.to_string())?
                .try_as_basic_value()
                .left()
                .expect("code_handler_takes returns i32")
                .into_int_value();
            let takes = self
                .builder
                .build_int_compare(IntPredicate::NE, takes, self.i32_ty.const_zero(), "takes")
                .map_err(|e| e.to_string())?;
            self.builder
                .build_conditional_branch(takes, taken, done)
                .map_err(|e| e.to_string())?;
            refused.push(look);
            self.builder.position_at_end(taken);
        }
        if let More::Look(particle, fields) = &more {
            let any = || Label::Named("Any".to_string());
            let names = fields.iter().map(|field| (field.field.clone(), any()));
            let node = self.type_node(&Label::Fields(names.collect()));
            let handler = self.global_str(class, "handlername")?;
            let names = self
                .builder
                .build_call(
                    self.fn_handler_names,
                    &[out.into(), (*particle).into(), node.into(), handler.into()],
                    "names",
                )
                .map_err(|e| e.to_string())?
                .try_as_basic_value()
                .left()
                .expect("code_handler_names returns i32")
                .into_int_value();
            let names = self
                .builder
                .build_int_compare(IntPredicate::NE, names, self.i32_ty.const_zero(), "names")
                .map_err(|e| e.to_string())?;
            let taken = self.context.append_basic_block(within, "taken");
            refused.push(self.builder.get_insert_block().expect("in a block"));
            self.builder
                .build_conditional_branch(names, taken, done)
                .map_err(|e| e.to_string())?;
            self.builder.position_at_end(taken);
        }
        let answered = if let More::Known(field) = more {
            let message = self.global_str(
                &crate::entry::takes_no(&crate::entry::taker(None, class), field),
                "takesno",
            )?;
            self.builder
                .build_call(self.fn_refuse_handler, &[out.into(), message.into()], "")
                .map_err(|e| e.to_string())?;
            self.i32_ty.const_zero()
        } else {
            self.builder
                .build_call(function, args, "")
                .map_err(|e| e.to_string())?
                .try_as_basic_value()
                .left()
                .expect("a direct entry answers i32")
                .into_int_value()
        };
        let from = self.builder.get_insert_block().expect("in a block");
        self.builder
            .build_unconditional_branch(done)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(done);
        let phi = self
            .builder
            .build_phi(self.i32_ty, "answered")
            .map_err(|e| e.to_string())?;
        phi.add_incoming(&[(&answered, from)]);
        for block in refused {
            phi.add_incoming(&[(&self.i32_ty.const_zero(), block)]);
        }
        Ok(phi.as_basic_value().into_int_value())
    }

    /// `return <particle>` — check, store, and branch to the frame's exit.
    fn gen_return(&mut self, value: &Expr) -> Result<(), String> {
        let answer = self.handler_frame.as_ref().and_then(|f| f.answer);
        if let (Some((slots, flag)), Expr::Object(fields)) = (answer, value) {
            // The handler's answer shape: each field into the caller's slot,
            // in the order written, and no object (see `answer_shapes`).
            for (at, (_, value)) in fields.iter().skip(1).enumerate() {
                let dest = self.slot_at(slots, at as u64, "answerfield")?;
                self.hand_value(dest, value)?;
            }
            self.builder
                .build_store(flag, self.i32_ty.const_int(1, false))
                .map_err(|e| e.to_string())?;
            let exit = self.handler_frame.as_ref().expect("in a handler").exit;
            self.builder
                .build_unconditional_branch(exit)
                .map_err(|e| e.to_string())?;
            let function = self.current_function();
            let dead = self.context.append_basic_block(function, "after_return");
            self.builder.position_at_end(dead);
            return Ok(());
        }
        let value_ptr = self.gen_expr(value)?;
        self.builder
            .build_call(self.fn_check_particle, &[value_ptr.into()], "")
            .map_err(|e| e.to_string())?;
        self.check_failed()?;
        let frame = self
            .handler_frame
            .as_ref()
            .expect("the parser rejects 'return' outside a handler body");
        let (out, exit) = (frame.out, frame.exit);
        self.builder
            .build_call(self.fn_copy, &[out.into(), value_ptr.into()], "")
            .map_err(|e| e.to_string())?;
        self.builder
            .build_unconditional_branch(exit)
            .map_err(|e| e.to_string())?;
        // Anything written after a `return` is unreachable but still has to
        // land somewhere LLVM accepts — the same shape `gen_break` uses.
        let function = self.current_function();
        let dead = self.context.append_basic_block(function, "after_return");
        self.builder.position_at_end(dead);
        Ok(())
    }

    /// A call to `_code_drain_inbound`, emitted after every top-level
    /// statement so the compiled program hands off queued particles at
    /// exactly the points the interpreter does (see
    /// `interpreter::drain_inbound`).
    fn gen_drain_call(&mut self) -> Result<(), String> {
        let Some(drain) = self.drain_fn else {
            return Ok(());
        };
        // Nothing to drain from, so don't pay a call per statement — unless
        // this program can open modules while it runs, in which case what
        // there is to drain is not knowable from here. A guest is a library:
        // it has queues and no loop of its own, so this program's drain is
        // the only thing that will ever empty them.
        if self.native_links.is_empty() && !self.links_at_runtime && !self.emits {
            return Ok(());
        }
        self.builder
            .build_call(drain, &[], "")
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Defines `_code_drain_inbound`: poll every linked module in turn,
    /// dispatching each queued particle to the program's own handlers, and
    /// keep going until a full pass finds nothing — so a handler that causes
    /// further pushes has them picked up before the function returns.
    ///
    /// Generated last, once every module's handle global exists. The globals
    /// are what make this possible at all: a handle used to be an SSA value
    /// in `main`, which a separate function could not see.
    /// Emits, at the end of `main`, the loop that keeps the program up while
    /// any linked module is still expecting to speak:
    ///
    /// ```text
    /// head:  %serving = code_native_serving(h1) | code_native_serving(h2) | …
    ///        br %serving, body, done
    /// body:  code_host_park()          ; sleeps until a push, or a re-check
    ///        _code_drain_inbound()     ; hands everything queued to handlers
    ///        br head
    /// done:  …cleanup…
    /// ```
    ///
    /// This is why an application writes no keep-alive loop of its own, and
    /// the same shape `interpreter::keep_alive` runs — the two output modes
    /// have to idle, and stop, identically.
    ///
    /// It could not be a plain join on the module's thread: a pushed particle
    /// is dispatched to the program's *own* handlers, which run on this
    /// thread, between statements. A thread blocked in `join` is not between
    /// statements, and every request would time out one frame below the
    /// handler that should have answered it.
    ///
    /// Nothing is emitted when the program links no native module — a plain
    /// script compiles exactly as it did. Only `.so` handles are asked:
    /// a `.a`'s exports are called by their prefixed names from generated
    /// code, so a static module holding the program open would need its own
    /// call emitted here, and none does yet.
    fn gen_keep_alive(&mut self) -> Result<(), String> {
        let Some(drain) = self.drain_fn else {
            return Ok(());
        };
        let handles: Vec<PointerValue<'a>> = self
            .native_links
            .values()
            .filter_map(|link| match link {
                NativeLink::Dynamic(slot) => Some(*slot),
                NativeLink::Static { .. } => None,
            })
            .collect();
        // A linked-in module that serves is asked directly (a
        // static timer let the program end before its delay fired).
        let static_serving: Vec<FunctionValue<'a>> = self
            .native_links
            .values()
            .filter_map(|link| match link {
                NativeLink::Static { serving, .. } => *serving,
                NativeLink::Dynamic(_) => None,
            })
            .collect();
        // Empty *and* unable to open anything later means there is nothing
        // that could ever hold this program open — skip the loop entirely.
        // A program that links while running cannot say that from here.
        if handles.is_empty() && static_serving.is_empty() && !self.links_at_runtime {
            return Ok(());
        }

        let Some(current) = self.builder.get_insert_block() else {
            return Ok(());
        };
        let function = current
            .get_parent()
            .ok_or_else(|| "keep-alive emitted outside a function".to_string())?;
        let head = self.context.append_basic_block(function, "keepalive_head");
        let body = self.context.append_basic_block(function, "keepalive_body");
        let done = self.context.append_basic_block(function, "keepalive_done");

        self.builder
            .build_unconditional_branch(head)
            .map_err(|e| e.to_string())?;

        self.builder.position_at_end(head);
        let zero = self.i32_ty.const_zero();
        let mut serving = self.context.bool_type().const_zero();
        if self.links_at_runtime {
            // Asked every time round rather than once: what this program has
            // open changes while it runs.
            let answer = self
                .builder
                .build_call(self.fn_runtime_any_serving, &[], "runtime_serving")
                .map_err(|e| e.to_string())?
                .try_as_basic_value()
                .left()
                .ok_or_else(|| "code_runtime_any_serving returned nothing".to_string())?
                .into_int_value();
            serving = self
                .builder
                .build_int_compare(
                    inkwell::IntPredicate::NE,
                    answer,
                    zero,
                    "runtime_is_serving",
                )
                .map_err(|e| e.to_string())?;
        }
        for slot in handles {
            let handle = self
                .builder
                .build_load(self.i8_ptr_ty, slot, "native_handle")
                .map_err(|e| e.to_string())?
                .into_pointer_value();
            let answer = self
                .builder
                .build_call(self.fn_native_serving, &[handle.into()], "serving")
                .map_err(|e| e.to_string())?
                .try_as_basic_value()
                .left()
                .ok_or_else(|| "code_native_serving returned nothing".to_string())?
                .into_int_value();
            let is_serving = self
                .builder
                .build_int_compare(inkwell::IntPredicate::NE, answer, zero, "is_serving")
                .map_err(|e| e.to_string())?;
            serving = self
                .builder
                .build_or(serving, is_serving, "any_serving")
                .map_err(|e| e.to_string())?;
        }
        for serving_fn in static_serving {
            let answer = self
                .builder
                .build_call(serving_fn, &[], "static_serving")
                .map_err(|e| e.to_string())?
                .try_as_basic_value()
                .left()
                .ok_or_else(|| "<prefix>_code_module_serving returned nothing".to_string())?
                .into_int_value();
            let is_serving = self
                .builder
                .build_int_compare(inkwell::IntPredicate::NE, answer, zero, "static_is_serving")
                .map_err(|e| e.to_string())?;
            serving = self
                .builder
                .build_or(serving, is_serving, "any_serving")
                .map_err(|e| e.to_string())?;
        }
        self.builder
            .build_conditional_branch(serving, body, done)
            .map_err(|e| e.to_string())?;

        self.builder.position_at_end(body);
        self.builder
            .build_call(self.fn_host_park, &[], "")
            .map_err(|e| e.to_string())?;
        self.builder
            .build_call(drain, &[], "")
            .map_err(|e| e.to_string())?;
        self.builder
            .build_unconditional_branch(head)
            .map_err(|e| e.to_string())?;

        self.builder.position_at_end(done);
        Ok(())
    }

    fn gen_drain_body(&mut self) -> Result<(), String> {
        let Some(drain) = self.drain_fn else {
            return Ok(());
        };
        // The handle to poll, and how this module hears the answer. Kept
        // together because the answer has to go back to the module that
        // asked, and a pooled list of particles no longer says which that was.
        let handles: Vec<(String, PointerValue<'a>, Option<StaticReply<'a>>)> = self
            .native_links
            .iter()
            .filter_map(|(alias, link)| match link {
                // A `.so` replies through the runtime, which holds the
                // dlsym'd pointer; `None` here means "use `code_native_reply`
                // with this handle", which is a no-op for a module that
                // exports none.
                NativeLink::Dynamic(slot) => Some((alias.clone(), *slot, None)),
                // A `.a` is here too, when it stopped being
                // a `.so`-only story: it has no handle to *call* through, but
                // `code_static_open` gave it one to queue into, and from this
                // function's point of view the two are the same pointer. Its
                // reply, like its dispatch, is a direct call.
                NativeLink::Static { inbound, reply, .. } => {
                    inbound.map(|slot| (alias.clone(), slot, *reply))
                }
            })
            .collect();

        let entry = self.context.append_basic_block(drain, "entry");
        let saved_block = self.builder.get_insert_block();
        self.builder.position_at_end(entry);
        let round = self.context.append_basic_block(drain, "round");
        self.builder
            .build_unconditional_branch(round)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(round);

        // Guests first, and before the early return below: a host may hold
        // applications while linking no speaking module of its own, and
        // its guests' queues still have to be emptied. This is where the one
        // park/drain loop reaches them — no polling anywhere.
        self.builder
            .build_call(self.fn_runtime_drain_guests, &[], "")
            .map_err(|e| e.to_string())?;

        // And modules this program linked while running, which are not in
        // the list below because they were not knowable when it was built. A
        // door chosen at runtime pushes into a queue only this reaches.
        let mut heard = self
            .builder
            .build_call(self.fn_runtime_drain_speakers, &[], "heard")
            .map_err(|e| e.to_string())?
            .try_as_basic_value()
            .left()
            .expect("code_runtime_drain_speakers returns i32")
            .into_int_value();
        // A library linked at the top level has its own queues to empty too.
        let mut linked: Vec<PointerValue<'a>> = Vec::new();
        linked.extend(self.native_links.values().filter_map(|link| match link {
            NativeLink::Dynamic(slot) => Some(*slot),
            NativeLink::Static { .. } => None,
        }));
        for slot in linked {
            let handle = self
                .builder
                .build_load(self.i8_ptr_ty, slot, "native_handle")
                .map_err(|e| e.to_string())?;
            self.trace_call("code_native_drain_guest", &[handle.into()], false)?;
        }

        if !handles.is_empty() {
            let polled = self.gen_drain_pass(drain, entry, handles)?;
            heard = self
                .builder
                .build_or(heard, polled, "heard")
                .map_err(|e| e.to_string())?;
        }
        // Events come after what modules said, and whatever any of it led to
        // is another round.
        let events = self
            .trace_call("code_emitted_round", &[], true)?
            .expect("code_emitted_round answers");
        let events = self
            .builder
            .build_int_truncate(events, self.i32_ty, "events")
            .map_err(|e| e.to_string())?;
        heard = self
            .builder
            .build_or(heard, events, "heard")
            .map_err(|e| e.to_string())?;
        let again = self
            .builder
            .build_int_compare(IntPredicate::NE, heard, self.i32_ty.const_zero(), "again")
            .map_err(|e| e.to_string())?;
        let quiet = self.context.append_basic_block(drain, "quiet");
        self.builder
            .build_conditional_branch(again, round, quiet)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(quiet);
        self.builder.build_return(None).map_err(|e| e.to_string())?;
        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        Ok(())
    }

    /// The part of the drain that asks each module linked at the top level
    /// for what it pushed, until none of them has more. Answers whether one
    /// had, as an `i32`.
    fn gen_drain_pass(
        &mut self,
        drain: FunctionValue<'a>,
        entry: inkwell::basic_block::BasicBlock<'a>,
        handles: Vec<(String, PointerValue<'a>, Option<StaticReply<'a>>)>,
    ) -> Result<IntValue<'a>, String> {
        // Two slots, allocated here rather than through `alloc_slot`: they
        // belong to this function, and it is neither `main` nor a handler
        // frame.
        let alloca_builder = self.context.create_builder();
        // The entry ends in a branch to the first round already.
        alloca_builder.position_before(&entry.get_terminator().expect("entry ends"));
        let bytes = self.i64_ty.const_int(VALUE_SIZE, false);
        let particle = alloca_builder
            .build_array_alloca(self.i8_ty, bytes, "inbound")
            .map_err(|e| e.to_string())?;
        let result = alloca_builder
            .build_array_alloca(self.i8_ty, bytes, "inbound_result")
            .map_err(|e| e.to_string())?;
        for slot in [particle, result] {
            slot.as_instruction()
                .expect("alloca is always an instruction")
                .set_alignment(VALUE_ALIGN)
                .map_err(|e| e.to_string())?;
            alloca_builder
                .build_memset(slot, VALUE_ALIGN, self.i8_ty.const_zero(), bytes)
                .map_err(|e| e.to_string())?;
        }
        let progress = alloca_builder
            .build_alloca(self.i32_ty, "drain_progress")
            .map_err(|e| e.to_string())?;

        self.builder
            .build_store(progress, self.i32_ty.const_zero())
            .map_err(|e| e.to_string())?;

        for (alias, handle_slot, static_reply) in handles {
            let poll = self.context.append_basic_block(drain, "poll");
            let handle_body = self.context.append_basic_block(drain, "handle");
            let next = self.context.append_basic_block(drain, "poll_next");
            self.builder
                .build_unconditional_branch(poll)
                .map_err(|e| e.to_string())?;

            self.builder.position_at_end(poll);
            let handle = self
                .builder
                .build_load(self.i8_ptr_ty, handle_slot, "handle")
                .map_err(|e| e.to_string())?
                .into_pointer_value();
            let got = self
                .builder
                .build_call(
                    self.fn_poll_inbound,
                    &[handle.into(), particle.into()],
                    "got",
                )
                .map_err(|e| e.to_string())?
                .try_as_basic_value()
                .left()
                .expect("code_poll_inbound returns i32")
                .into_int_value();
            let cond = self
                .builder
                .build_int_compare(
                    IntPredicate::NE,
                    got,
                    self.i32_ty.const_zero(),
                    "haspending",
                )
                .map_err(|e| e.to_string())?;
            self.builder
                .build_conditional_branch(cond, handle_body, next)
                .map_err(|e| e.to_string())?;

            self.builder.position_at_end(handle_body);
            self.builder
                .build_store(progress, self.i32_ty.const_int(1, false))
                .map_err(|e| e.to_string())?;
            // A pushed particle nothing handles is dropped — the polled
            // value is simply released with the rest of the pass. When the
            // program defines no handler at all there is no chain to walk,
            // so the drop needs no code beyond not calling anything.
            //
            // Null first, then dispatch over it. A zeroed slot is *not* null
            // — tag 0 is `CODE_NUMBER` (see `code_abi.h`) — so a program with
            // no handlers at all would otherwise hand every module the number
            // zero as its answer. Found by an http_server test expecting a
            // 404 and getting 200.
            self.builder
                .build_call(self.fn_null, &[result.into()], "")
                .map_err(|e| e.to_string())?;
            // A pushed particle is an interaction of its own: the root of a
            // trace, from the module that pushed it.
            let flow_id = if self.flows {
                let from = self.global_str(crate::links::written(&alias), "flow_from")?;
                self.flow_call(
                    "code_flow_begin_push",
                    &[from.into(), particle.into()],
                    true,
                )?
            } else {
                None
            };
            self.gen_for_library(result, particle, |gen| {
                if let Some(dispatch) = gen.hears_all().or(gen.dispatch_fn) {
                    gen.builder
                        .build_call(dispatch, &[result.into(), particle.into()], "")
                        .map_err(|e| e.to_string())?;
                }
                Ok(())
            })?;
            if let Some(id) = flow_id {
                self.flow_call("code_flow_finish", &[id.into(), result.into()], false)?;
            }
            // Whether the module was waiting for the answer.
            let heard: inkwell::values::IntValue = match static_reply {
                Some(StaticReply::Numbered(reply)) => {
                    let to = self
                        .builder
                        .build_call(self.fn_inbound_answering, &[handle.into()], "to")
                        .map_err(|e| e.to_string())?
                        .try_as_basic_value()
                        .left()
                        .expect("code_inbound_answering returns i64")
                        .into_int_value();
                    self.builder
                        .build_call(reply, &[to.into(), particle.into(), result.into()], "")
                        .map_err(|e| e.to_string())?;
                    let asked = self
                        .builder
                        .build_int_compare(IntPredicate::NE, to, self.i64_ty.const_zero(), "asked")
                        .map_err(|e| e.to_string())?;
                    self.builder
                        .build_int_z_extend(asked, self.i32_ty, "heard")
                        .map_err(|e| e.to_string())?
                }
                Some(StaticReply::Plain(reply)) => {
                    self.builder
                        .build_call(reply, &[particle.into(), result.into()], "")
                        .map_err(|e| e.to_string())?;
                    self.i32_ty.const_int(1, false)
                }
                None => self
                    .builder
                    .build_call(
                        self.fn_native_reply,
                        &[handle.into(), particle.into(), result.into()],
                        "heard",
                    )
                    .map_err(|e| e.to_string())?
                    .try_as_basic_value()
                    .left()
                    .expect("code_native_reply returns i32")
                    .into_int_value(),
            };
            self.builder
                .build_call(
                    self.fn_nobody_took,
                    &[particle.into(), result.into(), heard.into()],
                    "",
                )
                .map_err(|e| e.to_string())?;
            // Straight back to the same module: one poll per pass would
            // reorder a burst across modules.
            self.builder
                .build_unconditional_branch(poll)
                .map_err(|e| e.to_string())?;

            self.builder.position_at_end(next);
        }

        let progress = self
            .builder
            .build_load(self.i32_ty, progress, "made_progress")
            .map_err(|e| e.to_string())?
            .into_int_value();
        for slot in [particle, result] {
            self.builder
                .build_call(self.fn_release, &[slot.into()], "")
                .map_err(|e| e.to_string())?;
            self.builder
                .build_memset(slot, VALUE_ALIGN, self.i8_ty.const_zero(), bytes)
                .map_err(|e| e.to_string())?;
        }
        Ok(progress)
    }

    /// `emit <particle> [to <target>]`: checked as a `send`'s particle is, and
    /// queued with the number of who it is for (`Heard`).
    fn gen_event(&mut self, particle: &Expr, target: Option<&EmitTarget>) -> Result<(), String> {
        let class = crate::entry::class_sent(particle).map(str::to_string);
        let sent = self.gen_expr(particle)?;
        self.builder
            .build_call(self.fn_check_emittable, &[sent.into()], "")
            .map_err(|e| e.to_string())?;
        self.check_failed()?;
        let mut address = self.i8_ptr_ty.const_null();
        let to = match target {
            None => Heard::Everyone(class),
            Some(to @ EmitTarget::File(own)) => {
                let heard = match &own.handler {
                    Some(handler) => Heard::Handler(handler.clone(), to.traced()),
                    None => Heard::File(own.file, to.traced()),
                };
                match self.given_for(to) {
                    Some(its) => Heard::Given(its, Box::new(heard)),
                    None => heard,
                }
            }
            Some(EmitTarget::This) => unreachable!("links.rs settled it"),
            // For who links this library. Nobody who links this file takes it.
            Some(EmitTarget::Base) if self.library => {
                let slot = self.base_slot();
                self.runtime_call("code_emit_to_base", &[slot.into(), sent.into()], None)?;
                return Ok(());
            }
            Some(EmitTarget::Base) => return Ok(()),
            Some(EmitTarget::Core) => Heard::Core,
            Some(EmitTarget::Module(alias)) if self.native_link(alias).is_some() => {
                Heard::Module(alias.clone(), Some(self.file))
            }
            Some(EmitTarget::Module(alias)) => {
                address = self
                    .lookup(alias)
                    .expect("verify_defined checked this name is a linked alias or bound");
                Heard::At(self.file)
            }
        };
        let who = self.heard_as(to);
        let hear = self.hear_fn();
        let hear = hear.as_global_value().as_pointer_value();
        let who = self.i64_ty.const_int(who, false);
        let given = [hear.into(), who.into(), sent.into(), address.into()];
        self.trace_call("code_emitted_put", &given, false)?;
        self.check_failed()
    }

    fn base_slot(&mut self) -> PointerValue<'a> {
        *self.base_slot.get_or_insert_with(|| {
            let ty = self.i8_ptr_ty.array_type(2);
            let slot = self.module.add_global(ty, None, "_code_base_hears");
            slot.set_initializer(&ty.const_zero());
            slot.set_linkage(Linkage::Internal);
            slot.as_pointer_value()
        })
    }

    fn hear_fn(&mut self) -> FunctionValue<'a> {
        if let Some(hear) = self.hear_fn {
            return hear;
        }
        let ptr = self.i8_ptr_ty;
        let ty = self.context.void_type();
        let ty = ty.fn_type(&[self.i64_ty.into(), ptr.into(), ptr.into()], false);
        let hear = self.module.add_function("_code_hear", ty, None);
        self.hear_fn = Some(hear);
        hear
    }

    /// Defines `_code_hear(who, particle, address)`: gives an event to whoever
    /// it is for (`Heard`). Must match `interpreter.rs`'s `hear`.
    fn gen_hear_body(&mut self) -> Result<(), String> {
        let Some(hear) = self.hear_fn else {
            return Ok(());
        };
        let saved_block = self.builder.get_insert_block();
        let entry = self.context.append_basic_block(hear, "entry");
        self.builder.position_at_end(entry);
        let who = hear.get_nth_param(0).expect("who").into_int_value();
        let particle = hear
            .get_nth_param(1)
            .expect("particle")
            .into_pointer_value();
        let address = hear.get_nth_param(2).expect("address").into_pointer_value();
        let bytes = self.i64_ty.const_int(VALUE_SIZE, false);
        let answer = self
            .builder
            .build_array_alloca(self.i8_ty, bytes, "heard_answer")
            .map_err(|e| e.to_string())?;
        answer
            .as_instruction()
            .expect("alloca is always an instruction")
            .set_alignment(VALUE_ALIGN)
            .map_err(|e| e.to_string())?;
        self.builder
            .build_memset(answer, VALUE_ALIGN, self.i8_ty.const_zero(), bytes)
            .map_err(|e| e.to_string())?;
        let done = self.context.append_basic_block(hear, "heard");
        let mut cases = Vec::new();
        for (who, to) in self.heard.clone().into_iter().enumerate() {
            let block = self.context.append_basic_block(hear, "who");
            cases.push((self.i64_ty.const_int(who as u64, false), block));
            self.builder.position_at_end(block);
            match to {
                Heard::Everyone(class) => {
                    let listeners = self.entries.listeners.clone();
                    for listener in listeners.into_iter().filter(|one| one.opens) {
                        let (alias, takes) = (listener.alias, listener.takes);
                        let mut classes: Vec<&str> = takes.iter().map(|t| &*t.class).collect();
                        if let Some(class) = &class {
                            classes.retain(|one| one == class);
                        }
                        if classes.is_empty() {
                            continue;
                        }
                        let to = Heard::Module(alias, None);
                        self.gen_if_among(particle, &classes, |gen| {
                            gen.gen_tell(particle, address, answer, &to, false)
                        })?;
                    }
                    let mut own: Vec<String> = self.handler_fns.keys().cloned().collect();
                    own.sort();
                    if let Some(class) = &class {
                        own.retain(|one| one == class);
                    }
                    // A record says whose handler it is, so each by itself.
                    let alone = if self.tracing { own.as_slice() } else { &[] };
                    for class in alone {
                        self.gen_if_among(particle, &[class], |gen| {
                            let to = Heard::Handler(class.clone(), "this".to_string());
                            gen.gen_tell(particle, address, answer, &to, false)
                        })?;
                    }
                    if !own.is_empty() && !self.tracing {
                        let classes: Vec<&str> = own.iter().map(String::as_str).collect();
                        self.gen_if_among(particle, &classes, |gen| {
                            let to = Heard::Everyone(None);
                            gen.gen_tell(particle, address, answer, &to, false)
                        })?;
                    }
                    for (shared, places) in self.apart.shared.clone() {
                        if class.as_ref().is_some_and(|class| *class != shared) {
                            continue;
                        }
                        self.gen_if_among(particle, &[&shared], |gen| {
                            for place in places {
                                let to = Heard::Handler(place.key, "this".to_string());
                                gen.gen_tell(particle, address, answer, &to, false)?;
                            }
                            Ok(())
                        })?;
                    }
                }
                Heard::Base(file, classes) => {
                    let classes: Vec<&str> = classes.iter().map(String::as_str).collect();
                    self.gen_if_among(particle, &classes, |gen| {
                        let to = Heard::File(file, "base".to_string());
                        gen.gen_tell(particle, address, answer, &to, false)
                    })?;
                }
                Heard::Given(its, to) => {
                    self.gen_tell_given(Some(its), particle, address, answer, &to, true)?
                }
                to => self.gen_tell(particle, address, answer, &to, true)?,
            }
            self.builder
                .build_unconditional_branch(done)
                .map_err(|e| e.to_string())?;
        }
        self.builder.position_at_end(entry);
        self.builder
            .build_switch(who, done, &cases)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(done);
        self.builder
            .build_call(self.fn_release, &[answer.into()], "")
            .map_err(|e| e.to_string())?;
        self.builder.build_return(None).map_err(|e| e.to_string())?;
        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        Ok(())
    }

    /// `then`, where the class of `particle` is one of `classes`.
    fn gen_if_among(
        &mut self,
        particle: PointerValue<'a>,
        classes: &[&str],
        then: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<(), String> {
        let among = self.class_among(particle, classes)?;
        self.branch_on(among, then, |_| Ok(()))
    }

    /// Whether the class of `particle` is one of `classes`.
    fn class_among(
        &mut self,
        particle: PointerValue<'a>,
        classes: &[&str],
    ) -> Result<IntValue<'a>, String> {
        let names = format!("\n{}\n", classes.join("\n"));
        let names = self.global_str(&names, "classes")?;
        let among = self
            .trace_call("code_class_among", &[particle.into(), names.into()], true)?
            .expect("code_class_among answers");
        self.builder
            .build_int_compare(IntPredicate::NE, among, self.i64_ty.const_zero(), "among")
            .map_err(|e| e.to_string())
    }

    /// Gives an event to one listener. What it answers is nobody's, unless it
    /// is a failure. Must match `interpreter.rs`'s `tell`.
    fn gen_tell(
        &mut self,
        particle: PointerValue<'a>,
        address: PointerValue<'a>,
        answer: PointerValue<'a>,
        to: &Heard,
        named: bool,
    ) -> Result<(), String> {
        self.gen_tell_given(None, particle, address, answer, to, named)
    }

    fn gen_tell_given(
        &mut self,
        its: Option<String>,
        particle: PointerValue<'a>,
        address: PointerValue<'a>,
        answer: PointerValue<'a>,
        to: &Heard,
        named: bool,
    ) -> Result<(), String> {
        let name = match to {
            Heard::Everyone(_) => "this".to_string(),
            Heard::Handler(_, to) | Heard::File(_, to) => to.to_string(),
            Heard::Core => "core".to_string(),
            Heard::Module(alias, _) => format!("module:{}", crate::links::written(alias)),
            Heard::At(_) => "module".to_string(),
            Heard::Base(..) | Heard::Given(..) => String::new(),
        };
        let traced = if self.tracing {
            let target = match to {
                Heard::Handler(key, _) => self.heard_in.get(key).unwrap_or(&name).clone(),
                Heard::File(file, _) => crate::trace::heard_in(&self.files, *file),
                _ => name.clone(),
            };
            let target = self.global_str(&target, "trace_target")?;
            let given = [target.into(), particle.into()];
            self.trace_call("code_trace_begin", &given, true)?
        } else {
            None
        };
        let flow = if self.flows && *to != Heard::Core {
            let name = self.global_str(&name, "flow_target")?;
            let from = self.global_str("this", "flow_from")?;
            let given = [name.into(), particle.into(), from.into()];
            self.flow_call("code_flow_begin", &given, true)?
        } else {
            None
        };
        self.builder
            .build_call(self.fn_null, &[answer.into()], "")
            .map_err(|e| e.to_string())?;
        let given = [answer.into(), particle.into()];
        match to {
            // Its class is one of those with one handler (`gen_hear_body`).
            Heard::Everyone(_) | Heard::File(..) | Heard::Handler(..) => {
                let dispatch = match to {
                    Heard::File(file, _) => self.file_dispatch(*file),
                    Heard::Handler(key, _) => self.handler_fns.get(key).copied(),
                    _ => self.dispatch_fn,
                };
                self.gen_given(its, answer, particle, |gen| {
                    if let Some(dispatch) = dispatch {
                        gen.builder
                            .build_call(dispatch, &given, "")
                            .map_err(|e| e.to_string())?;
                    }
                    Ok(())
                })?;
            }
            Heard::Base(..) | Heard::Given(..) => unreachable!("gen_hear_body takes them apart"),
            Heard::Core => {
                self.builder
                    .build_call(self.fn_core_dispatch, &given, "")
                    .map_err(|e| e.to_string())?;
            }
            Heard::At(file) => {
                self.asks(Some(*file))?;
                let given = [answer.into(), address.into(), particle.into()];
                self.builder
                    .build_call(self.fn_runtime_dispatch, &given, "")
                    .map_err(|e| e.to_string())?;
            }
            Heard::Module(alias, file) => {
                let listeners = &self.entries.listeners;
                let takes = listeners.iter().find(|one| one.alias == *alias);
                let refused = match takes.map(|one| Rc::clone(&one.takes)) {
                    Some(takes) if !takes.is_empty() => {
                        Some(self.gen_module_takes(answer, particle, &takes)?)
                    }
                    _ => None,
                };
                self.gen_module_dispatch(alias, *file, answer, particle)?;
                if let Some(refused) = refused {
                    self.builder
                        .build_unconditional_branch(refused)
                        .map_err(|e| e.to_string())?;
                    self.builder.position_at_end(refused);
                }
            }
        }
        self.trace_call("code_emitted_failed", &[answer.into()], false)?;
        if named {
            let from = self.global_str(crate::trace::named(&name), "from")?;
            let null = self.has_tag(answer, crate::ast::ValueKind::Null.tag())?;
            self.branch_on(
                null,
                |gen| {
                    let given = [answer.into(), particle.into(), from.into()];
                    gen.builder
                        .build_call(gen.fn_no_answer, &given, "")
                        .map_err(|e| e.to_string())?;
                    Ok(())
                },
                |_| Ok(()),
            )?;
        }
        if let Some(traced) = traced {
            let given = [traced.into(), answer.into()];
            self.trace_call("code_trace_finish", &given, false)?;
        }
        if let Some(flow) = flow {
            self.flow_call("code_flow_finish", &[flow.into(), answer.into()], false)?;
        }
        let nobody = self.i32_ty.const_zero();
        self.builder
            .build_call(
                self.fn_nobody_took,
                &[particle.into(), answer.into(), nobody.into()],
                "",
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Fills in `_code_dispatch_this` over the whole program's handlers.
    /// Generated last, once every handler function exists.
    fn gen_dispatch_body(&mut self) -> Result<(), String> {
        let Some(dispatch) = self.dispatch_fn else {
            return Ok(());
        };
        // Sorted: a `HashMap`'s order changes from run to run, and with it
        // the order the chain's strings were made in — so the same program
        // built twice gave two different binaries.
        let shared = &self.apart.shared;
        let one = |key: &&String| !shared.contains_key(crate::links::written(key));
        let own = self.handler_fns.keys().filter(one);
        let mut names: Vec<Reach> = own.map(|key| (key.clone(), key.clone())).collect();
        names.extend(shared.keys().filter_map(|class| {
            let first = self.apart.first(class)?;
            Some((class.clone(), first.key.clone()))
        }));
        self.gen_dispatch_chain(&dispatch, &names)?;
        for (chain, names) in self.chains.values().cloned().collect::<Vec<_>>() {
            self.gen_dispatch_chain(&chain, &names)?;
        }
        self.gen_hears_all_body()
    }

    /// What a `send` to `file` of a class not written out calls. `None` where
    /// that file handles nothing: it is null then.
    fn file_dispatch(&mut self, file: usize) -> Option<FunctionValue<'a>> {
        if self.apart.only(file) {
            return self.dispatch_fn;
        }
        let own = self.apart.handled(file);
        let names: Vec<Reach> = own
            .map(|(class, key)| (class.to_string(), key.to_string()))
            .collect();
        (!names.is_empty()).then(|| self.chain(format!("_code_dispatch_file_{file}"), names))
    }

    /// The dispatch function called `name`, whose body comes last.
    fn chain(&mut self, name: String, reaches: Vec<Reach>) -> FunctionValue<'a> {
        if let Some((known, _)) = self.chains.get(&name) {
            return *known;
        }
        let ptr = self.i8_ptr_ty;
        let ty = self.context.void_type();
        let ty = ty.fn_type(&[ptr.into(), ptr.into()], false);
        let chain = self.module.add_function(&name, ty, None);
        self.chains.insert(name, (chain, reaches));
        chain
    }

    /// `_code_hears_all(out, particle)`, where a class has several handlers:
    /// what a module pushed is heard by each of them, and answered by the one
    /// `_code_dispatch_this` asks. Must match `interpreter.rs`'s
    /// `dispatch_to_all`.
    fn hears_all(&self) -> Option<FunctionValue<'a>> {
        if self.apart.shared.is_empty() {
            return None;
        }
        let known = self.module.get_function("_code_hears_all");
        let ptr = self.i8_ptr_ty;
        let ty = self.context.void_type();
        let ty = ty.fn_type(&[ptr.into(), ptr.into()], false);
        known.or_else(|| Some(self.module.add_function("_code_hears_all", ty, None)))
    }

    fn gen_hears_all_body(&mut self) -> Result<(), String> {
        let (Some(all), Some(dispatch)) = (self.hears_all(), self.dispatch_fn) else {
            return Ok(());
        };
        let saved_block = self.builder.get_insert_block();
        let entry = self.context.append_basic_block(all, "entry");
        let done = self.context.append_basic_block(all, "heard");
        self.builder.position_at_end(entry);
        let out = all.get_nth_param(0).expect("out").into_pointer_value();
        let particle = all.get_nth_param(1).expect("particle").into_pointer_value();
        let bytes = self.i64_ty.const_int(VALUE_SIZE, false);
        let said = self
            .builder
            .build_array_alloca(self.i8_ty, bytes, "said")
            .map_err(|e| e.to_string())?;
        said.as_instruction()
            .expect("alloca is always an instruction")
            .set_alignment(VALUE_ALIGN)
            .map_err(|e| e.to_string())?;
        self.builder
            .build_memset(said, VALUE_ALIGN, self.i8_ty.const_zero(), bytes)
            .map_err(|e| e.to_string())?;
        // For the file that had asked for it, if it takes it, and it alone.
        let hearing = self
            .trace_call("code_hearing_for", &[], true)?
            .expect("code_hearing_for answers");
        for (class, places) in self.apart.shared.clone() {
            let first = self.apart.first(&class).cloned();
            let nobody = self.i32_ty.const_zero();
            self.gen_if_among(particle, &[&class], |gen| {
                let mut cases = Vec::new();
                for place in &places {
                    let block = gen.context.append_basic_block(all, "own");
                    let file = gen.i64_ty.const_int(place.file as u64, false);
                    cases.push((file, block));
                }
                let each = gen.context.append_basic_block(all, "each");
                gen.builder
                    .build_switch(hearing, each, &cases)
                    .map_err(|e| e.to_string())?;
                for (place, (_, block)) in places.iter().zip(&cases) {
                    gen.builder.position_at_end(*block);
                    let handler = gen.handler_fns[&place.key];
                    gen.builder
                        .build_call(handler, &[out.into(), particle.into()], "")
                        .map_err(|e| e.to_string())?;
                    gen.builder
                        .build_unconditional_branch(done)
                        .map_err(|e| e.to_string())?;
                }
                gen.builder.position_at_end(each);
                for place in places {
                    let handler = gen.handler_fns[&place.key];
                    let answers = first.as_ref() == Some(&place);
                    let into = if answers { out } else { said };
                    gen.builder
                        .build_call(handler, &[into.into(), particle.into()], "")
                        .map_err(|e| e.to_string())?;
                    if !answers {
                        let given = [particle.into(), said.into(), nobody.into()];
                        gen.builder
                            .build_call(gen.fn_nobody_took, &given, "")
                            .map_err(|e| e.to_string())?;
                    }
                }
                gen.builder
                    .build_unconditional_branch(done)
                    .map_err(|e| e.to_string())?;
                // Where nothing comes from: what follows needs a block.
                let after = gen.context.append_basic_block(all, "after");
                gen.builder.position_at_end(after);
                Ok(())
            })?;
        }
        self.builder
            .build_call(dispatch, &[out.into(), particle.into()], "")
            .map_err(|e| e.to_string())?;
        self.builder
            .build_unconditional_branch(done)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(done);
        self.builder
            .build_call(self.fn_release, &[said.into()], "")
            .map_err(|e| e.to_string())?;
        self.builder.build_return(None).map_err(|e| e.to_string())?;
        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        Ok(())
    }

    /// The `if code_is_particle(p, "N") { handler_N(out, p); return; }`
    /// chain over exactly the named classes, ending in null for a class
    /// none of them handle. Shared by `_code_dispatch_this` (the whole
    /// program's table) and the `_code_dispatch_file_*` chains (one file's).
    fn gen_dispatch_chain(
        &mut self,
        dispatch: &FunctionValue<'a>,
        reaches: &[Reach],
    ) -> Result<(), String> {
        let entry = self.context.append_basic_block(*dispatch, "entry");
        let saved_block = self.builder.get_insert_block();
        self.builder.position_at_end(entry);

        let out = dispatch.get_nth_param(0).unwrap().into_pointer_value();
        let particle = dispatch.get_nth_param(1).unwrap().into_pointer_value();

        // A switch on the class name's hash, then one compare to confirm:
        // the same handler the old chain of compares in name order chose,
        // at a cost that no longer grows with the number of handlers. Two
        // names sharing a hash share a case and are told apart by name.
        let mut names: Vec<&Reach> = reaches.iter().collect();
        names.sort();
        let mut by_hash: Vec<(u32, Vec<&Reach>)> = Vec::new();
        for name in names {
            let hash = key_hash(&name.0);
            match by_hash.iter_mut().find(|(h, _)| *h == hash) {
                Some((_, same)) => same.push(name),
                None => by_hash.push((hash, vec![name])),
            }
        }
        let missed = self.context.append_basic_block(*dispatch, "missed");
        let hash = self
            .builder
            .build_call(self.fn_class_hash, &[particle.into()], "classhash")
            .map_err(|e| e.to_string())?
            .try_as_basic_value()
            .left()
            .expect("code_class_hash returns i32")
            .into_int_value();
        let mut cases = Vec::new();
        for (h, _) in &by_hash {
            let block = self.context.append_basic_block(*dispatch, "classcase");
            cases.push((self.i32_ty.const_int(u64::from(*h), false), block));
        }
        self.builder
            .build_switch(hash, missed, &cases)
            .map_err(|e| e.to_string())?;
        for ((_, same), (_, block)) in by_hash.iter().zip(cases.iter()) {
            self.builder.position_at_end(*block);
            for (class_name, key) in same {
                let matched = self.context.append_basic_block(*dispatch, "matched");
                let next = self.context.append_basic_block(*dispatch, "next");
                let name_ptr = self.global_str(class_name, "hclass")?;
                let is = self
                    .builder
                    .build_call(
                        self.fn_is_particle,
                        &[particle.into(), name_ptr.into()],
                        "ishandler",
                    )
                    .map_err(|e| e.to_string())?
                    .try_as_basic_value()
                    .left()
                    .expect("code_is_particle returns i32")
                    .into_int_value();
                let cond = self
                    .builder
                    .build_int_compare(IntPredicate::NE, is, self.i32_ty.const_zero(), "hmatch")
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_conditional_branch(cond, matched, next)
                    .map_err(|e| e.to_string())?;

                self.builder.position_at_end(matched);
                let given = [out.into(), particle.into()];
                let function = self.handler_fns[key];
                self.builder
                    .build_call(function, &given, "")
                    .map_err(|e| e.to_string())?;
                self.builder.build_return(None).map_err(|e| e.to_string())?;

                self.builder.position_at_end(next);
            }
            self.builder
                .build_unconditional_branch(missed)
                .map_err(|e| e.to_string())?;
        }
        self.builder.position_at_end(missed);

        // Nothing matched: write null into `out` and return. One answer for
        // every caller — a `send` to one of the program's files binds the
        // null, the inbound drain ignores it.
        self.builder
            .build_call(self.fn_null, &[out.into()], "")
            .map_err(|e| e.to_string())?;
        self.builder.build_return(None).map_err(|e| e.to_string())?;

        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        Ok(())
    }

    /// The entry block of whichever function is being built — every alloca
    /// goes here rather than wherever the builder happens to be, so none
    /// lands inside a loop body (see `gen_loop`). A handler has its own.
    fn entry_builder(&self) -> &Builder<'a> {
        match &self.handler_frame {
            Some(frame) => &frame.alloca_builder,
            None => self.alloca_builder,
        }
    }

    /// Whichever function statements are currently being appended to.
    /// Emitted immediately after every runtime call that can fail: load
    /// `code_failed`, and branch to a landing block if a helper set it.
    ///
    /// Where that block goes, `shared_unwind_block` says: to the frame's own
    /// `Exception … =>`, to its answer, or at the top to the program's.
    ///
    /// Splitting the current block is always safe here: nothing in this
    /// backend carries values across blocks in phi nodes (`gen_and_or`, the
    /// one place with real control flow, routes its result through an alloca
    /// precisely so it doesn't have to).
    fn check_failed(&self) -> Result<(), String> {
        let flag = self
            .builder
            .build_load(self.i32_ty, self.failed_flag, "failed")
            .map_err(|e| e.to_string())?
            .into_int_value();
        let bad = self
            .builder
            .build_int_compare(
                IntPredicate::NE,
                flag,
                self.i32_ty.const_zero(),
                "hasfailed",
            )
            .map_err(|e| e.to_string())?;
        let unwind = self.unwind_block()?;
        let ok = self
            .context
            .append_basic_block(self.current_function(), "ok");
        self.builder
            .build_conditional_branch(bad, unwind, ok)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(ok);
        Ok(())
    }

    /// Where a failed check in the current statement goes: a block that
    /// points `code_location` at the statement and carries on to the
    /// function's shared landing block. Only a failure ever runs it, so a
    /// statement that works pays nothing to know its line, in a loop least of
    /// all. Without a place (a `Program` built by hand) it is the shared
    /// block itself.
    ///
    /// What it points at is what follows the message in `span::render`'s
    /// block at the top level, where the failure ends the program, and a
    /// plain `file:line:col` in a handler, where it is the `Exception`'s
    /// `at`.
    fn unwind_block(&self) -> Result<BasicBlock<'a>, String> {
        let shared = self.shared_unwind_block()?;
        let Some((source, at)) = self.place else {
            return Ok(shared);
        };
        let function = self.current_function();
        let key = (function, (source, at));
        if let Some(landing) = self.landings.borrow().get(&key) {
            return Ok(*landing);
        }
        let landing = self.context.append_basic_block(function, "unwindat");
        let resume = self.builder.get_insert_block().expect("in a block");
        self.builder.position_at_end(landing);
        let text = if self.handler_frame.is_some() {
            self.sources[source].position(at)
        } else {
            self.sources[source].block(at)
        };
        let text = self.global_str(&text, "loc")?;
        self.builder
            .build_store(self.location_slot, text)
            .map_err(|e| e.to_string())?;
        self.builder
            .build_unconditional_branch(shared)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(resume);
        self.landings.borrow_mut().insert(key, landing);
        Ok(landing)
    }

    /// Where a failed helper leaves the current function: one landing block
    /// per function, shared by every check in it — each check used to make
    /// its own, identical one, which was a good part of the code a program
    /// compiled to. Made the first time it is asked for; the
    /// builder is left where it was.
    fn shared_unwind_block(&self) -> Result<BasicBlock<'a>, String> {
        let function = self.current_function();
        let shared = match &self.handler_frame {
            Some(frame) => frame.unwind.get(),
            None => self
                .top_unwind
                .get()
                .filter(|(owner, _)| *owner == function)
                .map(|(_, block)| block),
        };
        if let Some(unwind) = shared {
            return Ok(unwind);
        }
        let unwind = self.context.append_basic_block(function, "unwind");
        match &self.handler_frame {
            Some(frame) => frame.unwind.set(Some(unwind)),
            None => self.top_unwind.set(Some((function, unwind))),
        }
        let resume = self.builder.get_insert_block().expect("in a block");
        self.builder.position_at_end(unwind);
        let goes = self.handler_frame.as_ref().map(|f| match &f.last {
            Some(last) => (last.failure, last.start),
            None => (f.out, f.exit),
        });
        match goes {
            // Inside a handler with an `Exception … =>` at its end: that part
            // gets it. In another, the frame's result becomes an Exception and
            // the frame ends — the same two moves `gen_return` makes, with
            // `code_take_failure` in place of the copy. The exit block clears
            // the re-entry guard and releases this invocation's slots, so a
            // failing handler cleans up exactly as a returning one does.
            Some((out, exit)) => {
                let class = self.current_handler.as_deref().unwrap_or_default();
                let handler = self.global_str(class, "handlername")?;
                self.builder
                    .build_call(self.fn_take_failure, &[out.into(), handler.into()], "")
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_unconditional_branch(exit)
                    .map_err(|e| e.to_string())?;
            }
            // At the top level it is the program's own `Exception … =>` that
            // hears of it, and what is under it there does not run.
            None => {
                self.builder
                    .build_call(self.fn_top_failed, &[], "")
                    .map_err(|e| e.to_string())?;
                let ended = self.top_ended.expect("made before the first statement");
                self.builder
                    .build_unconditional_branch(ended)
                    .map_err(|e| e.to_string())?;
            }
        }
        self.builder.position_at_end(resume);
        Ok(unwind)
    }

    fn current_function(&self) -> FunctionValue<'a> {
        self.builder
            .get_insert_block()
            .and_then(|b| b.get_parent())
            .expect("codegen always positions the builder inside a function")
    }

    /// One `CodeValue` slot, allocated in `entry` and zeroed there once.
    ///
    /// Every call site gets its own slot, so the total is fixed by the size
    /// of the program — a slot inside a loop body is *reused* by each
    /// iteration rather than reallocated. That reuse is safe only because a
    /// value's payload lives in a refcounted heap block, never in the slot:
    /// writing the next iteration's value releases the previous one, and
    /// anything that escaped the iteration (`let tmp = [x]` copied into an
    /// outer binding) still holds its own reference to a block this slot no
    /// longer names. Before values were refcounted, reusing slots this way
    /// would have overwritten an escaped array's storage.
    ///
    /// The zero-init is what makes the very first write to a slot safe:
    /// `runtime.c`'s constructors all release whatever `out` held first, and
    /// an all-zero `CodeValue` reads as a payload-less `CODE_NUMBER` whose
    /// `heap` flag is 0, so that release is a no-op.
    ///
    /// This is the slot for anything a later statement can still read — a
    /// binding. An intermediate value goes in an `alloc_temp` slot, which is
    /// this plus a clear when its statement ends.
    fn alloc_slot(&mut self, hint: &str) -> Result<PointerValue<'a>, String> {
        let ptr = self.alloc_zeroed(VALUE_SIZE, hint)?;
        self.record_slot(ptr, 1);
        Ok(ptr)
    }

    /// The stack home of a variable `kinds.rs` classed a plain number or
    /// boolean, in the current function's entry block. Nothing to zero and
    /// nothing to release: it is always written before it is read (the
    /// language has no unassigned name), and holds no reference.
    fn alloc_scalar(&mut self, kind: crate::kinds::Kind) -> Result<PointerValue<'a>, String> {
        let ty: inkwell::types::BasicTypeEnum = match kind {
            crate::kinds::Kind::Number => self.f64_ty.into(),
            crate::kinds::Kind::Boolean => self.context.bool_type().into(),
        };
        let ptr = self
            .entry_builder()
            .build_alloca(ty, "plain")
            .map_err(|e| e.to_string())?;
        self.scalar_slots.insert(ptr, kind);
        Ok(ptr)
    }

    /// A slot whose value is dead as soon as the statement that produced it
    /// is over — every intermediate `gen_expr` computes into one. It is an
    /// ordinary slot in every other respect (same allocation, same exit
    /// sweep); the only difference is that `gen_stmt` also clears it on the
    /// way out, so what it holds is dropped there rather than at the next
    /// write to that slot, which for a slot written once is program exit.
    ///
    /// Use `alloc_slot` instead for anything a later statement can still
    /// name: a `let`/`send ... get` binding, a loop's variable, key,
    /// accumulator or container, a handler's field bindings, a module
    /// object. Clearing one of those would blank a live variable.
    fn alloc_temp(&mut self, hint: &str) -> Result<PointerValue<'a>, String> {
        let ptr = match self.reuse_temp(1) {
            Some(ptr) => ptr,
            None => self.alloc_slot(hint)?,
        };
        self.temps.push((ptr, 1, false));
        Ok(ptr)
    }

    /// A temporary only ever written by something that never makes a heap
    /// value. It came out of the pool cleared (or zeroed), and what writes
    /// it leaves `heap` at 0, so the clear at its statement's end would do
    /// nothing — and it is skipped. Those clears were a sixth of a large
    /// program's instructions.
    fn alloc_plain_temp(&mut self, hint: &str) -> Result<PointerValue<'a>, String> {
        let ptr = self.alloc_temp(hint)?;
        if let Some(last) = self.temps.last_mut() {
            last.2 = true;
        }
        Ok(ptr)
    }

    /// A pooled temporary spanning exactly `count` slots, if one is free.
    fn reuse_temp(&mut self, count: u64) -> Option<PointerValue<'a>> {
        let at = self.temp_pool.iter().rposition(|(_, c)| *c == count)?;
        Some(self.temp_pool.swap_remove(at).0)
    }

    /// `alloc_buffer`'s temporary counterpart — an array's or object's
    /// scratch elements, which `code_array`/`code_object` copy *and retain*
    /// into the finished block, so the scratch slots hold a reference of
    /// their own until something drops it.
    fn alloc_temp_buffer(&mut self, len: u64, hint: &str) -> Result<PointerValue<'a>, String> {
        let ptr = match self.reuse_temp(len) {
            Some(ptr) => ptr,
            None => self.alloc_buffer(len, hint)?,
        };
        self.temps.push((ptr, len, false));
        Ok(ptr)
    }

    /// Clears and forgets the temporary slots allocated since `mark`.
    ///
    /// `gen_stmt` uses this at a statement boundary. Composite literals use
    /// it sooner: once an array item or object value has been copied into the
    /// literal's scratch buffer, that buffer owns its reference and every
    /// temporary used to produce the item is dead. Keeping those temporaries
    /// until the whole literal finishes made a large style object pin tens of
    /// thousands of wasm locals in one function.
    fn clear_temps_from(&mut self, mark: usize) -> Result<(), String> {
        for i in mark..self.temps.len() {
            let (buf, count, plain) = self.temps[i];
            if plain {
                continue;
            }
            for j in 0..count {
                let slot = self.slot_at(buf, j, "temp")?;
                if count > 1 || !self.mostly_empty.contains(&slot_key(buf)) {
                    self.builder
                        .build_call(self.fn_clear, &[slot.into()], "")
                        .map_err(|e| e.to_string())?;
                    continue;
                }
                // A temporary that usually ends holding nothing on the heap —
                // a slow path's scratch that did not run, a sum of numbers —
                // is looked at first, so clearing it is not a call for
                // nothing. Only those: the look costs code at every
                // statement, which a wasm module pays for in size.
                let heap_at = self.value_field(slot, 4)?;
                let heap = self
                    .builder
                    .build_load(self.i32_ty, heap_at, "heap")
                    .map_err(|e| e.to_string())?
                    .into_int_value();
                let holds = self
                    .builder
                    .build_int_compare(IntPredicate::NE, heap, self.i32_ty.const_zero(), "holds")
                    .map_err(|e| e.to_string())?;
                let function = self.current_function();
                let clear = self.context.append_basic_block(function, "clear");
                let next = self.context.append_basic_block(function, "cleared");
                self.builder
                    .build_conditional_branch(holds, clear, next)
                    .map_err(|e| e.to_string())?;
                self.builder.position_at_end(clear);
                self.builder
                    .build_call(self.fn_clear, &[slot.into()], "")
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_unconditional_branch(next)
                    .map_err(|e| e.to_string())?;
                self.builder.position_at_end(next);
            }
        }
        // Cleared now, so free for whatever is generated next (`temp_pool`).
        let freed = self.temps.split_off(mark);
        self.temp_pool
            .extend(freed.into_iter().map(|(ptr, count, _)| (ptr, count)));
        Ok(())
    }

    /// Slots belong to whichever frame allocated them: a handler's are
    /// released when that invocation returns, `main`'s when the program ends.
    fn record_slot(&mut self, ptr: PointerValue<'a>, count: u64) {
        match &mut self.handler_frame {
            Some(frame) => frame.slots.push((ptr, count)),
            None => self.slots.push((ptr, count)),
        }
    }

    /// A run of `len` contiguous slots — codegen's scratch space for an
    /// array's elements or an object's field values. `runtime.c` copies out
    /// of these into a heap block rather than keeping them, so they are
    /// reusable across iterations for exactly the same reason `alloc_slot`'s
    /// slots are.
    fn alloc_buffer(&mut self, len: u64, hint: &str) -> Result<PointerValue<'a>, String> {
        let ptr = self.alloc_zeroed(VALUE_SIZE * len, hint)?;
        self.record_slot(ptr, len);
        Ok(ptr)
    }

    /// `main`'s slots are **globals**; a handler body's are allocas in its
    /// own entry block.
    ///
    /// Both are permanent-and-reused, which is what the slot model needs (a
    /// slot inside a loop body is rewritten each iteration, never
    /// reallocated), so a global serves `main` exactly as well as an entry
    /// alloca did — and it is reachable from a handler function, which
    /// `main`'s stack is not. That is the whole reason for the split: a
    /// handler body reads and writes top-level bindings.
    ///
    /// A handler's slots must *not* be globals, though: each invocation
    /// needs its own, which is precisely what a stack frame is.
    fn alloc_zeroed(&mut self, bytes: u64, hint: &str) -> Result<PointerValue<'a>, String> {
        if self.handler_frame.is_none() {
            let ty = self.i8_ty.array_type(bytes.max(1) as u32);
            let name = format!("_code_slot_{}_{hint}", self.global_count);
            self.global_count += 1;
            let global = self.module.add_global(ty, None, &name);
            // A handler may read a top-level name before its line has run:
            // it is null until then, not the number 0 that zeroes spell.
            let value = if hint == "var" && bytes == VALUE_SIZE {
                let mut null = [self.i8_ty.const_zero(); VALUE_SIZE as usize];
                null[0] = self.i8_ty.const_int(CODE_NULL_TAG, false);
                self.i8_ty.const_array(&null)
            } else {
                ty.const_zero()
            };
            global.set_initializer(&value);
            global.set_alignment(VALUE_ALIGN);
            return Ok(global.as_pointer_value());
        }
        let count = self.i64_ty.const_int(bytes, false);
        let alloca_builder = self.entry_builder();
        let ptr = alloca_builder
            .build_array_alloca(self.i8_ty, count, hint)
            .map_err(|e| e.to_string())?;
        self.set_alignment(ptr)?;
        if bytes > 0 {
            alloca_builder
                .build_memset(ptr, VALUE_ALIGN, self.i8_ty.const_zero(), count)
                .map_err(|e| e.to_string())?;
        }
        Ok(ptr)
    }

    fn set_alignment(&self, ptr: PointerValue<'a>) -> Result<(), String> {
        ptr.as_instruction()
            .expect("alloca is always an instruction")
            .set_alignment(VALUE_ALIGN)
            .map_err(|e| e.to_string())
    }

    /// Address of the `index`-th `VALUE_SIZE`-byte slot inside a buffer
    /// allocated by `alloc_buffer` — a single byte-offset GEP, since the
    /// buffer is a flat `i8` allocation, not an LLVM array/struct type.
    fn slot_at(
        &self,
        buf: PointerValue<'a>,
        index: u64,
        hint: &str,
    ) -> Result<PointerValue<'a>, String> {
        let offset = self.i64_ty.const_int(index * VALUE_SIZE, false);
        unsafe {
            self.builder
                .build_gep(self.i8_ty, buf, &[offset], hint)
                .map_err(|e| e.to_string())
        }
    }

    fn global_str(&self, s: &str, hint: &str) -> Result<PointerValue<'a>, String> {
        self.builder
            .build_global_string_ptr(s, hint)
            .map(|g| g.as_pointer_value())
            .map_err(|e| e.to_string())
    }

    /// The statements of a nested body, each failing at its own place.
    fn gen_body(&mut self, body: &Body) -> Result<(), String> {
        let outer = self.place;
        for (i, stmt) in body.iter().enumerate() {
            self.place = self.source.zip(body.starts.get(i).copied());
            self.gen_stmt(stmt)?;
        }
        self.place = outer;
        Ok(())
    }

    /// One statement, then its temporaries — the values it computed on the
    /// way to its result, which nothing can name afterwards.
    ///
    /// They are released here rather than at exit. Statements nest, so the
    /// list is a stack and this takes a watermark: an inner statement clears
    /// its own range and truncates back, leaving the enclosing statement's
    /// entries untouched below it.
    ///
    /// The clears land wherever the builder ended up, which is the right
    /// place in each case: after a loop's exit block for a loop, inside the
    /// body block for a statement *within* one (so every iteration drops its
    /// own intermediates), and in an unreachable block after a `break` or a
    /// `return` — dropped by LLVM, and harmless, since the exit sweep still
    /// covers those slots. Clearing a slot that was never written is a
    /// no-op: it is zeroed, which reads as a payload-less number.
    fn gen_stmt(&mut self, stmt: &Stmt) -> Result<(), String> {
        let mark = self.temps.len();
        let address = stmt as *const Stmt as usize;
        // Every statement of a loop's generic version can be arrived at from
        // the fast one, so each starts a block of its own.
        if self.version == Some(Version::Generic) {
            let entry = self.generic_entry(address);
            self.builder
                .build_unconditional_branch(entry)
                .map_err(|e| e.to_string())?;
            self.builder.position_at_end(entry);
        }
        // In the fast version, an assignment and an `if` can be redone from
        // the start by the generic one: what they change, they change last.
        // Anything else (an emit, a return) is generated as it always is.
        let redoable = matches!(stmt, Stmt::Assign { .. } | Stmt::If { .. });
        let outer = std::mem::replace(
            &mut self.bail,
            (self.version == Some(Version::Fast) && redoable).then_some(Bail {
                block: None,
                statement: address,
            }),
        );
        let result = self.gen_stmt_inner(stmt);
        if result.is_ok() {
            if let Some(Bail {
                block: Some(block),
                statement,
            }) = self.bail
            {
                let here = self.builder.get_insert_block().expect("in a block");
                self.builder.position_at_end(block);
                self.emit_clears_from(self.fast_temps_mark)?;
                let entry = self.generic_entry(statement);
                self.builder
                    .build_unconditional_branch(entry)
                    .map_err(|e| e.to_string())?;
                self.builder.position_at_end(here);
            }
        }
        self.bail = outer;
        if result.is_ok() {
            self.clear_temps_from(mark)?;
        }
        if result.is_err() {
            self.temps.truncate(mark);
        }
        result
    }

    /// Where the current statement goes when an in-line check fails, in a
    /// loop's fast version — `None` anywhere else, and the check makes its
    /// own slow path as it always did.
    ///
    /// Checks with the same temporaries alive share a block on the way there,
    /// which clears them. The shared block is generated after
    /// the whole statement, when its temporaries have been cleared and
    /// forgotten, or marked as holding nothing (an object literal's scratch
    /// once the template has taken it); a check that fails halfway through
    /// the statement still has the values read so far in them. Without this,
    /// an object literal whose later field's guess failed leaked the fields
    /// read before it (two literal shapes reaching one loop variable).
    fn bail(&mut self) -> Option<BasicBlock<'a>> {
        let function = self.current_function();
        let shared = {
            let bail = self.bail.as_mut()?;
            *bail
                .block
                .get_or_insert_with(|| self.context.append_basic_block(function, "bail"))
        };
        let alive: Vec<(PointerValue<'a>, u64)> = self.temps[self.fast_temps_mark..]
            .iter()
            .filter(|(_, _, plain)| !plain)
            .map(|(buf, count, _)| (*buf, *count))
            .collect();
        if alive.is_empty() {
            return Some(shared);
        }
        if let Some((block, from, to)) = &self.way_out {
            if *block == shared && *from == alive {
                return Some(*to);
            }
        }
        let here = self.builder.get_insert_block()?;
        let landing = self.context.append_basic_block(function, "bailhere");
        self.builder.position_at_end(landing);
        for (buf, count) in &alive {
            for j in 0..*count {
                let slot = self.slot_at(*buf, j, "temp").ok()?;
                self.builder
                    .build_call(self.fn_clear, &[slot.into()], "")
                    .ok()?;
            }
        }
        self.builder.build_unconditional_branch(shared).ok()?;
        self.builder.position_at_end(here);
        self.way_out = Some((shared, alive, landing));
        Some(landing)
    }

    /// The first block of a statement's generic version.
    fn generic_entry(&mut self, statement: usize) -> BasicBlock<'a> {
        let function = self.current_function();
        *self
            .generic_entries
            .entry(statement)
            .or_insert_with(|| self.context.append_basic_block(function, "generic"))
    }

    /// Clears the temporaries made since `mark`, keeping them made: on the
    /// way from a failed check to the generic version, which redoes the
    /// statement in temporaries of its own.
    fn emit_clears_from(&mut self, mark: usize) -> Result<(), String> {
        for i in mark..self.temps.len() {
            let (buf, count, plain) = self.temps[i];
            if plain {
                continue;
            }
            for j in 0..count {
                let slot = self.slot_at(buf, j, "temp")?;
                self.builder
                    .build_call(self.fn_clear, &[slot.into()], "")
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    /// The slot a new binding lives in: the one this statement's binding
    /// got before, when it is generated a second time (a loop's two
    /// versions), else a new one.
    fn binding_slot(
        &mut self,
        key: (usize, usize),
        make: impl FnOnce(&mut Self) -> Result<PointerValue<'a>, String>,
    ) -> Result<PointerValue<'a>, String> {
        if let Some(slot) = self.binding_slots.get(&key) {
            return Ok(*slot);
        }
        let slot = make(self)?;
        self.binding_slots.insert(key, slot);
        Ok(slot)
    }

    fn gen_stmt_inner(&mut self, stmt: &Stmt) -> Result<(), String> {
        match stmt {
            Stmt::HandlerDef {
                class_name,
                fields,
                body,
                ..
            } => self.gen_handler(class_name, fields, body),
            Stmt::Return { value, .. } => self.gen_return(value),
            Stmt::Link { alias, .. } => match alias {
                Some(alias) => self.bind_empty(alias),
                None => Ok(()),
            },
            Stmt::Import {
                alias,
                body,
                origin,
                file,
                ..
            } => {
                let linking = std::mem::replace(&mut self.file, *file);
                let result = self.gen_import(alias.as_deref(), body, origin);
                self.file = linking;
                result
            }
            Stmt::ImportNative {
                alias,
                module,
                opens: false,
                uses,
                ..
            } => {
                let (opened, vars) = self.opened[module].clone();
                self.bind(alias, vars);
                if *alias != opened {
                    self.linked_as.insert(alias.clone(), opened);
                }
                self.gen_uses(alias, *module, uses)?;
                Ok(())
            }
            Stmt::ImportNative {
                alias,
                path,
                format,
                module,
                new,
                uses,
                ..
            } => {
                self.gen_import_native(alias, path, format, *new)?;
                let vars = self.lookup(alias).expect("just bound");
                self.opened.insert(*module, (alias.clone(), vars));
                self.gen_uses(alias, *module, uses)?;
                Ok(())
            }
            Stmt::LinkRuntime { alias, path, new } => self.gen_link_runtime(alias, path, *new),
            Stmt::Unlink(address) => {
                let address_ptr = self.gen_expr(address)?;
                self.builder
                    .build_call(self.fn_runtime_unlink, &[address_ptr.into()], "")
                    .map_err(|e| e.to_string())?;
                self.check_failed()
            }
            Stmt::Assign { name, value, .. } => self.gen_assign(name, value),
            Stmt::Assert(expr) => {
                let ptr = self.gen_expr(expr)?;
                self.builder
                    .build_call(self.fn_assert, &[ptr.into()], "")
                    .map_err(|e| e.to_string())?;
                self.check_failed()?;
                Ok(())
            }
            Stmt::If { condition, body } => self.gen_if(condition, body),
            Stmt::Loop { over, body } => self.gen_loop(over.as_ref(), body),
            Stmt::Send {
                particle,
                target,
                result,
                asked,
                ..
            } => self.gen_emit(particle, target, result.as_ref(), *asked),
            Stmt::Emit {
                particle, target, ..
            } => self.gen_event(particle, target.as_ref()),
            Stmt::Break => self.gen_jump(JumpTarget::Break),
            Stmt::Continue => self.gen_jump(JumpTarget::Continue),
            // A name for a set of values: `code check`'s, nothing to run.
            Stmt::TypeDef { .. } | Stmt::Pass => Ok(()),
            Stmt::OnFailure { fields, body, .. } => self.gen_on_failure(fields, body),
        }
    }

    /// The `Exception … =>` a handler ends with. The body above it goes past
    /// it, to the frame's exit; what failed there lands here, with the
    /// failure in its slot (`shared_unwind_block`).
    ///
    /// Its temporaries are its own: the statement that failed may have left
    /// something in any of the body's, which the exit releases.
    fn gen_on_failure(&mut self, fields: &[Field], body: &Body) -> Result<(), String> {
        let frame = self.handler_frame.as_mut().expect("ends a handler");
        let last = frame.last.take().expect("found when the body was begun");
        frame.unwind.set(None);
        let exit = frame.exit;
        self.builder
            .build_unconditional_branch(exit)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(last.start);
        self.temp_pool.clear();
        for name in &last.names {
            let slot = self.env.last().and_then(|scope| scope.get(name)).copied();
            let kept = |slot: &PointerValue<'a>| {
                self.scalar_slots.contains_key(slot) || self.split_answers.contains_key(slot)
            };
            if let Some(slot) = slot.filter(|slot| !kept(slot)) {
                self.entry_builder()
                    .build_call(self.fn_null, &[slot.into()], "")
                    .map_err(|e| e.to_string())?;
            }
        }
        self.env.push(HashMap::new());
        for field in fields {
            let slot = self.alloc_slot("var")?;
            let key = self.global_str(&field.field, "fieldname")?;
            self.builder
                .build_call(
                    self.fn_field,
                    &[slot.into(), last.failure.into(), key.into()],
                    "",
                )
                .map_err(|e| e.to_string())?;
            self.bind(&field.name, slot);
        }
        self.gen_body(body)?;
        self.env.pop();
        Ok(())
    }

    /// Branches straight to one of the innermost enclosing loop's blocks —
    /// its exit for `break`, its continue block (the increment/back-edge,
    /// see `gen_loop`) for `continue` — then leaves the builder in a *fresh*
    /// block so any statements written afterwards still have somewhere to be
    /// emitted. That block has no predecessors, so LLVM drops it, which is
    /// exactly the semantics (`loop_break.code` covers this: statements
    /// after a `break` never run).
    fn gen_jump(&mut self, target: JumpTarget) -> Result<(), String> {
        let blocks = *self
            .loop_blocks
            .last()
            .expect("the parser rejects 'break'/'continue' outside a loop");
        let (dest, label) = match target {
            JumpTarget::Break => (blocks.exit, "after_break"),
            JumpTarget::Continue => (blocks.cont, "after_continue"),
        };
        self.builder
            .build_unconditional_branch(dest)
            .map_err(|e| e.to_string())?;
        let dead = self
            .context
            .append_basic_block(self.current_function(), label);
        self.builder.position_at_end(dead);
        Ok(())
    }

    /// `loop var[, index] over iterable { body }`. The counter and both
    /// variable slots are allocated *once*, in the block the loop starts
    /// from, and rewritten each iteration — the same permanent-slot model as
    /// every other binding (see `env`'s doc comment), which is why no PHI
    /// nodes are needed here either.
    ///
    /// A loop's memory stays bounded by the size of the program, not by the
    /// iteration count, because nothing it emits allocates: all the allocas
    /// live in `entry` (see `alloc_slot`) and every heap block a body
    /// produces is released when its slot is rewritten next time round.
    ///
    /// **Two versions.** A loop with no loop inside it is generated twice.
    /// The fast version has every in-line check —
    /// a field at its known slot, a list element, a number — and none of
    /// their slow paths: a check that fails leaves for the same statement in
    /// the generic version, which has nothing in line and finishes the loop
    /// the way every loop used to run. A statement changes what it changes
    /// last, so redoing it from the start is the same as finishing it. With
    /// no slow path joining back in, nothing a check found out is lost to a
    /// call that might have changed it: LLVM keeps it for the rest of the
    /// body — `pts[i]` is found once, not at every read.
    fn gen_loop(&mut self, over: Option<&LoopOver>, body: &Body) -> Result<(), String> {
        // `loop { }` has no iterable, no counter and no bound — `head_bb`
        // just falls into the body every time, and only a `break` leaves.
        let iteration = match over {
            Some(over) => Some(self.gen_loop_cursor(over)?),
            None => None,
        };
        let after_bb = self
            .context
            .append_basic_block(self.current_function(), "loop_after");
        let before = self.builder.get_insert_block().expect("in a block");
        let head_bb = if self.version.is_none() && !contains_loop(body) {
            self.version = Some(Version::Fast);
            self.fast_temps_mark = self.temps.len();
            let fast = self.gen_loop_version(over, iteration.as_ref(), body, after_bb, None);
            self.version = Some(Version::Generic);
            // The generic version finishes the iteration a check failed in;
            // the next one is the fast version's again.
            let generic = match &fast {
                Ok(head) => {
                    self.gen_loop_version(over, iteration.as_ref(), body, after_bb, Some(*head))
                }
                Err(e) => Err(e.clone()),
            };
            self.version = None;
            self.generic_entries.clear();
            generic?;
            fast?
        } else {
            self.gen_loop_version(over, iteration.as_ref(), body, after_bb, None)?
        };
        self.builder.position_at_end(before);
        self.builder
            .build_unconditional_branch(head_bb)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(after_bb);
        Ok(())
    }

    /// One version of a loop (`gen_loop`): its head, body and back edge,
    /// leaving for `after_bb`. Answers the head, for the loop's entry.
    fn gen_loop_version(
        &mut self,
        over: Option<&LoopOver>,
        iteration: Option<&LoopCursor<'a>>,
        body: &Body,
        after_bb: BasicBlock<'a>,
        back_to: Option<BasicBlock<'a>>,
    ) -> Result<BasicBlock<'a>, String> {
        let head_bb = self
            .context
            .append_basic_block(self.current_function(), "loop_head");
        let body_bb = self
            .context
            .append_basic_block(self.current_function(), "loop_body");
        // Where an iteration ends: the increment and the back-edge. A
        // `continue` branches straight here, which is the whole reason this
        // is its own block rather than code appended to the body.
        let cont_bb = self
            .context
            .append_basic_block(self.current_function(), "loop_cont");

        self.builder.position_at_end(head_bb);
        let i = match iteration {
            Some(cursor) => {
                let i = self
                    .builder
                    .build_load(self.i64_ty, cursor.counter, "i")
                    .map_err(|e| e.to_string())?
                    .into_int_value();
                let more = self
                    .builder
                    .build_int_compare(IntPredicate::SLT, i, cursor.len, "loop_more")
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_conditional_branch(more, body_bb, after_bb)
                    .map_err(|e| e.to_string())?;
                Some(i)
            }
            None => {
                self.builder
                    .build_unconditional_branch(body_bb)
                    .map_err(|e| e.to_string())?;
                None
            }
        };

        self.builder.position_at_end(body_bb);
        let mut scope = HashMap::new();
        if let (Some(over), Some(cursor), Some(i)) = (over, iteration, i) {
            self.gen_iter_at(cursor, i)?;
            // `code_iter_key` decides the key's *kind* (a `Number` position
            // for an array, a `Str` field name for an object) — codegen
            // stays container-agnostic, same as `fn_iter_len`/`fn_iter_at`.
            if let Some(key_slot) = cursor.key_slot {
                self.builder
                    .build_call(
                        self.fn_iter_key,
                        &[key_slot.into(), cursor.container_ptr.into(), i.into()],
                        "",
                    )
                    .map_err(|e| e.to_string())?;
            }
            scope.insert(over.value.clone(), cursor.var_slot);
            if let (Some(key), Some(key_slot)) = (&over.key, cursor.key_slot) {
                scope.insert(key.clone(), key_slot);
            }
        }

        self.env.push(scope);
        self.loop_blocks.push(LoopBlocks {
            exit: after_bb,
            cont: cont_bb,
        });
        self.gen_body(body)?;
        self.loop_blocks.pop();
        self.env.pop();

        // Emitted at whatever block the body *ended* in — after an `if` that
        // is `if_after`, after a `break` it's the dead block `gen_jump` left
        // us in. Either way that's the fall-through path, so it belongs
        // there.
        self.builder
            .build_unconditional_branch(cont_bb)
            .map_err(|e| e.to_string())?;

        self.builder.position_at_end(cont_bb);
        // A loop iteration is a statement boundary too, so queued particles
        // are handed over here rather than waiting for the loop to finish.
        // `cont_bb` is where both the fall-through and every `continue`
        // arrive, which makes it the one place an iteration always passes
        // through.
        //
        // Not inside a handler: a drain there would dispatch a particle into
        // a handler while one is running, and re-entry is what the language
        // forbids — the loop would quietly fill with `Exception`s.
        // `interpreter.rs`'s `drain_between_iterations` makes the same test
        // against `env.active`.
        if self.handler_frame.is_none() {
            let held = match self.emits {
                true => self.trace_call("code_emitted_let_go", &[], true)?,
                false => None,
            };
            self.gen_drain_call()?;
            if let Some(held) = held {
                self.trace_call("code_emitted_hold", &[held.into()], false)?;
            }
        }
        if let Some(cursor) = iteration {
            let current = self
                .builder
                .build_load(self.i64_ty, cursor.counter, "i_cur")
                .map_err(|e| e.to_string())?
                .into_int_value();
            let next = self
                .builder
                .build_int_add(current, self.i64_ty.const_int(1, false), "i_next")
                .map_err(|e| e.to_string())?;
            self.builder
                .build_store(cursor.counter, next)
                .map_err(|e| e.to_string())?;
        }
        self.builder
            .build_unconditional_branch(back_to.unwrap_or(head_bb))
            .map_err(|e| e.to_string())?;
        Ok(head_bb)
    }

    /// Sets up everything `loop ... over` iterates *with*: the snapshot of
    /// the container, its length, the counter, and the slots the value and
    /// key are written into each time round. Split out of `gen_loop` only
    /// so the bare `loop { }` form can skip all of it. "Container" rather
    /// than "array" throughout: this also serves `loop`
    /// over an `Object`, and neither this function nor `gen_loop` needs to
    /// know which — `code_iter_len`/`code_iter_at`/`code_iter_key` are the
    /// only things that branch on it (see `runtime.c`).
    fn gen_loop_cursor(&mut self, over: &LoopOver) -> Result<LoopCursor<'a>, String> {
        // The loop owns its container rather than reading it through
        // whatever slot the expression happened to land in. `gen_expr`
        // returns a *borrowed* pointer for `Expr::Ident`, so iterating `xs`
        // while the body reassigns `xs` would otherwise walk a buffer that
        // had already been released underneath it
        // (`loop_iterable_reassigned.code`). This mirrors the interpreter
        // holding the `Rc` for the loop's duration.
        let evaluated = self.gen_expr(&over.iterable)?;
        let container_ptr = self.alloc_slot("loopcontainer")?;
        self.builder
            .build_call(self.fn_copy, &[container_ptr.into(), evaluated.into()], "")
            .map_err(|e| e.to_string())?;

        let len = self
            .builder
            .build_call(self.fn_iter_len, &[container_ptr.into()], "iterlen")
            .map_err(|e| e.to_string())?
            .try_as_basic_value()
            .left()
            .expect("code_iter_len returns i64, not void")
            .into_int_value();
        // Checked *before* the length is used: a failed `code_iter_len`
        // answers 0, which would otherwise iterate zero times and swallow the
        // error rather than report it.
        self.check_failed()?;

        let counter = self
            .entry_builder()
            .build_alloca(self.i64_ty, "loop_i")
            .map_err(|e| e.to_string())?;
        self.builder
            .build_store(counter, self.i64_ty.const_zero())
            .map_err(|e| e.to_string())?;
        let var_slot = self.alloc_slot("loopvar")?;
        let key_slot = match over.key {
            Some(_) => Some(self.alloc_slot("loopkey")?),
            None => None,
        };
        Ok(LoopCursor {
            container_ptr,
            len,
            counter,
            var_slot,
            key_slot,
        })
    }

    /// A resolved `link`. The module's body runs in a world of its own, and
    /// only what it exported survives that world closing.
    ///
    /// Nothing here is module-specific machinery: the alias case builds an
    /// ordinary object out of the exported names — literally by handing
    /// `gen_expr` an `Expr::Object`, so `alias.name` is the same field access
    /// as any other — and the flatten case re-registers the module's *own*
    /// slots under the enclosing scope. Slots live in `main`'s entry block
    /// (see `alloc_slot`), so they stay valid long after the scope that
    /// introduced them is gone.
    fn gen_import(
        &mut self,
        alias: Option<&str>,
        body: &Body,
        origin: &crate::span::Origin,
    ) -> Result<(), String> {
        // The linked file is a world of its own: a fresh stack, not one
        // stacked on this file's. That is the direction of a link — nothing
        // travels down, so its statements and its handlers cannot name
        // anything out here, and since `export` was removed nothing travels
        // up either. `gen_handler` keeps the bottom frame of whatever stack
        // it finds, which is now exactly the file the handler is written in.
        let enclosing = std::mem::replace(&mut self.env, vec![HashMap::new()]);
        self.sources.push(crate::span::Source::new(origin));
        let importing = self.source.replace(self.sources.len() - 1);
        self.gen_body(body)?;
        self.source = importing;
        self.env = enclosing;

        // An alias binds an empty object — see the interpreter's `Import`
        // arm, which this has to match.
        match alias {
            Some(alias) => self.bind_empty(alias),
            None => Ok(()),
        }
    }

    /// The name of a linked file: an empty object.
    fn bind_empty(&mut self, alias: &str) -> Result<(), String> {
        let object = self.gen_expr(&Expr::Object(ObjectLiteral::default()))?;
        let permanent = self.alloc_slot("module")?;
        self.builder
            .build_call(self.fn_copy, &[permanent.into(), object.into()], "")
            .map_err(|e| e.to_string())?;
        self.bind(alias, permanent);
        Ok(())
    }

    /// A resolved native `link` (`link "x.so" as x` or `link "x.a" as x`).
    /// `Dynamic` opens the module exactly once, at the point the `link`
    /// appears in program order — `code_native_open` aborts (via
    /// `code_runtime_error`) on a bad path, wrong ABI version, or a module
    /// missing a required symbol, so there's nothing here to check; the
    /// returned handle is just remembered under `alias` for `gen_emit` to
    /// call through later.
    ///
    /// `Static` has no handle to open at all — its `<prefix>_code_module_*`
    /// functions are already declared (see `static_native_fns`), so this
    /// just calls the version check and vars lookup, then remembers the
    /// dispatch function directly for `gen_emit`.
    fn gen_import_native(
        &mut self,
        alias: &str,
        path: &str,
        format: &NativeFormat,
        new: bool,
    ) -> Result<(), String> {
        match format {
            NativeFormat::Dynamic => {
                let path_ptr = self.global_str(path, "native_path")?;
                let tail = self.global_str(&module_tail(path, &self.folder), "native_tail")?;
                let program = match self.library {
                    true => self.i8_ptr_ty.const_null(),
                    false => self.global_str(&self.folder.clone(), "program_folder")?,
                };
                // A `.so`'s own links may be given: but for a `link new`.
                let its = match self.gives && self.file == 0 && !new {
                    true => self.global_str(crate::links::written(alias), "its")?,
                    false => self.i8_ptr_ty.const_null(),
                };
                let given = [path_ptr.into(), tail.into(), program.into(), its.into()];
                let handle = self
                    .builder
                    .build_call(self.fn_native_open, &given, "native_handle")
                    .map_err(|e| e.to_string())?
                    .try_as_basic_value()
                    .left()
                    .expect("code_native_open returns i8*, not void")
                    .into_pointer_value();
                // Parked in a global rather than kept as an SSA value: a
                // handler body is a separate function, and `main`'s SSA
                // values don't reach it. `link` is top-level only, so the
                // store always dominates every load.
                let slot = self.module.add_global(
                    self.i8_ptr_ty,
                    None,
                    &format!("_code_native_handle_{alias}"),
                );
                slot.set_initializer(&self.i8_ptr_ty.const_null());
                let slot = slot.as_pointer_value();
                self.builder
                    .build_store(slot, handle)
                    .map_err(|e| e.to_string())?;
                self.native_links
                    .insert(alias.to_string(), NativeLink::Dynamic(slot));
                // The module's exported variables (constants) become an
                // object bound under `alias`, so `alias.name` is ordinary
                // field access — the same binding `gen_import`'s alias uses.
                // The object is built at *runtime* (the module is dlopen'd
                // at runtime, so its variables are only known then), by
                // `code_native_vars_object` reading the module's optional
                // `code_module_vars` export and deep-copying each value out.
                // A module with no such export yields an empty object.
                let permanent = self.alloc_slot("module")?;
                self.builder
                    .build_call(
                        self.fn_native_vars_object,
                        &[handle.into(), permanent.into()],
                        "",
                    )
                    .map_err(|e| e.to_string())?;
                self.bind(alias, permanent);
            }
            NativeFormat::Static { prefix, .. } => {
                // Declared up front in `compile_to_object`, by alias — see
                // `static_native_fns`'s doc comment for why that has to
                // happen before `Gen` exists rather than here.
                let fns = self
                    .static_native_fns
                    .remove(alias)
                    .expect("compile_to_object declared this alias's functions up front");

                let version = self
                    .builder
                    .build_call(fns.abi_version, &[], "static_module_version")
                    .map_err(|e| e.to_string())?
                    .try_as_basic_value()
                    .left()
                    .expect("<prefix>_code_module_abi_version returns i32, not void")
                    .into_int_value();
                let prefix_ptr = self.global_str(prefix, "native_prefix")?;
                self.builder
                    .build_call(
                        self.fn_static_module_check,
                        &[version.into(), prefix_ptr.into()],
                        "",
                    )
                    .map_err(|e| e.to_string())?;

                let vars_ptr = if let Some(vars_fn) = fns.vars {
                    self.builder
                        .build_call(vars_fn, &[], "static_module_vars")
                        .map_err(|e| e.to_string())?
                        .try_as_basic_value()
                        .left()
                        .expect("<prefix>_code_module_vars returns i8*, not void")
                        .into_pointer_value()
                } else {
                    self.i8_ptr_ty.const_null()
                };
                let permanent = self.alloc_slot("module")?;
                self.builder
                    .build_call(
                        self.fn_static_vars_object,
                        &[vars_ptr.into(), permanent.into()],
                        "",
                    )
                    .map_err(|e| e.to_string())?;
                self.bind(alias, permanent);

                // An instance of its own, made where this alias is linked and
                // parked in a global, as the queue is: a handler that emits
                // to it is a function of its own.
                let own = match fns.instances {
                    None => None,
                    Some((make, dispatch)) => {
                        let made = self
                            .builder
                            .build_call(make, &[], "static_instance")
                            .map_err(|e| e.to_string())?
                            .try_as_basic_value()
                            .left()
                            .expect("<prefix>_code_module_instance_new returns i8*, not void")
                            .into_pointer_value();
                        let slot = self.module.add_global(
                            self.i8_ptr_ty,
                            None,
                            &format!("_code_static_instance_{alias}"),
                        );
                        slot.set_initializer(&self.i8_ptr_ty.const_null());
                        let slot = slot.as_pointer_value();
                        self.builder
                            .build_store(slot, made)
                            .map_err(|e| e.to_string())?;
                        Some((slot, dispatch))
                    }
                };

                // A queue of its own, but only if the archive said it would
                // push. A module that never speaks first pays for nothing.
                let set_inbound = fns.set_inbound.map(|all| SetInbound {
                    all,
                    own: fns.instance_set_inbound,
                    numbered: fns.numbered.map(|(set, _)| set),
                });
                let inbound = match set_inbound {
                    None => None,
                    Some(set_inbound) => {
                        let handle = self
                            .builder
                            .build_call(self.fn_static_open, &[], "static_queue")
                            .map_err(|e| e.to_string())?
                            .try_as_basic_value()
                            .left()
                            .expect("code_static_open returns i8*, not void")
                            .into_pointer_value();
                        // Parked in a global for the same reason a `.so`'s
                        // handle is: `_code_drain_inbound` is a separate
                        // function and `main`'s SSA values do not reach it.
                        let slot = self.module.add_global(
                            self.i8_ptr_ty,
                            None,
                            &format!("_code_static_queue_{alias}"),
                        );
                        slot.set_initializer(&self.i8_ptr_ty.const_null());
                        let slot = slot.as_pointer_value();
                        self.builder
                            .build_store(slot, handle)
                            .map_err(|e| e.to_string())?;
                        self.give_queue(&set_inbound, own, handle)?;
                        Some(slot)
                    }
                };

                let base = fns.set_base_hears.map(|set| {
                    let name = format!("_code_static_ear_{alias}");
                    let ear = self.module.add_global(self.i8_ptr_ty, None, &name);
                    ear.set_initializer(&self.i8_ptr_ty.const_null());
                    (ear.as_pointer_value(), set)
                });
                self.native_links.insert(
                    alias.to_string(),
                    NativeLink::Static {
                        base,
                        instance: permanent,
                        dispatch: fns.dispatch,
                        inbound,
                        set_inbound,
                        reply: match fns.numbered {
                            Some((_, reply)) => Some(StaticReply::Numbered(reply)),
                            None => fns.inbound_reply.map(StaticReply::Plain),
                        },
                        own,
                        serving: fns.serving,
                    },
                );
            }
            // Only ever produced by `crates/code-wasm`'s own resolver, which
            // `code build` never runs — see `ast::NativeFormat::JsBridge`.
            NativeFormat::JsBridge => {
                return Err(format!(
                    "internal error: link \"{path}\" (JsBridge) reached codegen"
                ))
            }
        }
        Ok(())
    }

    /// `send particle to core|<alias> [get name]`. The handler call always
    /// writes into a temp slot first, exactly like every other `gen_expr`
    /// call — only *if* `get name` is present does that result get copied
    /// into a fresh permanent slot and bound, the same two-step `gen_let`
    /// already uses. Without `get`, the temp slot is simply never bound to
    /// anything; `emit_cleanup`'s end-of-program sweep still releases it
    /// like any other slot.
    fn gen_emit(
        &mut self,
        particle: &Expr,
        target: &EmitTarget,
        result: Option<&EmitResult>,
        asked: bool,
    ) -> Result<(), String> {
        let given = self.given_for(target);
        if let Some(class) = target.handler(particle).filter(|_| given.is_none()) {
            if self.is_direct(particle, class) {
                return self.gen_direct_emit(particle, class, result, asked);
            }
        }
        let particle_ptr = self.gen_expr(particle)?;
        // Asked once, before the target is even looked at: whether something
        // is a particle has nothing to do with where it was being sent. See
        // `runtime.c`'s `code_check_emittable`, and `interpreter.rs`'s
        // `check_emittable`, which this must match.
        self.builder
            .build_call(self.fn_check_emittable, &[particle_ptr.into()], "")
            .map_err(|e| e.to_string())?;
        self.check_failed()?;
        let trace_id = if self.tracing {
            let name = self.global_str(&target.traced(), "trace_target")?;
            self.trace_call(
                "code_trace_begin",
                &[name.into(), particle_ptr.into()],
                true,
            )?
        } else {
            None
        };
        // The program's own record of this interaction, when it defines
        // `Trace`. At the top of the program an emit *is* an interaction —
        // the root — and nothing to `core` is ever one of its steps. Must
        // match interpreter.rs's `Stmt::Send` arm.
        let flow_id = if self.flows && !matches!(target, EmitTarget::Core) {
            let name = self.global_str(&target.traced(), "flow_target")?;
            let from = if self.handler_frame.is_none() {
                self.global_str("this", "flow_from")?
            } else {
                self.i8_ptr_ty.const_null()
            };
            self.flow_call(
                "code_flow_begin",
                &[name.into(), particle_ptr.into(), from.into()],
                true,
            )?
        } else {
            None
        };
        let temp = self.alloc_temp("emit_result")?;
        // What a module is sent as it is, its contract has a say in: refused,
        // the answer is there and the module does not get it.
        let takes = match (target, particle) {
            (_, Expr::Object(_)) => None,
            (EmitTarget::Module(alias), _) => self.entries.modules.get(alias).cloned(),
            _ => None,
        };
        let answered = match takes {
            Some(takes) => Some(self.gen_module_takes(temp, particle_ptr, &takes)?),
            None => None,
        };
        match target {
            EmitTarget::This | EmitTarget::Base => unreachable!("links.rs settled it"),
            EmitTarget::File(to) => {
                let known = to.handler.as_ref();
                let known = known.and_then(|key| self.handler_fns.get(key).copied());
                let dispatch = known.or_else(|| self.file_dispatch(to.file));
                self.gen_given(given, temp, particle_ptr, |gen| {
                    // Nobody there takes anything: null, as for a class that
                    // one who does would not take.
                    let (to, given) = match dispatch {
                        Some(dispatch) => (dispatch, vec![temp.into(), particle_ptr.into()]),
                        None => (gen.fn_null, vec![temp.into()]),
                    };
                    let called = gen.builder.build_call(to, &given, "");
                    called.map(|_| ()).map_err(|e| e.to_string())
                })?;
            }
            EmitTarget::Core => {
                self.builder
                    .build_call(
                        self.fn_core_dispatch,
                        &[temp.into(), particle_ptr.into()],
                        "",
                    )
                    .map_err(|e| e.to_string())?;
                self.check_failed()?;
            }
            EmitTarget::Module(alias) => {
                // A statically linked alias first — every program that
                // compiled before runtime linking existed takes exactly this
                // path. Only when the name is not one does it become an
                // ordinary variable holding an address (`Stmt::LinkRuntime`),
                // which `verify_defined` has already confirmed is bound
                // somewhere. Must match interpreter.rs's `EmitTarget::Module`
                // arm, which derives the same answer from the same fact.
                if self.native_link(alias).is_none() {
                    let address = self
                        .lookup(alias)
                        .expect("verify_defined checked this name is a linked alias or bound");
                    self.asks(Some(self.file))?;
                    self.builder
                        .build_call(
                            self.fn_runtime_dispatch,
                            &[temp.into(), address.into(), particle_ptr.into()],
                            "",
                        )
                        .map_err(|e| e.to_string())?;
                    self.check_failed()?;
                    self.answered(temp, particle_ptr, target)?;
                    if let Some(id) = trace_id {
                        self.trace_call("code_trace_finish", &[id.into(), temp.into()], false)?;
                    }
                    if let Some(id) = flow_id {
                        self.flow_call("code_flow_finish", &[id.into(), temp.into()], false)?;
                    }
                    self.goes_up(temp, asked)?;
                    return self.bind_emit_result(temp, result);
                }
                self.gen_module_dispatch(alias, Some(self.file), temp, particle_ptr)?;
            }
        }
        self.answered(temp, particle_ptr, target)?;
        if let EmitTarget::Module(alias) = target {
            let said = self.entries.answers(alias, particle);
            self.held_to_contract(temp, particle_ptr, &said)?;
        }
        if let Some(answered) = answered {
            self.builder
                .build_unconditional_branch(answered)
                .map_err(|e| e.to_string())?;
            self.builder.position_at_end(answered);
        }
        if let Some(id) = trace_id {
            self.trace_call("code_trace_finish", &[id.into(), temp.into()], false)?;
        }
        if let Some(id) = flow_id {
            self.flow_call("code_flow_finish", &[id.into(), temp.into()], false)?;
        }
        self.goes_up(temp, asked)?;
        self.bind_emit_result(temp, result)
    }

    /// What the link `alias` of the module numbered `module` is of for both:
    /// this file hears what the module emits to its base, and the module's
    /// own links are of what this one `uses` for them.
    fn gen_uses(
        &mut self,
        alias: &str,
        module: usize,
        uses: &[(String, EmitTarget)],
    ) -> Result<(), String> {
        let emits = self.entries.emits.get(alias).cloned();
        let who = emits.and_then(|emits| self.heard_from_below(Some(&emits)));
        if who.is_none() && uses.is_empty() {
            return Ok(());
        }
        let opened = self.linked_as.get(alias).map_or(alias, String::as_str);
        let opened = opened.to_string();
        let handle = match &self.native_links[&opened] {
            NativeLink::Dynamic(slot) => self
                .builder
                .build_load(self.i8_ptr_ty, *slot, "native_handle")
                .map_err(|e| e.to_string())?
                .into_pointer_value(),
            NativeLink::Static { base, .. } => {
                let (Some((ear, set)), Some(who)) = (*base, who) else {
                    return Ok(());
                };
                let hear = self.hear_fn().as_global_value().as_pointer_value();
                let who = self.i64_ty.const_int(who, false);
                let given = [ear.into(), hear.into(), who.into()];
                let ear = self.runtime_call("code_ear", &given, Some(self.i8_ptr_ty.into()))?;
                let ear = ear.expect("code_ear answers");
                let ty = self.context.void_type();
                let ty = ty.fn_type(&[self.i8_ptr_ty.into(), self.i8_ptr_ty.into()], false);
                let known = self.module.get_function("code_ear_hears");
                let hears =
                    known.unwrap_or_else(|| self.module.add_function("code_ear_hears", ty, None));
                let hears = hears.as_global_value().as_pointer_value();
                self.builder
                    .build_call(set, &[ear.into(), hears.into()], "")
                    .map_err(|e| e.to_string())?;
                return Ok(());
            }
        };
        if let Some(who) = who {
            let hear = self.hear_fn().as_global_value().as_pointer_value();
            let who = self.i64_ty.const_int(who, false);
            let given = [handle.into(), hear.into(), who.into()];
            self.runtime_call("code_native_heard_by", &given, None)?;
        }
        for (its, mine) in uses {
            let mine = self.gen_mine(module, its, mine)?;
            let mine = mine.as_global_value().as_pointer_value();
            let its = self.global_str(its, "its")?;
            let given = [handle.into(), its.into(), mine.into()];
            self.runtime_call("code_native_use", &given, None)?;
        }
        Ok(())
    }

    /// `_code_mine(out, particle)`: what the module numbered `module` is given
    /// as `its`, which is `mine` here.
    fn gen_mine(
        &mut self,
        module: usize,
        its: &str,
        mine: &EmitTarget,
    ) -> Result<FunctionValue<'a>, String> {
        let ty = self.context.void_type();
        let ty = ty.fn_type(&[self.i8_ptr_ty.into(), self.i8_ptr_ty.into()], false);
        let name = format!("_code_mine_{module}_{its}");
        let function = self.module.add_function(&name, ty, None);
        let saved = self.builder.get_insert_block();
        let entry = self.context.append_basic_block(function, "entry");
        self.builder.position_at_end(entry);
        let out = function.get_nth_param(0).expect("out").into_pointer_value();
        let particle = function.get_nth_param(1).expect("particle");
        let particle = particle.into_pointer_value();
        self.builder
            .build_call(self.fn_null, &[out.into()], "")
            .map_err(|e| e.to_string())?;
        match mine {
            EmitTarget::Module(alias) => {
                let library = crate::entry::LIBRARY_ASKS + module;
                self.gen_module_dispatch(alias, Some(library), out, particle)?;
            }
            EmitTarget::File(to) => {
                if let Some(dispatch) = self.file_dispatch(to.file) {
                    self.builder
                        .build_call(dispatch, &[out.into(), particle.into()], "")
                        .map_err(|e| e.to_string())?;
                }
            }
            _ => unreachable!("links.rs settled it"),
        }
        self.builder.build_return(None).map_err(|e| e.to_string())?;
        if let Some(block) = saved {
            self.builder.position_at_end(block);
        }
        Ok(function)
    }

    /// `otherwise`, unless what a module pushed is for a module that is given
    /// what it asked for it: it is that one's then, if it takes it.
    fn gen_for_library(
        &mut self,
        result: PointerValue<'a>,
        particle: PointerValue<'a>,
        otherwise: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<(), String> {
        let libraries = self.entries.libraries.iter();
        let libraries: Vec<(usize, String, Vec<String>)> = libraries
            .map(|(module, one)| (*module, one.alias.clone(), one.takes.clone()))
            .collect();
        if libraries.is_empty() {
            return otherwise(self);
        }
        let of = self.trace_call("code_hearing_library", &[], true)?;
        let of = of.expect("code_hearing_library answers");
        let function = self.current_function();
        let done = self.context.append_basic_block(function, "library_heard");
        for (module, alias, takes) in libraries {
            let takes: Vec<&str> = takes.iter().map(String::as_str).collect();
            let among = self.class_among(particle, &takes)?;
            let number = self.i64_ty.const_int(module as u64, false);
            let meant = self
                .builder
                .build_int_compare(IntPredicate::EQ, of, number, "meant")
                .map_err(|e| e.to_string())?;
            let meant = self
                .builder
                .build_and(meant, among, "for_library")
                .map_err(|e| e.to_string())?;
            let its = self.context.append_basic_block(function, "library");
            let next = self.context.append_basic_block(function, "not_library");
            self.builder
                .build_conditional_branch(meant, its, next)
                .map_err(|e| e.to_string())?;
            self.builder.position_at_end(its);
            self.gen_module_dispatch(&alias, None, result, particle)?;
            self.builder
                .build_unconditional_branch(done)
                .map_err(|e| e.to_string())?;
            self.builder.position_at_end(next);
        }
        otherwise(self)?;
        self.builder
            .build_unconditional_branch(done)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(done);
        Ok(())
    }

    /// Whether who asks a module makes a difference.
    fn askers(&self) -> bool {
        !self.apart.shared.is_empty() || !self.entries.libraries.is_empty()
    }

    /// What this is sent to may be given by who links this library: its name
    /// here.
    fn given_for(&self, target: &EmitTarget) -> Option<String> {
        let EmitTarget::File(to) = target else {
            return None;
        };
        (self.file == 0 && self.given.contains_key(&to.to)).then(|| to.to.clone())
    }

    /// Hands `particle` to what is given as `its`, where something is, and
    /// does `otherwise` where not. What comes back is held to what the file
    /// it is given for answers: this was written with that.
    fn gen_given(
        &mut self,
        its: Option<String>,
        answer: PointerValue<'a>,
        particle: PointerValue<'a>,
        otherwise: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<(), String> {
        let Some(its) = its else {
            return otherwise(self);
        };
        let said = self.given[&its].clone();
        let name = self.global_str(&its, "its")?;
        let mine = self.runtime_call("code_used", &[name.into()], Some(self.i8_ptr_ty.into()))?;
        let mine = mine.expect("code_used answers").into_pointer_value();
        let given = self
            .builder
            .build_is_not_null(mine, "given")
            .map_err(|e| e.to_string())?;
        self.branch_on(
            given,
            |gen| {
                let to = [mine.into(), answer.into(), particle.into()];
                gen.builder
                    .build_call(gen.fn_native_dispatch, &to, "")
                    .map_err(|e| e.to_string())?;
                gen.held_to_contract(answer, particle, &said)
            },
            otherwise,
        )
    }

    /// Calls `name` of the runtime, which answers an `answer`.
    fn runtime_call(
        &self,
        name: &str,
        given: &[inkwell::values::BasicMetadataValueEnum<'a>],
        answer: Option<inkwell::types::BasicTypeEnum<'a>>,
    ) -> Result<Option<inkwell::values::BasicValueEnum<'a>>, String> {
        use inkwell::types::BasicType;
        let known = self.module.get_function(name);
        let function = known.unwrap_or_else(|| {
            let takes: Vec<inkwell::types::BasicMetadataTypeEnum<'a>> = given
                .iter()
                .map(|one| match one {
                    inkwell::values::BasicMetadataValueEnum::IntValue(n) => n.get_type().into(),
                    _ => self.i8_ptr_ty.into(),
                })
                .collect();
            let ty = match answer {
                Some(answer) => answer.fn_type(&takes, false),
                None => self.context.void_type().fn_type(&takes, false),
            };
            self.module.add_function(name, ty, None)
        });
        let called = self.builder.build_call(function, given, "");
        Ok(called
            .map_err(|e| e.to_string())?
            .try_as_basic_value()
            .left())
    }

    /// That this file hears what the module behind `handle` emits to its
    /// base: `classes`, of which it takes some.
    fn heard_from_below(&mut self, classes: Option<&[String]>) -> Option<u64> {
        let own = self.apart.handled(self.file);
        let own = own.map(|(class, _)| class.to_string());
        let mut own: Vec<String> = own
            .filter(|class| classes.is_none_or(|classes| classes.contains(class)))
            .collect();
        own.sort();
        if own.is_empty() {
            return None;
        }
        Some(self.heard_as(Heard::Base(self.file, own)))
    }

    /// What `_code_hear` knows `to` by.
    fn heard_as(&mut self, to: Heard) -> u64 {
        let who = match self.heard.iter().position(|known| *known == to) {
            Some(who) => who,
            None => {
                self.heard.push(to);
                self.heard.len() - 1
            }
        };
        who as u64
    }

    /// The module linked as `alias` at the top level of a file.
    fn native_link(&self, alias: &str) -> Option<&NativeLink<'a>> {
        let opened = self.linked_as.get(alias).map_or(alias, String::as_str);
        self.native_links.get(opened)
    }

    fn static_asked(&self) -> FunctionValue<'a> {
        let known = self.module.get_function("code_static_asked");
        let ptr = self.i8_ptr_ty;
        let ty = ptr.fn_type(&[ptr.into()], false);
        known.unwrap_or_else(|| self.module.add_function("code_static_asked", ty, None))
    }

    /// Hands a `.a` the `queue` it pushes into. The pusher is *this*
    /// runtime's, which is also the module's — there is only one.
    fn give_queue(
        &self,
        set: &SetInbound<'a>,
        own: Option<(PointerValue<'a>, FunctionValue<'a>)>,
        queue: PointerValue<'a>,
    ) -> Result<(), String> {
        let emit = self.fn_emit_inbound.as_global_value().as_pointer_value();
        // Its own instance takes its own queue, so a second alias does not
        // replace the first's.
        match (own, set.own) {
            (Some((instance, _)), Some(set_own)) => {
                let instance = self
                    .builder
                    .build_load(self.i8_ptr_ty, instance, "own_instance")
                    .map_err(|e| e.to_string())?;
                let given = [instance.into(), queue.into(), emit.into()];
                self.builder.build_call(set_own, &given, "")
            }
            _ => {
                let given = [queue.into(), emit.into()];
                self.builder.build_call(set.all, &given, "")
            }
        }
        .map_err(|e| e.to_string())?;
        if let Some(numbered) = set.numbered {
            let emit = self.fn_emit_inbound_to.as_global_value().as_pointer_value();
            self.builder
                .build_call(numbered, &[queue.into(), emit.into()], "")
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// What goes to a module next is from `file`, if one names the module:
    /// what the module says to it later is for that one. Of no matter where
    /// every class has one handler. Must match `interpreter.rs`'s `asks`.
    fn asks(&self, file: Option<usize>) -> Result<(), String> {
        if !self.askers() {
            return Ok(());
        }
        let file = file.map_or(-1, |file| file as i64);
        let file = self.i64_ty.const_int(file as u64, true);
        self.trace_call("code_asks", &[file.into()], false)?;
        Ok(())
    }

    /// Hands `particle` to the module linked as `alias` at the top level,
    /// from `file`.
    fn gen_module_dispatch(
        &mut self,
        alias: &str,
        file: Option<usize>,
        temp: PointerValue<'a>,
        particle_ptr: PointerValue<'a>,
    ) -> Result<(), String> {
        let link = self.native_link(alias).expect("its callers asked");
        match link {
            NativeLink::Dynamic(slot) => {
                self.asks(file)?;
                let handle = self
                    .builder
                    .build_load(self.i8_ptr_ty, *slot, "native_handle")
                    .map_err(|e| e.to_string())?
                    .into_pointer_value();
                self.builder
                    .build_call(
                        self.fn_native_dispatch,
                        &[handle.into(), temp.into(), particle_ptr.into()],
                        "",
                    )
                    .map_err(|e| e.to_string())?;
            }
            NativeLink::Static {
                dispatch,
                instance,
                own,
                inbound,
                set_inbound,
                ..
            } => {
                // The page's half of a module asks who it is for itself.
                if self.web_instance.is_some() {
                    self.asks(file)?;
                }
                let speaks = inbound.as_ref().zip(set_inbound.as_ref());
                if let (true, Some((queue, set_inbound))) = (self.askers(), speaks) {
                    self.asks(file)?;
                    let handle = self
                        .builder
                        .build_load(self.i8_ptr_ty, *queue, "static_queue")
                        .map_err(|e| e.to_string())?;
                    let queue = self
                        .builder
                        .build_call(self.static_asked(), &[handle.into()], "queue")
                        .map_err(|e| e.to_string())?
                        .try_as_basic_value()
                        .left()
                        .expect("code_static_asked returns i8*")
                        .into_pointer_value();
                    self.give_queue(set_inbound, *own, queue)?;
                }
                // Restore the caller's identity after nested dispatch:
                // a browser half can ask this program another question.
                let previous = if let Some(slot) = self.web_instance {
                    let previous = self
                        .builder
                        .build_load(self.i8_ptr_ty, slot, "previous_instance")
                        .map_err(|e| e.to_string())?;
                    self.builder
                        .build_store(slot, *instance)
                        .map_err(|e| e.to_string())?;
                    Some((slot, previous))
                } else {
                    None
                };
                match own {
                    Some((slot, instance_dispatch)) => {
                        let own_instance = self
                            .builder
                            .build_load(self.i8_ptr_ty, *slot, "own_instance")
                            .map_err(|e| e.to_string())?;
                        self.builder
                            .build_call(
                                *instance_dispatch,
                                &[own_instance.into(), temp.into(), particle_ptr.into()],
                                "",
                            )
                            .map_err(|e| e.to_string())?;
                    }
                    None => {
                        self.builder
                            .build_call(*dispatch, &[temp.into(), particle_ptr.into()], "")
                            .map_err(|e| e.to_string())?;
                    }
                }
                if let Some((slot, previous)) = previous {
                    self.builder
                        .build_store(slot, previous)
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        Ok(())
    }

    /// Holds what a module answered to what it `said` it would
    /// (`code_module_answers`).
    fn held_to_contract(
        &mut self,
        answer: PointerValue<'a>,
        particle: PointerValue<'a>,
        said: &[Rc<crate::entry::Answered>],
    ) -> Result<(), String> {
        let mut table = Vec::new();
        for one in said {
            let class = self.global_str(&one.class, "class")?;
            let who = self.global_str(&one.who, "who")?;
            let says = self.global_str(&one.says, "says")?;
            for answer in &one.answers {
                let node = self.type_node(&match answer.open {
                    true => Label::Open(answer.fields.clone()),
                    false => Label::Fields(answer.fields.clone()),
                });
                let broken = answer
                    .fields
                    .iter()
                    .map(|(field, label)| {
                        let fault = crate::entry::broken(&one.who, field, label);
                        self.global_str(&fault, "broken")
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                let answered = self.global_str(&answer.class, "class")?;
                let broken = self.pointer_table(&broken);
                table.extend([class, answered, node, broken, who, says]);
            }
            if one.others {
                let none = self.i8_ptr_ty.const_null();
                table.extend([class, none, none, none, who, says]);
            }
        }
        if table.is_empty() {
            return Ok(());
        }
        let count = self.i32_ty.const_int(table.len() as u64 / 6, false);
        let table = self.pointer_table(&table);
        self.builder
            .build_call(
                self.fn_module_answers,
                &[answer.into(), particle.into(), table.into(), count.into()],
                "",
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Puts an Exception in the place of the null of whoever had nothing to
    /// say to `particle` (`code_no_answer`).
    fn answered(
        &mut self,
        answer: PointerValue<'a>,
        particle: PointerValue<'a>,
        target: &EmitTarget,
    ) -> Result<(), String> {
        let from = target.traced();
        let from = self.global_str(crate::trace::named(&from), "from")?;
        let null = self.has_tag(answer, crate::ast::ValueKind::Null.tag())?;
        self.branch_on(
            null,
            |gen| {
                gen.builder
                    .build_call(
                        gen.fn_no_answer,
                        &[answer.into(), particle.into(), from.into()],
                        "",
                    )
                    .map_err(|e| e.to_string())?;
                Ok(())
            },
            |_| Ok(()),
        )
    }

    /// The answer of an emit nobody under it `asked` about a failure: when it
    /// is one, the statement fails with it (`code_goes_up`). Most answers are
    /// known not to be by a look at the tag.
    fn goes_up(&mut self, answer: PointerValue<'a>, asked: bool) -> Result<(), String> {
        if asked {
            return Ok(());
        }
        let object = self.has_tag(answer, crate::ast::ValueKind::Object.tag())?;
        self.branch_on(
            object,
            |gen| {
                gen.builder
                    .build_call(gen.fn_goes_up, &[answer.into()], "")
                    .map_err(|e| e.to_string())?;
                gen.check_failed()
            },
            |_| Ok(()),
        )
    }

    /// Asks `code_module_takes` whether a module takes `particle`, and goes on
    /// where it does. Where it does not, `out` has the answer, and the block
    /// that comes after the module's is where it goes: the one returned.
    fn gen_module_takes(
        &mut self,
        out: PointerValue<'a>,
        particle: PointerValue<'a>,
        takes: &[crate::entry::Taken],
    ) -> Result<inkwell::basic_block::BasicBlock<'a>, String> {
        let mut table = Vec::with_capacity(takes.len() * 4);
        for taken in takes {
            let label = match taken.open {
                true => Label::Open(taken.fields.clone()),
                false => Label::Fields(taken.fields.clone()),
            };
            let node = self.type_node(&label);
            let asks = taken
                .fields
                .iter()
                .map(|(field, label)| {
                    self.global_str(&crate::entry::asks(&taken.taker, field, label), "asks")
                })
                .collect::<Result<Vec<_>, String>>()?;
            table.push(self.global_str(&taken.class, "class")?);
            table.push(node);
            table.push(self.pointer_table(&asks));
            table.push(self.global_str(&taken.taker, "taker")?);
        }
        let count = self.i32_ty.const_int(takes.len() as u64, false);
        let table = self.pointer_table(&table);
        let taken = self
            .builder
            .build_call(
                self.fn_module_takes,
                &[out.into(), particle.into(), table.into(), count.into()],
                "taken",
            )
            .map_err(|e| e.to_string())?
            .try_as_basic_value()
            .left()
            .expect("code_module_takes returns i32")
            .into_int_value();
        let taken = self
            .builder
            .build_int_compare(IntPredicate::NE, taken, self.i32_ty.const_zero(), "taken")
            .map_err(|e| e.to_string())?;
        let within = self.current_function();
        let goes = self.context.append_basic_block(within, "taken");
        let answered = self.context.append_basic_block(within, "answered");
        self.builder
            .build_conditional_branch(taken, goes, answered)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(goes);
        Ok(answered)
    }

    /// Whether a `send Class { … }` to the handler by the name `class` can
    /// call it directly: one that always answers, every key written down and
    /// none twice, and nothing recording the particle (tracing, `Trace`
    /// flows). Otherwise it is sent the old way.
    fn is_direct(&self, particle: &Expr, class: &str) -> bool {
        if self.tracing || self.flows {
            return false;
        }
        let Expr::Object(fields) = particle else {
            return false;
        };
        if !self.direct_fns.contains_key(class) || self.silent.contains(class) {
            return false;
        }
        let mut seen = HashSet::new();
        for (key, _) in fields {
            match key {
                FieldKey::Literal(name) if seen.insert(name.as_str()) => {}
                _ => return false,
            }
        }
        true
    }

    /// `send Class { … } to this` as a call to `_code_direct_Class`: the
    /// field values go straight to the handler, and no particle is built,
    /// checked, matched, searched or released. Fields are evaluated in the
    /// order written, as building the particle did; one the handler does not
    /// take is evaluated and dropped, one it takes that is not written stays
    /// null — what `code_field` read from the particle.
    fn gen_direct_emit(
        &mut self,
        particle: &Expr,
        class: &str,
        result: Option<&EmitResult>,
        asked: bool,
    ) -> Result<(), String> {
        let Expr::Object(fields) = particle else {
            unreachable!("direct_class looked");
        };
        let (function, params) = self.direct_fns[class].clone();
        let args_buf = if params.is_empty() {
            None
        } else {
            Some(self.alloc_temp_buffer(params.len() as u64, "emitargs")?)
        };
        // The class, first, is a field like the others to a handler that
        // lists it, and nothing to do for one that does not.
        let first = usize::from(!params.iter().any(|param| param == "_class"));
        for (key, value) in fields.iter().skip(first) {
            let FieldKey::Literal(name) = key else {
                unreachable!("direct_class looked");
            };
            match (params.iter().position(|p| p == name), args_buf) {
                (Some(at), Some(buf)) => {
                    let dest = self.slot_at(buf, at as u64, "emitarg")?;
                    self.hand_value(dest, value)?;
                }
                _ => {
                    let value_mark = self.temps.len();
                    self.gen_expr(value)?;
                    self.clear_temps_from(value_mark)?;
                    self.bound_block()?;
                }
            }
        }
        let temp = self.alloc_temp("emit_result")?;
        // Where a handler with an answer shape writes its answer's fields:
        // the variable's own slots when the answer is only ever read field by
        // field (`kinds::Kinds::answers`), a scratch buffer otherwise.
        let shape = self.answer_shapes.get(class).cloned();
        let kept_name = match (&shape, result) {
            (Some(_), Some(EmitResult::Whole(name))) if self.answer_kept(name) => {
                Some(name.clone())
            }
            _ => None,
        };
        let site = result.map_or(0, |r| r as *const EmitResult as usize);
        let answer_buf = match &shape {
            Some((_, keys)) if kept_name.is_some() => {
                let len = keys.len() as u64 + 1;
                Some(self.binding_slot((site, 1), |gen| gen.alloc_buffer(len, "answer"))?)
            }
            Some((_, keys)) => Some(self.alloc_temp_buffer(keys.len() as u64 + 1, "answer")?),
            None => None,
        };
        let answer_arg = match answer_buf {
            Some(buf) => self.slot_at(buf, 1, "answerslots")?,
            None => self.i8_ptr_ty.const_null(),
        };
        let mut args: Vec<inkwell::values::BasicMetadataValueEnum> =
            vec![temp.into(), answer_arg.into()];
        for (at, param) in params.iter().enumerate() {
            let buf = args_buf.expect("a buffer when there are fields");
            let slot = self.slot_at(buf, at as u64, "emitarg")?;
            // Not written: null, as reading it from the particle answered.
            // Said outright, because a pooled temporary is not always clear.
            let written = fields
                .iter()
                .any(|(key, _)| matches!(key, FieldKey::Literal(name) if name == param));
            if !written {
                self.builder
                    .build_call(self.fn_null, &[slot.into()], "")
                    .map_err(|e| e.to_string())?;
            }
            args.push(slot.into());
        }
        // What this emit is not sure to give of what the handler asks.
        let sure = self.entries.given.get(&(particle as *const Expr as usize));
        let unsure: Vec<(usize, Label)> = self
            .entries
            .asked
            .get(class)
            .into_iter()
            .flatten()
            .filter(|(at, _)| !sure.is_some_and(|sure| sure.contains(at)))
            .cloned()
            .collect();
        let given: Vec<(PointerValue<'a>, Label, String)> = unsure
            .into_iter()
            .map(|(at, label)| {
                let buf = args_buf.expect("a buffer when there are fields");
                let slot = self.slot_at(buf, at as u64, "emitarg")?;
                Ok((slot, label, params[at].clone()))
            })
            .collect::<Result<_, String>>()?;
        // `code check` refuses it; this is for a run without the check.
        let more = fields
            .iter()
            .filter_map(|(key, _)| key.as_literal())
            .find(|key| *key != "_class" && !params.iter().any(|param| param == key))
            .filter(|_| !self.open_handlers.contains(class))
            .map_or(More::None, More::Known);
        let answered = self.call_taken(class, function, &args, temp, &given, more)?;
        if let Some(buf) = args_buf {
            self.settle_temp(buf, params.len() as u64)?;
        }
        self.goes_up(temp, asked)?;
        let (Some((answer_class, keys)), Some(buf)) = (shape, answer_buf) else {
            self.bind_emit_result(temp, result)?;
            return self.settle_temp(temp, 1);
        };
        let Some(name) = kept_name else {
            self.answer_object_if(answered, temp, &answer_class, &keys, buf)?;
            self.bind_emit_result(temp, result)?;
            return self.settle_temp(temp, 1);
        };
        // Kept as fields: the flag says whether they are the answer. When
        // they are not (an Exception, a handler that fell off its end) the
        // answer is an ordinary value in the variable's slot, as always.
        let flag = self.binding_slot((site, 2), |gen| gen.alloc_flag())?;
        self.builder
            .build_store(flag, answered)
            .map_err(|e| e.to_string())?;
        let slot = self.binding_slot((site, 0), |gen| gen.alloc_slot("var"))?;
        let function = self.current_function();
        let whole = self.context.append_basic_block(function, "answerwhole");
        let done = self.context.append_basic_block(function, "answerdone");
        let in_slots = self
            .builder
            .build_int_compare(
                IntPredicate::NE,
                answered,
                self.i32_ty.const_zero(),
                "inslots",
            )
            .map_err(|e| e.to_string())?;
        self.builder
            .build_conditional_branch(in_slots, done, whole)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(whole);
        self.builder
            .build_call(self.fn_copy, &[slot.into(), temp.into()], "")
            .map_err(|e| e.to_string())?;
        self.builder
            .build_unconditional_branch(done)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(done);
        self.settle_temp(temp, 1)?;
        self.split_answers
            .insert(slot, SplitAnswer { flag, buf, keys });
        self.bind(&name, slot);
        Ok(())
    }

    /// Whether `name`, in the function being generated, is an answer that
    /// may be kept as its fields (`kinds::Kinds::answers`). Never inside a
    /// module's body: only the program's own top level and handlers.
    fn answer_kept(&self, name: &str) -> bool {
        match &self.current_handler {
            Some(class) => self
                .kinds
                .answers
                .get(class)
                .is_some_and(|names| names.contains(name)),
            None => self.file == 0 && self.kinds.answers_top.contains(name),
        }
    }

    /// An `i32` that lives as long as the function: a global in `main`
    /// (whose slots are globals), an alloca in a handler.
    fn alloc_flag(&mut self) -> Result<PointerValue<'a>, String> {
        if self.handler_frame.is_none() {
            let name = format!("_code_flag_{}", self.global_count);
            self.global_count += 1;
            let global = self.module.add_global(self.i32_ty, None, &name);
            global.set_initializer(&self.i32_ty.const_zero());
            global.set_linkage(inkwell::module::Linkage::Private);
            return Ok(global.as_pointer_value());
        }
        let ptr = self
            .entry_builder()
            .build_alloca(self.i32_ty, "answerflag")
            .map_err(|e| e.to_string())?;
        self.entry_builder()
            .build_store(ptr, self.i32_ty.const_zero())
            .map_err(|e| e.to_string())?;
        Ok(ptr)
    }

    /// When `answered` says the answer is in `buf`'s slots (from slot 1),
    /// builds the object the handler's `return` would have built into
    /// `out` — class first, then the keys in order — and clears the slots.
    fn answer_object_if(
        &mut self,
        answered: IntValue<'a>,
        out: PointerValue<'a>,
        class: &str,
        keys: &[String],
        buf: PointerValue<'a>,
    ) -> Result<(), String> {
        let function = self.current_function();
        let build = self.context.append_basic_block(function, "answerbuild");
        let done = self.context.append_basic_block(function, "answerbuilt");
        let in_slots = self
            .builder
            .build_int_compare(
                IntPredicate::NE,
                answered,
                self.i32_ty.const_zero(),
                "inslots",
            )
            .map_err(|e| e.to_string())?;
        self.builder
            .build_conditional_branch(in_slots, build, done)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(build);
        let class_value = self.str_constant(class);
        let first = self.slot_at(buf, 0, "answerclass")?;
        self.builder
            .build_call(self.fn_copy, &[first.into(), class_value.into()], "")
            .map_err(|e| e.to_string())?;
        let mut order = vec!["_class".to_string()];
        order.extend(keys.iter().cloned());
        let shape = self.shape_keys(&order);
        self.builder
            .build_call(
                self.fn_object_literal,
                &[
                    out.into(),
                    shape.into(),
                    buf.into(),
                    self.i64_ty.const_int(order.len() as u64, false).into(),
                ],
                "",
            )
            .map_err(|e| e.to_string())?;
        for at in 0..order.len() as u64 {
            let slot = self.slot_at(buf, at, "answerclear")?;
            self.builder
                .build_call(self.fn_clear, &[slot.into()], "")
                .map_err(|e| e.to_string())?;
        }
        self.builder
            .build_unconditional_branch(done)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(done);
        Ok(())
    }

    /// `name.field` for an answer kept as its fields: the field's slot when
    /// the flag says the fields are the answer (null for a key the shape
    /// does not have), the ordinary read of the variable otherwise.
    fn split_field(
        &mut self,
        slot: PointerValue<'a>,
        split: &SplitAnswer<'a>,
        field: &str,
    ) -> Result<PointerValue<'a>, String> {
        let function = self.current_function();
        let kept = self.context.append_basic_block(function, "keptfield");
        let whole = self.context.append_basic_block(function, "wholefield");
        let merge = self.context.append_basic_block(function, "field");
        let flag = self
            .builder
            .build_load(self.i32_ty, split.flag, "answered")
            .map_err(|e| e.to_string())?
            .into_int_value();
        let in_slots = self
            .builder
            .build_int_compare(IntPredicate::NE, flag, self.i32_ty.const_zero(), "inslots")
            .map_err(|e| e.to_string())?;
        self.builder
            .build_conditional_branch(in_slots, kept, whole)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(kept);
        let kept_ptr = match split.keys.iter().position(|k| k == field) {
            Some(at) => self.slot_at(split.buf, at as u64 + 1, "keptslot")?,
            None => self.null_constant(),
        };
        self.builder
            .build_unconditional_branch(merge)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(whole);
        let found = self.field_ref(slot, field)?;
        let whole_end = self.builder.get_insert_block().expect("in a block");
        self.builder
            .build_unconditional_branch(merge)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(merge);
        let phi = self
            .builder
            .build_phi(self.i8_ptr_ty, "field")
            .map_err(|e| e.to_string())?;
        phi.add_incoming(&[(&kept_ptr, kept), (&found, whole_end)]);
        Ok(phi.as_basic_value().into_pointer_value())
    }

    /// A constant null `CodeValue`, made once.
    fn null_constant(&mut self) -> PointerValue<'a> {
        if let Some(ptr) = self.null_value {
            return ptr;
        }
        let ty = self.context.struct_type(
            &[self.i32_ty.into(), self.i32_ty.into(), self.i64_ty.into()],
            false,
        );
        let global = self.module.add_global(ty, None, "nullvalue");
        global.set_initializer(&ty.const_named_struct(&[
            self.i32_ty.const_int(CODE_NULL_TAG, false).into(),
            self.i32_ty.const_zero().into(),
            self.i64_ty.const_zero().into(),
        ]));
        global.set_constant(true);
        global.set_alignment(VALUE_ALIGN);
        global.set_linkage(inkwell::module::Linkage::Private);
        let ptr = global.as_pointer_value();
        self.null_value = Some(ptr);
        ptr
    }

    /// `base.field` through `code_field_ref`, with this read's own memory of
    /// where the field was last time, and the failure check after.
    fn field_ref(
        &mut self,
        base: PointerValue<'a>,
        field: &str,
    ) -> Result<PointerValue<'a>, String> {
        let name = self.global_str(field, "fieldname")?;
        let hash = self
            .context
            .i32_type()
            .const_int(u64::from(key_hash(field)), false);
        let guess = self.module.add_global(self.i64_ty, None, "fieldguess");
        guess.set_initializer(&self.i64_ty.const_zero());
        guess.set_linkage(inkwell::module::Linkage::Private);
        let found = self
            .builder
            .build_call(
                self.fn_field_ref,
                &[
                    base.into(),
                    name.into(),
                    hash.into(),
                    guess.as_pointer_value().into(),
                ],
                "fieldref",
            )
            .map_err(|e| e.to_string())?
            .try_as_basic_value()
            .left()
            .expect("code_field_ref returns a pointer")
            .into_pointer_value();
        self.check_failed()?;
        Ok(found)
    }

    /// A call into `runtime.c`'s `code_flow_*`, declared on first use — the
    /// same shape `trace_call` has, and only ever emitted into a program that
    /// defines `Trace`.
    fn flow_call(
        &self,
        name: &str,
        args: &[inkwell::values::BasicMetadataValueEnum<'a>],
        returns_id: bool,
    ) -> Result<Option<IntValue<'a>>, String> {
        self.trace_call(name, args, returns_id)
    }

    /// Switches recording on at the start of `main`, and tells the runtime
    /// which classes this program answers: a pushed particle nobody answers
    /// is dropped, and a dropped particle is no interaction.
    fn gen_flows_on(&mut self) -> Result<(), String> {
        if !self.flows {
            return Ok(());
        }
        if self.flows_self {
            self.flow_call("code_flow_on", &[], false)?;
        }
        let keys = self.handler_fns.keys();
        let classes = keys.map(|key| crate::links::written(key).to_string());
        let classes: std::collections::BTreeSet<String> = classes.collect();
        for class in classes {
            let name = self.global_str(&class, "flow_handles")?;
            self.flow_call("code_flow_handles", &[name.into()], false)?;
        }
        Ok(())
    }

    /// Only traced executable objects contain these calls. Handler depth is
    /// independent of dispatch count (missing handlers do not enter a frame).
    fn trace_call(
        &self,
        name: &str,
        args: &[inkwell::values::BasicMetadataValueEnum<'a>],
        returns_id: bool,
    ) -> Result<Option<IntValue<'a>>, String> {
        let types: Vec<inkwell::types::BasicMetadataTypeEnum<'a>> = args
            .iter()
            .map(|arg| match arg {
                inkwell::values::BasicMetadataValueEnum::IntValue(_) => {
                    self.context.i64_type().into()
                }
                _ => self.i8_ptr_ty.into(),
            })
            .collect();
        let ty = if returns_id {
            self.context.i64_type().fn_type(&types, false)
        } else {
            self.context.void_type().fn_type(&types, false)
        };
        let function = self
            .module
            .get_function(name)
            .unwrap_or_else(|| self.module.add_function(name, ty, None));
        let call = self
            .builder
            .build_call(function, args, "")
            .map_err(|e| e.to_string())?;
        Ok(if returns_id {
            Some(call.try_as_basic_value().left().unwrap().into_int_value())
        } else {
            None
        })
    }

    /// The `get` clause: the answer whole under one name, or its fields under
    /// theirs, or nothing at all.
    ///
    /// A destructured field goes through the same `code_field` a `.`
    /// compiles to, so `get { value }` fails exactly where
    /// `get r` + `let value = r.value` fails — an answer that is not an
    /// object — and answers null exactly where that would, for a field the
    /// particle does not carry. `interpreter.rs`'s `Stmt::Send` arm states
    /// the same two rules in its own words.
    fn bind_emit_result(
        &mut self,
        temp: PointerValue<'a>,
        result: Option<&EmitResult>,
    ) -> Result<(), String> {
        match result {
            Some(EmitResult::Whole(name)) => {
                let key = (result.map_or(0, |r| r as *const EmitResult as usize), 0);
                let permanent = self.binding_slot(key, |gen| gen.alloc_slot("var"))?;
                self.builder
                    .build_call(self.fn_copy, &[permanent.into(), temp.into()], "")
                    .map_err(|e| e.to_string())?;
                self.bind(name, permanent);
            }
            Some(EmitResult::Fields(fields)) => {
                for (at, entry) in fields.iter().enumerate() {
                    let key = (result.map_or(0, |r| r as *const EmitResult as usize), at);
                    let permanent = self.binding_slot(key, |gen| gen.alloc_slot("var"))?;
                    let key = self.global_str(&entry.field, "fieldname")?;
                    self.builder
                        .build_call(
                            self.fn_field,
                            &[permanent.into(), temp.into(), key.into()],
                            "",
                        )
                        .map_err(|e| e.to_string())?;
                    self.check_failed()?;
                    if let Some(label) = &entry.annotation {
                        let says = crate::held::expects(&entry.field, label);
                        let value = Val::Boxed(permanent);
                        self.hold(value, label, &says, &entry.field, Some(temp))?;
                    }
                    self.bind(&entry.name, permanent);
                }
            }
            None => {}
        }
        Ok(())
    }

    /// Registers `slot` under `name` in the current scope, shadowing any
    /// outer same-named binding for the scope's lifetime — the same rule
    /// `interpreter::Environment::declare` follows.
    fn bind(&mut self, name: &str, slot: PointerValue<'a>) {
        self.env.last_mut().unwrap().insert(name.to_string(), slot);
    }

    /// Hands the runtime this program's dispatch chain, so a guest linked
    /// while the program runs can have its own `link`s answered by this
    /// program's handlers (`code_abi.h` item 10).
    ///
    /// A no-op in a program that defines no handlers: there would be nothing
    /// to ask, and the runtime already treats "no chain" as "offers
    /// nothing".
    /// Whether the program has a handler for `class`.
    fn handles(&self, class: &str) -> bool {
        self.handler_fns.contains_key(class) || self.apart.shared.contains_key(class)
    }

    fn gen_publish_dispatch(&mut self) -> Result<(), String> {
        let Some(dispatch) = self.dispatch_fn else {
            return Ok(());
        };
        let ptr = dispatch.as_global_value().as_pointer_value();
        let takes_failures = self.handles("Exception");
        let takes_failures = self.i32_ty.const_int(takes_failures.into(), false);
        self.builder
            .build_call(
                self.fn_set_program_dispatch,
                &[ptr.into(), takes_failures.into()],
                "",
            )
            .map_err(|e| e.to_string())?;
        if let Some(all) = self.hears_all() {
            let all = all.as_global_value().as_pointer_value();
            self.trace_call("code_set_program_hears", &[all.into()], false)?;
        }
        Ok(())
    }

    /// `link <expr> as <name>` inside a handler — see
    /// `ast::Stmt::LinkRuntime`.
    ///
    /// Nothing here is parked in a global, which is the whole difference
    /// from `gen_import_native`. That one stores a handle in a module-level
    /// slot because the alias is a compile-time name every `send` to it can
    /// address directly. Here the alias is an ordinary binding holding an
    /// address value, so it lives in a slot like any other `let` — and the
    /// same `link new` running twice opens two modules and binds two
    /// different addresses, which a global could not represent.
    fn gen_link_runtime(&mut self, alias: &str, path: &Expr, new: bool) -> Result<(), String> {
        let path_ptr = self.gen_expr(path)?;
        let temp = self.alloc_temp("module_address")?;
        let name = self.global_str(alias, "link_name")?;
        let fresh = self.i32_ty.const_int(u64::from(new), false);
        // What it emits to its base is not known before it is opened.
        let (hear, who) = match self.heard_from_below(None) {
            Some(who) => (self.hear_fn().as_global_value().as_pointer_value(), who),
            None => (self.i8_ptr_ty.const_null(), 0),
        };
        let who = self.i64_ty.const_int(who, false);
        self.builder
            .build_call(
                self.fn_runtime_link,
                &[
                    temp.into(),
                    path_ptr.into(),
                    name.into(),
                    fresh.into(),
                    hear.into(),
                    who.into(),
                ],
                "",
            )
            .map_err(|e| e.to_string())?;
        // Before the binding: a failed link leaves `temp` null, and the
        // landing block this jumps to turns the failure into an `Exception`
        // rather than binding a name to nothing.
        self.check_failed()?;
        let permanent = self.alloc_slot("var")?;
        self.builder
            .build_call(self.fn_copy, &[permanent.into(), temp.into()], "")
            .map_err(|e| e.to_string())?;
        self.bind(alias, permanent);
        Ok(())
    }

    /// Bare `name = value` (no `let`) — reassigns an existing binding.
    /// `verify_defined` already guarantees `name` is bound somewhere before
    /// codegen ever runs, so `lookup` here can't miss.
    /// `name = value`: into the visible slot if there is one, otherwise a
    /// fresh slot bound here. Must match `interpreter::Environment::set` —
    /// nothing may shadow a visible name (`verify.rs` refuses that), so the
    /// two cases can never both apply.
    fn gen_assign(&mut self, name: &str, value: &Expr) -> Result<(), String> {
        let site = value as *const Expr as usize;
        if self.take_last_sites.contains(&site) && !self.scalar_names.contains_key(name) {
            let Expr::Index(array, _) = value else {
                unreachable!("last-element site")
            };
            let source = self.gen_expr(array)?;
            let out = match self.lookup(name) {
                Some(slot) => slot,
                None => {
                    let slot = self.binding_slot((site, 0), |gen| gen.alloc_slot("var"))?;
                    self.bind(name, slot);
                    slot
                }
            };
            return self.gen_take_last(out, source);
        }

        // `fishes[5].x = v` changes the variable's own value, level by level
        // where nothing else holds it, instead of rebuilding it.
        // `stack = stack[0, length - 1)` cuts the variable's own list where
        // it stands when nothing else holds it, rather than copying the part
        // that is kept.
        if let Expr::Slice {
            value: whole,
            from,
            to,
        } = value
        {
            if let (Expr::Ident(read), Some(slot)) = (&**whole, self.lookup(name)) {
                if read == name && !self.scalar_slots.contains_key(&slot) {
                    // `stack = stack[0, length - 1)`, a pop: the last
                    // element let go where it stands, no bounds to build.
                    if **from == Expr::Number(0.0)
                        && matches!(&**to, Expr::Binary(length, BinOp::Sub, one)
                            if **one == Expr::Number(1.0)
                                && matches!(&**length, Expr::LengthOf(measured) if **measured == **whole))
                    {
                        return self.gen_drop_last(slot);
                    }
                    let from = self.gen_expr(from)?;
                    let to = self.gen_expr(to)?;
                    self.builder
                        .build_call(
                            self.fn_slice_into,
                            &[slot.into(), from.into(), to.into()],
                            "",
                        )
                        .map_err(|e| e.to_string())?;
                    return self.check_failed();
                }
            }
        }
        if let Expr::SetAt {
            base,
            path,
            value: part,
        } = value
        {
            if let (Expr::Ident(read), Some(slot)) = (&**base, self.lookup(name)) {
                if read == name && !self.scalar_slots.contains_key(&slot) {
                    let site = value as *const Expr as usize;
                    // `name[k] += piece`: the part grown where it stands
                    // (`code_add_at`), and the statement as written only when
                    // the path does not lead to a part that is there. Only a
                    // piece that cannot fail (`grows_in_place`): it is worked
                    // out before the path is walked, which the statement as
                    // written does the other way round, so a failing piece
                    // could change which error a broken path reports.
                    if let Expr::Binary(lhs, BinOp::Add, piece) = &**part {
                        if reads_part(lhs, name, path) && grows_in_place(piece) {
                            let grown = self.gen_set_at(self.fn_add_at, site, slot, path, piece)?;
                            let grown = grown.expect("code_add_at answers").into_int_value();
                            let function = self.current_function();
                            let done = self.context.append_basic_block(function, "addedat");
                            let as_written = self.context.append_basic_block(function, "addat");
                            let zero = self.i32_ty.const_zero();
                            let applied = self
                                .builder
                                .build_int_compare(IntPredicate::NE, grown, zero, "grown")
                                .map_err(|e| e.to_string())?;
                            self.builder
                                .build_conditional_branch(applied, done, as_written)
                                .map_err(|e| e.to_string())?;
                            self.builder.position_at_end(as_written);
                            self.gen_set_at(self.fn_set_at, site, slot, path, part)?;
                            self.builder
                                .build_unconditional_branch(done)
                                .map_err(|e| e.to_string())?;
                            self.builder.position_at_end(done);
                            return Ok(());
                        }
                    }
                    self.gen_set_at(self.fn_set_at, site, slot, path, part)?;
                    return Ok(());
                }
            }
        }
        // `name = name + x` (and `name += x`, which is the same statement)
        // grows the variable's own value where it stands when nothing else
        // holds it, instead of building a new one and dropping the old —
        // one piece at a time was n² work.
        if let Expr::Binary(lhs, BinOp::Add, rhs) = value {
            if let (Expr::Ident(read), Some(slot)) = (&**lhs, self.lookup(name)) {
                if read == name && !self.scalar_slots.contains_key(&slot) {
                    if let Expr::Interpolated(parts) = &**rhs {
                        self.gen_text_parts(slot, parts, true)?;
                        return self.check_failed();
                    }
                    // An element or a field (`stack += node.l`) is copied
                    // into a temporary in line, its count raised, and handed
                    // over: no `code_copy`.
                    if let Expr::Index(..) | Expr::Field(..) = &**rhs {
                        let piece = self.alloc_temp("piece")?;
                        self.hand_value_bare(piece, rhs)?;
                        let numbers = !self.layouts.not_numbers.contains(&slot_key_expr(lhs));
                        self.gen_add_into(self.fn_add_take, slot, piece, numbers)?;
                        if let Some(at) = self.temps.iter().rposition(|(ptr, _, _)| *ptr == piece) {
                            self.temps[at].2 = true;
                        }
                        return Ok(());
                    }
                    // `name = name + { key = value }` on an object: the
                    // field goes in where it stands when the object is held
                    // alone, as `name[key] = value` puts it (`code_add_field`).
                    // A list still takes the literal, its shape and all.
                    if let Expr::Object(fields) = &**rhs {
                        if let [(key, part)] = &fields[..] {
                            let key = match key {
                                FieldKey::Literal(name) => Expr::Str(name.clone()),
                                FieldKey::Computed(expr) => expr.clone(),
                            };
                            let function = self.current_function();
                            let field = self.context.append_basic_block(function, "addfield");
                            let grow = self.context.append_basic_block(function, "addpiece");
                            let done = self.context.append_basic_block(function, "addedfield");
                            let object = self.has_tag(slot, 5)?;
                            self.builder
                                .build_conditional_branch(object, field, grow)
                                .map_err(|e| e.to_string())?;
                            self.builder.position_at_end(field);
                            self.gen_set_at(
                                self.fn_add_field,
                                &**rhs as *const Expr as usize,
                                slot,
                                std::slice::from_ref(&key),
                                part,
                            )?;
                            self.builder
                                .build_unconditional_branch(done)
                                .map_err(|e| e.to_string())?;
                            self.builder.position_at_end(grow);
                            self.gen_grow_by(slot, lhs, rhs)?;
                            self.builder
                                .build_unconditional_branch(done)
                                .map_err(|e| e.to_string())?;
                            self.builder.position_at_end(done);
                            return Ok(());
                        }
                    }
                    return self.gen_grow_by(slot, lhs, rhs);
                }
            }
        }
        let site = value as *const Expr as usize;
        let value = self.gen_operand(value)?;
        let slot = match self.lookup(name) {
            Some(existing) => existing,
            None => {
                let kind = self.scalar_names.get(name).copied();
                let fresh = self.binding_slot((site, 0), |gen| match kind {
                    Some(kind) => gen.alloc_scalar(kind),
                    None => gen.alloc_slot("var"),
                })?;
                self.bind(name, fresh);
                fresh
            }
        };
        // A variable that only ever holds a number or a boolean is a plain
        // one on the stack (`kinds.rs` vouches for the value's kind).
        if let Some(kind) = self.scalar_slots.get(&slot).copied() {
            let plain: inkwell::values::BasicValueEnum = match kind {
                crate::kinds::Kind::Number => self.number_of(value)?.into(),
                crate::kinds::Kind::Boolean => match value {
                    Val::Bool(b) => b,
                    Val::Boxed(ptr) | Val::Held(ptr) => self.load_flag(ptr)?,
                    Val::Num(_) => unreachable!("kinds.rs classed a number as a boolean"),
                }
                .into(),
            };
            self.builder
                .build_store(slot, plain)
                .map_err(|e| e.to_string())?;
            return Ok(());
        }
        // A number or a boolean is written straight into the slot: no
        // temporary to build it in, no call to move it.
        if let (Val::Num(n), Some(bail)) = (value, self.bail()) {
            return self.write_number_or(slot, n, bail);
        }
        let value_ptr = match value {
            Val::Num(n) => return self.write_number(slot, n),
            Val::Bool(b) => return self.write_bool(slot, b),
            Val::Boxed(ptr) | Val::Held(ptr) => ptr,
        };
        // A value just computed into a temporary of this statement is moved,
        // not copied: the temporary would only be cleared at the statement's
        // end, so copying (a retain) and clearing it (a release) was two
        // calls for nothing. Moved, it is empty, so its clear is skipped too.
        // A sum of numbers, say, written into a variable that holds nothing
        // on the heap: the tag and the number, in line.
        if self.likely_numbers.contains(&slot_key(value_ptr)) && self.hot() {
            if self.bail.is_some() {
                let n = self.likely_number_of(Val::Boxed(value_ptr))?;
                let bail = self.bail().expect("in a fast version");
                return self.write_number_or(slot, n, bail);
            }
            return self.likely_number_assign(slot, value_ptr);
        }
        let temp = self
            .temps
            .iter()
            .rposition(|(ptr, count, _)| *ptr == value_ptr && *count == 1);
        // A value read where it stands (`v = values[i]`, a record), where
        // code runs many times: `code_copy` in line. Its sixteen bytes are
        // read first and its count raised, then what the slot held lets go
        // (in line unless that was its last reference), as `code_copy` does
        // it: the value may live inside the block being let go
        // (`o = o.inner`). weighted and nearest spent a third of their
        // instructions in the call.
        if temp.is_none() && self.hot() {
            let words = [0, 8]
                .into_iter()
                .map(|offset| {
                    let from = self.value_field(value_ptr, offset)?;
                    self.builder
                        .build_load(self.i64_ty, from, "word")
                        .map_err(|e| e.to_string())
                })
                .collect::<Result<Vec<_>, _>>()?;
            self.retain_in_line(value_ptr)?;
            self.release_if_heap(slot, false)?;
            for (offset, word) in [0, 8].into_iter().zip(words) {
                let to = self.value_field(slot, offset)?;
                self.builder
                    .build_store(to, word)
                    .map_err(|e| e.to_string())?;
            }
            return Ok(());
        }
        let helper = if temp.is_some() {
            self.fn_move
        } else {
            self.fn_copy
        };
        self.builder
            .build_call(helper, &[slot.into(), value_ptr.into()], "")
            .map_err(|e| e.to_string())?;
        if let Some(at) = temp {
            self.temps[at].2 = true;
        }
        Ok(())
    }

    /// Replaces the part of the value in `target` at `path` with `value`
    /// (`code_set_at`): the keys into a slot buffer, then the value.
    fn gen_set_at(
        &mut self,
        call: FunctionValue<'a>,
        site: usize,
        target: PointerValue<'a>,
        path: &[Expr],
        value: &Expr,
    ) -> Result<Option<inkwell::values::BasicValueEnum<'a>>, String> {
        let len = path.len() as u64;
        let count = self.i64_ty.const_int(len, false);
        // The keys, then the value — the order the program wrote them.
        let mut key_vals = Vec::with_capacity(path.len());
        for key in path {
            let key = self.gen_index_key(key)?;
            key_vals.push(self.settle(key)?);
        }
        // In a loop's fast version, an element or field read the program
        // only fills with numbers (`xs[i] = ys[j]`) is read where it is and
        // its number taken, as an operand's would be; anything else leaves
        // for the generic version. Read with `gen_val`, it was copied into a
        // temporary by a call, stored from there, then cleared by another
        // (merge sort 2× slower). The pointer into
        // its container is used only to load the number, before the write.
        let value_val = if self.bail.is_some()
            && matches!(value, Expr::Field(..) | Expr::Index(..))
            && self
                .layouts
                .numbers
                .contains(&(value as *const Expr as usize))
        {
            let read = self.gen_operand(value)?;
            Val::Num(self.likely_number_of(read)?)
        } else {
            self.gen_val(value)?
        };
        let value_val = self.settle(value_val)?;
        // A scalar written where every step is a list index or a field whose
        // slot is known: straight in, when each level is held alone and the
        // slot holds nothing on the heap; `code_set_at` otherwise.
        let shaped = if call == self.fn_set_at {
            self.shaped_write(site, target, path, &key_vals, value_val)?
        } else {
            None
        };
        let merge = match shaped {
            Some(Written::Done) => return Ok(None),
            Some(Written::Slow(merge)) => Some(merge),
            None => None,
        };
        // Pointers to each key where it already is — kept alive by this
        // statement's temporaries until the call.
        let keys = self
            .entry_builder()
            .build_array_alloca(self.i8_ptr_ty, count, "setkeys")
            .map_err(|e| e.to_string())?;
        for (i, key) in key_vals.iter().enumerate() {
            let key_ptr = self.box_val(*key)?;
            let at = unsafe {
                self.builder
                    .build_gep(
                        self.i8_ptr_ty,
                        keys,
                        &[self.i64_ty.const_int(i as u64, false)],
                        "setkey",
                    )
                    .map_err(|e| e.to_string())?
            };
            self.builder
                .build_store(at, key_ptr)
                .map_err(|e| e.to_string())?;
        }
        // A literal field name's hash, worked out here (bit 32 says it is
        // one), and this assignment's memory of where each field was last.
        let hashes: Vec<_> = path
            .iter()
            .map(|key| match key {
                Expr::Str(name) => self
                    .i64_ty
                    .const_int((1u64 << 32) | u64::from(key_hash(name)), false),
                _ => self.i64_ty.const_zero(),
            })
            .collect();
        let hash_ty = self.i64_ty.array_type(len as u32);
        let hash_table = self.module.add_global(hash_ty, None, "sethashes");
        hash_table.set_initializer(&self.i64_ty.const_array(&hashes));
        hash_table.set_constant(true);
        hash_table.set_linkage(inkwell::module::Linkage::Private);
        let guesses = self.module.add_global(hash_ty, None, "setguesses");
        guesses.set_initializer(&hash_ty.const_zero());
        guesses.set_linkage(inkwell::module::Linkage::Private);
        // The shape each named step's object is expected to have, and the
        // field's slot in it, where the program shows it (`infer`).
        let mut shape_words = Vec::new();
        let mut slot_words = Vec::new();
        for step in 0..path.len() {
            match self.layouts.parts.get(&(site, step)).cloned() {
                Some((order, at)) => {
                    shape_words.push(self.shape_keys(&order));
                    slot_words.push(self.i64_ty.const_int(at as u64, false));
                }
                None => {
                    shape_words.push(self.i8_ptr_ty.const_null());
                    slot_words.push(self.i64_ty.const_zero());
                }
            }
        }
        let shapes_ty = self.i8_ptr_ty.array_type(len as u32);
        let shapes = self.module.add_global(shapes_ty, None, "setshapes");
        shapes.set_initializer(&self.i8_ptr_ty.const_array(&shape_words));
        shapes.set_constant(true);
        shapes.set_linkage(inkwell::module::Linkage::Private);
        let slots = self.module.add_global(hash_ty, None, "setslots");
        slots.set_initializer(&self.i64_ty.const_array(&slot_words));
        slots.set_constant(true);
        slots.set_linkage(inkwell::module::Linkage::Private);
        let value = self.box_val(value_val)?;
        let answer = self
            .builder
            .build_call(
                call,
                &[
                    target.into(),
                    keys.into(),
                    count.into(),
                    value.into(),
                    hash_table.as_pointer_value().into(),
                    guesses.as_pointer_value().into(),
                    shapes.as_pointer_value().into(),
                    slots.as_pointer_value().into(),
                ],
                "",
            )
            .map_err(|e| e.to_string())?
            .try_as_basic_value()
            .left();
        self.check_failed()?;
        if let Some(merge) = merge {
            self.builder
                .build_unconditional_branch(merge)
                .map_err(|e| e.to_string())?;
            self.builder.position_at_end(merge);
        }
        Ok(answer)
    }

    /// The in-line half of a part write (see `gen_set_at`): returns the block
    /// both halves meet in, leaving the builder at the slow half's start, or
    /// `None` — and nothing emitted — when this write is not one it can do.
    fn shaped_write(
        &mut self,
        site: usize,
        target: PointerValue<'a>,
        path: &[Expr],
        keys: &[Val<'a>],
        value: Val<'a>,
    ) -> Result<Option<Written<'a>>, String> {
        // Numbers already use this path. A known Bool gets it only in a
        // versioned loop: the generic statement remains the fallback, without
        // adding another inline path to straight-line application handlers.
        let boolean = matches!(value, Val::Bool(_));
        let boxed_number = match value {
            Val::Num(_) => None,
            Val::Boxed(ptr) | Val::Held(ptr) => Some(ptr),
            Val::Bool(_) if self.bail.is_some() => None,
            Val::Bool(_) => return Ok(None),
        };
        let mut steps = Vec::with_capacity(path.len());
        for (step, (key, val)) in path.iter().zip(keys).enumerate() {
            match (key, val) {
                (Expr::Str(_), _) => match self.layouts.parts.get(&(site, step)).cloned() {
                    Some((order, at)) => steps.push((Some((order, at)), None)),
                    None => return Ok(None),
                },
                (_, Val::Num(n)) => steps.push((None, Some(*n))),
                _ => return Ok(None),
            }
        }
        let function = self.current_function();
        // In a loop's fast version a write it cannot do in line is the
        // generic version's, and nothing is left for the caller to generate.
        let bail = self.bail();
        let slow = match bail {
            Some(bail) => bail,
            None => self.context.append_basic_block(function, "writeslow"),
        };
        let merge = self.context.append_basic_block(function, "written");
        let mut current = target;
        for (field, index) in steps {
            let b = self.builder;
            // Held alone: a heap value whose block's count is 1.
            let tag = if field.is_some() { 5 } else { 4 };
            let right_kind = self.has_tag(current, tag)?;
            let heap_at = self.value_field(current, 4)?;
            let heap = b
                .build_load(self.i32_ty, heap_at, "heap")
                .map_err(|e| e.to_string())?
                .into_int_value();
            let on_heap = b
                .build_int_compare(IntPredicate::NE, heap, self.i32_ty.const_zero(), "onheap")
                .map_err(|e| e.to_string())?;
            let ok = b
                .build_and(right_kind, on_heap, "level")
                .map_err(|e| e.to_string())?;
            let alone_check = self.context.append_basic_block(function, "alone");
            b.build_conditional_branch(ok, alone_check, slow)
                .map_err(|e| e.to_string())?;
            b.position_at_end(alone_check);
            let block = self.load_list(current)?;
            let (i8_ty, i64_ty) = (self.i8_ty, self.i64_ty);
            let header_word = |offset: i64, name: &str| -> Result<IntValue<'a>, String> {
                let at = unsafe {
                    b.build_gep(i8_ty, block, &[i64_ty.const_int(offset as u64, true)], name)
                        .map_err(|e| e.to_string())?
                };
                Ok(b.build_load(i64_ty, at, name)
                    .map_err(|e| e.to_string())?
                    .into_int_value())
            };
            // The block's count is the i32 at -16 (runtime.c's `CodeHeader`).
            let count_at = unsafe {
                b.build_gep(
                    i8_ty,
                    block,
                    &[i64_ty.const_int((-16i64) as u64, true)],
                    "countat",
                )
                .map_err(|e| e.to_string())?
            };
            let count = b
                .build_load(self.i32_ty, count_at, "count")
                .map_err(|e| e.to_string())?
                .into_int_value();
            let mut ok = b
                .build_int_compare(
                    IntPredicate::EQ,
                    count,
                    self.i32_ty.const_int(1, false),
                    "alone",
                )
                .map_err(|e| e.to_string())?;
            let slot_index = match (field, index) {
                (Some((order, at)), _) => {
                    let shape = self.shape_keys(&order);
                    let mark = header_word(-8, "mark")?;
                    let expected = b
                        .build_ptr_to_int(shape, self.i64_ty, "shape")
                        .map_err(|e| e.to_string())?;
                    let same = b
                        .build_int_compare(IntPredicate::EQ, mark, expected, "sameshape")
                        .map_err(|e| e.to_string())?;
                    ok = b.build_and(ok, same, "shaped").map_err(|e| e.to_string())?;
                    self.i64_ty.const_int(at as u64, false)
                }
                (None, Some(n)) => {
                    let len = b
                        .build_load(self.i64_ty, block, "len")
                        .map_err(|e| e.to_string())?
                        .into_int_value();
                    let (i, number_ok) = self.element_index(n, len)?;
                    ok = b
                        .build_and(ok, number_ok, "element")
                        .map_err(|e| e.to_string())?;
                    i
                }
                _ => unreachable!("a step is a field or an index"),
            };
            let next = self.context.append_basic_block(function, "writestep");
            b.build_conditional_branch(ok, next, slow)
                .map_err(|e| e.to_string())?;
            b.position_at_end(next);
            let items = self.list_items(block)?;
            let offset = b
                .build_int_mul(
                    slot_index,
                    self.i64_ty.const_int(VALUE_SIZE, false),
                    "offset",
                )
                .map_err(|e| e.to_string())?;
            current = unsafe {
                b.build_gep(self.i8_ty, items, &[offset], "partslot")
                    .map_err(|e| e.to_string())?
            };
        }
        // In a fast version the old scalar must have the same tag. Writing
        // only its payload preserves the tag facts used by later reads.
        let b = self.builder;
        let mut empty = if bail.is_some() {
            self.has_tag(current, if boolean { 2 } else { 0 })?
        } else {
            let heap_at = self.value_field(current, 4)?;
            let heap = b
                .build_load(self.i32_ty, heap_at, "oldheap")
                .map_err(|e| e.to_string())?
                .into_int_value();
            b.build_int_compare(IntPredicate::EQ, heap, self.i32_ty.const_zero(), "noheap")
                .map_err(|e| e.to_string())?
        };
        if let Some(ptr) = boxed_number {
            let is_number = self.has_tag(ptr, 0)?;
            empty = self
                .builder
                .build_and(empty, is_number, "numbervalue")
                .map_err(|e| e.to_string())?;
        }
        let b = self.builder;
        let store = self.context.append_basic_block(function, "storenumber");
        b.build_conditional_branch(empty, store, slow)
            .map_err(|e| e.to_string())?;
        b.position_at_end(store);
        let payload: inkwell::values::BasicValueEnum = match (value, boxed_number) {
            (Val::Num(n), _) => n.into(),
            (Val::Bool(flag), _) => self
                .builder
                .build_int_z_extend(flag, self.i32_ty, "flag")
                .map_err(|e| e.to_string())?
                .into(),
            (_, Some(ptr)) => self.load_number(ptr)?.into(),
            _ => unreachable!("a number, boxed number or loop Bool"),
        };
        let b = self.builder;
        if bail.is_none() {
            b.build_store(current, self.i32_ty.const_zero())
                .map_err(|e| e.to_string())?;
        }
        let payload_at = self.value_field(current, 8)?;
        b.build_store(payload_at, payload)
            .map_err(|e| e.to_string())?;
        b.build_unconditional_branch(merge)
            .map_err(|e| e.to_string())?;
        if bail.is_some() {
            b.position_at_end(merge);
            return Ok(Some(Written::Done));
        }
        b.position_at_end(slow);
        Ok(Some(Written::Slow(merge)))
    }

    /// `name` the way an object stores a key: its hash (`key_hash`, four
    /// bytes, little-endian as both targets are), then its characters and a
    /// NUL — and a pointer to the characters. Lets `code_object_literal`
    /// copy a literal's keys without hashing them each time it runs.
    fn hashed_key(&mut self, name: &str) -> PointerValue<'a> {
        if let Some(ptr) = self.hashed_keys.get(name) {
            return *ptr;
        }
        let mut bytes = key_hash(name).to_le_bytes().to_vec();
        bytes.extend_from_slice(name.as_bytes());
        bytes.push(0);
        let i8_ty = self.context.i8_type();
        let data = i8_ty.const_array(
            &bytes
                .iter()
                .map(|b| i8_ty.const_int(u64::from(*b), false))
                .collect::<Vec<_>>(),
        );
        let global =
            self.module
                .add_global(i8_ty.array_type(bytes.len() as u32), None, "hashedkey");
        global.set_initializer(&data);
        global.set_constant(true);
        global.set_linkage(inkwell::module::Linkage::Private);
        let ptr = unsafe {
            global
                .as_pointer_value()
                .const_gep(i8_ty, &[self.i64_ty.const_int(4, false)])
        };
        self.hashed_keys.insert(name.to_string(), ptr);
        ptr
    }

    /// The guarded fast path of a `.field` read whose layout is known: if the
    /// value at `base` is an object still marked with `order`'s shape, the
    /// slot at `at`. Leaves the builder in the block that does the slow read
    /// (`code_field_ref`) and answers the fast slot, the block it is in, and
    /// the block both go on to.
    fn shaped_slot(
        &mut self,
        base: PointerValue<'a>,
        order: &[String],
        at: usize,
    ) -> Result<
        (
            PointerValue<'a>,
            inkwell::basic_block::BasicBlock<'a>,
            inkwell::basic_block::BasicBlock<'a>,
        ),
        String,
    > {
        let shape = self.shape_keys(order);
        let function = self.current_function();
        let check = self.context.append_basic_block(function, "shapecheck");
        let marked = self.context.append_basic_block(function, "shapemark");
        let fast = self.context.append_basic_block(function, "shaped");
        let slow = self.context.append_basic_block(function, "unshaped");
        let merge = self.context.append_basic_block(function, "fieldread");
        let b = self.builder;
        let is_object = self.has_tag(base, 5)?;
        b.build_conditional_branch(is_object, check, slow)
            .map_err(|e| e.to_string())?;
        b.position_at_end(check);
        let keys = self.load_list(base)?;
        let has_keys = b
            .build_is_not_null(keys, "haskeys")
            .map_err(|e| e.to_string())?;
        b.build_conditional_branch(has_keys, marked, slow)
            .map_err(|e| e.to_string())?;
        b.position_at_end(marked);
        // The block header's spare word, just before the keys: the shape.
        let mark_at = unsafe {
            b.build_gep(
                self.i8_ty,
                keys,
                &[self.i64_ty.const_int((-8i64) as u64, true)],
                "markat",
            )
            .map_err(|e| e.to_string())?
        };
        let mark = b
            .build_load(self.i64_ty, mark_at, "mark")
            .map_err(|e| e.to_string())?
            .into_int_value();
        let expected = b
            .build_ptr_to_int(shape, self.i64_ty, "shape")
            .map_err(|e| e.to_string())?;
        let same = b
            .build_int_compare(IntPredicate::EQ, mark, expected, "sameshape")
            .map_err(|e| e.to_string())?;
        b.build_conditional_branch(same, fast, slow)
            .map_err(|e| e.to_string())?;
        b.position_at_end(fast);
        let items = self.list_items(keys)?;
        let slot = self.slot_at(items, at as u64, "shapedslot")?;
        b.build_unconditional_branch(merge)
            .map_err(|e| e.to_string())?;
        let fast_end = b.get_insert_block().expect("in a block");
        b.position_at_end(slow);
        Ok((slot, fast_end, merge))
    }

    /// `shaped_slot` in a loop's fast version: the slot when `base` has the
    /// shape, `bail` when it does not.
    fn shaped_slot_or(
        &mut self,
        base: PointerValue<'a>,
        order: &[String],
        at: usize,
        bail: BasicBlock<'a>,
    ) -> Result<PointerValue<'a>, String> {
        let shape = self.shape_keys(order);
        let function = self.current_function();
        let check = self.context.append_basic_block(function, "shapecheck");
        let marked = self.context.append_basic_block(function, "shapemark");
        let fast = self.context.append_basic_block(function, "shaped");
        let b = self.builder;
        let is_object = self.has_tag(base, 5)?;
        b.build_conditional_branch(is_object, check, bail)
            .map_err(|e| e.to_string())?;
        b.position_at_end(check);
        let keys = self.load_list(base)?;
        let has_keys = b
            .build_is_not_null(keys, "haskeys")
            .map_err(|e| e.to_string())?;
        b.build_conditional_branch(has_keys, marked, bail)
            .map_err(|e| e.to_string())?;
        b.position_at_end(marked);
        let mark_at = unsafe {
            b.build_gep(
                self.i8_ty,
                keys,
                &[self.i64_ty.const_int((-8i64) as u64, true)],
                "markat",
            )
            .map_err(|e| e.to_string())?
        };
        let mark = b
            .build_load(self.i64_ty, mark_at, "mark")
            .map_err(|e| e.to_string())?
            .into_int_value();
        let expected = b
            .build_ptr_to_int(shape, self.i64_ty, "shape")
            .map_err(|e| e.to_string())?;
        let same = b
            .build_int_compare(IntPredicate::EQ, mark, expected, "sameshape")
            .map_err(|e| e.to_string())?;
        b.build_conditional_branch(same, fast, bail)
            .map_err(|e| e.to_string())?;
        b.position_at_end(fast);
        let items = self.list_items(keys)?;
        self.slot_at(items, at as u64, "shapedslot")
    }

    /// A read-only `CodeValue` slot holding the literal `text` — tag String,
    /// `heap` 0, `str` at the program's copy of the characters — laid out
    /// field by field as `code_abi.h` lays out a `CodeValue` on this target,
    /// padded to `VALUE_SIZE`. What a string literal evaluates to: no call,
    /// no temporary, nothing to clear.
    fn str_constant(&mut self, text: &str) -> PointerValue<'a> {
        if let Some(ptr) = self.str_constants.get(text) {
            return *ptr;
        }
        let chars = self
            .builder
            .build_global_string_ptr(text, "strlit")
            .map(|g| g.as_pointer_value())
            .expect("a global string");
        let i32_ty = self.i32_ty;
        let mut fields: Vec<inkwell::types::BasicTypeEnum> =
            vec![i32_ty.into(), i32_ty.into(), self.i8_ptr_ty.into()];
        let mut values: Vec<inkwell::values::BasicValueEnum> = vec![
            i32_ty.const_int(1, false).into(),
            i32_ty.const_zero().into(),
            chars.into(),
        ];
        if self.wasm {
            fields.push(i32_ty.into());
            values.push(i32_ty.const_zero().into());
        }
        let ty = self.context.struct_type(&fields, true);
        let global = self.module.add_global(ty, None, "strvalue");
        global.set_initializer(&ty.const_named_struct(&values));
        global.set_constant(true);
        global.set_alignment(8);
        global.set_linkage(inkwell::module::Linkage::Private);
        let ptr = global.as_pointer_value();
        self.str_constants.insert(text.to_string(), ptr);
        ptr
    }

    /// The constant key list for objects built with exactly these keys, in
    /// this order: an array of `hashed_key` pointers. Its address is the
    /// shape `code_object_literal` marks such objects with.
    fn shape_keys(&mut self, order: &[String]) -> PointerValue<'a> {
        if let Some(ptr) = self.shapes.get(order) {
            return *ptr;
        }
        let keys: Vec<PointerValue<'a>> = order.iter().map(|key| self.hashed_key(key)).collect();
        let array_ty = self.i8_ptr_ty.array_type(keys.len() as u32);
        let global = self.module.add_global(array_ty, None, "shape");
        global.set_initializer(&self.i8_ptr_ty.const_array(&keys));
        global.set_constant(true);
        global.set_linkage(inkwell::module::Linkage::Private);
        let ptr = global.as_pointer_value();
        self.shapes.insert(order.to_vec(), ptr);
        ptr
    }

    /// `slot = value` where `value` is usually a number: when it is one and
    /// `slot` holds nothing on the heap, its tag and number are written in
    /// line; otherwise `code_copy`, as any assignment. (`value` stays as it
    /// is: a temporary is cleared at the statement's end either way.)
    fn likely_number_assign(
        &mut self,
        slot: PointerValue<'a>,
        value: PointerValue<'a>,
    ) -> Result<(), String> {
        let function = self.current_function();
        let fast = self.context.append_basic_block(function, "assignnumber");
        let slow = self.context.append_basic_block(function, "assignvalue");
        let merge = self.context.append_basic_block(function, "assigned");
        let is_number = self.has_tag(value, 0)?;
        let heap_at = self.value_field(slot, 4)?;
        let heap = self
            .builder
            .build_load(self.i32_ty, heap_at, "heap")
            .map_err(|e| e.to_string())?
            .into_int_value();
        let empty = self
            .builder
            .build_int_compare(IntPredicate::EQ, heap, self.i32_ty.const_zero(), "empty")
            .map_err(|e| e.to_string())?;
        let both = self
            .builder
            .build_and(is_number, empty, "inline")
            .map_err(|e| e.to_string())?;
        self.builder
            .build_conditional_branch(both, fast, slow)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(fast);
        let number = self.load_number(value)?;
        self.builder
            .build_store(slot, self.i32_ty.const_zero())
            .map_err(|e| e.to_string())?;
        let at = self.value_field(slot, 8)?;
        self.builder
            .build_store(at, number)
            .map_err(|e| e.to_string())?;
        self.builder
            .build_unconditional_branch(merge)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(slow);
        self.builder
            .build_call(self.fn_copy, &[slot.into(), value.into()], "")
            .map_err(|e| e.to_string())?;
        self.builder
            .build_unconditional_branch(merge)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(merge);
        Ok(())
    }

    /// Searches the scope stack innermost-to-outermost, returning the
    /// first match — the permanent slot for `name`, wherever it lives.
    fn lookup(&self, name: &str) -> Option<PointerValue<'a>> {
        self.env
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).copied())
    }

    /// No `else`, ever — a deliberate language decision, not a missing
    /// feature (see `ast::Stmt::If`'s doc comment). `body` gets its own
    /// scope, pushed before and popped after generating it; a name
    /// assigned inside that already exists in an outer scope resolves
    /// through `gen_assign`'s `lookup` to that outer permanent slot, so
    /// mutating it here is correctly visible after the `if` — and, just as
    /// correctly, simply doesn't happen if the branch doesn't run, with no
    /// merge/phi logic needed (see `env`'s doc comment).
    fn gen_if(&mut self, condition: &Expr, body: &Body) -> Result<(), String> {
        let value = self.gen_operand(condition)?;
        // Not "'if' requires booleans": `if` is not an operator, and
        // interpreter.rs words this one differently for that reason.
        let cond = self.condition(value, "if requires a boolean")?;

        let then_bb = self
            .context
            .append_basic_block(self.current_function(), "if_then");
        let after_bb = self
            .context
            .append_basic_block(self.current_function(), "if_after");
        self.builder
            .build_conditional_branch(cond, then_bb, after_bb)
            .map_err(|e| e.to_string())?;

        self.builder.position_at_end(then_bb);
        self.env.push(HashMap::new());
        self.gen_body(body)?;
        self.env.pop();
        self.builder
            .build_unconditional_branch(after_bb)
            .map_err(|e| e.to_string())?;

        self.builder.position_at_end(after_bb);
        Ok(())
    }

    /// Ends the current block once it is long, with a failure check (which
    /// can never fire here — every failure is checked where it happens — but
    /// is a branch the backend cannot fold away, as it does a plain jump).
    /// Called between elements of a list or object literal, which is where
    /// a block grows without end: a literal of a few hundred numbers is
    /// otherwise one block, and the wasm backend is slower than linear in a
    /// block's length — one such handler took 0.68 s to build
    /// instead of 0.15 s.
    fn bound_block(&self) -> Result<(), String> {
        const LONGEST: usize = 256;
        let block = self.builder.get_insert_block().expect("in a block");
        if block.get_instructions().nth(LONGEST).is_none() {
            return Ok(());
        }
        self.check_failed()
    }

    /// `expr` in a `CodeValue` slot — what everything that stores, sends or
    /// hands a value to the runtime needs. See `gen_boxed` for what the
    /// pointer may be used for.
    fn gen_expr(&mut self, expr: &Expr) -> Result<PointerValue<'a>, String> {
        let value = self.gen_val(expr)?;
        self.box_val(value)
    }

    /// `expr`, as a plain number or boolean where its operator can only
    /// answer one (see `Val`), boxed otherwise.
    fn gen_val(&mut self, expr: &Expr) -> Result<Val<'a>, String> {
        // For this expression alone, not for anything inside it.
        let deferred = std::mem::take(&mut self.defer);
        match expr {
            Expr::Number(n) => Ok(Val::Num(self.f64_ty.const_float(*n))),
            Expr::LengthOf(inner) if self.hot() => self.gen_container_length(inner).map(Val::Num),
            Expr::Bool(b) => Ok(Val::Bool(
                self.context.bool_type().const_int(*b as u64, false),
            )),
            Expr::Binary(lhs, BinOp::And, rhs) => self.gen_and_or(lhs, rhs, true).map(Val::Bool),
            Expr::Binary(lhs, BinOp::Or, rhs) => self.gen_and_or(lhs, rhs, false).map(Val::Bool),
            Expr::Binary(lhs, BinOp::Eq, rhs) => self.gen_equality(lhs, rhs, false).map(Val::Bool),
            Expr::Binary(lhs, BinOp::Ne, rhs) => self.gen_equality(lhs, rhs, true).map(Val::Bool),
            Expr::Binary(lhs, op @ (BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge), rhs) => {
                self.gen_compare(lhs, *op, rhs).map(Val::Bool)
            }
            Expr::Binary(lhs, BinOp::Add, rhs) => match join_chain(expr) {
                Some(leaves) => self.gen_join(&leaves).map(Val::Boxed),
                None => self.gen_add(lhs, rhs, deferred),
            },
            Expr::Binary(lhs, op, rhs) => {
                // Before `/`, only when the zero check cannot speak first.
                let quiet = match op {
                    BinOp::Div => matches!(&**rhs, Expr::Number(n) if *n != 0.0),
                    _ => self.never_fails(rhs),
                };
                let lhs = self.gen_deferred(lhs, quiet)?;
                // A divisor that is not finite would not show, 1 / inf being 0,
                // unless `written_over` looks at it.
                let shows = *op != BinOp::Div || self.written(&lhs).is_some();
                let rhs = self.gen_deferred(rhs, shows)?;
                self.gen_arith(*op, &[lhs, rhs], deferred)
            }
            Expr::Unary(UnOp::Neg, operand) => {
                let operand = self.gen_deferred(operand, deferred)?;
                self.gen_arith(BinOp::Sub, &[operand], deferred)
            }
            Expr::Unary(UnOp::Not, operand) => self.gen_not(operand).map(Val::Bool),
            Expr::Is(operand, test) => self.gen_is(operand, test).map(Val::Bool),
            Expr::Labelled(value, held) => {
                let value = self.gen_val(value)?;
                self.hold(value, &held.label, &held.says, &held.named, None)
            }
            Expr::Ident(name) => {
                let slot = self
                    .lookup(name)
                    .ok_or_else(|| format!("undefined variable '{name}'"))?;
                match self.scalar_slots.get(&slot) {
                    Some(crate::kinds::Kind::Number) => Ok(Val::Num(
                        self.builder
                            .build_load(self.f64_ty, slot, name)
                            .map_err(|e| e.to_string())?
                            .into_float_value(),
                    )),
                    Some(crate::kinds::Kind::Boolean) => Ok(Val::Bool(
                        self.builder
                            .build_load(self.context.bool_type(), slot, name)
                            .map_err(|e| e.to_string())?
                            .into_int_value(),
                    )),
                    None => Ok(Val::Boxed(slot)),
                }
            }
            _ => self.gen_boxed(expr).map(Val::Boxed),
        }
    }

    /// `expr` for a use that only looks at it — an operand, a condition, the
    /// right side of an assignment: like `gen_val`, except that a field or
    /// element read points at the value where it is rather than copying it
    /// out. Never for a value that is stored or handed on
    /// (`gen_expr`): only this statement's expression is sure to leave the
    /// container alone while the pointer is used.
    fn gen_operand(&mut self, expr: &Expr) -> Result<Val<'a>, String> {
        match expr {
            Expr::Field(..) | Expr::Index(..) => {
                let slot = self.gen_peek(expr)?;
                if self
                    .layouts
                    .numbers
                    .contains(&(expr as *const Expr as usize))
                {
                    self.likely_numbers.insert(slot_key(slot));
                }
                Ok(Val::Boxed(slot))
            }
            // A variable, only where code runs many times (`hot`).
            Expr::Ident(_) if self.hot() => {
                let value = self.gen_val(expr)?;
                if let Val::Boxed(slot) = value {
                    if self
                        .layouts
                        .numbers
                        .contains(&(expr as *const Expr as usize))
                    {
                        self.likely_numbers.insert(slot_key(slot));
                    }
                }
                Ok(value)
            }
            Expr::Labelled(value, held) => {
                let value = self.gen_operand(value)?;
                self.hold(value, &held.label, &held.says, &held.named, None)
            }
            _ => self.gen_val(expr),
        }
    }

    /// `value` once it is found to be in `label`; when it is not, that is
    /// this statement's error (`code_held`). One of the six types is a look
    /// at the tag.
    fn hold(
        &mut self,
        value: Val<'a>,
        label: &Label,
        says: &str,
        named: &str,
        answer: Option<PointerValue<'a>>,
    ) -> Result<Val<'a>, String> {
        let kinds = crate::entry::Entries::kinds(label, &self.types);
        let has = |kind| kinds.as_ref().is_some_and(|kinds| kinds.contains(&kind));
        let value = self.settle(value)?;
        match value {
            Val::Num(_) if has(crate::ast::ValueKind::Number) => return Ok(value),
            Val::Bool(_) if has(crate::ast::ValueKind::Boolean) => return Ok(value),
            _ => {}
        }
        if matches!(self.types.resolve(label), Label::Named(any) if any == "Any") {
            return Ok(value);
        }
        let ptr = self.box_val(value)?;
        let within = self.current_function();
        let look = self.context.append_basic_block(within, "look");
        let holds = self.context.append_basic_block(within, "holds");
        let mut is = self.context.bool_type().const_zero();
        for kind in kinds.iter().flatten() {
            let has = self.has_tag(ptr, kind.tag())?;
            is = self
                .builder
                .build_or(is, has, "isheld")
                .map_err(|e| e.to_string())?;
        }
        self.builder
            .build_conditional_branch(is, holds, look)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(look);
        let node = self.type_node(label);
        let says = self.global_str(says, "says")?;
        let named = self.global_str(named, "named")?;
        let answer = answer.unwrap_or_else(|| self.i8_ptr_ty.const_null());
        self.builder
            .build_call(
                self.fn_held,
                &[
                    ptr.into(),
                    node.into(),
                    says.into(),
                    named.into(),
                    answer.into(),
                ],
                "",
            )
            .map_err(|e| e.to_string())?;
        self.check_failed()?;
        self.builder
            .build_unconditional_branch(holds)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(holds);
        match kinds.as_deref() {
            Some([crate::ast::ValueKind::Number]) => Ok(Val::Num(self.load_number(ptr)?)),
            _ => Ok(Val::Boxed(ptr)),
        }
    }

    /// An operand of arithmetic. With `may`, a result that is not finite is
    /// left for the operation around it to find: an infinity or NaN stays one
    /// through `+`, `-`, `*`, unary `-` and as what is divided, so one check
    /// at the end of `a * b + c` says what three would. Only where nothing
    /// else can fail in between, since the first failure is the one reported.
    fn gen_deferred(&mut self, expr: &Expr, may: bool) -> Result<Val<'a>, String> {
        self.defer = may
            && matches!(
                expr,
                Expr::Binary(_, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div, _)
                    | Expr::Unary(UnOp::Neg, _)
            );
        let value = self.gen_operand(expr);
        self.defer = false;
        value
    }

    /// Whether generating `expr` makes no check that says anything: arithmetic
    /// (but `/`) on literals and variables that are plain numbers, or that a
    /// loop's fast version reads as numbers. There a failed check leaves for
    /// the generic version, which finds the statement's first failure itself.
    fn never_fails(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Number(_) => true,
            Expr::Ident(name) => {
                self.lookup(name)
                    .and_then(|slot| self.scalar_slots.get(&slot))
                    .is_some_and(|kind| *kind == crate::kinds::Kind::Number)
                    || (self.bail.is_some()
                        && self.hot()
                        && self
                            .layouts
                            .numbers
                            .contains(&(expr as *const Expr as usize)))
            }
            Expr::Binary(lhs, BinOp::Add | BinOp::Sub | BinOp::Mul, rhs) => {
                self.never_fails(lhs) && self.never_fails(rhs)
            }
            Expr::Unary(UnOp::Neg, operand) => self.never_fails(operand),
            _ => false,
        }
    }

    /// The result of `op` on `operands`, checked here or, when `deferred`,
    /// left to the operation around it; neither when it cannot be anything
    /// but finite (`stays_finite`).
    fn result_of(
        &mut self,
        op: BinOp,
        operands: &[FloatValue<'a>],
        value: FloatValue<'a>,
        deferred: bool,
    ) -> Result<Val<'a>, String> {
        let from_unchecked = operands.iter().any(|v| self.unchecked.contains(v));
        if from_unchecked || !stays_finite(op, operands) {
            if deferred {
                self.unchecked.insert(value);
            } else {
                self.finite(value, None)?;
            }
        }
        Ok(Val::Num(value))
    }

    /// The number `value` is written as, where dividing it takes one check
    /// (`written_over`): in a loop's fast version.
    fn written(&self, value: &Val<'a>) -> Option<f64> {
        match value {
            Val::Num(n) if self.bail.is_some() => n.get_constant().map(|(n, _)| n),
            _ => None,
        }
    }

    /// `n / divisor` in a loop's fast version. That the divisor is not zero,
    /// that it is finite and that the result is are one comparison: its size
    /// is between `|n|` times the smallest normal number and the largest one.
    /// Outside that the generic version answers, which looks at each.
    fn written_over(&mut self, n: f64, divisor: FloatValue<'a>) -> Result<Val<'a>, String> {
        let b = self.builder;
        // Without its sign, a double orders as its bits do.
        let bits = |n: f64| n.to_bits() << 1;
        let least = bits(n.abs().max(1.0) * f64::MIN_POSITIVE);
        let word = |n: u64| self.i64_ty.const_int(n, false);
        let size = b
            .build_bitcast(divisor, self.i64_ty, "divisorbits")
            .map_err(|e| e.to_string())?
            .into_int_value();
        let size = b
            .build_left_shift(size, word(1), "divisorsize")
            .map_err(|e| e.to_string())?;
        let above = b
            .build_int_sub(size, word(least), "aboveleast")
            .map_err(|e| e.to_string())?;
        let fine = b
            .build_int_compare(
                IntPredicate::ULT,
                above,
                word(bits(f64::INFINITY) - least),
                "divides",
            )
            .map_err(|e| e.to_string())?;
        let bail = self.bail().ok_or("a fast version without a way out")?;
        let fast = self
            .context
            .append_basic_block(self.current_function(), "divided");
        b.build_conditional_branch(fine, fast, bail)
            .map_err(|e| e.to_string())?;
        b.position_at_end(fast);
        b.build_float_div(self.f64_ty.const_float(n), divisor, "div")
            .map(Val::Num)
            .map_err(|e| e.to_string())
    }

    /// Whether `operand` is a number, or is read as one in a loop's fast
    /// version, where anything else leaves for the generic version, which
    /// does the whole statement again: nothing is told in between.
    fn read_or_bail(&self, operand: &Val<'a>) -> bool {
        match operand {
            Val::Num(_) => true,
            Val::Boxed(ptr) => {
                self.bail.is_some() && self.hot() && self.likely_numbers.contains(&slot_key(*ptr))
            }
            _ => false,
        }
    }

    /// Checks now what was left to this operation, which turns out not to be
    /// done on two plain numbers and so would not show it.
    fn check_deferred(&mut self, operands: &[Val<'a>]) -> Result<(), String> {
        for operand in operands {
            if let Val::Num(value) = operand {
                if self.unchecked.remove(value) {
                    self.finite(*value, None)?;
                }
            }
        }
        Ok(())
    }

    /// Goes on only when `value` is a finite number, which `known` says too
    /// when it is true; otherwise the statement fails (`code_not_finite`),
    /// through one block for all its checks.
    fn finite(&mut self, value: FloatValue<'a>, known: Option<IntValue<'a>>) -> Result<(), String> {
        let abs = inkwell::intrinsics::Intrinsic::find("llvm.fabs")
            .and_then(|i| i.get_declaration(self.module, &[self.f64_ty.into()]))
            .ok_or("llvm.fabs is missing")?;
        let size = self
            .builder
            .build_call(abs, &[value.into()], "size")
            .map_err(|e| e.to_string())?
            .try_as_basic_value()
            .left()
            .expect("llvm.fabs answers")
            .into_float_value();
        let fine = self
            .builder
            .build_float_compare(
                FloatPredicate::OLT,
                size,
                self.f64_ty.const_float(f64::INFINITY),
                "finite",
            )
            .map_err(|e| e.to_string())?;
        let fine = match known {
            Some(known) => self
                .builder
                .build_or(known, fine, "knownfinite")
                .map_err(|e| e.to_string())?,
            None => fine,
        };
        if fine.get_zero_extended_constant() == Some(1) {
            return Ok(());
        }
        let function = self.current_function();
        // In a loop's fast version, the generic version redoes the statement
        // and says why it fails. A way out of the function here instead would
        // keep the optimiser from holding the loop's values in registers
        // (a matrix product took three times as long).
        if let Some(bail) = self.bail() {
            let fast = self.context.append_basic_block(function, "isfinite");
            self.builder
                .build_conditional_branch(fine, fast, bail)
                .map_err(|e| e.to_string())?;
            self.builder.position_at_end(fast);
            return Ok(());
        }
        let unwind = self.unwind_block()?;
        let failed = match self.not_finite.get(&unwind) {
            Some(block) => *block,
            None => {
                let block = self.context.append_basic_block(function, "notfinite");
                let here = self.builder.get_insert_block().expect("in a block");
                self.builder.position_at_end(block);
                self.builder
                    .build_call(self.fn_not_finite, &[], "")
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_unconditional_branch(unwind)
                    .map_err(|e| e.to_string())?;
                self.builder.position_at_end(here);
                self.not_finite.insert(unwind, block);
                block
            }
        };
        let fast = self.context.append_basic_block(function, "isfinite");
        self.builder
            .build_conditional_branch(fine, fast, failed)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(fast);
        Ok(())
    }

    /// Whether the code being generated runs many times: inside a loop. The
    /// in-line reads — a field's known slot, a list element, a number — are
    /// code at every site; they pay for themselves where they run many times
    /// and are only size where they run once. Everywhere they make a
    /// page's program a tenth larger and the benchmarks no faster. (The
    /// handlers a loop sends to do not count: nearly every handler of a
    /// frame-driven page is one.)
    fn hot(&self) -> bool {
        match self.version {
            Some(version) => version == Version::Fast,
            None => !self.loop_blocks.is_empty(),
        }
    }

    /// The number in `ptr`'s slot, read in line when the tag says it is
    /// one; otherwise `code_operand_number` — which answers the same number
    /// or words the failure — as before.
    fn likely_number(
        &mut self,
        ptr: PointerValue<'a>,
        other: PointerValue<'a>,
        on_left: bool,
        op_name: PointerValue<'a>,
    ) -> Result<inkwell::values::FloatValue<'a>, String> {
        let function = self.current_function();
        let fast = self.context.append_basic_block(function, "isnumber");
        let is_number = self.has_tag(ptr, 0)?;
        if let Some(bail) = self.bail() {
            self.builder
                .build_conditional_branch(is_number, fast, bail)
                .map_err(|e| e.to_string())?;
            self.builder.position_at_end(fast);
            return self.load_number(ptr);
        }
        let slow = self.context.append_basic_block(function, "notnumber");
        let merge = self.context.append_basic_block(function, "number");
        self.builder
            .build_conditional_branch(is_number, fast, slow)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(fast);
        let read = self.load_number(ptr)?;
        self.builder
            .build_unconditional_branch(merge)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(slow);
        let side = self.context.i32_type().const_int(on_left as u64, false);
        let called = self
            .builder
            .build_call(
                self.fn_operand_number,
                &[ptr.into(), other.into(), side.into(), op_name.into()],
                "operand",
            )
            .map_err(|e| e.to_string())?
            .try_as_basic_value()
            .left()
            .expect("code_operand_number returns a double")
            .into_float_value();
        self.builder
            .build_unconditional_branch(merge)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(merge);
        let phi = self
            .builder
            .build_phi(self.f64_ty, "number")
            .map_err(|e| e.to_string())?;
        phi.add_incoming(&[(&read, fast), (&called, slow)]);
        Ok(phi.as_basic_value().into_float_value())
    }

    /// The slot `expr` reads, pointing into its container for a field or an
    /// element read (`code_field_ref`, `code_index_ref`), all the way down a
    /// chain like `pts[i].x`.
    fn gen_peek(&mut self, expr: &Expr) -> Result<PointerValue<'a>, String> {
        match expr {
            Expr::Field(obj, field) => {
                if let Expr::Ident(name) = &**obj {
                    if let Some(slot) = self.lookup(name) {
                        if let Some(split) = self.split_answers.get(&slot).cloned() {
                            return self.split_field(slot, &split, field);
                        }
                    }
                }
                let base = self.gen_peek(obj)?;
                // An object built the way the program builds this one has the
                // field at a known slot: check it still has that shape, and
                // read the slot without a call.
                let layout = self
                    .layouts
                    .fields
                    .get(&(expr as *const Expr as usize))
                    .cloned();
                let layout = layout.filter(|_| self.hot());
                if let (Some((order, at)), Some(bail)) = (&layout, self.bail()) {
                    return self.shaped_slot_or(base, order, *at, bail);
                }
                let fast = match layout {
                    Some((order, at)) => Some(self.shaped_slot(base, &order, at)?),
                    None => None,
                };
                let name = self.global_str(field, "fieldname")?;
                let hash = self
                    .context
                    .i32_type()
                    .const_int(u64::from(key_hash(field)), false);
                // This read's own memory of where the field was last time.
                let guess = self.module.add_global(self.i64_ty, None, "fieldguess");
                guess.set_initializer(&self.i64_ty.const_zero());
                guess.set_linkage(inkwell::module::Linkage::Private);
                let found = self
                    .builder
                    .build_call(
                        self.fn_field_ref,
                        &[
                            base.into(),
                            name.into(),
                            hash.into(),
                            guess.as_pointer_value().into(),
                        ],
                        "fieldref",
                    )
                    .map_err(|e| e.to_string())?
                    .try_as_basic_value()
                    .left()
                    .expect("code_field_ref returns a pointer")
                    .into_pointer_value();
                self.check_failed()?;
                match fast {
                    Some((slot, fast_block, merge)) => {
                        let slow_block = self.builder.get_insert_block().expect("in a block");
                        self.builder
                            .build_unconditional_branch(merge)
                            .map_err(|e| e.to_string())?;
                        self.builder.position_at_end(merge);
                        let phi = self
                            .builder
                            .build_phi(self.i8_ptr_ty, "field")
                            .map_err(|e| e.to_string())?;
                        phi.add_incoming(&[(&slot, fast_block), (&found, slow_block)]);
                        Ok(phi.as_basic_value().into_pointer_value())
                    }
                    None => Ok(found),
                }
            }
            Expr::Index(arr, index) => {
                let base = self.gen_peek(arr)?;
                let key = self.gen_index_key(index)?;
                if let Val::Num(n) = self.settle(key)? {
                    if self.hot() {
                        return self.number_index(base, n);
                    }
                }
                let key = self.box_val(key)?;
                let scratch = self.alloc_temp("indexref")?;
                let found = self
                    .builder
                    .build_call(
                        self.fn_index_ref,
                        &[scratch.into(), base.into(), key.into()],
                        "indexref",
                    )
                    .map_err(|e| e.to_string())?
                    .try_as_basic_value()
                    .left()
                    .expect("code_index_ref returns a pointer")
                    .into_pointer_value();
                self.check_failed()?;
                Ok(found)
            }
            _ => self.gen_expr(expr),
        }
    }

    /// `xs[n]` with `n` a plain number: when `xs` is a list and `n` a whole
    /// number below its length, the element's slot, found in line; anything
    /// else — a string, an object, a fraction, past the end — is
    /// `code_index_ref`'s, as before. The number is only
    /// boxed on that slow side.
    fn number_index(
        &mut self,
        base: PointerValue<'a>,
        n: inkwell::values::FloatValue<'a>,
    ) -> Result<PointerValue<'a>, String> {
        let function = self.current_function();
        let bail = self.bail();
        let fast = self.context.append_basic_block(function, "element");
        let slow = match bail {
            Some(bail) => bail,
            None => self.context.append_basic_block(function, "notelement"),
        };
        let b = self.builder;
        // A list, with a block (an empty one has none), then its length.
        let is_array = self.has_tag(base, 4)?;
        let has_list = self.context.append_basic_block(function, "haslist");
        b.build_conditional_branch(is_array, has_list, slow)
            .map_err(|e| e.to_string())?;
        b.position_at_end(has_list);
        let list = self.load_list(base)?;
        let measured = self.context.append_basic_block(function, "measured");
        let non_empty = b
            .build_is_not_null(list, "nonempty")
            .map_err(|e| e.to_string())?;
        b.build_conditional_branch(non_empty, measured, slow)
            .map_err(|e| e.to_string())?;
        b.position_at_end(measured);
        let len = b
            .build_load(self.i64_ty, list, "len")
            .map_err(|e| e.to_string())?
            .into_int_value();
        let (i, ok) = self.element_index(n, len)?;
        b.build_conditional_branch(ok, fast, slow)
            .map_err(|e| e.to_string())?;
        b.position_at_end(fast);
        let items = self.list_items(list)?;
        let offset = b
            .build_int_mul(i, self.i64_ty.const_int(VALUE_SIZE, false), "offset")
            .map_err(|e| e.to_string())?;
        let slot = unsafe {
            b.build_gep(self.i8_ty, items, &[offset], "elementslot")
                .map_err(|e| e.to_string())?
        };
        if bail.is_some() {
            return Ok(slot);
        }
        let merge = self.context.append_basic_block(function, "indexread");
        b.build_unconditional_branch(merge)
            .map_err(|e| e.to_string())?;
        b.position_at_end(slow);
        let key = self.box_val(Val::Num(n))?;
        let scratch = self.alloc_temp("indexref")?;
        self.mostly_empty.insert(slot_key(scratch));
        let found = self
            .builder
            .build_call(
                self.fn_index_ref,
                &[scratch.into(), base.into(), key.into()],
                "indexref",
            )
            .map_err(|e| e.to_string())?
            .try_as_basic_value()
            .left()
            .expect("code_index_ref returns a pointer")
            .into_pointer_value();
        self.check_failed()?;
        let slow_end = self.builder.get_insert_block().expect("in a block");
        self.builder
            .build_unconditional_branch(merge)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(merge);
        let phi = self
            .builder
            .build_phi(self.i8_ptr_ty, "element")
            .map_err(|e| e.to_string())?;
        phi.add_incoming(&[(&slot, fast), (&found, slow_end)]);
        Ok(phi.as_basic_value().into_pointer_value())
    }

    /// Container lengths in hot code avoid boxing a number just to unbox it
    /// in an index. Strings and invalid operands retain the runtime path.
    fn gen_container_length(
        &mut self,
        expr: &Expr,
    ) -> Result<inkwell::values::FloatValue<'a>, String> {
        let value = self.gen_expr(expr)?;
        let function = self.current_function();
        let bail = self.bail();
        let slow = bail.unwrap_or_else(|| self.context.append_basic_block(function, "lengthslow"));
        let array = self.has_tag(value, 4)?;
        let object = self.has_tag(value, 5)?;
        let container = self
            .builder
            .build_or(array, object, "container")
            .map_err(|e| e.to_string())?;
        let fast = self.context.append_basic_block(function, "lengthfast");
        self.builder
            .build_conditional_branch(container, fast, slow)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(fast);
        let list = self.load_list(value)?;
        let nonempty = self
            .builder
            .build_is_not_null(list, "haslength")
            .map_err(|e| e.to_string())?;
        let measured = self.context.append_basic_block(function, "lengthmeasured");
        let ready = self.context.append_basic_block(function, "lengthready");
        self.builder
            .build_conditional_branch(nonempty, measured, ready)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(measured);
        let len = self
            .builder
            .build_load(self.i64_ty, list, "length")
            .map_err(|e| e.to_string())?
            .into_int_value();
        let number = self
            .builder
            .build_signed_int_to_float(len, self.f64_ty, "lengthnumber")
            .map_err(|e| e.to_string())?;
        self.builder
            .build_unconditional_branch(ready)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(ready);
        let length = self
            .builder
            .build_phi(self.f64_ty, "lengthvalue")
            .map_err(|e| e.to_string())?;
        length.add_incoming(&[(&self.f64_ty.const_zero(), fast), (&number, measured)]);
        let length = length.as_basic_value().into_float_value();
        if bail.is_some() {
            return Ok(length);
        }
        let merge = self.context.append_basic_block(function, "lengthmerged");
        self.builder
            .build_unconditional_branch(merge)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(slow);
        let out = self.alloc_plain_temp("lengthslow")?;
        self.builder
            .build_call(self.fn_length_of, &[out.into(), value.into()], "")
            .map_err(|e| e.to_string())?;
        self.check_failed()?;
        let number = self.load_number(out)?;
        let end = self.builder.get_insert_block().unwrap();
        self.builder
            .build_unconditional_branch(merge)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(merge);
        let result = self
            .builder
            .build_phi(self.f64_ty, "lengthresult")
            .map_err(|e| e.to_string())?;
        result.add_incoming(&[(&length, ready), (&number, end)]);
        Ok(result.as_basic_value().into_float_value())
    }

    /// A slot holding `value`. A number or a boolean goes in a fresh plain
    /// temporary, through the same constructor a literal always used.
    fn box_val(&mut self, value: Val<'a>) -> Result<PointerValue<'a>, String> {
        match value {
            Val::Boxed(ptr) | Val::Held(ptr) => Ok(ptr),
            Val::Num(n) => {
                let slot = self.alloc_plain_temp("num")?;
                self.builder
                    .build_call(self.fn_number, &[slot.into(), n.into()], "")
                    .map_err(|e| e.to_string())?;
                Ok(slot)
            }
            Val::Bool(b) => {
                let slot = self.alloc_plain_temp("bool")?;
                let flag = self
                    .builder
                    .build_int_z_extend(b, self.i32_ty, "flag")
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_call(self.fn_bool, &[slot.into(), flag.into()], "")
                    .map_err(|e| e.to_string())?;
                Ok(slot)
            }
        }
    }

    /// The element `i` of the loop's container into the loop variable's
    /// slot. A number, a boolean or null leaving a slot that holds nothing
    /// on the heap is copied in line, 16 bytes; anything else goes through
    /// `code_iter_at`, which retains and releases. The container is a list
    /// or an object (`code_iter_len` checked), and not empty, or the loop
    /// would not be here.
    fn gen_iter_at(&mut self, cursor: &LoopCursor<'a>, i: IntValue<'a>) -> Result<(), String> {
        let function = self.current_function();
        let list = self.load_list(cursor.container_ptr)?;
        let items = self.list_items(list)?;
        let offset = self
            .builder
            .build_int_mul(i, self.i64_ty.const_int(16, false), "elementoffset")
            .map_err(|e| e.to_string())?;
        let element = unsafe {
            self.builder
                .build_gep(self.i8_ty, items, &[offset], "element")
                .map_err(|e| e.to_string())?
        };
        let element_heap = self.load_heap(element)?;
        let slot_heap = self.load_heap(cursor.var_slot)?;
        let either = self
            .builder
            .build_or(element_heap, slot_heap, "heaps")
            .map_err(|e| e.to_string())?;
        let plain = self
            .builder
            .build_int_compare(IntPredicate::EQ, either, self.i32_ty.const_zero(), "plain")
            .map_err(|e| e.to_string())?;
        let copy = self.context.append_basic_block(function, "elementplain");
        let call = self.context.append_basic_block(function, "elementheld");
        let done = self.context.append_basic_block(function, "elementread");
        self.builder
            .build_conditional_branch(plain, copy, call)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(copy);
        for half in [0u64, 8] {
            let from = self.value_field(element, half)?;
            let to = self.value_field(cursor.var_slot, half)?;
            let word = self
                .builder
                .build_load(self.i64_ty, from, "half")
                .map_err(|e| e.to_string())?;
            self.builder
                .build_store(to, word)
                .map_err(|e| e.to_string())?;
        }
        self.builder
            .build_unconditional_branch(done)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(call);
        self.builder
            .build_call(
                self.fn_iter_at,
                &[
                    cursor.var_slot.into(),
                    cursor.container_ptr.into(),
                    i.into(),
                ],
                "",
            )
            .map_err(|e| e.to_string())?;
        self.builder
            .build_unconditional_branch(done)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(done);
        Ok(())
    }

    /// `name += piece` through `helper` (`code_add_into`/`code_add_take`).
    /// In code that runs many times, two numbers are added in line first:
    /// the same addition, in the same order, those functions begin with. A
    /// number holds nothing on the heap, so nothing is released and a
    /// number temporary needs no clearing.
    ///
    /// `numbers` false skips the attempt to add two numbers: `infer.rs`
    /// knows the variable never holds one (a hint only; the call still
    /// adds anything). Checks for a failure on the paths that call, so
    /// the caller does not.
    /// `name = name + rhs` where `rhs` is computed into a temporary and
    /// grown in: the general case of the statement `gen_assign` fuses.
    fn gen_grow_by(
        &mut self,
        slot: PointerValue<'a>,
        lhs: &Expr,
        rhs: &Expr,
    ) -> Result<(), String> {
        let piece = self.gen_expr(rhs)?;
        // A part just computed into a temporary is handed over,
        // as `gen_assign` moves one; `code_add_take` leaves it
        // empty, so its clear is skipped.
        let temp = self
            .temps
            .iter()
            .rposition(|(ptr, count, _)| *ptr == piece && *count == 1);
        let helper = if temp.is_some() {
            self.fn_add_take
        } else {
            self.fn_add_into
        };
        // A list or object literal, or a variable known never to
        // hold a number, cannot be added as one.
        let numbers = !matches!(rhs, Expr::Array(..) | Expr::Object(..))
            && !self.layouts.not_numbers.contains(&slot_key_expr(lhs));
        self.gen_add_into(helper, slot, piece, numbers)?;
        if let Some(at) = temp {
            self.temps[at].2 = true;
        }
        Ok(())
    }

    fn gen_add_into(
        &mut self,
        helper: FunctionValue<'a>,
        slot: PointerValue<'a>,
        piece: PointerValue<'a>,
        numbers: bool,
    ) -> Result<(), String> {
        if !self.hot() {
            self.builder
                .build_call(helper, &[slot.into(), piece.into()], "")
                .map_err(|e| e.to_string())?;
            return self.check_failed();
        }
        let function = self.current_function();
        if !numbers {
            let done = self.context.append_basic_block(function, "added");
            if helper == self.fn_add_take && !self.wasm {
                self.append_in_line(slot, piece, done)?;
            }
            self.builder
                .build_call(helper, &[slot.into(), piece.into()], "")
                .map_err(|e| e.to_string())?;
            self.check_failed()?;
            self.builder
                .build_unconditional_branch(done)
                .map_err(|e| e.to_string())?;
            self.builder.position_at_end(done);
            return Ok(());
        }
        let left = self.has_tag(slot, 0)?;
        let right = self.has_tag(piece, 0)?;
        let both = self
            .builder
            .build_and(left, right, "bothnumbers")
            .map_err(|e| e.to_string())?;
        let add = self.context.append_basic_block(function, "addnumbers");
        let call = self.context.append_basic_block(function, "addcall");
        let done = self.context.append_basic_block(function, "added");
        self.builder
            .build_conditional_branch(both, add, call)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(add);
        let a = self.load_number(slot)?;
        let b = self.load_number(piece)?;
        let sum = self
            .builder
            .build_float_add(a, b, "sum")
            .map_err(|e| e.to_string())?;
        self.finite(sum, None)?;
        let at = self.value_field(slot, 8)?;
        self.builder
            .build_store(at, sum)
            .map_err(|e| e.to_string())?;
        self.builder
            .build_unconditional_branch(done)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(call);
        if helper == self.fn_add_take && !self.wasm {
            self.append_in_line(slot, piece, done)?;
        }
        self.builder
            .build_call(helper, &[slot.into(), piece.into()], "")
            .map_err(|e| e.to_string())?;
        self.check_failed()?;
        self.builder
            .build_unconditional_branch(done)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(done);
        Ok(())
    }

    /// Leaves the builder where the value at `slot` is a list on the heap
    /// that nothing else holds (its count, the i32 sixteen bytes before
    /// the block, is 1), and answers the block; anything else goes to
    /// `slow`.
    fn alone_list(
        &mut self,
        slot: PointerValue<'a>,
        slow: BasicBlock<'a>,
    ) -> Result<PointerValue<'a>, String> {
        let function = self.current_function();
        let is_array = self.has_tag(slot, 4)?;
        let heap = self.holds_heap(slot)?;
        let both = self
            .builder
            .build_and(is_array, heap, "heaplist")
            .map_err(|e| e.to_string())?;
        let held = self.context.append_basic_block(function, "heldlist");
        self.builder
            .build_conditional_branch(both, held, slow)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(held);
        let list = self.load_list(slot)?;
        let count = self.block_word_i32(list, -16)?;
        let alone = self
            .builder
            .build_int_compare(
                IntPredicate::EQ,
                count,
                self.i32_ty.const_int(1, false),
                "alone",
            )
            .map_err(|e| e.to_string())?;
        let fast = self.context.append_basic_block(function, "alonelist");
        self.builder
            .build_conditional_branch(alone, fast, slow)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(fast);
        Ok(list)
    }

    /// The i32 at `offset` from a block's payload (runtime.c's
    /// `CodeHeader`: the count at -16, the pool class at -12).
    fn block_word_i32(&self, block: PointerValue<'a>, offset: i64) -> Result<IntValue<'a>, String> {
        let at = unsafe {
            self.builder
                .build_gep(
                    self.i8_ty,
                    block,
                    &[self.i64_ty.const_int(offset as u64, true)],
                    "hdr",
                )
                .map_err(|e| e.to_string())?
        };
        Ok(self
            .builder
            .build_load(self.i32_ty, at, "hdrword")
            .map_err(|e| e.to_string())?
            .into_int_value())
    }

    /// A list block's length, and its slot `index`.
    fn list_len(&self, list: PointerValue<'a>) -> Result<IntValue<'a>, String> {
        Ok(self
            .builder
            .build_load(self.i64_ty, list, "len")
            .map_err(|e| e.to_string())?
            .into_int_value())
    }

    fn list_slot(
        &self,
        list: PointerValue<'a>,
        index: IntValue<'a>,
    ) -> Result<PointerValue<'a>, String> {
        let items = self.list_items(list)?;
        let bytes = self
            .builder
            .build_int_mul(index, self.i64_ty.const_int(VALUE_SIZE, false), "bytes")
            .map_err(|e| e.to_string())?;
        unsafe {
            self.builder
                .build_gep(self.i8_ty, items, &[bytes], "slot")
                .map_err(|e| e.to_string())
        }
    }

    fn zero_value(&self, slot: PointerValue<'a>) -> Result<(), String> {
        for offset in [0, 8] {
            let at = self.value_field(slot, offset)?;
            self.builder
                .build_store(at, self.i64_ty.const_zero())
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// `out = list[length - 1]` right before the list is cut by one
    /// (`take_last_sites`): when the list is held alone and not empty, its
    /// last element moves into `out` in line, `out`'s old value let go;
    /// otherwise `code_take_last`.
    fn gen_take_last(
        &mut self,
        out: PointerValue<'a>,
        source: PointerValue<'a>,
    ) -> Result<(), String> {
        if !self.hot() {
            self.builder
                .build_call(self.fn_take_last, &[out.into(), source.into()], "")
                .map_err(|e| e.to_string())?;
            return self.check_failed();
        }
        let function = self.current_function();
        let slow = self.context.append_basic_block(function, "takeslow");
        let done = self.context.append_basic_block(function, "taken");
        let list = self.alone_list(source, slow)?;
        let len = self.list_len(list)?;
        let some = self
            .builder
            .build_int_compare(IntPredicate::SGT, len, self.i64_ty.const_zero(), "some")
            .map_err(|e| e.to_string())?;
        let fast = self.context.append_basic_block(function, "take");
        self.builder
            .build_conditional_branch(some, fast, slow)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(fast);
        // Nothing `out` holds can hold the list: its count is 1.
        self.release_if_heap(out, false)?;
        let last_at = self
            .builder
            .build_int_sub(len, self.i64_ty.const_int(1, false), "lastat")
            .map_err(|e| e.to_string())?;
        let last = self.list_slot(list, last_at)?;
        self.copy_words(out, last)?;
        self.zero_value(last)?;
        self.builder
            .build_unconditional_branch(done)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(slow);
        self.builder
            .build_call(self.fn_take_last, &[out.into(), source.into()], "")
            .map_err(|e| e.to_string())?;
        self.check_failed()?;
        self.builder
            .build_unconditional_branch(done)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(done);
        Ok(())
    }

    /// `name = name[0, length - 1)`: when the list is held alone and has
    /// more than one element, its last let go and its length cut in line;
    /// otherwise `code_drop_last`.
    fn gen_drop_last(&mut self, slot: PointerValue<'a>) -> Result<(), String> {
        if !self.hot() {
            self.builder
                .build_call(self.fn_drop_last, &[slot.into()], "")
                .map_err(|e| e.to_string())?;
            return self.check_failed();
        }
        let function = self.current_function();
        let slow = self.context.append_basic_block(function, "dropslow");
        let done = self.context.append_basic_block(function, "dropped");
        let list = self.alone_list(slot, slow)?;
        let len = self.list_len(list)?;
        let more = self
            .builder
            .build_int_compare(
                IntPredicate::SGT,
                len,
                self.i64_ty.const_int(1, false),
                "more",
            )
            .map_err(|e| e.to_string())?;
        let fast = self.context.append_basic_block(function, "drop");
        self.builder
            .build_conditional_branch(more, fast, slow)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(fast);
        let shorter = self
            .builder
            .build_int_sub(len, self.i64_ty.const_int(1, false), "shorter")
            .map_err(|e| e.to_string())?;
        let last = self.list_slot(list, shorter)?;
        self.release_if_heap(last, false)?;
        self.builder
            .build_store(list, shorter)
            .map_err(|e| e.to_string())?;
        self.builder
            .build_unconditional_branch(done)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(slow);
        self.builder
            .build_call(self.fn_drop_last, &[slot.into()], "")
            .map_err(|e| e.to_string())?;
        self.check_failed()?;
        self.builder
            .build_unconditional_branch(done)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(done);
        Ok(())
    }

    /// `name += piece` with `piece` a temporary that is not a list, `name`
    /// a list held alone with room for one more (native: the room is the
    /// block's pool class, in its header): the piece moves onto the end in
    /// line. Leaves the builder where that did not apply, for the call.
    fn append_in_line(
        &mut self,
        slot: PointerValue<'a>,
        piece: PointerValue<'a>,
        done: BasicBlock<'a>,
    ) -> Result<(), String> {
        let function = self.current_function();
        let slow = self.context.append_basic_block(function, "appendslow");
        let piece_list = self.has_tag(piece, 4)?;
        let check = self.context.append_basic_block(function, "appendcheck");
        self.builder
            .build_conditional_branch(piece_list, slow, check)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(check);
        let list = self.alone_list(slot, slow)?;
        let len = self.list_len(list)?;
        let class = self.block_word_i32(list, -12)?;
        // runtime.c's `room_for`: a malloc'd block's word is MALLOC_ROOM and
        // its units; a pool block's is its class under its pool's number.
        let malloced = self
            .builder
            .build_int_compare(
                IntPredicate::SLT,
                class,
                self.i32_ty.const_zero(),
                "malloced",
            )
            .map_err(|e| e.to_string())?;
        let mask = self
            .builder
            .build_select(
                malloced,
                self.i32_ty.const_int(0x7fff_ffff, false),
                self.i32_ty.const_int(63, false),
                "unitmask",
            )
            .map_err(|e| e.to_string())?
            .into_int_value();
        let units = self
            .builder
            .build_and(class, mask, "units")
            .map_err(|e| e.to_string())?;
        let units = self
            .builder
            .build_int_z_extend(units, self.i64_ty, "units64")
            .map_err(|e| e.to_string())?;
        let room = self
            .builder
            .build_left_shift(units, self.i64_ty.const_int(4, false), "room")
            .map_err(|e| e.to_string())?;
        let longer = self
            .builder
            .build_int_add(len, self.i64_ty.const_int(1, false), "longer")
            .map_err(|e| e.to_string())?;
        let slots = self
            .builder
            .build_int_mul(longer, self.i64_ty.const_int(VALUE_SIZE, false), "slots")
            .map_err(|e| e.to_string())?;
        // The header and the list's head before its slots.
        let need = self
            .builder
            .build_int_add(slots, self.i64_ty.const_int(16 + LIST_HEAD, false), "need")
            .map_err(|e| e.to_string())?;
        let fits = self
            .builder
            .build_int_compare(IntPredicate::ULE, need, room, "fits")
            .map_err(|e| e.to_string())?;
        let fast = self.context.append_basic_block(function, "append");
        self.builder
            .build_conditional_branch(fits, fast, slow)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(fast);
        let end = self.list_slot(list, len)?;
        self.copy_words(end, piece)?;
        self.zero_value(piece)?;
        self.builder
            .build_store(list, longer)
            .map_err(|e| e.to_string())?;
        self.builder
            .build_unconditional_branch(done)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(slow);
        Ok(())
    }

    /// The `heap` word of the value `ptr` points at: nonzero when it holds
    /// a counted block.
    fn load_heap(&self, ptr: PointerValue<'a>) -> Result<IntValue<'a>, String> {
        let at = self.value_field(ptr, 4)?;
        Ok(self
            .builder
            .build_load(self.i32_ty, at, "heap")
            .map_err(|e| e.to_string())?
            .into_int_value())
    }

    /// The byte at `offset` inside the value `ptr` points at.
    fn value_field(&self, ptr: PointerValue<'a>, offset: u64) -> Result<PointerValue<'a>, String> {
        let offset = self.i64_ty.const_int(offset, false);
        unsafe {
            self.builder
                .build_gep(self.i8_ty, ptr, &[offset], "field")
                .map_err(|e| e.to_string())
        }
    }

    /// The element a number `n` names in a list of `len`: its index, and
    /// whether `n` is a whole number from 0 below `len`. Checked as whole
    /// numbers, not as fractions: a loop's counter is a whole number LLVM
    /// can see through, and then the check is one comparison.
    /// The conversion is frozen, so an `n` outside an i64's range gives some
    /// whole number rather than poison; it converts back to something other
    /// than `n`, or (near 2^63) to an index far past any list.
    /// An index (`xs[i * n + j]`) where code runs many times: its number
    /// as always, and, when it is `+`, `-` and `*` over plain numbers and
    /// whole literals, the same value in integers beside it, which
    /// `element_index` then uses. Every
    /// check stays: each number must be whole, and every value on the way
    /// within ±2^53, where double arithmetic on whole numbers is exact, so
    /// the integer is the number exactly; otherwise the read takes the
    /// slow side with the number, as before. Written this way LLVM can
    /// prove the checks on loop counters true and drop them; on the double
    /// it could not, and each read converted and compared.
    fn gen_index_key(&mut self, expr: &Expr) -> Result<Val<'a>, String> {
        if !self.hot()
            || !matches!(
                expr,
                Expr::Binary(_, BinOp::Add | BinOp::Sub | BinOp::Mul, _)
            )
        {
            return self.gen_val(expr);
        }
        // A number that is exactly an integer within ±2^53 is finite: said
        // of the integer, the double's own arithmetic can still be dropped.
        let key = self.gen_deferred(expr, self.never_fails(expr))?;
        if let Val::Num(n) = key {
            let exact = self.exact_int(expr)?;
            if let Some(exact) = exact {
                self.exact_indexes.insert(n, exact);
            }
            if self.unchecked.remove(&n) {
                self.finite(n, exact.map(|(_, ok)| ok))?;
            }
        }
        Ok(key)
    }

    /// `expr` in `i64`, with whether that is exactly its number: `None`
    /// when it is not made of plain numbers, whole literals, `+`, `-`, `*`.
    fn exact_int(&mut self, expr: &Expr) -> Result<Option<(IntValue<'a>, IntValue<'a>)>, String> {
        const LIMIT: f64 = 9_007_199_254_740_992.0; // 2^53
        let yes = self.context.bool_type().const_int(1, false);
        match expr {
            Expr::Number(v) if v.fract() == 0.0 && v.abs() <= LIMIT => {
                Ok(Some((self.i64_ty.const_int(*v as i64 as u64, true), yes)))
            }
            Expr::Ident(_) => {
                let Val::Num(f) = self.gen_val(expr)? else {
                    return Ok(None);
                };
                let b = self.builder;
                let raw = b
                    .build_float_to_signed_int(f, self.i64_ty, "leaf")
                    .map_err(|e| e.to_string())?;
                let i = unsafe {
                    IntValue::new(inkwell::llvm_sys::core::LLVMBuildFreeze(
                        b.as_mut_ptr(),
                        inkwell::values::AsValueRef::as_value_ref(&raw),
                        c"leafint".as_ptr(),
                    ))
                };
                // Whole: `trunc(f) == f`; within ±2^53: two comparisons on
                // `f`. Asked of the number rather than of `i` because LLVM
                // knows a converted loop counter answers yes to each, and
                // drops them.
                let trunc = inkwell::intrinsics::Intrinsic::find("llvm.trunc")
                    .ok_or("llvm.trunc is missing")?
                    .get_declaration(self.module, &[self.f64_ty.into()])
                    .ok_or("llvm.trunc.f64 is missing")?;
                let cut = b
                    .build_call(trunc, &[f.into()], "leaftrunc")
                    .map_err(|e| e.to_string())?
                    .try_as_basic_value()
                    .left()
                    .expect("llvm.trunc returns a double")
                    .into_float_value();
                let whole = b
                    .build_float_compare(FloatPredicate::OEQ, cut, f, "leafwhole")
                    .map_err(|e| e.to_string())?;
                let low = b
                    .build_float_compare(
                        FloatPredicate::OGE,
                        f,
                        self.f64_ty.const_float(-LIMIT),
                        "leaflow",
                    )
                    .map_err(|e| e.to_string())?;
                let high = b
                    .build_float_compare(
                        FloatPredicate::OLE,
                        f,
                        self.f64_ty.const_float(LIMIT),
                        "leafhigh",
                    )
                    .map_err(|e| e.to_string())?;
                let ok = b
                    .build_and(whole, low, "leafok")
                    .map_err(|e| e.to_string())?;
                let ok = b.build_and(ok, high, "leafok").map_err(|e| e.to_string())?;
                Ok(Some((i, ok)))
            }
            Expr::Binary(lhs, op @ (BinOp::Add | BinOp::Sub | BinOp::Mul), rhs) => {
                let Some((a, a_ok)) = self.exact_int(lhs)? else {
                    return Ok(None);
                };
                let Some((c, c_ok)) = self.exact_int(rhs)? else {
                    return Ok(None);
                };
                let b = self.builder;
                let both = b
                    .build_and(a_ok, c_ok, "bothexact")
                    .map_err(|e| e.to_string())?;
                // Each side within ±2^53: a sum or difference fits an i64,
                // a product may not.
                let (result, ok) = match op {
                    BinOp::Add => (
                        b.build_int_add(a, c, "exactsum")
                            .map_err(|e| e.to_string())?,
                        both,
                    ),
                    BinOp::Sub => (
                        b.build_int_sub(a, c, "exactdiff")
                            .map_err(|e| e.to_string())?,
                        both,
                    ),
                    _ => {
                        let smul = inkwell::intrinsics::Intrinsic::find("llvm.smul.with.overflow")
                            .ok_or("llvm.smul.with.overflow is missing")?
                            .get_declaration(self.module, &[self.i64_ty.into()])
                            .ok_or("llvm.smul.with.overflow.i64 is missing")?;
                        let pair = b
                            .build_call(smul, &[a.into(), c.into()], "exactmul")
                            .map_err(|e| e.to_string())?
                            .try_as_basic_value()
                            .left()
                            .expect("smul.with.overflow returns a pair")
                            .into_struct_value();
                        let product = b
                            .build_extract_value(pair, 0, "exactproduct")
                            .map_err(|e| e.to_string())?
                            .into_int_value();
                        let overflow = b
                            .build_extract_value(pair, 1, "overflow")
                            .map_err(|e| e.to_string())?
                            .into_int_value();
                        let fits = b.build_not(overflow, "fits").map_err(|e| e.to_string())?;
                        (
                            product,
                            b.build_and(both, fits, "mulexact")
                                .map_err(|e| e.to_string())?,
                        )
                    }
                };
                let small = self.within_exact(result)?;
                let ok = b.build_and(ok, small, "exact").map_err(|e| e.to_string())?;
                Ok(Some((result, ok)))
            }
            _ => Ok(None),
        }
    }

    /// Whether `i` is within ±2^53.
    fn within_exact(&self, i: IntValue<'a>) -> Result<IntValue<'a>, String> {
        let limit = 1u64 << 53;
        let shifted = self
            .builder
            .build_int_add(i, self.i64_ty.const_int(limit, false), "shifted")
            .map_err(|e| e.to_string())?;
        self.builder
            .build_int_compare(
                IntPredicate::ULE,
                shifted,
                self.i64_ty.const_int(limit * 2, false),
                "withinexact",
            )
            .map_err(|e| e.to_string())
    }

    fn element_index(
        &self,
        n: FloatValue<'a>,
        len: IntValue<'a>,
    ) -> Result<(IntValue<'a>, IntValue<'a>), String> {
        let b = self.builder;
        if let Some(&(i, exact)) = self.exact_indexes.get(&n) {
            let below = b
                .build_int_compare(IntPredicate::ULT, i, len, "below")
                .map_err(|e| e.to_string())?;
            let ok = b
                .build_and(exact, below, "elementok")
                .map_err(|e| e.to_string())?;
            return Ok((i, ok));
        }
        let raw = b
            .build_float_to_signed_int(n, self.i64_ty, "i")
            .map_err(|e| e.to_string())?;
        let i = unsafe {
            IntValue::new(inkwell::llvm_sys::core::LLVMBuildFreeze(
                b.as_mut_ptr(),
                inkwell::values::AsValueRef::as_value_ref(&raw),
                c"index".as_ptr(),
            ))
        };
        let back = b
            .build_signed_int_to_float(i, self.f64_ty, "back")
            .map_err(|e| e.to_string())?;
        let whole = b
            .build_float_compare(FloatPredicate::OEQ, back, n, "whole")
            .map_err(|e| e.to_string())?;
        // Unsigned: a negative index is past every length.
        let below = b
            .build_int_compare(IntPredicate::ULT, i, len, "below")
            .map_err(|e| e.to_string())?;
        let ok = b
            .build_and(whole, below, "elementok")
            .map_err(|e| e.to_string())?;
        Ok((i, ok))
    }

    /// The block (`CodeList`) of the list or object `value` holds — null for
    /// an empty one. Only for a value whose tag says it is one.
    fn load_list(&self, value: PointerValue<'a>) -> Result<PointerValue<'a>, String> {
        let at = self.value_field(value, 8)?;
        Ok(self
            .builder
            .build_load(self.i8_ptr_ty, at, "list")
            .map_err(|e| e.to_string())?
            .into_pointer_value())
    }

    /// A list block's first slot: just past its count and keys.
    fn list_items(&self, list: PointerValue<'a>) -> Result<PointerValue<'a>, String> {
        self.value_field(list, LIST_HEAD)
    }

    /// Whether the value `ptr` points at is of kind `tag` (`ast::ValueKind::tag`).
    fn has_tag(&self, ptr: PointerValue<'a>, tag: u64) -> Result<IntValue<'a>, String> {
        let found = self
            .builder
            .build_load(self.i32_ty, ptr, "tag")
            .map_err(|e| e.to_string())?
            .into_int_value();
        self.builder
            .build_int_compare(
                IntPredicate::EQ,
                found,
                self.i32_ty.const_int(tag, false),
                "is_tag",
            )
            .map_err(|e| e.to_string())
    }

    /// The `number` of the value `ptr` points at. Every slot has those
    /// bytes, so reading them is safe whatever the kind — only meaningful
    /// for a number, and only used where `has_tag` said so.
    fn load_number(&self, ptr: PointerValue<'a>) -> Result<FloatValue<'a>, String> {
        let at = self.value_field(ptr, 8)?;
        Ok(self
            .builder
            .build_load(self.f64_ty, at, "number")
            .map_err(|e| e.to_string())?
            .into_float_value())
    }

    /// The `boolean` of the value `ptr` points at, as an `i1` — the same
    /// "any bytes, meaningful only for its kind" read as `load_number`.
    fn load_flag(&self, ptr: PointerValue<'a>) -> Result<IntValue<'a>, String> {
        let at = self.value_field(ptr, self.bool_offset)?;
        let raw = self
            .builder
            .build_load(self.i32_ty, at, "boolean")
            .map_err(|e| e.to_string())?
            .into_int_value();
        self.builder
            .build_int_compare(IntPredicate::NE, raw, self.i32_ty.const_zero(), "flag")
            .map_err(|e| e.to_string())
    }

    /// A number written into a variable's slot. Through `code_number`, not
    /// in line: the slot may hold text or a list to release first, and a
    /// branch for that at every assignment makes a page's program a tenth
    /// bigger for one call saved.
    fn write_number(&self, slot: PointerValue<'a>, n: FloatValue<'a>) -> Result<(), String> {
        self.builder
            .build_call(self.fn_number, &[slot.into(), n.into()], "")
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// `write_number` in a loop's fast version: in line when the slot holds
    /// nothing on the heap, `bail` when it does.
    fn write_number_or(
        &mut self,
        slot: PointerValue<'a>,
        n: FloatValue<'a>,
        bail: BasicBlock<'a>,
    ) -> Result<(), String> {
        let heap_at = self.value_field(slot, 4)?;
        let heap = self
            .builder
            .build_load(self.i32_ty, heap_at, "heap")
            .map_err(|e| e.to_string())?
            .into_int_value();
        let empty = self
            .builder
            .build_int_compare(IntPredicate::EQ, heap, self.i32_ty.const_zero(), "empty")
            .map_err(|e| e.to_string())?;
        let store = self
            .context
            .append_basic_block(self.current_function(), "storenumber");
        self.builder
            .build_conditional_branch(empty, store, bail)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(store);
        self.builder
            .build_store(slot, self.i32_ty.const_zero())
            .map_err(|e| e.to_string())?;
        let at = self.value_field(slot, 8)?;
        self.builder.build_store(at, n).map_err(|e| e.to_string())?;
        Ok(())
    }

    /// `code_null(slot)`, in line unless the slot holds something on the
    /// heap that has to be released first.
    fn store_null(&mut self, slot: PointerValue<'a>) -> Result<(), String> {
        let heap = self.holds_heap(slot)?;
        let null = self.fn_null;
        self.branch_on(
            heap,
            |gen| {
                gen.builder
                    .build_call(null, &[slot.into()], "")
                    .map_err(|e| e.to_string())?;
                Ok(())
            },
            |gen| {
                gen.builder
                    .build_store(slot, gen.i32_ty.const_int(CODE_NULL_TAG, false))
                    .map_err(|e| e.to_string())?;
                Ok(())
            },
        )
    }

    /// Clears the temporary `slot` now, calling only when it holds
    /// something on the heap, so the statement's end need not.
    fn settle_temp(&mut self, slot: PointerValue<'a>, count: u64) -> Result<(), String> {
        for at in 0..count {
            let one = self.slot_at(slot, at, "settle")?;
            self.release_if_heap(one, true)?;
        }
        if let Some(t) = self
            .temps
            .iter()
            .rposition(|(ptr, c, _)| *ptr == slot && *c == count)
        {
            self.temps[t].2 = true;
        }
        Ok(())
    }

    /// Whether `slot` holds a block on the heap, as an `i1`.
    fn holds_heap(&self, slot: PointerValue<'a>) -> Result<IntValue<'a>, String> {
        let heap_at = self.value_field(slot, 4)?;
        let heap = self
            .builder
            .build_load(self.i32_ty, heap_at, "heap")
            .map_err(|e| e.to_string())?
            .into_int_value();
        self.builder
            .build_int_compare(IntPredicate::NE, heap, self.i32_ty.const_zero(), "onheap")
            .map_err(|e| e.to_string())
    }

    /// Runs `slow` (a runtime call) only when `cond` holds, and `fast`
    /// (stores in line) otherwise; the builder ends after both.
    fn branch_on(
        &mut self,
        cond: IntValue<'a>,
        slow: impl FnOnce(&mut Self) -> Result<(), String>,
        fast: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<(), String> {
        let function = self.current_function();
        let slow_block = self.context.append_basic_block(function, "slow");
        let fast_block = self.context.append_basic_block(function, "fast");
        let done = self.context.append_basic_block(function, "done");
        self.builder
            .build_conditional_branch(cond, slow_block, fast_block)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(slow_block);
        slow(self)?;
        self.builder
            .build_unconditional_branch(done)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(fast_block);
        fast(self)?;
        self.builder
            .build_unconditional_branch(done)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(done);
        Ok(())
    }

    /// `code_number(slot, n)`, in line unless the slot holds something on
    /// the heap that has to be released first. For the slots an emit hands
    /// its values through, which almost never do.
    fn store_number(&mut self, slot: PointerValue<'a>, n: FloatValue<'a>) -> Result<(), String> {
        let heap = self.holds_heap(slot)?;
        self.branch_on(
            heap,
            |gen| gen.write_number(slot, n),
            |gen| {
                gen.builder
                    .build_store(slot, gen.i32_ty.const_zero())
                    .map_err(|e| e.to_string())?;
                let heap_at = gen.value_field(slot, 4)?;
                gen.builder
                    .build_store(heap_at, gen.i32_ty.const_zero())
                    .map_err(|e| e.to_string())?;
                let at = gen.value_field(slot, 8)?;
                gen.builder.build_store(at, n).map_err(|e| e.to_string())?;
                Ok(())
            },
        )
    }

    /// `code_copy(dst, src)`, in line when neither holds anything on the
    /// heap: nothing to retain or release, so it is the sixteen bytes.
    fn copy_value(&mut self, dst: PointerValue<'a>, src: PointerValue<'a>) -> Result<(), String> {
        let src_heap = self.holds_heap(src)?;
        let dst_heap = self.holds_heap(dst)?;
        let either = self
            .builder
            .build_or(src_heap, dst_heap, "eitherheap")
            .map_err(|e| e.to_string())?;
        let copy = self.fn_copy;
        self.branch_on(
            either,
            |gen| {
                gen.builder
                    .build_call(copy, &[dst.into(), src.into()], "")
                    .map_err(|e| e.to_string())?;
                Ok(())
            },
            |gen| {
                for offset in [0, 8] {
                    let from = gen.value_field(src, offset)?;
                    let word = gen
                        .builder
                        .build_load(gen.i64_ty, from, "word")
                        .map_err(|e| e.to_string())?;
                    let to = gen.value_field(dst, offset)?;
                    gen.builder
                        .build_store(to, word)
                        .map_err(|e| e.to_string())?;
                }
                Ok(())
            },
        )
    }

    /// The sixteen bytes of `src` into `dst`.
    fn copy_words(&self, dst: PointerValue<'a>, src: PointerValue<'a>) -> Result<(), String> {
        for offset in [0, 8] {
            let from = self.value_field(src, offset)?;
            let word = self
                .builder
                .build_load(self.i64_ty, from, "word")
                .map_err(|e| e.to_string())?;
            let to = self.value_field(dst, offset)?;
            self.builder
                .build_store(to, word)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// `code_retain(slot)` in line: one more reference on the block of a
    /// value on the heap, its count the i32 sixteen bytes before the payload
    /// (runtime.c's `CodeHeader`); nothing otherwise.
    fn retain_in_line(&mut self, slot: PointerValue<'a>) -> Result<(), String> {
        let heap = self.holds_heap(slot)?;
        self.branch_on(
            heap,
            |gen| {
                let block = gen.load_list(slot)?;
                let count_at = unsafe {
                    gen.builder
                        .build_gep(
                            gen.i8_ty,
                            block,
                            &[gen.i64_ty.const_int((-16i64) as u64, true)],
                            "countat",
                        )
                        .map_err(|e| e.to_string())?
                };
                let count = gen
                    .builder
                    .build_load(gen.i32_ty, count_at, "count")
                    .map_err(|e| e.to_string())?
                    .into_int_value();
                let more = gen
                    .builder
                    .build_int_add(count, gen.i32_ty.const_int(1, false), "more")
                    .map_err(|e| e.to_string())?;
                gen.builder
                    .build_store(count_at, more)
                    .map_err(|e| e.to_string())?;
                Ok(())
            },
            |_| Ok(()),
        )
    }

    /// `number` into a slot that holds nothing on the heap: two stores.
    fn store_number_bare(&self, slot: PointerValue<'a>, n: FloatValue<'a>) -> Result<(), String> {
        self.builder
            .build_store(slot, self.i64_ty.const_zero())
            .map_err(|e| e.to_string())?;
        let at = self.value_field(slot, 8)?;
        self.builder.build_store(at, n).map_err(|e| e.to_string())?;
        Ok(())
    }

    /// One value into a slot known to hold nothing on the heap (a cleared
    /// scratch slot, such as an object literal's), with no runtime call: a
    /// number is two stores, a temporary's value moves (its sixteen bytes,
    /// the temporary zeroed), and anything else (a variable, an element, a
    /// field, read where it stands through `gen_peek`) is copied with its
    /// count raised in line. binary_trees' `up += { l = level[j], r =
    /// level[j + 1] }` was nine calls a node.
    fn hand_value_bare(&mut self, dest: PointerValue<'a>, value: &Expr) -> Result<(), String> {
        if let Expr::Null = value {
            let null = self.null_constant();
            return self.copy_words(dest, null);
        }
        let value_mark = self.temps.len();
        let val = match value {
            Expr::Index(..) | Expr::Field(..) => Val::Boxed(self.gen_peek(value)?),
            _ => self.gen_operand(value)?,
        };
        let val = self.settle(val)?;
        if let Val::Num(n) = val {
            self.store_number_bare(dest, n)?;
        } else {
            let value_ptr = self.box_val(val)?;
            let temp = (value_mark..self.temps.len())
                .rev()
                .find(|&t| self.temps[t].0 == value_ptr && self.temps[t].1 == 1);
            self.copy_words(dest, value_ptr)?;
            match temp {
                Some(t) => {
                    for offset in [0, 8] {
                        let at = self.value_field(value_ptr, offset)?;
                        self.builder
                            .build_store(at, self.i64_ty.const_zero())
                            .map_err(|e| e.to_string())?;
                    }
                    self.temps[t].2 = true;
                }
                None => self.retain_in_line(dest)?,
            }
        }
        self.clear_temps_from(value_mark)?;
        self.bound_block()
    }

    /// `code_release(slot)`, called only when the slot holds something on
    /// the heap; nothing to do otherwise.
    fn release_if_heap(&mut self, slot: PointerValue<'a>, clear: bool) -> Result<(), String> {
        let heap = self.holds_heap(slot)?;
        let helper = if clear {
            self.fn_clear
        } else {
            self.fn_release
        };
        let wasm = self.wasm;
        self.branch_on(
            heap,
            |gen| {
                if wasm {
                    gen.builder
                        .build_call(helper, &[slot.into()], "")
                        .map_err(|e| e.to_string())?;
                    return Ok(());
                }
                // Native: a block something else still holds only loses a
                // count, in line; the call is for the last reference.
                let block = gen.load_list(slot)?;
                let count = gen.block_word_i32(block, -16)?;
                let last = gen
                    .builder
                    .build_int_compare(
                        IntPredicate::EQ,
                        count,
                        gen.i32_ty.const_int(1, false),
                        "last",
                    )
                    .map_err(|e| e.to_string())?;
                gen.branch_on(
                    last,
                    |gen| {
                        gen.builder
                            .build_call(helper, &[slot.into()], "")
                            .map_err(|e| e.to_string())?;
                        Ok(())
                    },
                    |gen| {
                        let less = gen
                            .builder
                            .build_int_sub(count, gen.i32_ty.const_int(1, false), "less")
                            .map_err(|e| e.to_string())?;
                        let at = unsafe {
                            gen.builder
                                .build_gep(
                                    gen.i8_ty,
                                    block,
                                    &[gen.i64_ty.const_int((-16i64) as u64, true)],
                                    "countat",
                                )
                                .map_err(|e| e.to_string())?
                        };
                        gen.builder
                            .build_store(at, less)
                            .map_err(|e| e.to_string())?;
                        if clear {
                            gen.zero_value(slot)?;
                        }
                        Ok(())
                    },
                )
            },
            |_| Ok(()),
        )
    }

    /// One value into a slot an emit hands on (an argument, an answer
    /// field): a number stored in line, a temporary moved, anything else
    /// copied.
    fn hand_value(&mut self, dest: PointerValue<'a>, value: &Expr) -> Result<(), String> {
        let value_mark = self.temps.len();
        let val = self.gen_operand(value)?;
        let val = self.settle(val)?;
        if let Val::Num(n) = val {
            self.store_number(dest, n)?;
        } else {
            let value_ptr = self.box_val(val)?;
            let temp = (value_mark..self.temps.len())
                .rev()
                .find(|&t| self.temps[t].0 == value_ptr && self.temps[t].1 == 1);
            match temp {
                Some(t) => {
                    self.builder
                        .build_call(self.fn_move, &[dest.into(), value_ptr.into()], "")
                        .map_err(|e| e.to_string())?;
                    self.temps[t].2 = true;
                }
                None => self.copy_value(dest, value_ptr)?,
            }
        }
        self.clear_temps_from(value_mark)?;
        self.bound_block()
    }

    fn write_bool(&self, slot: PointerValue<'a>, b: IntValue<'a>) -> Result<(), String> {
        let flag = self
            .builder
            .build_int_z_extend(b, self.i32_ty, "flag")
            .map_err(|e| e.to_string())?;
        self.builder
            .build_call(self.fn_bool, &[slot.into(), flag.into()], "")
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// A number the runtime left in a slot, read out as one; anything else
    /// as it is.
    fn settle(&self, value: Val<'a>) -> Result<Val<'a>, String> {
        match value {
            Val::Held(ptr) => self.load_number(ptr).map(Val::Num),
            _ => Ok(value),
        }
    }

    /// An operand already known to be a number, as one.
    fn number_of(&self, operand: Val<'a>) -> Result<FloatValue<'a>, String> {
        match operand {
            Val::Num(n) => Ok(n),
            Val::Boxed(ptr) | Val::Held(ptr) => self.load_number(ptr),
            Val::Bool(_) => unreachable!("a boolean is never known to be a number"),
        }
    }

    /// Goes on only when `fine`; otherwise runs `fail` — the runtime
    /// function that always did this operation — and leaves through the
    /// function's unwind block.
    ///
    /// Only for an operation whose runtime function *always* fails when
    /// `fine` is false — today `/` by a zero divisor. That is what makes the
    /// slow side a dead end rather than a second path to merge, the same
    /// shape a failure check always had, and it keeps the message the
    /// runtime's own.
    fn guard(
        &mut self,
        fine: IntValue<'a>,
        fail: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<(), String> {
        if fine.get_zero_extended_constant() == Some(1) {
            return Ok(());
        }
        let function = self.current_function();
        let slow = self.context.append_basic_block(function, "slow");
        let fast = self.context.append_basic_block(function, "fast");
        self.builder
            .build_conditional_branch(fine, fast, slow)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(slow);
        fail(self)?;
        let unwind = self.unwind_block()?;
        self.builder
            .build_unconditional_branch(unwind)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(fast);
        Ok(())
    }

    /// `-`, `*`, `/` on two operands, unary `-` (`op` is `Sub`) on one.
    /// Plain floating point when every operand is a known number;
    /// otherwise the runtime function that always did it, as it always did.
    ///
    /// Not a tag check and a fast path for a boxed operand: a
    /// profile of a page that draws shows no time in these calls, and that path
    /// made it 5% bigger and its build a third slower for nothing measurable.
    /// A boxed operand is still known to come back a number, which is
    /// what `Val::Num` from a `load_number` says.
    fn gen_arith(
        &mut self,
        op: BinOp,
        operands: &[Val<'a>],
        deferred: bool,
    ) -> Result<Val<'a>, String> {
        let operands = operands
            .iter()
            .map(|v| self.settle(*v))
            .collect::<Result<Vec<_>, _>>()?;
        let operands = operands.as_slice();
        let known = operands.iter().all(|v| matches!(v, Val::Num(_)));
        if !known && !operands.iter().all(|v| self.read_or_bail(v)) {
            self.check_deferred(operands)?;
        }
        let numbers;
        let operands = if !known && operands.len() == 2 {
            numbers = self.numbers_of(op, operands)?;
            numbers.as_slice()
        } else {
            operands
        };
        let known = operands.iter().all(|v| matches!(v, Val::Num(_)));
        if !known {
            let ptrs = operands
                .iter()
                .map(|v| self.box_val(*v))
                .collect::<Result<Vec<_>, _>>()?;
            let out = self.alloc_plain_temp("arith")?;
            self.call_arith(op, out, &ptrs)?;
            self.check_failed()?;
            return Ok(Val::Held(out));
        }
        if op == BinOp::Div {
            // `code_div` refuses a zero divisor (`-0` included); a divisor
            // only known when the program runs is left to it.
            let divisor = self.number_of(operands[1])?;
            if let Some(n) = self.written(&operands[0]) {
                if !divisor.is_const() {
                    return self.written_over(n, divisor);
                }
            }
            let nonzero = self
                .builder
                .build_float_compare(
                    FloatPredicate::UNE,
                    divisor,
                    self.f64_ty.const_zero(),
                    "nonzero",
                )
                .map_err(|e| e.to_string())?;
            self.guard(nonzero, |gen| {
                let ptrs = operands
                    .iter()
                    .map(|v| gen.box_val(*v))
                    .collect::<Result<Vec<_>, _>>()?;
                let out = gen.alloc_plain_temp("arith")?;
                gen.call_arith(op, out, &ptrs)
            })?;
        }
        let values = operands
            .iter()
            .map(|v| self.number_of(*v))
            .collect::<Result<Vec<_>, _>>()?;
        let b = self.builder;
        let result = match (op, values.as_slice()) {
            (BinOp::Sub, [a]) => b.build_float_neg(*a, "neg"),
            (BinOp::Sub, [a, c]) => b.build_float_sub(*a, *c, "sub"),
            (BinOp::Mul, [a, c]) => b.build_float_mul(*a, *c, "mul"),
            (BinOp::Div, [a, c]) => b.build_float_div(*a, *c, "div"),
            _ => unreachable!("gen_arith is only given -, *, / and unary -"),
        }
        .map_err(|e| e.to_string())?;
        self.result_of(op, &values, result, deferred)
    }

    /// Two operands of an operator that takes only numbers (`-`, `*`, `/`,
    /// ordering), each as a plain number: one `code_operand_number` call for
    /// each side that is not one already, then one failure check. What lets
    /// `a * vec[i]` multiply in line rather than box `a` for `code_mul`.
    fn numbers_of(&mut self, op: BinOp, operands: &[Val<'a>]) -> Result<Vec<Val<'a>>, String> {
        let boxed = operands
            .iter()
            .map(|v| match v {
                Val::Num(_) => Ok(None),
                other => self.box_val(*other).map(Some),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let op_name = self.global_str(op.symbol(), "opname")?;
        let mut numbers = Vec::with_capacity(operands.len());
        let mut called = false;
        for (side, value) in operands.iter().enumerate() {
            let Some(ptr) = boxed[side] else {
                numbers.push(*value);
                continue;
            };
            let other = boxed[1 - side].unwrap_or(self.i8_ptr_ty.const_null());
            if self.likely_numbers.contains(&slot_key(ptr)) && self.hot() {
                // Its slow side calls, unless a failed check leaves instead.
                called |= self.bail.is_none();
                let number = self.likely_number(ptr, other, side == 0, op_name)?;
                numbers.push(Val::Num(number));
                continue;
            }
            called = true;
            let on_left = self.context.i32_type().const_int((side == 0) as u64, false);
            let number = self
                .builder
                .build_call(
                    self.fn_operand_number,
                    &[ptr.into(), other.into(), on_left.into(), op_name.into()],
                    "operand",
                )
                .map_err(|e| e.to_string())?
                .try_as_basic_value()
                .left()
                .expect("code_operand_number returns a double")
                .into_float_value();
            numbers.push(Val::Num(number));
        }
        if called {
            self.check_failed()?;
        }
        Ok(numbers)
    }

    fn call_arith(
        &self,
        op: BinOp,
        out: PointerValue<'a>,
        operands: &[PointerValue<'a>],
    ) -> Result<(), String> {
        let (function, args): (FunctionValue<'a>, Vec<_>) = match (op, operands) {
            (BinOp::Sub, [a]) => (self.fn_neg, vec![out.into(), (*a).into()]),
            (BinOp::Sub, [a, b]) => (self.fn_sub, vec![out.into(), (*a).into(), (*b).into()]),
            (BinOp::Mul, [a, b]) => (self.fn_mul, vec![out.into(), (*a).into(), (*b).into()]),
            (BinOp::Div, [a, b]) => (self.fn_div, vec![out.into(), (*a).into(), (*b).into()]),
            _ => unreachable!("gen_arith is only given -, *, / and unary -"),
        };
        self.builder
            .build_call(function, &args, "")
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// `+` — added in line when both sides are known numbers. Anything else
    /// is `code_add`'s, as it always was: it can join text and lists, so its
    /// slow side is not a dead end, and an in-line number path merging back
    /// cost more code than it saved.
    /// A chain of `+` built once (`join_chain`):
    /// each leaf evaluated where `gen_add` would evaluate it, a slice as a
    /// piece of its text (`code_slice_piece`), each `+` checked right after
    /// its right side (`code_join_check`), and the value built at the end
    /// (`code_join`) with one copy of each byte.
    fn gen_join(&mut self, leaves: &[&Expr]) -> Result<PointerValue<'a>, String> {
        let count = self.i64_ty.const_int(leaves.len() as u64, false);
        // In the entry block, as `gen_text_parts`'s: once a function.
        let pointers = self
            .entry_builder()
            .build_array_alloca(self.i8_ptr_ty, count, "joinleaves")
            .map_err(|e| e.to_string())?;
        let bytes = self
            .entry_builder()
            .build_array_alloca(self.i64_ty, count, "joinbytes")
            .map_err(|e| e.to_string())?;
        let kind = self
            .entry_builder()
            .build_alloca(self.i32_ty, "joinkind")
            .map_err(|e| e.to_string())?;
        for (i, leaf) in leaves.iter().enumerate() {
            let at = self.i64_ty.const_int(i as u64, false);
            let size_at = unsafe {
                self.builder
                    .build_gep(self.i64_ty, bytes, &[at], "joinsize")
            }
            .map_err(|e| e.to_string())?;
            let value = match leaf {
                Expr::Slice { value, from, to } => {
                    let to_end = matches!(&**to, Expr::LengthOf(measured) if **measured == **value);
                    let value_ptr = self.gen_expr(value)?;
                    let from_ptr = self.gen_expr(from)?;
                    let to_ptr = if to_end {
                        self.i8_ptr_ty.const_null()
                    } else {
                        self.gen_expr(to)?
                    };
                    let piece = self.alloc_temp("piece")?;
                    self.builder
                        .build_call(
                            self.fn_slice_piece,
                            &[
                                piece.into(),
                                size_at.into(),
                                value_ptr.into(),
                                from_ptr.into(),
                                to_ptr.into(),
                            ],
                            "",
                        )
                        .map_err(|e| e.to_string())?;
                    self.check_failed()?;
                    piece
                }
                _ => {
                    let value = self.gen_expr(leaf)?;
                    self.builder
                        .build_store(size_at, self.i64_ty.const_all_ones())
                        .map_err(|e| e.to_string())?;
                    value
                }
            };
            let slot = unsafe {
                self.builder
                    .build_gep(self.i8_ptr_ty, pointers, &[at], "joinleaf")
            }
            .map_err(|e| e.to_string())?;
            self.builder
                .build_store(slot, value)
                .map_err(|e| e.to_string())?;
            let first = self.i32_ty.const_int(u64::from(i == 0), false);
            self.builder
                .build_call(
                    self.fn_join_check,
                    &[kind.into(), value.into(), first.into()],
                    "",
                )
                .map_err(|e| e.to_string())?;
            if i > 0 {
                self.check_failed()?;
            }
        }
        let out = self.alloc_temp("joined")?;
        self.builder
            .build_call(
                self.fn_join,
                &[out.into(), pointers.into(), bytes.into(), count.into()],
                "",
            )
            .map_err(|e| e.to_string())?;
        self.check_failed()?;
        Ok(out)
    }

    fn gen_add(&mut self, lhs: &Expr, rhs: &Expr, deferred: bool) -> Result<Val<'a>, String> {
        let lhs = self.gen_deferred(lhs, self.never_fails(rhs))?;
        let lhs = self.settle(lhs)?;
        let rhs = self.gen_deferred(rhs, true)?;
        let rhs = self.settle(rhs)?;
        if let (Val::Num(a), Val::Num(b)) = (lhs, rhs) {
            let sum = self
                .builder
                .build_float_add(a, b, "add")
                .map_err(|e| e.to_string())?;
            return self.result_of(BinOp::Add, &[a, b], sum, deferred);
        }
        if !(self.read_or_bail(&lhs) && self.read_or_bail(&rhs)) {
            self.check_deferred(&[lhs, rhs])?;
        }
        let likely = |gen: &Self, v: &Val<'a>| match v {
            Val::Num(_) => true,
            Val::Boxed(ptr) => gen.likely_numbers.contains(&slot_key(*ptr)),
            _ => false,
        };
        if likely(self, &lhs) && likely(self, &rhs) && self.hot() {
            return self.likely_add(lhs, rhs, deferred);
        }
        let a = self.box_val(lhs)?;
        let b = self.box_val(rhs)?;
        let out = self.alloc_temp("binop")?;
        self.builder
            .build_call(self.fn_add, &[out.into(), a.into(), b.into()], "")
            .map_err(|e| e.to_string())?;
        self.check_failed()?;
        Ok(Val::Boxed(out))
    }

    /// `a + b` where both sides are numbers wherever the program puts them:
    /// added in line when both tags say Number, written into the result's
    /// slot; `code_add` otherwise — a string on either side still joins, a
    /// wrong kind still fails the way it always did.
    fn likely_add(
        &mut self,
        lhs: Val<'a>,
        rhs: Val<'a>,
        deferred: bool,
    ) -> Result<Val<'a>, String> {
        // In a loop's fast version: both numbers, or the generic version.
        if self.bail.is_some() {
            let a = self.likely_number_of(lhs)?;
            let b = self.likely_number_of(rhs)?;
            let sum = self
                .builder
                .build_float_add(a, b, "sum")
                .map_err(|e| e.to_string())?;
            return self.result_of(BinOp::Add, &[a, b], sum, deferred);
        }
        let out = self.alloc_temp("binop")?;
        self.mostly_empty.insert(slot_key(out));
        let function = self.current_function();
        let fast = self.context.append_basic_block(function, "addnumbers");
        let slow = self.context.append_basic_block(function, "addvalues");
        let merge = self.context.append_basic_block(function, "added");
        let mut checks = Vec::new();
        for v in [lhs, rhs] {
            if let Val::Boxed(ptr) = v {
                checks.push(self.has_tag(ptr, 0)?);
            }
        }
        let both = checks
            .into_iter()
            .reduce(|a, b| self.builder.build_and(a, b, "both").expect("and"))
            .unwrap_or_else(|| self.context.bool_type().const_int(1, false));
        self.builder
            .build_conditional_branch(both, fast, slow)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(fast);
        let a = self.number_of(lhs)?;
        let b = self.number_of(rhs)?;
        let sum = self
            .builder
            .build_float_add(a, b, "sum")
            .map_err(|e| e.to_string())?;
        self.finite(sum, None)?;
        // `out` is a fresh temporary — zeroed, heap 0 — so a number is its
        // tag and its bytes.
        self.builder
            .build_store(out, self.i32_ty.const_zero())
            .map_err(|e| e.to_string())?;
        let at = self.value_field(out, 8)?;
        self.builder
            .build_store(at, sum)
            .map_err(|e| e.to_string())?;
        self.builder
            .build_unconditional_branch(merge)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(slow);
        let a = self.box_val(lhs)?;
        let b = self.box_val(rhs)?;
        self.builder
            .build_call(self.fn_add, &[out.into(), a.into(), b.into()], "")
            .map_err(|e| e.to_string())?;
        self.check_failed()?;
        self.builder
            .build_unconditional_branch(merge)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(merge);
        self.likely_numbers.insert(slot_key(out));
        Ok(Val::Boxed(out))
    }

    /// A likely number as a number, in a loop's fast version: its tag
    /// checked, the generic version when it is not one.
    fn likely_number_of(&mut self, value: Val<'a>) -> Result<FloatValue<'a>, String> {
        let Val::Boxed(ptr) = value else {
            return self.number_of(value);
        };
        let bail = self.bail().expect("only asked for in a fast version");
        let function = self.current_function();
        let fast = self.context.append_basic_block(function, "isnumber");
        let is_number = self.has_tag(ptr, 0)?;
        self.builder
            .build_conditional_branch(is_number, fast, bail)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(fast);
        self.load_number(ptr)
    }

    /// The flag of a value that must be a boolean: a known one as it is;
    /// anything else through `ask`, the runtime function that reads it (and
    /// fails what is not one), as it always did.
    fn flag_of(
        &mut self,
        value: Val<'a>,
        ask: impl FnOnce(&mut Self, PointerValue<'a>) -> Result<IntValue<'a>, String>,
    ) -> Result<IntValue<'a>, String> {
        if let Val::Bool(b) = value {
            return Ok(b);
        }
        let ptr = self.box_val(value)?;
        let flag = ask(self, ptr)?;
        self.check_failed()?;
        self.builder
            .build_int_compare(IntPredicate::NE, flag, self.i32_ty.const_zero(), "flag")
            .map_err(|e| e.to_string())
    }

    /// `not` — a known boolean flipped in line; anything else through
    /// `code_not`, which fails what is not a boolean.
    fn gen_not(&mut self, operand: &Expr) -> Result<IntValue<'a>, String> {
        let operand = self.gen_operand(operand)?;
        if let Val::Bool(b) = operand {
            return self.builder.build_not(b, "not").map_err(|e| e.to_string());
        }
        // `code_not` answers the flipped boolean (or fails); its flag is
        // the answer.
        self.flag_of(operand, |gen, ptr| {
            let out = gen.alloc_plain_temp("not")?;
            gen.builder
                .build_call(gen.fn_not, &[out.into(), ptr.into()], "")
                .map_err(|e| e.to_string())?;
            gen.check_failed()?;
            let flag = gen.load_flag(out)?;
            gen.builder
                .build_int_z_extend(flag, gen.i32_ty, "flag")
                .map_err(|e| e.to_string())
        })
    }

    /// `x ∈ Number` and its siblings compare the tag in line; `x ∈ Class`
    /// asks `code_is_particle`.
    fn gen_is(&mut self, operand: &Expr, test: &IsTest) -> Result<IntValue<'a>, String> {
        let operand = self.gen_operand(operand)?;
        let operand = self.settle(operand)?;
        let bool_ty = self.context.bool_type();
        match (test, operand) {
            (IsTest::Kind(kind), Val::Num(_)) => {
                Ok(bool_ty.const_int((kind.tag() == 0) as u64, false))
            }
            (IsTest::Kind(kind), Val::Bool(_)) => {
                Ok(bool_ty.const_int((kind.tag() == 2) as u64, false))
            }
            (IsTest::Kind(kind), Val::Boxed(ptr)) => self.has_tag(ptr, kind.tag()),
            (IsTest::Kind(_), Val::Held(_)) => unreachable!("settled above"),
            (IsTest::Label(label), _) => self.is_type(operand, label),
            (IsTest::Class(class), _) => {
                let ptr = self.box_val(operand)?;
                let class_ptr = self.global_str(class, "isclass")?;
                let flag = self
                    .builder
                    .build_call(self.fn_is_particle, &[ptr.into(), class_ptr.into()], "")
                    .map_err(|e| e.to_string())?
                    .try_as_basic_value()
                    .left()
                    .expect("code_is_particle returns i32, not void")
                    .into_int_value();
                self.builder
                    .build_int_compare(IntPredicate::NE, flag, self.i32_ty.const_zero(), "is")
                    .map_err(|e| e.to_string())
            }
        }
    }

    /// `operand ∈ label` for a declared type or a label: `code_is_type`
    /// walks the type's nodes (`type_node`).
    fn is_type(
        &mut self,
        operand: Val<'a>,
        label: &crate::ast::Label,
    ) -> Result<IntValue<'a>, String> {
        let ptr = self.box_val(operand)?;
        let node = self.type_node(label);
        let flag = self
            .builder
            .build_call(self.fn_is_type, &[ptr.into(), node.into()], "")
            .map_err(|e| e.to_string())?
            .try_as_basic_value()
            .left()
            .expect("code_is_type returns i32, not void")
            .into_int_value();
        self.builder
            .build_int_compare(IntPredicate::NE, flag, self.i32_ty.const_zero(), "is")
            .map_err(|e| e.to_string())
    }

    /// The constant `CodeTypeNode` (`runtime.c`) that describes `label`: an
    /// operation, its members or fields, a value. A declared type's name is
    /// its own node, made once — made before its parts, so a part that is
    /// the type itself points back at it.
    fn type_node(&mut self, label: &crate::ast::Label) -> PointerValue<'a> {
        use crate::ast::{Label, LabelValue};
        const ANY: u64 = 0;
        const KIND: u64 = 1;
        const STR: u64 = 2;
        const NUMBER: u64 = 3;
        const BOOL: u64 = 4;
        const UNION: u64 = 5;
        const ARRAY_OF: u64 = 6;
        const OBJECT_OF: u64 = 7;
        const FIELDS: u64 = 8;
        const OPEN: u64 = 9;
        const CLASS: u64 = 10;
        let node_ty = self.context.struct_type(
            &[
                self.i32_ty.into(),
                self.i32_ty.into(),
                self.i8_ptr_ty.into(),
                self.i8_ptr_ty.into(),
                self.i8_ptr_ty.into(),
                self.f64_ty.into(),
            ],
            false,
        );
        let null = self.i8_ptr_ty.const_null();
        if let Label::Named(name) = label {
            if let Some(node) = self.type_nodes.get(name) {
                return *node;
            }
            if let Some(def) = self.types.get(name).cloned() {
                let global = self.module.add_global(node_ty, None, "typenode");
                global.set_constant(true);
                global.set_linkage(inkwell::module::Linkage::Private);
                let node = global.as_pointer_value();
                self.type_nodes.insert(name.clone(), node);
                // A type named for another (`type A = B`) is the union of
                // that one alone; any other label is its own node's content.
                let inner = self.type_node(&def);
                let children = self.pointer_table(&[inner]);
                global.set_initializer(&node_ty.const_named_struct(&[
                    self.i32_ty.const_int(UNION, false).into(),
                    self.i32_ty.const_int(1, false).into(),
                    children.into(),
                    null.into(),
                    null.into(),
                    self.f64_ty.const_zero().into(),
                ]));
                return node;
            }
        }
        let text = |gen: &mut Self, t: &str| -> inkwell::values::BasicValueEnum<'a> {
            let key = format!("text {t}");
            if let Some(known) = gen.type_parts.get(&key) {
                return (*known).into();
            }
            let made = gen.global_str(t, "typetext").expect("a global string");
            gen.type_parts.insert(key, made);
            made.into()
        };
        let (op, count, children, names, text_value, number) = match label {
            Label::Named(name) => match name.as_str() {
                "Any" => (ANY, 0, null, null, null.into(), 0.0),
                _ => match crate::ast::ValueKind::parse(name) {
                    Some(kind) => (KIND, 0, null, null, null.into(), kind.tag() as f64),
                    None => (CLASS, 0, null, null, text(self, name), 0.0),
                },
            },
            Label::Value(LabelValue::Str(s)) => (STR, 0, null, null, text(self, s), 0.0),
            Label::Value(LabelValue::Number(n)) => (NUMBER, 0, null, null, null.into(), *n),
            Label::Value(LabelValue::Bool(b)) => {
                (BOOL, 0, null, null, null.into(), if *b { 1.0 } else { 0.0 })
            }
            Label::Union(members) => {
                let nodes: Vec<_> = members.iter().map(|m| self.type_node(m)).collect();
                let table = self.pointer_table(&nodes);
                (UNION, nodes.len() as u64, table, null, null.into(), 0.0)
            }
            Label::ArrayOf(element) | Label::ObjectOf(element) => {
                let node = self.type_node(element);
                let table = self.pointer_table(&[node]);
                let op = if matches!(label, Label::ArrayOf(_)) {
                    ARRAY_OF
                } else {
                    OBJECT_OF
                };
                (op, 1, table, null, null.into(), 0.0)
            }
            Label::Fields(fields) | Label::Open(fields) => {
                let nodes: Vec<_> = fields.iter().map(|(_, l)| self.type_node(l)).collect();
                let name_ptrs: Vec<_> = fields
                    .iter()
                    .map(|(n, _)| text(self, n).into_pointer_value())
                    .collect();
                let table = self.pointer_table(&nodes);
                let names = self.pointer_table(&name_ptrs);
                let op = if matches!(label, Label::Open(_)) {
                    OPEN
                } else {
                    FIELDS
                };
                (op, nodes.len() as u64, table, names, null.into(), 0.0)
            }
        };
        let key = format!(
            "node {op} {count} {} {} {} {}",
            slot_key(children),
            slot_key(names),
            slot_key(text_value.into_pointer_value()),
            number.to_bits()
        );
        if let Some(known) = self.type_parts.get(&key) {
            return *known;
        }
        let global = self.module.add_global(node_ty, None, "typenode");
        global.set_constant(true);
        global.set_linkage(inkwell::module::Linkage::Private);
        self.type_parts.insert(key, global.as_pointer_value());
        global.set_initializer(&node_ty.const_named_struct(&[
            self.i32_ty.const_int(op, false).into(),
            self.i32_ty.const_int(count, false).into(),
            children.into(),
            names.into(),
            text_value,
            self.f64_ty.const_float(number).into(),
        ]));
        global.as_pointer_value()
    }

    /// A constant array of these pointers, and where it is.
    fn pointer_table(&mut self, pointers: &[PointerValue<'a>]) -> PointerValue<'a> {
        let of: Vec<usize> = pointers.iter().map(|p| slot_key(*p)).collect();
        let key = format!("table {of:?}");
        if let Some(known) = self.type_parts.get(&key) {
            return *known;
        }
        let ty = self.i8_ptr_ty.array_type(pointers.len() as u32);
        let global = self.module.add_global(ty, None, "typetable");
        self.type_parts.insert(key, global.as_pointer_value());
        global.set_constant(true);
        global.set_linkage(inkwell::module::Linkage::Private);
        global.set_initializer(&self.i8_ptr_ty.const_array(pointers));
        global.as_pointer_value()
    }

    /// A value an `if`, `and` or `or` branches on: a known boolean as it
    /// is, anything else through `code_bool_value`, which fails what is not
    /// a boolean with `requirement`.
    fn condition(&mut self, value: Val<'a>, requirement: &str) -> Result<IntValue<'a>, String> {
        let requirement_ptr = self.global_str(requirement, "opname")?;
        self.flag_of(value, |gen, ptr| {
            Ok(gen
                .builder
                .build_call(gen.fn_bool_value, &[ptr.into(), requirement_ptr.into()], "")
                .map_err(|e| e.to_string())?
                .try_as_basic_value()
                .left()
                .expect("code_bool_value returns i32, not void")
                .into_int_value())
        })
    }

    /// Capture every part before mutating an accumulator: later parts may
    /// refer to its old value. Runtime handles that alias as render-then-add.
    fn gen_text_parts(
        &mut self,
        out: PointerValue<'a>,
        parts: &[Expr],
        append: bool,
    ) -> Result<(), String> {
        let count = self.i64_ty.const_int(parts.len() as u64, false);
        // Entry builders append allocations until their final branch is emitted.
        // Repositioning one would put that branch before its allocations; using
        // the main builder here would also allocate handler buffers in main.
        let pointers = self
            .entry_builder()
            .build_array_alloca(self.i8_ptr_ty, count, "textparts")
            .map_err(|e| e.to_string())?;
        for (i, part) in parts.iter().enumerate() {
            let value = self.gen_expr(part)?;
            let at = unsafe {
                self.builder.build_gep(
                    self.i8_ptr_ty,
                    pointers,
                    &[self.i64_ty.const_int(i as u64, false)],
                    "textpart",
                )
            }
            .map_err(|e| e.to_string())?;
            self.builder
                .build_store(at, value)
                .map_err(|e| e.to_string())?;
        }
        let function = if append {
            self.fn_append_text
        } else {
            self.fn_text_parts
        };
        self.builder
            .build_call(function, &[out.into(), pointers.into(), count.into()], "")
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Evaluates `expr` into a `CodeValue` and returns a pointer to it.
    ///
    /// The pointer is *borrowed*, not owned: for `Expr::Ident` it is the
    /// variable's own slot, so it stays valid only as long as that binding
    /// is untouched. Anything that needs the value to outlive the statement
    /// — a variable being assigned, an array element, an object field, a
    /// loop's iterable — copies it into storage of its own via `code_copy`,
    /// which is what takes the reference. `gen_loop` is the one place where
    /// forgetting that was an actual bug rather than a style point; see its
    /// comment.
    fn gen_boxed(&mut self, expr: &Expr) -> Result<PointerValue<'a>, String> {
        match expr {
            Expr::Labelled(..) => self.gen_expr(expr),
            // A constant value, built once when the program is compiled: a
            // literal's text is borrowed (`heap` 0), so nothing retains or
            // releases it, and every use reads the same read-only slot.
            Expr::Str(s) => Ok(self.str_constant(s)),
            Expr::Interpolated(parts) => {
                let out = self.alloc_temp("interp")?;
                self.gen_text_parts(out, parts, false)?;
                Ok(out)
            }
            Expr::Null => {
                let slot = self.alloc_plain_temp("null")?;
                self.builder
                    .build_call(self.fn_null, &[slot.into()], "")
                    .map_err(|e| e.to_string())?;
                Ok(slot)
            }
            Expr::Ident(name) => self
                .lookup(name)
                .ok_or_else(|| format!("undefined variable '{name}'")),
            // Only ever the value of an assignment to the same name, which
            // `gen_assign` sets in place; this is the general reading, on a
            // copy.
            Expr::SetAt { base, path, value } => {
                let base = self.gen_expr(base)?;
                let out = self.alloc_temp("setat")?;
                self.builder
                    .build_call(self.fn_copy, &[out.into(), base.into()], "")
                    .map_err(|e| e.to_string())?;
                self.gen_set_at(
                    self.fn_set_at,
                    expr as *const Expr as usize,
                    out,
                    path,
                    value,
                )?;
                Ok(out)
            }
            Expr::Array(items) => {
                let len = items.len() as u64;
                let buf = self.alloc_temp_buffer(len, "arrbuf")?;
                for (i, item) in items.iter().enumerate() {
                    let item_mark = self.temps.len();
                    let item_ptr = self.gen_expr(item)?;
                    let dest = self.slot_at(buf, i as u64, "arrelem")?;
                    self.builder
                        .build_call(self.fn_copy, &[dest.into(), item_ptr.into()], "")
                        .map_err(|e| e.to_string())?;
                    self.clear_temps_from(item_mark)?;
                    self.bound_block()?;
                }
                let out = self.alloc_temp("arr")?;
                let len_val = self.i64_ty.const_int(len, false);
                self.builder
                    .build_call(self.fn_array, &[out.into(), buf.into(), len_val.into()], "")
                    .map_err(|e| e.to_string())?;
                Ok(out)
            }
            Expr::Object(fields) => {
                let all_literal = fields
                    .iter()
                    .all(|(key, _)| matches!(key, FieldKey::Literal(_)));
                let len = fields.len() as u64;
                let key_count = self.i64_ty.const_int(len, false);
                // Keys all written down: one constant list for every object
                // built with them, whose address is their shape.
                let shape = if all_literal && len > 0 {
                    let order: Vec<String> = fields
                        .iter()
                        .map(|(key, _)| match key {
                            FieldKey::Literal(name) => name.clone(),
                            FieldKey::Computed(_) => unreachable!("all literal"),
                        })
                        .collect();
                    Some(self.shape_keys(&order))
                } else {
                    None
                };
                // Plain pointers to string literals, fully rewritten before
                // every use, so this one needs no zero-init — but it still
                // belongs in `entry` like every other alloca.
                let keys_buf = self
                    .entry_builder()
                    .build_array_alloca(self.i8_ptr_ty, key_count, "objkeys")
                    .map_err(|e| e.to_string())?;
                let values_buf = self.alloc_temp_buffer(len, "objvals")?;

                for (i, (key, value)) in fields.iter().enumerate() {
                    let key_ptr = match key {
                        // Written down: a pointer to a program literal, the
                        // same as every other constant here — with its hash
                        // in front when every key is one (`hashed_key`).
                        FieldKey::Literal(name) if all_literal => self.hashed_key(name),
                        FieldKey::Literal(name) => self.global_str(name, "keylit")?,
                        // Built while the program runs (`{ "$name" = v }`).
                        // Always a Str — it is an interpolation, and
                        // interpolation is total — so there is nothing to
                        // check, only the characters to fetch. Safe to pass
                        // straight to `code_object` because objects copy
                        // their key characters (see `runtime.c`), so the
                        // slot this borrows from may be reused afterwards.
                        FieldKey::Computed(expr) => {
                            let slot = self.gen_expr(expr)?;
                            self.builder
                                .build_call(self.fn_str_text, &[slot.into()], "keytext")
                                .map_err(|e| e.to_string())?
                                .try_as_basic_value()
                                .left()
                                .expect("code_str_text returns a pointer")
                                .into_pointer_value()
                        }
                    };
                    if shape.is_none() {
                        let key_slot = unsafe {
                            self.builder
                                .build_gep(
                                    self.i8_ptr_ty,
                                    keys_buf,
                                    &[self.i64_ty.const_int(i as u64, false)],
                                    "keyslot",
                                )
                                .map_err(|e| e.to_string())?
                        };
                        self.builder
                            .build_store(key_slot, key_ptr)
                            .map_err(|e| e.to_string())?;
                    }

                    // The destination keeps its own reference. Everything
                    // used to compute this field value is cleared before the
                    // next field; computed-key temporaries were allocated
                    // before and deliberately remain until `code_object`
                    // copies their characters. The scratch slot is empty
                    // (cleared at the statement's end, or zeroed by
                    // `code_object_template`), so the value goes in with no
                    // call (`hand_value_bare`).
                    let dest = self.slot_at(values_buf, i as u64, "objelem")?;
                    self.hand_value_bare(dest, value)?;
                }

                let out = self.alloc_temp("obj")?;
                let len_val = self.i64_ty.const_int(len, false);
                if all_literal && len > 0 && self.hot() {
                    self.builder
                        .build_call(
                            self.fn_object_template,
                            &[
                                out.into(),
                                shape.unwrap().into(),
                                values_buf.into(),
                                len_val.into(),
                            ],
                            "",
                        )
                        .map_err(|e| e.to_string())?;
                    // The template took the values and left the scratch
                    // zeroed (`runtime.c`): nothing in it to clear.
                    if let Some(at) = self
                        .temps
                        .iter()
                        .rposition(|(ptr, count, _)| *ptr == values_buf && *count == len)
                    {
                        self.temps[at].2 = true;
                    }
                } else {
                    self.builder
                        .build_call(
                            if all_literal {
                                self.fn_object_literal
                            } else {
                                self.fn_object
                            },
                            &[
                                out.into(),
                                shape.unwrap_or(keys_buf).into(),
                                values_buf.into(),
                                len_val.into(),
                            ],
                            "",
                        )
                        .map_err(|e| e.to_string())?;
                }
                Ok(out)
            }
            // Found the way an operand is (`gen_peek`: the field's hash, this
            // read's remembered position), then copied, since this value is
            // kept or handed on.
            Expr::Field(..) => {
                let found = self.gen_peek(expr)?;
                let out = self.alloc_temp("field")?;
                self.builder
                    .build_call(self.fn_copy, &[out.into(), found.into()], "")
                    .map_err(|e| e.to_string())?;
                Ok(out)
            }
            Expr::LengthOf(value) => {
                let value_ptr = self.gen_expr(value)?;
                let out = self.alloc_temp("lengthof")?;
                self.builder
                    .build_call(self.fn_length_of, &[out.into(), value_ptr.into()], "")
                    .map_err(|e| e.to_string())?;
                self.check_failed()?;
                Ok(out)
            }
            Expr::Slice { value, from, to } if matches!(&**to, Expr::LengthOf(measured) if **measured == **value) =>
            {
                // `text[from, length)`: to the end, without counting every
                // character only to find the end again.
                let value_ptr = self.gen_expr(value)?;
                let from_ptr = self.gen_expr(from)?;
                let out = self.alloc_temp("slice")?;
                self.builder
                    .build_call(
                        self.fn_slice_to_end,
                        &[out.into(), value_ptr.into(), from_ptr.into()],
                        "",
                    )
                    .map_err(|e| e.to_string())?;
                self.check_failed()?;
                Ok(out)
            }
            Expr::Slice { value, from, to } => {
                let value_ptr = self.gen_expr(value)?;
                let from_ptr = self.gen_expr(from)?;
                let to_ptr = self.gen_expr(to)?;
                let out = self.alloc_temp("slice")?;
                self.builder
                    .build_call(
                        self.fn_slice,
                        &[out.into(), value_ptr.into(), from_ptr.into(), to_ptr.into()],
                        "",
                    )
                    .map_err(|e| e.to_string())?;
                self.check_failed()?;
                Ok(out)
            }
            Expr::Index(arr, index) => {
                let arr_ptr = self.gen_expr(arr)?;
                let index_ptr = self.gen_expr(index)?;
                let out = self.alloc_temp("index")?;
                self.builder
                    .build_call(
                        self.fn_index,
                        &[out.into(), arr_ptr.into(), index_ptr.into()],
                        "",
                    )
                    .map_err(|e| e.to_string())?;
                self.check_failed()?;
                Ok(out)
            }
            Expr::Number(_) | Expr::Bool(_) | Expr::Unary(..) | Expr::Is(..) | Expr::Binary(..) => {
                unreachable!("gen_val answers these itself")
            }
        }
    }

    /// `is_and`: `true` for `and` (short-circuits on `false`), `false` for
    /// `or` (short-circuits on `true`). The right side is only evaluated
    /// when the left side didn't already decide the result, so this is a
    /// real branch, merged with a phi.
    fn gen_and_or(&mut self, lhs: &Expr, rhs: &Expr, is_and: bool) -> Result<IntValue<'a>, String> {
        // The whole clause, not the operator name: `code_bool_value` prints
        // it verbatim and appends ", found <a type>", so this is what makes
        // the compiled message identical to the one `interpreter.rs`'s
        // `'{op}' requires booleans, found {}` arm formats.
        let op_name = if is_and {
            "'and' requires booleans"
        } else {
            "'or' requires booleans"
        };
        let lhs = self.gen_operand(lhs)?;
        let lhs_bool = self.condition(lhs, op_name)?;
        let decided_bb = self.builder.get_insert_block().expect("in a block");
        let rhs_bb = self
            .context
            .append_basic_block(self.current_function(), "logic_rhs");
        let merge_bb = self
            .context
            .append_basic_block(self.current_function(), "logic_merge");
        let (on_true, on_false) = if is_and {
            (rhs_bb, merge_bb)
        } else {
            (merge_bb, rhs_bb)
        };
        self.builder
            .build_conditional_branch(lhs_bool, on_true, on_false)
            .map_err(|e| e.to_string())?;

        self.builder.position_at_end(rhs_bb);
        let rhs = self.gen_operand(rhs)?;
        let rhs_bool = self.condition(rhs, op_name)?;
        let rhs_end = self.builder.get_insert_block().expect("in a block");
        self.builder
            .build_unconditional_branch(merge_bb)
            .map_err(|e| e.to_string())?;

        self.builder.position_at_end(merge_bb);
        let phi = self
            .builder
            .build_phi(self.context.bool_type(), "logic")
            .map_err(|e| e.to_string())?;
        phi.add_incoming(&[(&lhs_bool, decided_bb), (&rhs_bool, rhs_end)]);
        Ok(phi.as_basic_value().into_int_value())
    }

    /// `negate`: `false` for `=`, `true` for `≠`. Equality is defined for
    /// any two values and never fails, so the in-line answers are exact:
    /// two numbers are equal as doubles are (`code_values_equal`'s `!=`), a
    /// number never equals another kind. Two boxed values go to
    /// `code_values_equal`.
    fn gen_equality(
        &mut self,
        lhs: &Expr,
        rhs: &Expr,
        negate: bool,
    ) -> Result<IntValue<'a>, String> {
        let bool_ty = self.context.bool_type();
        // `x = null` asks only what kind `x` is — `x ∈ Null`, a tag read in
        // line — so it never needs `code_values_equal`.
        if let (Expr::Null, other) | (other, Expr::Null) = (lhs, rhs) {
            let value = self.gen_operand(other)?;
            let equal = match self.settle(value)? {
                Val::Boxed(ptr) | Val::Held(ptr) => self.has_tag(ptr, 3)?,
                Val::Num(_) | Val::Bool(_) => bool_ty.const_zero(),
            };
            return if negate {
                self.builder
                    .build_not(equal, "ne")
                    .map_err(|e| e.to_string())
            } else {
                Ok(equal)
            };
        }
        let empty_other = match (lhs, rhs) {
            (Expr::Array(items), other) | (other, Expr::Array(items)) if items.is_empty() => {
                Some(other)
            }
            _ => None,
        };
        if let Some(other) = empty_other {
            let value = self.gen_operand(other)?;
            let equal = match self.settle(value)? {
                Val::Boxed(ptr) | Val::Held(ptr) => {
                    let array = self.has_tag(ptr, 4)?;
                    // Every empty array this runtime constructs has no block;
                    // native answers are rebuilt by code_array on arrival.
                    let list = self.load_list(ptr)?;
                    let empty = self
                        .builder
                        .build_is_null(list, "emptyarray")
                        .map_err(|e| e.to_string())?;
                    self.builder
                        .build_and(array, empty, "equalempty")
                        .map_err(|e| e.to_string())?
                }
                Val::Num(_) | Val::Bool(_) => bool_ty.const_zero(),
            };
            return if negate {
                self.builder
                    .build_not(equal, "ne")
                    .map_err(|e| e.to_string())
            } else {
                Ok(equal)
            };
        }
        let lhs = self.gen_operand(lhs)?;
        let lhs = self.settle(lhs)?;
        let rhs = self.gen_operand(rhs)?;
        let rhs = self.settle(rhs)?;
        let equal = match (lhs, rhs) {
            (Val::Num(a), Val::Num(b)) => self
                .builder
                .build_float_compare(FloatPredicate::OEQ, a, b, "eq")
                .map_err(|e| e.to_string())?,
            (Val::Bool(a), Val::Bool(b)) => self
                .builder
                .build_int_compare(IntPredicate::EQ, a, b, "eq")
                .map_err(|e| e.to_string())?,
            (Val::Num(_), Val::Bool(_)) | (Val::Bool(_), Val::Num(_)) => bool_ty.const_zero(),
            (Val::Boxed(ptr), Val::Num(n)) | (Val::Num(n), Val::Boxed(ptr)) => {
                let is_number = self.has_tag(ptr, 0)?;
                let found = self.load_number(ptr)?;
                let same = self
                    .builder
                    .build_float_compare(FloatPredicate::OEQ, found, n, "same")
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_and(is_number, same, "eq")
                    .map_err(|e| e.to_string())?
            }
            (Val::Boxed(ptr), Val::Bool(b)) | (Val::Bool(b), Val::Boxed(ptr)) => {
                let is_bool = self.has_tag(ptr, 2)?;
                let found = self.load_flag(ptr)?;
                let same = self
                    .builder
                    .build_int_compare(IntPredicate::EQ, found, b, "same")
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_and(is_bool, same, "eq")
                    .map_err(|e| e.to_string())?
            }
            (Val::Boxed(a), Val::Boxed(b)) => {
                let equal = self
                    .builder
                    .build_call(self.fn_values_equal, &[a.into(), b.into()], "")
                    .map_err(|e| e.to_string())?
                    .try_as_basic_value()
                    .left()
                    .expect("code_values_equal returns i32, not void")
                    .into_int_value();
                self.builder
                    .build_int_compare(IntPredicate::NE, equal, self.i32_ty.const_zero(), "eq")
                    .map_err(|e| e.to_string())?
            }
            (Val::Held(_), _) | (_, Val::Held(_)) => unreachable!("settled above"),
        };
        if negate {
            self.builder
                .build_not(equal, "ne")
                .map_err(|e| e.to_string())
        } else {
            Ok(equal)
        }
    }

    /// `<`/`>`/`≤`/`≥`, always compared in line, as the interpreter
    /// compares: a NaN is neither less, greater nor equal, so every
    /// ordering with one is false.
    fn gen_compare(&mut self, lhs: &Expr, op: BinOp, rhs: &Expr) -> Result<IntValue<'a>, String> {
        let lhs = self.gen_operand(lhs)?;
        let lhs = self.settle(lhs)?;
        let rhs = self.gen_operand(rhs)?;
        let rhs = self.settle(rhs)?;
        // Ordering is numbers only, so whatever is not one already becomes
        // one (`code_operand_number`, which words the failure) and the
        // comparison itself is always in line — IEEE, like the interpreter.
        let operands = if matches!((lhs, rhs), (Val::Num(_), Val::Num(_))) {
            vec![lhs, rhs]
        } else {
            self.numbers_of(op, &[lhs, rhs])?
        };
        let (a, b) = match operands[..] {
            [Val::Num(a), Val::Num(b)] => (a, b),
            _ => unreachable!("numbers_of answers numbers"),
        };
        let predicate = match op {
            BinOp::Lt => FloatPredicate::OLT,
            BinOp::Gt => FloatPredicate::OGT,
            BinOp::Le => FloatPredicate::OLE,
            BinOp::Ge => FloatPredicate::OGE,
            _ => unreachable!("gen_compare only called for ordering operators"),
        };
        self.builder
            .build_float_compare(predicate, a, b, "cmp")
            .map_err(|e| e.to_string())
    }

    /// Releases every slot in the program, then checks nothing is left.
    /// Runs as the program's last act, after the final observable output.
    ///
    /// Strictly speaking this is unnecessary — the process is about to exit
    /// and the OS reclaims everything either way. It exists to make the
    /// refcounting *testable*: with it, a finished program provably owns
    /// nothing, so a single missing release anywhere shows up as a non-zero
    /// `live_blocks` under `CODE_CHECK_LEAKS` instead of being invisible.
    /// The cost is one call per slot, i.e. bounded by program size, all of it
    /// after the last observable output.
    fn emit_cleanup(&mut self, fn_check_leaks: FunctionValue<'a>) -> Result<(), String> {
        // First, and before the leak check at the end looks: anything still
        // linked at runtime is closed, so a guest that was never `unlink`ed
        // still reaches its own release point. Same "owns nothing when it
        // exits" rule as the slots below, one level out — the difference is
        // that what it frees belongs to another copy of this runtime.
        self.builder
            .build_call(self.fn_runtime_unlink_all, &[], "")
            .map_err(|e| e.to_string())?;
        let slots = std::mem::take(&mut self.slots);
        for (buf, count) in slots {
            for i in 0..count {
                let slot = self.slot_at(buf, i, "cleanup")?;
                self.builder
                    .build_call(self.fn_release, &[slot.into()], "")
                    .map_err(|e| e.to_string())?;
            }
        }
        // Every linked module's handle — the same "owns nothing at exit" rule
        // as the `CodeValue` slots above, just a plain `free` instead of a
        // refcount release, plus a release of anything still queued.
        //
        // A `.so`'s handle comes from `code_native_open`. A `.a` has one only
        // when it pushes (`code_static_open`); one that never speaks first
        // allocated nothing, since it is an extern function reference into
        // this very binary and needs no handle to be called through.
        let links = std::mem::take(&mut self.native_links);
        for (_, link) in links {
            let slot = match link {
                NativeLink::Dynamic(slot) => Some(slot),
                NativeLink::Static { inbound, .. } => inbound,
            };
            if let Some(slot) = slot {
                let handle = self
                    .builder
                    .build_load(self.i8_ptr_ty, slot, "native_handle")
                    .map_err(|e| e.to_string())?
                    .into_pointer_value();
                self.builder
                    .build_call(self.fn_native_close, &[handle.into()], "")
                    .map_err(|e| e.to_string())?;
                // And leave nothing behind pointing at it. For a program
                // this is merely tidy — it is exiting. For a library it is
                // load-bearing: the module may be linked again after being
                // released, and a global still holding the closed handle
                // would be dispatched through. `code_native_dispatch`
                // refuses a null handle with a message, so if a module ever
                // does reach one, it says so instead of crashing.
                self.builder
                    .build_store(slot, self.i8_ptr_ty.const_null())
                    .map_err(|e| e.to_string())?;
            }
        }
        self.builder
            .build_call(fn_check_leaks, &[], "")
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Defines the module-ABI surface a `Shared`/`Static` build owes its
    /// consumers (`code_abi.h`): `code_module_abi_version` and
    /// `code_module_dispatch`. Never `code_module_vars` — a `.code` module
    /// has no names to report since `export` was removed, and the ABI allows
    /// leaving it out. `Static` prefixes every one of them with the source
    /// file's stem (see `LibraryMode`); `Shared` does not.
    ///
    /// What the file emits to its base goes to whoever `code_abi.h` item 17
    /// says, at once: this is always on the program's own thread.
    ///
    /// Deliberately *not* exported: `code_module_set_inbound` and
    /// `code_module_inbound_reply`. Both belong to a module that speaks from a
    /// thread of its own, and a compiled `.code` library has none. Exporting
    /// `set_inbound` anyway would not be merely inert: `native.rs` reads its
    /// presence as "this module may have spawned a thread" and skips the
    /// `dlclose`, so the library would stay mapped for the life of every
    /// process that loaded it, buying nothing. Both are optional in the ABI
    /// for exactly this case.
    ///
    /// Called after the stream is fully generated and closed, and before
    /// `entry`'s terminator is appended — a `Shared` build's `main` gets its
    /// body here, so `main` must still accept blocks.
    fn define_library_exports(
        &mut self,
        lib_mode: &LibraryMode,
        main_fn: Option<FunctionValue<'a>>,
        fn_check_leaks: FunctionValue<'a>,
    ) -> Result<(), String> {
        let prefix = match lib_mode {
            LibraryMode::Shared => String::new(),
            LibraryMode::Static { prefix } => format!("{prefix}_"),
        };

        // Taken before anything below, because `emit_cleanup` — which the
        // release point runs — empties `native_links` on its way through.
        let held: Vec<PointerValue<'a>> = self
            .native_links
            .values()
            .filter_map(|link| match link {
                NativeLink::Dynamic(slot) => Some(*slot),
                NativeLink::Static { .. } => None,
            })
            .collect();

        // First, because all three entry points below call it and it defines
        // the guard global they share.
        let lazy_init = self.lazy_init_fn(matches!(lib_mode, LibraryMode::Shared))?;
        // A `.so` whose top level failed answers every particle with that
        // failure (`runtime.c`'s `code_run_start`), so the one holding it
        // hears about it instead of being ended by it.
        let start_failure = match lib_mode {
            LibraryMode::Shared => Some(self.start_failure_fn()),
            LibraryMode::Static { .. } => None,
        };

        // Required: the ABI generation. A constant — the host compares it
        // against its own `CODE_ABI_VERSION` at open time and refuses a
        // mismatch, which is also what would catch this number drifting from
        // the header's.
        let abi_version = self.module.add_function(
            &format!("{prefix}code_module_abi_version"),
            self.i32_ty.fn_type(&[], false),
            None,
        );
        let entry = self.context.append_basic_block(abi_version, "entry");
        self.builder.position_at_end(entry);
        self.builder
            .build_return(Some(&self.i32_ty.const_int(MODULE_ABI_VERSION, false)))
            .map_err(|e| e.to_string())?;

        // Required: the dispatch entry. A thin wrapper over the internal
        // `_code_dispatch_this` chain — the chain keeps its internal name
        // because `send ... to this` and the inbound drain call it too, and
        // the ABI name is what a *consumer* resolves.
        //
        // Thin, but not a bare call: the particle is the consumer's, built
        // by the consumer's copy of the runtime and freed by it when this
        // returns. `code_dispatch_copied` copies it into this module's own
        // heap first, so a handler that keeps a piece of it keeps something
        // that is its own — the mirror of the copy `code_native_dispatch`
        // makes of the answer on the way back.
        let dispatch = self.module.add_function(
            &format!("{prefix}code_module_dispatch"),
            self.context
                .void_type()
                .fn_type(&[self.i8_ptr_ty.into(), self.i8_ptr_ty.into()], false),
            None,
        );
        let entry = self.context.append_basic_block(dispatch, "entry");
        self.builder.position_at_end(entry);
        self.builder
            .build_call(lazy_init, &[], "")
            .map_err(|e| e.to_string())?;
        let out = dispatch.get_nth_param(0).unwrap().into_pointer_value();
        let particle = dispatch.get_nth_param(1).unwrap().into_pointer_value();
        if let Some(start_failure) = start_failure {
            let failed = self.call_start_failure(start_failure, out)?;
            let refused = self.context.append_basic_block(dispatch, "did_not_start");
            let started = self.context.append_basic_block(dispatch, "started");
            self.builder
                .build_conditional_branch(failed, refused, started)
                .map_err(|e| e.to_string())?;
            self.builder.position_at_end(refused);
            self.builder.build_return(None).map_err(|e| e.to_string())?;
            self.builder.position_at_end(started);
        }
        match self.dispatch_fn {
            Some(chain) => {
                let chain_ptr = chain.as_global_value().as_pointer_value();
                self.builder
                    .build_call(
                        self.fn_dispatch_copied,
                        &[chain_ptr.into(), out.into(), particle.into()],
                        "",
                    )
                    .map_err(|e| e.to_string())?;
            }
            // A module with no handler at all answers null to everything —
            // the same answer a consumer gets when nothing matches, which is
            // not an error (see docs/reference/handlers.md).
            None => {
                self.builder
                    .build_call(self.fn_null, &[out.into()], "")
                    .map_err(|e| e.to_string())?;
            }
        }
        self.builder.build_return(None).map_err(|e| e.to_string())?;

        // Optional: whom to tell what this emits to its base, item 17. Only
        // where it emits anything there.
        if let Some(slot) = self.base_slot {
            let ptr = self.i8_ptr_ty;
            let ty = self.context.void_type();
            let ty = ty.fn_type(&[ptr.into(), ptr.into()], false);
            let name = format!("{prefix}code_module_set_base_hears");
            let set = self.module.add_function(&name, ty, None);
            let entry = self.context.append_basic_block(set, "entry");
            self.builder.position_at_end(entry);
            for at in 0..2 {
                let of = [self.i64_ty.const_zero(), self.i64_ty.const_int(at, false)];
                let pair = ptr.array_type(2);
                // SAFETY: the slot is an array of two, and `at` one of them.
                let to = unsafe { self.builder.build_gep(pair, slot, &of, "to") };
                let told = set.get_nth_param(at as u32).expect("two of them");
                self.builder
                    .build_store(to.map_err(|e| e.to_string())?, told)
                    .map_err(|e| e.to_string())?;
            }
            self.builder.build_return(None).map_err(|e| e.to_string())?;
        }

        // Optional: the release point, `code_abi.h` item 9.
        //
        // This is the sweep `compile_to_object` skips for a library, moved
        // into a function a consumer calls rather than dropped. The reason it
        // could not stay where a program has it is unchanged — `_code_init`
        // returning is not the end of a module's life, and sweeping there
        // frees an exported value before `code_module_vars` copies it out.
        // What was missing was any *later* point that is the end of its life.
        // This is that point, and the contract is the sharp one the absence
        // implied: after this call nothing in the module may be touched
        // again, because its exported values are gone. `unlink` is the only
        // caller, and it unloads the module immediately afterwards.
        //
        // `Shared` only. A `.a` is linked into a host that has its own
        // runtime and its own sweep, and a second one reachable by name would
        // free the host's slots out from under it.
        //
        // `code_check_leaks` stays inside, exactly as at the end of a
        // program: under `CODE_CHECK_LEAKS=1` this is what turns "the guest
        // let go of everything" from a claim into a check.
        if matches!(lib_mode, LibraryMode::Shared) {
            let release = self.module.add_function(
                "code_module_release",
                self.context.void_type().fn_type(&[], false),
                None,
            );
            let entry = self.context.append_basic_block(release, "entry");
            self.builder.position_at_end(entry);
            self.emit_cleanup(fn_check_leaks)?;
            self.builder.build_return(None).map_err(|e| e.to_string())?;
        }

        // Optional: this module's own inbound drain, run once on request.
        //
        // A library has queues — a module it linked may push — but no
        // loop of its own to empty them: its stream is `_code_init`, which
        // ran once and returned. So whoever opened it does the emptying, and
        // this is where they reach in.
        //
        // `Shared` only, and only when there is a drain to run: a module
        // that linked nothing that speaks first has no queues at all.
        if matches!(lib_mode, LibraryMode::Shared) {
            if let Some(inner) = self.drain_fn {
                let drain = self.module.add_function(
                    "code_module_drain",
                    self.context.void_type().fn_type(&[], false),
                    None,
                );
                let entry = self.context.append_basic_block(drain, "entry");
                self.builder.position_at_end(entry);
                // Nothing is queued before the module has run, and running it
                // is not this call's business — a drain must not be what
                // starts a module. The generated drain reads every handle
                // slot, all null until then, and finds nothing.
                self.builder
                    .build_call(inner, &[], "")
                    .map_err(|e| e.to_string())?;
                self.builder.build_return(None).map_err(|e| e.to_string())?;
            }
        }

        // Optional: whether anything this module holds is still working —
        // `code_abi.h` item 8, asked of a library rather than of a module.
        //
        // A program already asks this of every module it holds, and stays
        // up while any says yes; that is what keeps a server running past its
        // last statement. A held application needs the same question asked
        // *of it*, because whoever holds it has to know whether unloading it
        // is safe — its code cannot be unmapped while a thread is still
        // running in it.
        //
        // And the answer is an observation rather than a promise. A door
        // turns its own answer to no as the last act of its accepting
        // thread, after that loop has exited, and counts requests taken but
        // not yet answered separately. So no here means the threads are
        // finished and nothing is mid-flight — not merely that stopping was
        // requested.
        //
        // What it cannot see is a module that started a thread and never
        // reported working at all. Nothing can, from outside. The guarantee
        // is "nothing this module holds says it is still working", which is
        // exactly the bar a program's own exit already uses.
        if matches!(lib_mode, LibraryMode::Shared) {
            let handles = held;
            if !handles.is_empty() {
                let serving_fn = self.module.add_function(
                    "code_module_serving",
                    self.i32_ty.fn_type(&[], false),
                    None,
                );
                let entry = self.context.append_basic_block(serving_fn, "entry");
                self.builder.position_at_end(entry);
                let zero = self.i32_ty.const_zero();
                let mut any = self.context.bool_type().const_zero();
                for slot in handles {
                    let handle = self
                        .builder
                        .build_load(self.i8_ptr_ty, slot, "native_handle")
                        .map_err(|e| e.to_string())?
                        .into_pointer_value();
                    let answer = self
                        .builder
                        .build_call(self.fn_native_serving, &[handle.into()], "serving")
                        .map_err(|e| e.to_string())?
                        .try_as_basic_value()
                        .left()
                        .ok_or_else(|| "code_native_serving returned nothing".to_string())?
                        .into_int_value();
                    let is_serving = self
                        .builder
                        .build_int_compare(inkwell::IntPredicate::NE, answer, zero, "is_serving")
                        .map_err(|e| e.to_string())?;
                    any = self
                        .builder
                        .build_or(any, is_serving, "any_serving")
                        .map_err(|e| e.to_string())?;
                }
                let widened = self
                    .builder
                    .build_int_z_extend(any, self.i32_ty, "serving_i32")
                    .map_err(|e| e.to_string())?;
                self.builder
                    .build_return(Some(&widened))
                    .map_err(|e| e.to_string())?;
            }
        }

        // A `.so` keeps a runnable `main` — a standalone smoke run of the
        // artifact, and the reason `--target shared` stays loadable on its
        // own. It is nothing but the guard: run the stream once, answer 0.
        // (`Static` has no `main` at all; the archive is linked into a host
        // that already has one.)
        if let Some(main) = main_fn {
            let entry = self.context.append_basic_block(main, "entry");
            self.builder.position_at_end(entry);
            self.builder
                .build_call(lazy_init, &[], "")
                .map_err(|e| e.to_string())?;
            // Run on its own, a `.so` whose top level failed still ends
            // with a non-zero status, as a program would.
            let status = match start_failure {
                Some(start_failure) => {
                    let failed =
                        self.call_start_failure(start_failure, self.i8_ptr_ty.const_null())?;
                    self.builder
                        .build_int_z_extend(failed, self.i32_ty, "status")
                        .map_err(|e| e.to_string())?
                }
                None => self.i32_ty.const_int(0, false),
            };
            self.builder
                .build_return(Some(&status))
                .map_err(|e| e.to_string())?;
        }

        Ok(())
    }

    /// `runtime.c`'s `code_start_failure`: whether the top level failed,
    /// writing the failure into `out` as an Exception when `out` is not null.
    fn start_failure_fn(&self) -> FunctionValue<'a> {
        self.module.add_function(
            "code_start_failure",
            self.i32_ty.fn_type(&[self.i8_ptr_ty.into()], false),
            None,
        )
    }

    /// Calls `code_start_failure` and answers its result as an `i1`.
    fn call_start_failure(
        &self,
        start_failure: FunctionValue<'a>,
        out: PointerValue<'a>,
    ) -> Result<inkwell::values::IntValue<'a>, String> {
        let answer = self
            .builder
            .build_call(start_failure, &[out.into()], "start_failure")
            .map_err(|e| e.to_string())?
            .try_as_basic_value()
            .left()
            .ok_or_else(|| "code_start_failure returned nothing".to_string())?
            .into_int_value();
        self.builder
            .build_int_compare(
                IntPredicate::NE,
                answer,
                self.i32_ty.const_zero(),
                "did_not_start",
            )
            .map_err(|e| e.to_string())
    }

    /// The lazy-init trampoline: run the top-level stream once, guarded by
    /// `_code_module_initialized`.
    ///
    /// Shared by every entry point that could be the first one reached — a
    /// `.so`'s `main`, `code_module_dispatch`, and `code_module_vars` —
    /// because whichever a consumer calls first must find the module's `let`s
    /// already computed, and the ones called after must not compute them
    /// again. A library's stream lives in `_code_init` rather than in `main`
    /// for the same reason: running it twice would double every side effect
    /// and re-enter every `export let`.
    ///
    /// Defines the guard global itself, so no call site has to have created
    /// it first.
    ///
    /// `guarded` runs the stream through `code_run_start`, so a failure at
    /// the top level comes back here instead of ending the process — a
    /// `.so`'s, which runs inside whoever opened it.
    fn lazy_init_fn(&mut self, guarded: bool) -> Result<FunctionValue<'a>, String> {
        if let Some(existing) = self.module.get_function("_code_lazy_init") {
            return Ok(existing);
        }
        let flag = self
            .module
            .add_global(self.i32_ty, None, "_code_module_initialized");
        flag.set_initializer(&self.i32_ty.const_zero());
        let f = self.module.add_function(
            "_code_lazy_init",
            self.context.void_type().fn_type(&[], false),
            Some(Linkage::Private),
        );

        // Every caller is part-way through a function of its own, and this
        // one is built out of three fresh blocks — so where the builder was
        // is restored before returning.
        let resume = self.builder.get_insert_block();
        let check_bb = self.context.append_basic_block(f, "check");
        let init_bb = self.context.append_basic_block(f, "init");
        let done_bb = self.context.append_basic_block(f, "done");
        self.builder.position_at_end(check_bb);
        let initialized = self
            .builder
            .build_load(self.i32_ty, flag.as_pointer_value(), "initialized")
            .map_err(|e| e.to_string())?
            .into_int_value();
        let needs_init = self
            .builder
            .build_int_compare(
                IntPredicate::EQ,
                initialized,
                self.i32_ty.const_zero(),
                "needs_init",
            )
            .map_err(|e| e.to_string())?;
        self.builder
            .build_conditional_branch(needs_init, init_bb, done_bb)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(init_bb);
        // Set *before* the stream runs, not after: a handler reached during
        // initialization would otherwise re-enter this and recurse forever.
        self.builder
            .build_store(flag.as_pointer_value(), self.i32_ty.const_int(1, false))
            .map_err(|e| e.to_string())?;
        // This function exists only in a library build — it is what a linker
        // reaches this code through — so reaching it is itself the answer to
        // `Linked`. Said before the stream runs, because the first statement
        // may already be the one asking.
        self.builder
            .build_call(self.fn_set_linked, &[], "")
            .map_err(|e| e.to_string())?;
        if guarded {
            let run_start = self.module.add_function(
                "code_run_start",
                self.i32_ty.fn_type(&[self.i8_ptr_ty.into()], false),
                None,
            );
            let stream = self.stream_fn.as_global_value().as_pointer_value();
            self.builder
                .build_call(run_start, &[stream.into()], "")
                .map_err(|e| e.to_string())?;
        } else {
            self.builder
                .build_call(self.stream_fn, &[], "")
                .map_err(|e| e.to_string())?;
        }
        self.builder
            .build_unconditional_branch(done_bb)
            .map_err(|e| e.to_string())?;
        self.builder.position_at_end(done_bb);
        self.builder.build_return(None).map_err(|e| e.to_string())?;
        if let Some(resume) = resume {
            self.builder.position_at_end(resume);
        }
        Ok(f)
    }
}

/// Whether `expr` reads exactly the part of `name` that `path` writes:
/// `g[k].items` for the path `[k, "items"]`.
fn reads_part(expr: &Expr, name: &str, path: &[Expr]) -> bool {
    let mut expr = expr;
    for key in path.iter().rev() {
        expr = match expr {
            Expr::Field(base, field) if matches!(key, Expr::Str(k) if k == field) => base,
            Expr::Index(base, index) if **index == *key => base,
            _ => return false,
        };
    }
    matches!(expr, Expr::Ident(read) if read == name)
}

/// A piece `code_add_at` takes: a list, an object or a text written out
/// (`[item]`, `{ k = v }`, `"…$name"`), whose working out can never fail —
/// only names and literals inside, no read of a part (`.`, `[]`) and no
/// arithmetic, both of which can. Never a number: `sums[i] += x` is
/// already done in line where the program fills that part with numbers,
/// and a call would be slower.
fn grows_in_place(piece: &Expr) -> bool {
    fn cannot_fail(expr: &Expr) -> bool {
        match expr {
            Expr::Number(_) | Expr::Str(_) | Expr::Bool(_) | Expr::Null | Expr::Ident(_) => true,
            Expr::Interpolated(parts) => parts
                .iter()
                .all(|part| matches!(part, Expr::Str(_) | Expr::Ident(_))),
            Expr::Array(items) => items.iter().all(cannot_fail),
            Expr::Object(fields) => fields
                .iter()
                .all(|(key, value)| matches!(key, FieldKey::Literal(_)) && cannot_fail(value)),
            _ => false,
        }
    }
    matches!(
        piece,
        Expr::Array(_) | Expr::Object(_) | Expr::Str(_) | Expr::Interpolated(_)
    ) && cannot_fail(piece)
}

/// A slot pointer as a key for `likely_numbers`.
/// An expression's identity: its address, as `infer.rs` records reads.
fn slot_key_expr(expr: &Expr) -> usize {
    expr as *const Expr as usize
}

fn slot_key(ptr: PointerValue<'_>) -> usize {
    use inkwell::values::AsValueRef;
    ptr.as_value_ref() as usize
}

/// FNV-1a over a field name's bytes — `runtime.c`'s `key_hash`, which
/// stores the same number in front of every key an object holds, so a
/// literal `.field` read is compared by hash first without hashing it each
/// time the program runs.
fn key_hash(key: &str) -> u32 {
    key.bytes().fold(2_166_136_261u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(16_777_619)
    })
}

/// Whether `body` has a loop in it, at any depth (`gen_loop`).
fn contains_loop(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| match stmt {
        Stmt::Loop { .. } => true,
        Stmt::If { body, .. } => contains_loop(body),
        _ => false,
    })
}

/// Tells LLVM which way a loop's fast-version checks go: into a `bail`
/// block (the generic version) or `elementheld` (an element that holds a
/// heap block) only rarely. Without it the register allocator plans for
/// the call on that side and keeps a loop's plain number in memory across
/// every turn: `total += x` waited on a store and a reload each time.
fn mark_rare_paths<'a>(context: &'a Context, module: &Module<'a>) {
    let prof = context.get_kind_id("prof");
    let weights = |taken: u64, other: u64| {
        context.metadata_node(&[
            context.metadata_string("branch_weights").into(),
            context.i32_type().const_int(taken, false).into(),
            context.i32_type().const_int(other, false).into(),
        ])
    };
    let rare = |block: inkwell::basic_block::BasicBlock| {
        let name = block.get_name().to_string_lossy();
        // The calls behind an in-line list operation: a list that is
        // shared, full, empty or not a list at all.
        name.starts_with("bail")
            || name.starts_with("notfinite")
            || name.starts_with("elementheld")
            || name.starts_with("appendslow")
            || name.starts_with("takeslow")
            || name.starts_with("dropslow")
    };
    let mut function = module.get_first_function();
    while let Some(f) = function {
        for block in f.get_basic_blocks() {
            let Some(branch) = block.get_terminator() else {
                continue;
            };
            if branch.get_opcode() != inkwell::values::InstructionOpcode::Br
                || branch.get_num_operands() != 3
            {
                continue;
            }
            // A conditional `br`'s operands: the condition, then the false
            // target, then the true one.
            let target = |i| branch.get_operand(i).and_then(|o| o.right());
            let (Some(no), Some(yes)) = (target(1), target(2)) else {
                continue;
            };
            let node = match (rare(yes), rare(no)) {
                (true, false) => weights(1, 2000),
                (false, true) => weights(2000, 1),
                _ => continue,
            };
            let _ = branch.set_metadata(node, prof);
        }
        function = f.get_next_function();
    }
}

/// The leaves of `a + b + c …` (left to right, the left spine only: a
/// parenthesised `+` on the right is one leaf) when building it once saves
/// copies: a slice among them, or three or more with a text literal among
/// them. Anything else is `gen_add`'s, numbers above all.
fn join_chain(expr: &Expr) -> Option<Vec<&Expr>> {
    let mut leaves = Vec::new();
    let mut at = expr;
    while let Expr::Binary(lhs, BinOp::Add, rhs) = at {
        leaves.push(&**rhs);
        at = lhs;
    }
    leaves.push(at);
    leaves.reverse();
    let slice = leaves.iter().any(|e| matches!(e, Expr::Slice { .. }));
    let text = leaves
        .iter()
        .any(|e| matches!(e, Expr::Str(_) | Expr::Interpolated(_)));
    (slice || (text && leaves.len() >= 3)).then_some(leaves)
}

#[cfg(test)]
mod tests {
    /// The FNV-1a published vectors, so the compiler's hash of a field name
    /// is the one `runtime.c` stores in front of the key.
    #[test]
    fn key_hash_is_fnv_1a() {
        assert_eq!(super::key_hash(""), 0x811c_9dc5);
        assert_eq!(super::key_hash("a"), 0xe40c_292c);
        assert_eq!(super::key_hash("foobar"), 0xbf9c_f968);
    }

    use super::*;
    use std::fs;

    use crate::lexer::tokenize;
    use crate::parser::parse;

    fn trivial_program() -> Program {
        let lexed = tokenize("a = 1\nassert a = 1\n").expect("tokenize");
        parse(&lexed).expect("parse")
    }

    #[test]
    fn build_target_parses_every_flag_value() {
        assert_eq!(BuildTarget::parse("exe"), Some(BuildTarget::Exe));
        assert_eq!(BuildTarget::parse("shared"), Some(BuildTarget::Shared));
        assert_eq!(BuildTarget::parse("static"), Some(BuildTarget::Static));
        assert_eq!(BuildTarget::parse("wasm"), Some(BuildTarget::Wasm));
        assert_eq!(BuildTarget::parse("ir"), None);
        assert_eq!(BuildTarget::parse("EXE"), None);
        assert_eq!(BuildTarget::parse(""), None);
    }

    /// A statement clearing its own temporaries changes nothing a program
    /// prints — only how much memory it holds while it runs — so every other
    /// test in the suite passes just as well with the sweep deleted. This is
    /// the one that would not: the object names every runtime function it
    /// calls, and `code_clear` has exactly one caller.
    ///
    /// What it cannot check is the *size* of the win, which is not
    /// deterministic enough to assert on. That was measured instead.
    #[test]
    fn a_statement_releases_its_own_temporaries() {
        let dir = std::env::temp_dir().join(format!("code-clear-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let calls_clear = |source: &str, name: &str| {
            let program = parse(&tokenize(source).expect("tokenize")).expect("parse");
            let obj = dir.join(name);
            compile_to_object(&program, BuildTarget::Exe, &obj, false).expect("codegen");
            let bytes = fs::read(&obj).expect("read object");
            bytes
                .windows(b"code_clear".len())
                .any(|w| w == b"code_clear")
        };
        // A joined string is a heap value: kept nowhere, its temporary holds
        // a reference the statement must drop. (The literals themselves are
        // read-only constants — nothing to drop.)
        assert!(
            calls_clear("assert \"x\" + \"y\" = \"xy\"\n", "strings.o"),
            "the compiled object never calls code_clear — a statement's \
             intermediates are being held to program exit again"
        );
        // Numbers are not: their temporaries are plain, and the
        // one `a = 1` computes is moved into `a` — nothing is left to clear.
        assert!(
            !calls_clear("a = 1\nassert a = 1\n", "numbers.o"),
            "a statement of numbers clears temporaries that cannot hold anything"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn wasm_target_emits_an_object() {
        let dir = std::env::temp_dir().join(format!("code-gen-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let obj = dir.join("prog.o");
        compile_to_object(&trivial_program(), BuildTarget::Wasm, &obj, true).expect("wasm codegen");
        assert!(obj.is_file(), "expected a wasm object to be written");
        let _ = fs::remove_dir_all(&dir);
    }
}
