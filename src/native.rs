// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! Loads a native `.so` module and dispatches `send ... to <alias>` calls
//! into it — the interpreter's side of linking a module.
//! See `code_abi.h` for the contract a module implements, and `runtime.c`'s
//! "Native modules" section for the compiled backend's equivalent
//! (`code_native_open`/`code_native_dispatch`) — this file exists because
//! the interpreter never links `runtime.c` at all, so it needs its own copy
//! of the same marshaling logic in plain Rust rather than reusing C code.
//!
//! Gated by the `native-modules` feature (see `Cargo.toml`) — wasm32 has no
//! `dlopen`, and `crates/code-wasm` never resolves a `link` to a native
//! module in the first place (`loader::NoModules` refuses every `link`), so
//! there is nothing for this file to do there.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::ffi::{c_char, c_void, CStr, CString};
use std::mem::ManuallyDrop;
use std::rc::Rc;
use std::sync::Mutex;

use libloading::Library;

use crate::interpreter::{Pushed, NOBODY};
use crate::value::Value;

#[path = "borrowed_abi.rs"]
mod borrowed;
use borrowed::{CodeBorrowedApi, CodeValueInfo};

unsafe extern "C" fn inspect_borrowed(value: *const c_void) -> CodeValueInfo {
    // SAFETY: only pointers into this dispatch's immutable Value tree are used.
    let value = unsafe { &*value.cast::<Value>() };
    let (tag, length, bytes) = match value {
        Value::Number(_) => (TAG_NUMBER, 0, std::ptr::null()),
        Value::Bool(_) => (TAG_BOOL, 0, std::ptr::null()),
        Value::Null => (TAG_NULL, 0, std::ptr::null()),
        Value::Array(items) => (TAG_ARRAY, items.len(), std::ptr::null()),
        Value::Object(fields) => (TAG_OBJECT, fields.len(), std::ptr::null()),
        Value::Str(text) => {
            // Match Arena::cstr's existing interior-NUL transport behavior.
            let text = if text.as_bytes().contains(&0) {
                ""
            } else {
                text.as_ref()
            };
            (TAG_STR, text.len(), text.as_ptr())
        }
    };
    CodeValueInfo {
        tag,
        length: length as u64,
        bytes,
    }
}

unsafe extern "C" fn field_borrowed(
    value: *const c_void,
    key: *const u8,
    len: u64,
) -> *const c_void {
    // SAFETY: the synchronous module supplies valid key bytes; value is ours.
    let value = unsafe { &*value.cast::<Value>() };
    let key = if len == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(key, len as usize) }
    };
    let Ok(key) = std::str::from_utf8(key) else {
        return std::ptr::null();
    };
    match value {
        Value::Object(fields) => fields
            .field(key)
            .map(|v| v as *const Value as *const c_void)
            .unwrap_or(std::ptr::null()),
        _ => std::ptr::null(),
    }
}

static BORROWED_API: CodeBorrowedApi = CodeBorrowedApi {
    version: 1,
    inspect: inspect_borrowed,
    field: field_borrowed,
};

const CODE_ABI_VERSION: u32 = 2;

/// Must equal `code_abi.h`'s `CODE_INBOUND_CAPACITY`. The two runtimes have
/// to drop the *same* particles under overload or a fixture would assert
/// differently per output mode — the same lockstep rule `VALUE_SIZE` and
/// `CODE_VALUE_SLOT_SIZE` already live under.
const CODE_INBOUND_CAPACITY: usize = 256;
const CODE_VALUE_SLOT_SIZE: usize = 16; // must match code_abi.h / codegen.rs
/// `code_abi.h`'s `CodeList` head (count, keys) before a list's first slot,
/// and the block header (count, spare word) before that.
const LIST_HEAD_WORDS: usize = 2;
const BLOCK_HEADER_WORDS: usize = 2;

const TAG_NUMBER: i32 = 0;
const TAG_STR: i32 = 1;
const TAG_BOOL: i32 = 2;
const TAG_NULL: i32 = 3;
const TAG_ARRAY: i32 = 4;
const TAG_OBJECT: i32 = 5;

/// Bit-for-bit the same layout as `code_abi.h`'s `CodeValue` — a native
/// module reads/writes this directly, so the field order and types here are
/// a wire format, not an implementation detail (see that header's doc
/// comment). `sizeof(CodeValueFfi)` is *not* `CODE_VALUE_SLOT_SIZE`: nested
/// arrays/objects are strided at the latter, never at the former — see
/// `write_slot`.
#[repr(C)]
#[derive(Clone, Copy)]
struct CodeValueFfi {
    tag: i32,
    heap: i32,
    payload: Payload,
}

/// A value's one payload; its tag says which.
#[repr(C)]
#[derive(Clone, Copy)]
union Payload {
    number: f64,
    str_: *const c_char,
    boolean: i32,
    /// A list's or object's `CodeList` block, null when empty.
    list: *mut ListHead,
}

/// `code_abi.h`'s `CodeList`: the count and an object's keys, followed by
/// the slots.
#[repr(C)]
struct ListHead {
    len: i64,
    keys: *mut *const c_char,
}

impl CodeValueFfi {
    const NULL: CodeValueFfi = CodeValueFfi {
        tag: TAG_NULL,
        heap: 0,
        payload: Payload { number: 0.0 },
    };

    /// A list's or object's count, slots and keys (0/null when empty).
    unsafe fn list(&self) -> (i64, *const c_void, *mut *const c_char) {
        let list = self.payload.list;
        if list.is_null() {
            return (0, std::ptr::null(), std::ptr::null_mut());
        }
        ((*list).len, list.add(1) as *const c_void, (*list).keys)
    }
}

/// Bit-for-bit the same layout as `code_abi.h`'s `CodeVarList` — what a
/// module's optional `code_module_vars` export returns. `values` is strided
/// at `CODE_VALUE_SLOT_SIZE` (address it through `slot_at`, never `[]`),
/// exactly like a `CodeValue`'s own `items` buffer.
#[repr(C)]
struct CodeVarListFfi {
    count: i64,
    names: *const *const c_char,
    values: *mut CodeValueFfi,
}

/// Writes `v` at slot `index` of a `CODE_VALUE_SLOT_SIZE`-strided buffer —
/// the same addressing convention `runtime.c`'s `slot_at` uses, needed here
/// because a module's `slot_at(items, i)` would otherwise silently read the
/// wrong offset the moment `sizeof(CodeValueFfi) != CODE_VALUE_SLOT_SIZE`.
/// `buf` must be a `u64`-backed allocation so every slot start is 8-byte
/// aligned (`CodeValueFfi`'s own alignment, from its `f64`/pointer fields).
fn write_slot(buf: &mut [u64], index: usize, v: CodeValueFfi) {
    let words_per_slot = CODE_VALUE_SLOT_SIZE / std::mem::size_of::<u64>();
    debug_assert!(std::mem::size_of::<CodeValueFfi>() <= CODE_VALUE_SLOT_SIZE);
    let ptr = buf[index * words_per_slot..].as_mut_ptr() as *mut CodeValueFfi;
    unsafe { ptr.write(v) };
}

fn slot_at(buf: *const c_void, index: i64) -> *const CodeValueFfi {
    (buf as *const u8).wrapping_add(index as usize * CODE_VALUE_SLOT_SIZE) as *const CodeValueFfi
}

/// Owns every buffer/string a marshaled particle's `CodeValueFfi` tree
/// points into, so they outlive the dispatch call that reads them. A native
/// module must treat everything it's handed as read-only and valid only for
/// the duration of that one call — the same convention any C callback API
/// uses for a borrowed argument — and every value built here has `heap = 0`
/// throughout, so even a module that (incorrectly) tried to `code_release`
/// a piece of it would find that a no-op rather than an attempt to free
/// Rust-owned memory.
#[derive(Default)]
struct Arena {
    buffers: Vec<Box<[u64]>>,
    keys: Vec<Box<[*const c_char]>>,
    strings: Vec<CString>,
}

impl Arena {
    fn cstr(&mut self, s: &str) -> *const c_char {
        // Interior NULs can't happen: this language's strings come from
        // source text or from `+`-concatenation of the same, and the lexer
        // never admits a literal NUL byte.
        let cs = CString::new(s).unwrap_or_else(|_| CString::new("").unwrap());
        self.strings.push(cs);
        self.strings.last().unwrap().as_ptr()
    }

    /// A list or object value whose block (`code_abi.h`'s `CodeList`, a
    /// header word pair in front like any block's) lives in this arena.
    /// Empty, it has none, as the runtime's own empty values do not.
    fn list(
        &mut self,
        tag: i32,
        values: &[CodeValueFfi],
        keys: *mut *const c_char,
    ) -> CodeValueFfi {
        if values.is_empty() {
            return CodeValueFfi {
                tag,
                heap: 0,
                payload: Payload {
                    list: std::ptr::null_mut(),
                },
            };
        }
        let words_per_slot = CODE_VALUE_SLOT_SIZE / std::mem::size_of::<u64>();
        let start = BLOCK_HEADER_WORDS + LIST_HEAD_WORDS;
        let mut buf = vec![0u64; start + values.len() * words_per_slot].into_boxed_slice();
        // A count of 1, which nothing here ever drops: `heap` is 0.
        buf[0] = 1;
        for (i, v) in values.iter().enumerate() {
            write_slot(&mut buf[start..], i, *v);
        }
        let head = unsafe { buf.as_mut_ptr().add(BLOCK_HEADER_WORDS) } as *mut ListHead;
        unsafe {
            head.write(ListHead {
                len: values.len() as i64,
                keys,
            })
        };
        self.buffers.push(buf);
        CodeValueFfi {
            tag,
            heap: 0,
            payload: Payload { list: head },
        }
    }

    fn build(&mut self, value: &Value) -> CodeValueFfi {
        match value {
            Value::Number(n) => CodeValueFfi {
                tag: TAG_NUMBER,
                heap: 0,
                payload: Payload { number: *n },
            },
            Value::Str(s) => CodeValueFfi {
                tag: TAG_STR,
                heap: 0,
                payload: Payload { str_: self.cstr(s) },
            },
            Value::Bool(b) => CodeValueFfi {
                tag: TAG_BOOL,
                heap: 0,
                payload: Payload {
                    boolean: i32::from(*b),
                },
            },
            Value::Null => CodeValueFfi::NULL,
            Value::Array(items) => {
                let values: Vec<CodeValueFfi> = items.iter().map(|item| self.build(item)).collect();
                self.list(TAG_ARRAY, &values, std::ptr::null_mut())
            }
            Value::Object(fields) => {
                let mut keys: Vec<*const c_char> = Vec::with_capacity(fields.len());
                let mut values = Vec::with_capacity(fields.len());
                for (key, val) in fields.iter() {
                    keys.push(self.cstr(key));
                    values.push(self.build(val));
                }
                let mut keys = keys.into_boxed_slice();
                let keys_ptr = keys.as_mut_ptr();
                self.keys.push(keys);
                self.list(TAG_OBJECT, &values, keys_ptr)
            }
        }
    }
}

/// Reads a module-produced `CodeValueFfi` tree into an owned `Value` — the
/// interpreter's equivalent of `runtime.c`'s `code_native_copy_in`, for the
/// same reason: the memory a module handed back belongs to *its* allocator,
/// not ours, and becomes invalid the moment its own `code_release` runs on
/// it, so every byte needed has to be copied out first.
///
/// # Safety
/// `v` must point at a validly-initialized `CodeValueFfi` built by a module
/// honoring `code_abi.h` — nested `items`/`keys` pointers are trusted for
/// exactly `len` slots.
unsafe fn ffi_to_value(v: *const CodeValueFfi) -> Value {
    let v = &*v;
    match v.tag {
        TAG_NUMBER => Value::Number(v.payload.number),
        TAG_STR => {
            if v.payload.str_.is_null() {
                Value::Str("".into())
            } else {
                let s = CStr::from_ptr(v.payload.str_)
                    .to_string_lossy()
                    .into_owned();
                Value::Str(s.as_str().into())
            }
        }
        TAG_BOOL => Value::Bool(v.payload.boolean != 0),
        TAG_ARRAY => {
            let (len, items, _) = v.list();
            let mut out = Vec::with_capacity(len as usize);
            for i in 0..len {
                out.push(ffi_to_value(slot_at(items, i)));
            }
            Value::Array(Rc::new(out))
        }
        TAG_OBJECT => {
            let (len, items, keys) = v.list();
            let mut fields = Vec::with_capacity(len as usize);
            for i in 0..len {
                let key_ptr = *keys.add(i as usize);
                let key = CStr::from_ptr(key_ptr).to_string_lossy().into_owned();
                fields.push((key, ffi_to_value(slot_at(items, i))));
            }
            Value::Object(Rc::new(fields.into()))
        }
        _ => Value::Null, // TAG_NULL or anything unrecognized
    }
}

/// A loaded, ready-to-dispatch native module — what `link "x.so" as x`
/// produces at runtime.
pub struct NativeModule {
    borrowed_dispatch: Option<BorrowedDispatchFn>,
    dispatch_fn: DispatchFn,
    /// This link's own instance of a module opened once for every link
    /// (`code_abi.h` item 13), and the dispatch that takes it. `None` for
    /// every other module. Never freed, like the library itself.
    instance: Option<(*mut c_void, InstanceDispatchFn)>,
    release_value: ReleaseFn,
    /// `ManuallyDrop` because of `Drop for NativeModule` below: a module with
    /// a thread of its own must not be unloaded while that thread is running.
    lib: ManuallyDrop<Library>,
    path: String,
    /// How the module is handed a queue, if it took the inbound channel —
    /// the one thing that can give it a life of its own past a dispatch call.
    set_inbound: Option<SetInbound>,
    /// The file it was last asked by, and the queue each asks it through.
    asking: Cell<Option<usize>>,
    asked: RefCell<HashMap<usize, &'static InboundFor>>,
    /// Whether it also wants to hear what the program answered.
    has_reply: bool,
    /// The files that hear what it emits to its base, once one does.
    ear: Cell<Option<&'static Ear>>,
    /// `code_module_release`, if the module exports it — see `code_abi.h`
    /// item 9. Only meaningful for a module that will actually be unloaded,
    /// which today means one opened by a `link` inside a handler; a
    /// top-level `link` never reaches the end of the module's life before
    /// the process does.
    module_release: Option<ModuleReleaseFn>,
    /// The in-memory image this instance was loaded from, if it has one.
    /// Never read: held so the descriptor stays open, because the loader
    /// identifies an object by the file behind it and reusing the number
    /// would let a later instance be folded into this one.
    #[allow(dead_code)]
    image: Option<std::fs::File>,
    /// `code_module_serving`, if the module exports it — see `code_abi.h`.
    /// A module that answers non-zero holds the program open, the way a
    /// non-daemon thread holds a JVM open. Most modules export nothing here
    /// and so hold nothing.
    serving: Option<ServingFn>,
    /// Where this module's pushed particles land until the program drains
    /// them. Leaked at `open`, so the raw pointer the module keeps stays
    /// valid for as long as the module is loaded.
    inbound: &'static InboundQueue,
}

/// Unloads the module at the end of the run — unless it took the inbound
/// channel, in which case it is left mapped for the life of the process.
///
/// A module that can speak first is a module that may have spawned a thread,
/// and `dlclose` unmaps the code that thread is executing: the program would
/// die during its own cleanup, after its last statement succeeded. There is
/// no shutdown call in the ABI to avoid this with, deliberately — a module
/// that has to be asked politely before the program may exit is a module that
/// can hang it. So the mapping stays; the process is about to end anyway, and
/// `runtime.c`'s `code_native_close` keeps its half of this bargain the same
/// way.
///
/// On Windows never: `FreeLibrary` unmaps a DLL where `dlclose` on Linux
/// mostly leaves a Rust module in place (its thread-local destructors pin
/// it), and a module with no inbound channel may still run threads of its
/// own — mongodb's async runtime — which then crashed the process at exit.
impl Drop for NativeModule {
    fn drop(&mut self) {
        if !self.has_inbound() && !cfg!(windows) {
            // SAFETY: `lib` is never used again — this is `drop`, and the
            // field is `ManuallyDrop` precisely so this is the only place it
            // can happen.
            unsafe { ManuallyDrop::drop(&mut self.lib) };
        }
    }
}

impl std::fmt::Debug for NativeModule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeModule")
            .field("path", &self.path)
            .finish()
    }
}

type DispatchFn = unsafe extern "C" fn(*mut CodeValueFfi, *const CodeValueFfi);
/// `code_abi.h` item 16: where the library is, and the program's folder.
type OpenedFromFn = unsafe extern "C" fn(*const c_char, *const c_char);

static PROGRAM_FOLDER: std::sync::Mutex<Option<std::ffi::CString>> = std::sync::Mutex::new(None);

/// The folder of the program being run: where the libraries it links look for
/// their own modules, after beside themselves.
pub fn set_program_folder(folder: String) {
    *PROGRAM_FOLDER.lock().unwrap_or_else(|e| e.into_inner()) = std::ffi::CString::new(folder).ok();
}

/// `code_abi.h` item 13: a new instance, and a dispatch to one.
type InstanceNewFn = unsafe extern "C" fn() -> *mut c_void;
type InstanceDispatchFn = unsafe extern "C" fn(*mut c_void, *mut CodeValueFfi, *const CodeValueFfi);
/// `code_module_instance_set_inbound`: one link's queue, for its instance.
type InstanceSetInboundFn = unsafe extern "C" fn(*mut c_void, *mut c_void, EmitFn);
type BorrowedDispatchFn = unsafe extern "C" fn(
    *mut CodeValueFfi,
    *const CodeBorrowedApi,
    *const c_void,
) -> std::ffi::c_int;
type ReleaseFn = unsafe extern "C" fn(*mut CodeValueFfi);
type VersionFn = unsafe extern "C" fn() -> u32;
type VarsFn = unsafe extern "C" fn() -> *const CodeVarListFfi;
type SetInboundFn = unsafe extern "C" fn(*mut c_void, EmitFn);
/// `code_module_inbound_reply` — see `code_abi.h`. Optional, and most
/// modules do not export it.
type InboundReplyFn = unsafe extern "C" fn(*const CodeValueFfi, *const CodeValueFfi);

/// `code_module_set_inbound_to` and `code_module_inbound_reply_to`: a push
/// with a number beside it, and its answer with the same one (`code_abi.h`
/// item 15).
type SetInboundToFn = unsafe extern "C" fn(*mut c_void, EmitToFn);
type InboundReplyToFn = unsafe extern "C" fn(u64, *const CodeValueFfi, *const CodeValueFfi);

/// `code_module_serving` — non-zero while the module still expects to speak.
type ServingFn = unsafe extern "C" fn() -> std::ffi::c_int;
/// `code_module_release` — see `code_abi.h` item 9. Optional, and only a
/// `.code` library compiled with `--target shared` has one today: it is the
/// point at which a module gives up the top-level values the ABI otherwise
/// promises it owns for its whole lifetime.
type ModuleReleaseFn = unsafe extern "C" fn();
/// The host function a module calls to speak first — see `code_abi.h`'s
/// `CodeEmitFn`. Handed across as a pointer because a `.so` has its own copy
/// of the runtime, so a direct call would reach the wrong queue.
type EmitFn = unsafe extern "C" fn(*mut c_void, *const CodeValueFfi);
/// `CodeEmitToFn`: the same with a number of the module's own.
type EmitToFn = unsafe extern "C" fn(*mut c_void, *const CodeValueFfi, u64);

/// What `queue` actually points at on the host side. Boxed and leaked for the
/// module's lifetime: the module keeps the raw pointer, and a `.so` is never
/// unloaded before the program ends.
///
/// A `Mutex`, not a `RefCell`: a module may push from a thread of its own,
/// which is what makes an event loop more than polling. `runtime.c`'s ring
/// takes a `pthread_mutex_t` for the same reason.
///
/// `Value` holds `Rc`s and so is not `Send`, and nothing here asserts that it
/// is — the queue is shared with the module through a raw pointer across FFI,
/// which the compiler never type-checks. What makes it sound is that a queued
/// value is never *shared* between threads, only handed over: the pushing
/// thread builds a fresh deep copy (`ffi_to_value` allocates every node), the
/// mutex publishes it, and the program owns it alone from `take` onwards. No
/// two threads ever touch one `Rc`'s count, and the lock provides the
/// happens-before that hand-off needs.
#[derive(Default)]
pub struct InboundQueue {
    pending: Mutex<VecDeque<Pushed>>,
    /// The environment to wake after a push. Attached at link time rather
    /// than at construction, because the queue is handed to the module before
    /// there is an environment to belong to — and it is per environment, so a
    /// host running several programs never wakes the wrong one.
    wakeup: Mutex<Option<std::sync::Arc<crate::interpreter::Wakeup>>>,
}

impl InboundQueue {
    /// Tell this queue which environment to wake after a push. Called once,
    /// when the module is linked into that environment.
    pub fn wake(&self, wakeup: std::sync::Arc<crate::interpreter::Wakeup>) {
        *self.wakeup.lock().unwrap_or_else(|e| e.into_inner()) = Some(wakeup);
    }

    /// Takes everything queued so far, leaving the queue empty. Draining
    /// rather than peeking so a handler that causes more pushes has them
    /// picked up by the next round rather than this one.
    pub fn take(&self) -> Vec<Pushed> {
        self.lock().drain(..).collect()
    }

    /// Poisoning is ignored on purpose: the only code that can panic while
    /// holding this lock is `ffi_to_value` on a malformed value, and a
    /// half-pushed particle leaves the `VecDeque` itself intact — refusing
    /// every later push would turn one bad particle into a dead program.
    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<Pushed>> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Bounded, dropping the *oldest* past capacity — byte-for-byte the
    /// policy `runtime.c`'s ring follows, so both output modes lose exactly
    /// the same particles when a module outruns the program.
    fn push(&self, pushed: Pushed) {
        {
            let mut pending = self.lock();
            if pending.len() == CODE_INBOUND_CAPACITY {
                pending.pop_front();
            }
            pending.push_back(pushed);
        }
        // After the queue lock is released, never while holding it: the
        // waiter wakes into `take`, and waking it inside this critical
        // section only means it blocks again on the way out.
        let wakeup = self
            .wakeup
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(wakeup) = wakeup {
            wakeup.signal();
        }
    }
}

/// The queue as a module is handed it: a push through it is for the file that
/// was asking when it was. Leaked as the queue is, one for each file that asks.
struct InboundFor {
    queue: &'static InboundQueue,
    asker: usize,
}

/// The exports a module takes its queue through.
struct SetInbound {
    all: SetInboundFn,
    /// For an instance of its own (`code_abi.h` item 13).
    own: Option<InstanceSetInboundFn>,
    numbered: Option<SetInboundToFn>,
}

/// The `EmitFn` every module is handed. Deep-copies out of the module's heap
/// immediately — `ffi_to_value` does that — so the module is free to release
/// its own copy the moment this returns.
unsafe extern "C" fn push_inbound(queue: *mut c_void, value: *const CodeValueFfi) {
    unsafe { push_inbound_to(queue, value, 0) }
}

/// The `EmitToFn`: [`push_inbound`] with a number of the module's own.
unsafe extern "C" fn push_inbound_to(queue: *mut c_void, value: *const CodeValueFfi, to: u64) {
    if queue.is_null() || value.is_null() {
        return;
    }
    let InboundFor { queue, asker } = unsafe { &*(queue as *const InboundFor) };
    let particle = unsafe { ffi_to_value(&*value) };
    queue.push(Pushed {
        to,
        asker: *asker,
        particle,
    });
}

/// Loads `path` as an object of its own, distinct from every other load of
/// the same file.
///
/// **Who wants one of two opens it twice.** Links of one module share it,
/// which is settled before this is called; a `link new`, or a second program
/// in this process, wants one with a state of its own — its settings, its
/// connection. The loader does not see it that way: asked for a file it
/// already has, it hands back what it already loaded, and both share one set
/// of statics. Measured, and not a subtlety: configuring the second silently
/// changed what the first one signs with.
///
/// So each load gets its own image of the same file, in memory, which the
/// loader has no reason to associate with any other. Nothing is written
/// anywhere — the file on disk stays the single copy — and there is no limit
/// beyond ordinary memory.
///
/// Where there is no `memfd_create` (macOS) the image is a private temporary
/// file, removed as soon as it is loaded: the loader keys what it has loaded
/// by path, so a fresh name is a fresh image all the same.
///
/// `None` where this is not available, and the caller falls back to an
/// ordinary open: one instance, shared, as before. Must match `runtime.c`'s
/// `module_image`, which does the same for a compiled program.
///
/// Also says whether the file carries the name `code_module_stateless`
/// (`code_abi.h` item 12): such a module may be opened once and shared by
/// every link, which `open` then checks properly. Found in the
/// bytes rather than by opening the file, because opening a `.code` library
/// runs its top level.
fn module_image(path: &str) -> (Option<Image>, bool) {
    let Ok(bytes) = std::fs::read(path) else {
        return (None, false);
    };
    let marked = contains(&bytes, STATELESS_EXPORT) || contains(&bytes, INSTANCE_EXPORT);
    (image_of(&bytes), marked)
}

/// A module's private image: the descriptor held while it is loaded, the
/// path to open it by, and whether that path is a temporary file to remove.
struct Image {
    fd: std::fs::File,
    path: String,
    temporary: bool,
}

impl Image {
    /// Its temporary file gone (once loaded, or not wanted); a memfd's
    /// `/proc` path has nothing to remove.
    fn forget(&self) {
        if self.temporary {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn contains(bytes: &[u8], name: &[u8]) -> bool {
    bytes.windows(name.len()).any(|w| w == name)
}

/// The name a module that keeps no state exports (`code_abi.h` item 12).
const STATELESS_EXPORT: &[u8] = b"code_module_stateless";
/// The name a module with an instance per link exports (item 13).
const INSTANCE_EXPORT: &[u8] = b"code_module_instance_new";

#[cfg(target_os = "linux")]
fn image_of(bytes: &[u8]) -> Option<Image> {
    use std::os::fd::{AsRawFd, FromRawFd};

    let name = CString::new("code-module").ok()?;
    // SAFETY: `name` is a valid NUL-terminated string for the duration of
    // the call, and the result is checked before it is owned.
    let raw = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC) };
    if raw < 0 {
        return None;
    }
    // SAFETY: `raw` is a fresh descriptor this thread owns.
    let fd = std::fs::File::from(unsafe { std::os::fd::OwnedFd::from_raw_fd(raw) });
    let mut written = 0usize;
    while written < bytes.len() {
        // SAFETY: writing `bytes[written..]` into a descriptor we own.
        let n = unsafe {
            libc::write(
                raw,
                bytes[written..].as_ptr() as *const std::ffi::c_void,
                bytes.len() - written,
            )
        };
        if n <= 0 {
            return None;
        }
        written += n as usize;
    }
    Some(Image {
        path: format!("/proc/self/fd/{}", fd.as_raw_fd()),
        fd,
        temporary: false,
    })
}

#[cfg(not(target_os = "linux"))]
fn image_of(bytes: &[u8]) -> Option<Image> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    #[cfg(windows)]
    sweep_images();
    let path = std::env::temp_dir().join(format!(
        "code-module-{}-{}{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed),
        // Windows' loader adds `.dll` to a name without an extension.
        if cfg!(windows) { ".dll" } else { "" }
    ));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .ok()?;
    let path = path.to_str()?.to_string();
    if file.write_all(bytes).is_err() {
        let _ = std::fs::remove_file(&path);
        return None;
    }
    // Held read-only: Windows' loader will not open a file someone may
    // still write to.
    drop(file);
    let Ok(file) = std::fs::File::open(&path) else {
        let _ = std::fs::remove_file(&path);
        return None;
    };
    Some(Image {
        fd: file,
        path,
        temporary: true,
    })
}

/// Windows keeps a loaded library's file: an image cannot be removed while
/// its program runs, so each program's first image removes those of programs
/// that have ended, once. One still loaded refuses, and stays.
#[cfg(windows)]
fn sweep_images() {
    static SWEPT: std::sync::Once = std::sync::Once::new();
    SWEPT.call_once(|| {
        let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("code-module-") && name.ends_with(".dll") {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    });
}

/// Whether `lib` declares that it keeps no state and has nothing that would
/// make one instance per link matter: no queue it pushes into, nothing
/// holding the program open, no top-level values to give up. Must match
/// `runtime.c`'s `shares_one_instance`.
fn shares_one_instance(lib: &Library) -> bool {
    type StatelessFn = unsafe extern "C" fn() -> std::ffi::c_int;
    // SAFETY: resolved from a library that is loaded; the declaration's
    // signature is `code_abi.h` item 12's.
    let declares = unsafe {
        lib.get::<StatelessFn>(STATELESS_EXPORT)
            .map(|f| f() != 0)
            .unwrap_or(false)
    };
    declares && has_no_life_of_its_own(lib)
}

/// Whether `lib` offers an instance per link (`code_abi.h` item 13), under
/// the same conditions as item 12. Must match `runtime.c`'s
/// `offers_instances`.
fn offers_instances(lib: &Library) -> bool {
    // SAFETY: only looked up, not called.
    let offers = unsafe {
        lib.get::<InstanceNewFn>(INSTANCE_EXPORT).is_ok()
            && lib
                .get::<InstanceDispatchFn>(b"code_module_instance_dispatch")
                .is_ok()
    };
    // A module that pushes may still be shared when it takes its queue per
    // instance. Must match `runtime.c`'s `offers_instances`.
    // SAFETY: only looked up, not called.
    let (pushes, own_queue, held) = unsafe {
        (
            lib.get::<SetInboundFn>(b"code_module_set_inbound").is_ok(),
            lib.get::<InstanceSetInboundFn>(b"code_module_instance_set_inbound")
                .is_ok(),
            lib.get::<ServingFn>(b"code_module_serving").is_ok()
                || lib.get::<ModuleReleaseFn>(b"code_module_release").is_ok()
                || lib.get::<ModuleReleaseFn>(b"code_module_drain").is_ok(),
        )
    };
    offers && (!pushes || own_queue) && !held
}

/// No queue it pushes into, nothing holding the program open, no top-level
/// values to give up: nothing that ties a module to one link.
fn has_no_life_of_its_own(lib: &Library) -> bool {
    // SAFETY: only looked up, not called.
    unsafe {
        lib.get::<SetInboundFn>(b"code_module_set_inbound").is_err()
            && lib.get::<ServingFn>(b"code_module_serving").is_err()
            && lib.get::<ModuleReleaseFn>(b"code_module_release").is_err()
            && lib.get::<ModuleReleaseFn>(b"code_module_drain").is_err()
    }
}

impl NativeModule {
    pub fn open(path: &str) -> Result<NativeModule, String> {
        // Its own image, so this instance is nobody else's. A failure is not
        // fatal: the ordinary open still works, it just shares with any
        // other link of the same file.
        let (mut image, marked) = module_image(path);
        // A module that keeps no state: the ordinary open, which the loader
        // shares between every link of the file.
        let shared = if marked {
            unsafe { Library::new(path) }
                .ok()
                .filter(|lib| offers_instances(lib) || shares_one_instance(lib))
        } else {
            None
        };
        if shared.is_some() {
            if let Some(unused) = image.take() {
                unused.forget();
            }
        }
        let lib = match (shared, &image) {
            (Some(lib), _) => Ok(lib),
            (None, image) => match image {
                Some(own) => {
                    let loaded = unsafe { Library::new(&own.path) };
                    own.forget();
                    loaded.or_else(|_| unsafe { Library::new(path) })
                }
                None => unsafe { Library::new(path) },
            },
        }
        .map_err(|e| format!("cannot load native module '{path}': {e}"))?;
        let image = image.map(|own| own.fd);

        let version = unsafe {
            lib.get::<VersionFn>(b"code_module_abi_version")
                .map_err(|_| format!("native module '{path}' missing 'code_module_abi_version'"))?
        };
        let version = unsafe { version() };
        if version != CODE_ABI_VERSION {
            return Err(format!(
                "native module '{path}' is of another release of Code (ABI version {version}, \
                 this one's is {CODE_ABI_VERSION}) — `code upgrade` brings a project's modules \
                 to the release it is run with"
            ));
        }

        // Before anything in it runs: its own modules are looked for from
        // there (`code_abi.h` item 16).
        // SAFETY: the type is the one `code_abi.h` gives this export.
        if let Ok(from) = unsafe { lib.get::<OpenedFromFn>(b"code_module_opened_from") } {
            let whole = crate::paths::canonical(path).unwrap_or_else(|_| path.into());
            let named = |text: String| std::ffi::CString::new(text).ok();
            let program = PROGRAM_FOLDER.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(whole) = named(whole.display().to_string()) {
                let program = program.as_ref().map_or(std::ptr::null(), |p| p.as_ptr());
                // SAFETY: both are C strings, and it copies them.
                unsafe { from(whole.as_ptr(), program) }
            }
        }

        // Fail fast on the other two required symbols too, rather than only
        // discovering a missing one on the first `send` that reaches it.
        let dispatch_fn = *unsafe { lib.get::<DispatchFn>(b"code_module_dispatch") }
            .map_err(|_| format!("native module '{path}' missing 'code_module_dispatch'"))?;
        let release_value = *unsafe { lib.get::<ReleaseFn>(b"code_release") }
            .map_err(|_| format!("native module '{path}' missing 'code_release'"))?;

        // Optional, like `code_module_vars`: a module that never speaks
        // first simply doesn't export it. Leaked on purpose — the module
        // holds the raw pointer for as long as it is loaded, which is until
        // the program ends.
        // Opened once for every link, so this link gets an instance of its
        // own (`code_abi.h` item 13).
        let instance = if image.is_none() && offers_instances(&lib) {
            // SAFETY: both checked present by `offers_instances`.
            unsafe {
                let make = *lib.get::<InstanceNewFn>(INSTANCE_EXPORT).unwrap();
                let dispatch = *lib
                    .get::<InstanceDispatchFn>(b"code_module_instance_dispatch")
                    .unwrap();
                let made = make();
                if made.is_null() {
                    return Err(format!("native module '{path}' could not make an instance"));
                }
                Some((made, dispatch))
            }
        } else {
            None
        };

        let inbound: &'static InboundQueue = Box::leak(Box::new(InboundQueue::default()));
        // SAFETY: the types are the ones `code_abi.h` gives these exports.
        let set_inbound = unsafe {
            lib.get::<SetInboundFn>(b"code_module_set_inbound")
                .ok()
                .map(|set| SetInbound {
                    all: *set,
                    own: lib
                        .get::<InstanceSetInboundFn>(b"code_module_instance_set_inbound")
                        .ok()
                        .map(|f| *f),
                    numbered: lib
                        .get::<SetInboundToFn>(b"code_module_set_inbound_to")
                        .ok()
                        .map(|f| *f),
                })
        };

        // Optional and additive: only a module that pushes *questions* wants
        // the answer. Looked up once here rather than per reply.
        let has_reply = unsafe {
            lib.get::<InboundReplyFn>(b"code_module_inbound_reply")
                .is_ok()
                || lib
                    .get::<InboundReplyToFn>(b"code_module_inbound_reply_to")
                    .is_ok()
        };

        // Optional in the same way, and resolved once: a module that never
        // holds the program open simply doesn't export it.
        let serving = unsafe { lib.get::<ServingFn>(b"code_module_serving") }
            .ok()
            .map(|f| *f);

        // Optional in the same way. Absent from every hand-written module;
        // present on a `.code` library, which is the only kind of module
        // that has top-level values of its own to give up.
        let module_release = unsafe { lib.get::<ModuleReleaseFn>(b"code_module_release") }
            .ok()
            .map(|f| *f);

        let module = NativeModule {
            dispatch_fn,
            instance,
            release_value,
            borrowed_dispatch: unsafe {
                lib.get::<BorrowedDispatchFn>(b"code_module_dispatch_borrowed_v1")
            }
            .ok()
            .map(|f| *f),
            image,
            lib: ManuallyDrop::new(lib),
            path: path.to_string(),
            set_inbound,
            asking: Cell::new(None),
            asked: RefCell::default(),
            has_reply,
            ear: Cell::new(None),
            module_release,
            serving,
            inbound,
        };
        module.asked_by(NOBODY);
        Ok(module)
    }

    /// What the module pushes from now on is for `file`, which is about to
    /// send it something. One that pushes what it was asked for later keeps
    /// the queue it was asked through (`inbound_here`).
    pub fn asked_by(&self, file: usize) {
        let Some(set) = &self.set_inbound else {
            return;
        };
        if self.asking.replace(Some(file)) == Some(file) {
            return;
        }
        let mut asked = self.asked.borrow_mut();
        let queue = *asked.entry(file).or_insert_with(|| {
            Box::leak(Box::new(InboundFor {
                queue: self.inbound,
                asker: file,
            }))
        });
        let queue = queue as *const InboundFor as *mut c_void;
        // SAFETY: resolved from a library that is still loaded, and the queue
        // is never freed.
        unsafe {
            // A link with an instance of its own gets a queue of its own,
            // handed to that instance rather than to the module-wide export
            // another link's queue would replace.
            match (self.instance, set.own) {
                (Some((made, _)), Some(own)) => own(made, queue, push_inbound),
                _ => (set.all)(queue, push_inbound),
            }
            if let Some(numbered) = set.numbered {
                numbered(queue, push_inbound_to);
            }
        }
    }

    /// The queue itself, usable after this module has been moved into a
    /// dispatch closure — `'static` because it was leaked at `open`.
    pub fn inbound_handle(&self) -> &'static InboundQueue {
        self.inbound
    }

    /// Whether this module took the inbound channel — i.e. whether it can
    /// speak without being asked. What decides if it may be linked at
    /// runtime at all (see the `LinkRuntime` arm in `interpreter.rs`).
    pub fn has_inbound(&self) -> bool {
        self.set_inbound.is_some()
    }

    /// Hand this module a turn to deliver whatever its own modules
    /// pushed. A no-op for one that linked nothing speaking first, and for
    /// anything that is not a `.code` library.
    ///
    /// A library has queues but no loop of its own to empty them — its
    /// stream ran once and returned — so the program that opened it does the
    /// emptying, from its own drain.
    pub fn drain(&self) {
        // SAFETY: resolved from a library that is still loaded; the caller
        // holds this module.
        if let Ok(drain) = unsafe { self.lib.get::<ModuleReleaseFn>(b"code_module_drain") } {
            unsafe { drain() }
        }
    }

    /// Whether `drain` does anything.
    pub fn drains(&self) -> bool {
        // SAFETY: only looked up, in a library that is still loaded.
        unsafe { self.lib.get::<ModuleReleaseFn>(b"code_module_drain") }.is_ok()
    }

    /// Ask a held library to record its steps for this program's `Trace`
    /// (`runtime.c`'s `code_module_flows`). A no-op for anything built
    /// before that existed, which simply stays unrecorded.
    pub fn flows_on(&self) {
        // SAFETY: resolved from a library that is still loaded.
        if let Ok(on) = unsafe { self.lib.get::<ModuleReleaseFn>(b"code_module_flows") } {
            unsafe { on() }
        }
    }

    /// Whether it is to record nothing for now, because this program's
    /// `Trace` runs (`runtime.c`'s `code_module_flows_quiet`).
    pub fn flows_quiet(&self, on: bool) {
        type Quiet = unsafe extern "C" fn(std::ffi::c_int);
        // SAFETY: resolved from a library that is still loaded.
        if let Ok(quiet) = unsafe { self.lib.get::<Quiet>(b"code_module_flows_quiet") } {
            unsafe { quiet(on.into()) }
        }
    }

    /// The traces it finished since the last call, copied out of its heap
    /// and released there (`runtime.c`'s `code_module_flows_take`).
    pub fn flows_take(&self) -> Vec<Value> {
        // SAFETY: as `dispatch` — the out value is filled by the module's own
        // runtime, copied, then handed back to that runtime to release.
        unsafe {
            let Ok(take) = self.lib.get::<ReleaseFn>(b"code_module_flows_take") else {
                return Vec::new();
            };
            let mut result = CodeValueFfi::NULL;
            take(&mut result);
            let value = ffi_to_value(&result);
            if let Ok(release) = self.lib.get::<ReleaseFn>(b"code_release") {
                release(&mut result);
            }
            match value {
                Value::Array(ref items) => items.iter().cloned().collect(),
                _ => Vec::new(),
            }
        }
    }

    /// Tell the module it may let go of everything it owns — `code_abi.h`
    /// item 9, and a no-op for the modules that export no such point.
    ///
    /// Must be the last thing asked of it. `code_abi.h` says a module owns
    /// its exported values for its whole lifetime, so this call *is* the end
    /// of that lifetime: reading a value afterwards reads freed memory. The
    /// only caller is `unlink`, which drops the module immediately after.
    pub fn release(&self) {
        // SAFETY: resolved from a library still loaded — the `Rc` holding
        // this module is what the caller drops next, not before.
        if let Some(release) = self.module_release {
            unsafe { release() }
        }
    }

    /// Whether this module still expects to speak — a listening socket, a
    /// running timer. While any linked module says so, the program stays up
    /// after its last statement instead of exiting (see
    /// `interpreter::keep_alive`).
    ///
    /// A module that exports no `code_module_serving` holds nothing open,
    /// which is what keeps every existing program ending exactly when it
    /// used to.
    pub fn serving(&self) -> bool {
        // SAFETY: the symbol was resolved from a library that is still
        // loaded — a module with an inbound channel is never unloaded, and
        // one without has no thread to be serving from anyway.
        self.serving.map(|f| unsafe { f() != 0 }).unwrap_or(false)
    }

    /// Tell the module what the program's handler answered to a particle it
    /// pushed — `result` is null when nothing handled it. A no-op for a
    /// module that exports no `code_module_inbound_reply`.
    ///
    /// `to` is the number it was pushed under (`code_abi.h` item 15), which a
    /// module that asked for numbers is told instead.
    ///
    /// Both values are built into a fresh arena and freed when it drops: the
    /// module reads what it needs during the call and copies it out, which is
    /// the same boundary rule `dispatch` follows in the other direction.
    ///
    /// Whether the module was waiting for it: one that numbers what it asks
    /// pushes the rest under 0.
    pub fn reply(&self, to: u64, particle: &Value, result: &Value) -> bool {
        if !self.has_reply {
            return false;
        }
        let mut arena = Arena::default();
        let particle_ffi = arena.build(particle);
        let result_ffi = arena.build(result);
        unsafe {
            if let Ok(reply) = self
                .lib
                .get::<InboundReplyToFn>(b"code_module_inbound_reply_to")
            {
                reply(to, &particle_ffi, &result_ffi);
                return to != 0;
            }
            let Ok(reply) = self.lib.get::<InboundReplyFn>(b"code_module_inbound_reply") else {
                return false;
            };
            reply(&particle_ffi, &result_ffi);
        }
        true
    }

    /// Dispatch `particle` and copy/release the module-owned result. An opt-in
    /// metadata reader can answer without marshaling the input; a decline uses
    /// the ordinary ABI 2 path, like runtime.c's code_native_dispatch.
    pub fn dispatch(&self, particle: &Value) -> Result<Value, String> {
        let mut result = CodeValueFfi::NULL;
        unsafe {
            if let (Some(dispatch), None) = (self.borrowed_dispatch, self.instance) {
                // The module opts in and decides what it can answer. No engine
                // knowledge of module names, classes or Length semantics.
                let handled = dispatch(
                    &mut result,
                    &BORROWED_API,
                    particle as *const Value as *const c_void,
                );
                if handled != 0 {
                    let value = ffi_to_value(&result);
                    (self.release_value)(&mut result);
                    return Ok(value);
                }
                (self.release_value)(&mut result);
                result = CodeValueFfi::NULL;
            }
        }
        let mut arena = Arena::default();
        let particle_ffi = arena.build(particle);
        unsafe {
            match self.instance {
                Some((instance, dispatch)) => dispatch(instance, &mut result, &particle_ffi),
                None => (self.dispatch_fn)(&mut result, &particle_ffi),
            }
        }

        let value = unsafe { ffi_to_value(&result) };

        unsafe {
            (self.release_value)(&mut result);
        }

        Ok(value)
    }

    /// The module's exported variables (constants), as host-owned
    /// `(name, value)` pairs in the module's own order — the interpreter's
    /// equivalent of `runtime.c`'s `code_native_get_var`, for the same
    /// reason: each value a module hands back belongs to *its* allocator and
    /// becomes invalid the moment its own `code_release` runs on it, so
    /// every byte is copied out first. A module with no `code_module_vars`
    /// export (a handlers-only module) yields an empty list.
    pub fn vars(&self) -> Result<Vec<(String, Value)>, String> {
        let vars_ptr = unsafe {
            self.lib
                .get::<VarsFn>(b"code_module_vars")
                .ok()
                .map(|vars| vars())
                .filter(|p| !p.is_null())
        };
        let Some(vars_ptr) = vars_ptr else {
            return Ok(Vec::new());
        };
        let list = unsafe { &*vars_ptr };
        if list.count < 0 {
            return Err(format!(
                "native module '{}' reports a negative variable count",
                self.path
            ));
        }
        let count = list.count as usize;
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let name = unsafe { CStr::from_ptr(*list.names.add(i)) }
                .to_string_lossy()
                .into_owned();
            let value = unsafe { ffi_to_value(slot_at(list.values as *const c_void, i as i64)) };
            out.push((name, value));
        }
        Ok(out)
    }
}

/* ---- Hosting a guest ------------------------------------------------------
 *
 * The interpreter's half of `code_abi.h` item 10 — what `runtime.c`'s
 * `hosted_resolve`/`hosted_dispatch` do for a compiled program. Both halves
 * exist because both kinds of program can be a host, and the two must answer
 * a guest identically.
 *
 * Everything a host decides is decided in its own handlers. Nothing here
 * knows what a module is for; it turns the guest's C-level question into
 * a particle, asks the program, and turns the answer back.
 *
 * The tables below are addressed by row and a row is emptied rather than
 * removed, exactly as in `runtime.c` and for the same reason: nothing handed
 * across the ABI may be an address into this side's bookkeeping.
 */

/// `CodeHostModule` — one module as the host supplies it.
#[repr(C)]
struct CodeHostModuleFfi {
    dispatch: Option<unsafe extern "C" fn(*mut c_void, *mut CodeValueFfi, *const CodeValueFfi)>,
    release: Option<unsafe extern "C" fn(*mut c_void, *mut CodeValueFfi)>,
    vars: Option<unsafe extern "C" fn(*mut c_void) -> *const CodeVarListFfi>,
    serving: Option<unsafe extern "C" fn(*mut c_void) -> std::ffi::c_int>,
    ctx: *mut c_void,
}

/// `CodeHostVtable` — what the host answers a guest's `link` with.
#[repr(C)]
struct CodeHostVtableFfi {
    resolve:
        unsafe extern "C" fn(*mut c_void, *const c_char, *mut CodeHostModuleFfi) -> std::ffi::c_int,
    wake: unsafe extern "C" fn(*mut c_void),
}

type SetHostFn = unsafe extern "C" fn(*const CodeHostVtableFfi, *mut c_void);

/// One module standing in for another, on behalf of one guest.
struct StandIn {
    guest: usize,
    name: String,
    /// Whether the program actually offered this one — see `hosted_resolve`
    /// for why a refusal is still handed over.
    offered: bool,
}

/// Everything this program keeps in order to be a host.
///
/// A thread local rather than something threaded through `Environment`,
/// because the round trip that reaches it goes out through C and comes back:
/// there is no borrow to carry, only the raw environment pointer left here
/// when a guest was linked. The interpreter runs one program on one thread,
/// so there is exactly one of these while it matters.
#[derive(Default)]
struct Hosting {
    env: Option<*const crate::interpreter::Environment>,
    /// The path each guest was linked from; `None` once its row is emptied.
    guests: Vec<Option<String>>,
    /// `None` once the guest that owns it is gone.
    standins: Vec<Option<StandIn>>,
    /// Answers built for guests and not yet released. A guest copies an
    /// answer into its own heap and releases it immediately, so this is a
    /// short stack, popped in the order it is pushed.
    pending: Vec<Arena>,
}

thread_local! {
    static HOSTING: std::cell::RefCell<Hosting> = std::cell::RefCell::new(Hosting::default());
}

/// How a guest's module wakes this program.
///
/// Deliberately not in `Hosting` above: that is a thread local, and this is
/// called from whichever thread the guest's module pushed on. The same
/// wakeup a program's own modules signal, so one park covers both.
static HOST_WAKEUP: Mutex<Option<std::sync::Arc<crate::interpreter::Wakeup>>> = Mutex::new(None);

/// Rows travel across the ABI as handles: row + 1, so the zero handle is
/// never a valid row. Must match `runtime.c`'s `row_handle`.
fn row_handle(row: usize) -> *mut c_void {
    (row + 1) as *mut c_void
}

fn handle_row(handle: *mut c_void) -> Option<usize> {
    (handle as usize).checked_sub(1)
}

/// The module's *name*, from whatever path the guest was compiled with —
/// see `runtime.c`'s `module_stem` for why the first hyphen ends it, and
/// what that assumes. The two must agree exactly: a host handler matching on
/// this name has to see the same thing in both output modes.
fn module_stem(reference: &str) -> String {
    // Windows writes a path with either separator.
    let separator = |c: char| c == '/' || (cfg!(windows) && c == '\\');
    let base = reference.rsplit(separator).next().unwrap_or(reference);
    let base = base.strip_suffix(".so").unwrap_or(base);
    base.split('-').next().unwrap_or(base).to_string()
}

fn hosting_particle(class: &str, app: &str, name: &str, particle: Option<Value>) -> Value {
    let mut fields = vec![
        ("_class".to_string(), Value::Str(class.into())),
        ("app".to_string(), Value::Str(app.into())),
        ("name".to_string(), Value::Str(name.into())),
    ];
    if let Some(particle) = particle {
        fields.push(("particle".to_string(), particle));
    }
    Value::Object(Rc::new(fields.into()))
}

fn is_class(value: &Value, class: &str) -> bool {
    let Value::Object(fields) = value else {
        return false;
    };
    matches!(
        fields.iter().find(|(k, _)| k == "_class"),
        Some((_, Value::Str(found))) if &**found == class
    )
}

/// Asks the hosting program a question.
///
/// The environment comes back through a raw pointer because the round trip
/// went out through C, which cannot carry a borrow. It is the same
/// environment the caller is running in, and every calling frame is
/// blocked in this call. **Shared, never exclusive:** the interpreter's
/// frames hold `&Environment` and take short borrows of its state, so the
/// frame suspended in the module's dispatch holds nothing across this —
/// the handler that answers here runs on the same state with no stale
/// view of it above. The borrow of `HOSTING` is dropped before dispatching,
/// because the program's handlers may link another guest and reach it
/// again.
fn ask(particle: &Value) -> Value {
    let env = HOSTING.with(|h| h.borrow().env);
    let Some(env) = env else {
        return Value::Null;
    };
    // SAFETY: see this function's doc comment.
    let env = unsafe { &*env };
    crate::interpreter::ask_program(particle, env)
}

/// What a guest's `send ... to <module>` becomes: an `Module` particle
/// asked of the host's own handlers, on the host's thread, as an ordinary
/// nested handler call.
///
/// Nested rather than queued, and that is the whole reason it works. A queue
/// is drained between the program's statements, and this call happens
/// *during* one; `code_abi.h` item 8 describes that trap from the other
/// side. The existing re-entry guard still applies, so a host whose answer
/// loops back into the same guest gets an `Exception` rather than a hang.
unsafe extern "C" fn hosted_dispatch(
    ctx: *mut c_void,
    out: *mut CodeValueFfi,
    particle: *const CodeValueFfi,
) {
    let found = handle_row(ctx).and_then(|row| {
        HOSTING.with(|h| {
            let hosting = h.borrow();
            let standin = hosting.standins.get(row)?.as_ref()?;
            let app = hosting.guests.get(standin.guest)?.clone()?;
            Some((app, standin.name.clone(), standin.offered))
        })
    });

    let answer = match found {
        None => crate::interpreter::hosting_stopped(),
        Some((_, name, false)) => crate::interpreter::hosting_refusal(&name),
        Some((app, name, true)) => {
            let sent = unsafe { ffi_to_value(&*particle) };
            ask(&hosting_particle("Module", &app, &name, Some(sent)))
        }
    };

    // The answer has to outlive this call: the guest copies it into its own
    // heap and only then releases it. So it is built into an arena kept
    // here, which `hosted_release` drops.
    let mut arena = Arena::default();
    let built = arena.build(&answer);
    HOSTING.with(|h| h.borrow_mut().pending.push(arena));
    unsafe { *out = built };
}

/// A guest's module pushed something. Wake this program the same way its
/// own modules do, so the one park covers guests too — no polling, and
/// nothing at all while everyone is idle.
///
/// Reached from the module's own thread, which is why the wakeup lives in
/// a global rather than beside the rest of the hosting state.
unsafe extern "C" fn hosted_wake(_host_ctx: *mut c_void) {
    let wakeup = HOST_WAKEUP
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    if let Some(wakeup) = wakeup {
        wakeup.signal();
    }
}

/// The guest is done with a value built for it.
unsafe extern "C" fn hosted_release(_ctx: *mut c_void, _v: *mut CodeValueFfi) {
    // Last in, first out: a guest releases an answer immediately after
    // copying it, so the one being released is always the newest.
    HOSTING.with(|h| {
        h.borrow_mut().pending.pop();
    });
}

/// A guest is asking for a module. The program decides.
unsafe extern "C" fn hosted_resolve(
    host_ctx: *mut c_void,
    reference: *const c_char,
    out: *mut CodeHostModuleFfi,
) -> std::ffi::c_int {
    let Some(guest) = handle_row(host_ctx) else {
        return 0;
    };
    let Some(app) = HOSTING.with(|h| h.borrow().guests.get(guest).cloned().flatten()) else {
        return 0;
    };
    let reference = unsafe { CStr::from_ptr(reference) }
        .to_string_lossy()
        .into_owned();
    let name = module_stem(&reference);

    // **A host furnishes only what it says it furnishes.** With no `Offer`
    // handler nothing answers, and the guest opens its own module exactly
    // as it would running alone — its own file, its own settings, isolated.
    // A host that wants no say writes nothing to get none. One with the
    // handler says it each time: `Offered`, `Own` for the guest's own, and
    // anything else refuses. Must match `runtime.c`.
    let answer = ask(&hosting_particle("Offer", &app, &name, None));
    if matches!(answer, Value::Null) || is_class(&answer, "Own") {
        return 0;
    }
    let offered = is_class(&answer, "Offered");

    // A refusal is never a *failure to resolve*, and this is the one place
    // that distinction decides whether a host survives its guests. The ABI
    // lets a host answer "I do not offer that", and the guest's `link` then
    // fails — but a guest's top-level `link` failing ends the guest, and a
    // fatal error inside a module ends the process it was loaded into. So a
    // host that refused a module would be killed by its own policy, by a
    // guest it deliberately said no to.
    //
    // Instead a refused module is handed over as a module that
    // refuses: the guest links it, and every particle it sends gets an
    // `Exception`. Must match `runtime.c`'s `hosted_resolve`.
    let row = HOSTING.with(|h| {
        let mut hosting = h.borrow_mut();
        hosting.standins.push(Some(StandIn {
            guest,
            name,
            offered,
        }));
        hosting.standins.len() - 1
    });

    unsafe {
        *out = CodeHostModuleFfi {
            dispatch: Some(hosted_dispatch),
            release: Some(hosted_release),
            // No exported values and nothing held open. A stand-in is
            // reached only by `send`, and what actually holds the program up
            // is the host's own module, which the host holds directly.
            vars: None,
            serving: None,
            ctx: row_handle(row),
        };
    }
    1
}

static HOSTED_VTABLE: CodeHostVtableFfi = CodeHostVtableFfi {
    resolve: hosted_resolve,
    wake: hosted_wake,
};

/// How a guest's module wakes this program — see `hosted_wake`. Set when
/// the first guest is hosted; one program per process, so one wakeup.
pub fn set_host_wakeup(wakeup: std::sync::Arc<crate::interpreter::Wakeup>) {
    *HOST_WAKEUP.lock().unwrap_or_else(|e| e.into_inner()) = Some(wakeup);
}

/// Empties a guest's row and every stand-in handed out on its behalf. Their
/// handles stay valid *as handles* — they simply name nothing now, and
/// answer so.
pub fn close_hosted_guest(guest: usize) {
    HOSTING.with(|h| {
        let mut hosting = h.borrow_mut();
        for standin in hosting.standins.iter_mut() {
            if standin.as_ref().is_some_and(|s| s.guest == guest) {
                *standin = None;
            }
        }
        if let Some(slot) = hosting.guests.get_mut(guest) {
            *slot = None;
        }
    });
}

/// `code_abi.h` item 14: what a module this program linked is handed as
/// its base. The particle is the module's; the answer is this program's,
/// built into an arena kept until `base_release`, exactly as an answer to a
/// guest is (`hosted_dispatch`).
unsafe extern "C" fn base_ask(out: *mut CodeValueFfi, particle: *const CodeValueFfi) {
    let sent = unsafe { ffi_to_value(&*particle) };
    let answer = ask(&sent);
    let mut arena = Arena::default();
    let built = arena.build(&answer);
    HOSTING.with(|h| h.borrow_mut().pending.push(arena));
    unsafe { *out = built };
}

/// The module is done with an answer `base_ask` built: last in, first out,
/// as for `hosted_release`.
unsafe extern "C" fn base_release(_v: *mut CodeValueFfi) {
    HOSTING.with(|h| {
        h.borrow_mut().pending.pop();
    });
}

/// Who hears what a library emits to its base (`code_abi.h` item 17): files
/// of this program, by their numbers. Leaked, as the library keeps it.
struct Ear {
    env: *const crate::interpreter::Environment,
    files: RefCell<Vec<usize>>,
}

type BaseHearsFn = unsafe extern "C" fn(*mut c_void, *const CodeValueFfi);
type SetBaseHearsFn = unsafe extern "C" fn(*mut c_void, BaseHearsFn);
type UseFn = unsafe extern "C" fn(*const c_char, *const CodeHostModuleFfi);

unsafe extern "C" fn ear_hears(ctx: *mut c_void, particle: *const CodeValueFfi) {
    // SAFETY: `ctx` is the ear it was given, and the environment outlives
    // every dispatch into the library.
    let ear = unsafe { &*(ctx as *const Ear) };
    let (env, particle) = unsafe { (&*ear.env, ffi_to_value(&*particle)) };
    for file in ear.files.borrow().iter() {
        env.hears_from_below(*file, &particle);
    }
}

/// What is used for a link of a library's own answers its particles so.
type Answers = Box<dyn Fn(&Value, &crate::interpreter::Environment) -> Value>;

/// What a library is given for a link of its own (item 18). Leaked too.
struct Mine {
    env: *const crate::interpreter::Environment,
    answer: Answers,
}

unsafe extern "C" fn mine_dispatch(
    ctx: *mut c_void,
    out: *mut CodeValueFfi,
    particle: *const CodeValueFfi,
) {
    // SAFETY: as for `ear_hears`.
    let mine = unsafe { &*(ctx as *const Mine) };
    let sent = unsafe { ffi_to_value(&*particle) };
    let answer = (mine.answer)(&sent, unsafe { &*mine.env });
    let mut arena = Arena::default();
    let built = arena.build(&answer);
    HOSTING.with(|h| h.borrow_mut().pending.push(arena));
    unsafe { *out = built };
}

impl NativeModule {
    /// `file` of this program hears what the module emits to its base.
    pub fn heard_by(&self, env: &crate::interpreter::Environment, file: usize) {
        // SAFETY: the type is the one `code_abi.h` gives this export.
        let set = unsafe {
            self.lib
                .get::<SetBaseHearsFn>(b"code_module_set_base_hears")
        };
        let Ok(set) = set else {
            return;
        };
        let ear = self.ear.get().unwrap_or_else(|| {
            let ear = Ear {
                env,
                files: RefCell::default(),
            };
            let ear: &'static Ear = Box::leak(Box::new(ear));
            self.ear.set(Some(ear));
            // SAFETY: the library keeps both, and neither is ever freed.
            unsafe { set(ear as *const Ear as *mut c_void, ear_hears) };
            ear
        });
        let mut files = ear.files.borrow_mut();
        if !files.contains(&file) {
            files.push(file);
        }
    }

    /// What the module sends to what it links as `its` goes to `answer`.
    pub fn given(
        &self,
        its: &str,
        env: &crate::interpreter::Environment,
        answer: impl Fn(&Value, &crate::interpreter::Environment) -> Value + 'static,
    ) -> Result<(), String> {
        // SAFETY: the type is the one `code_abi.h` gives this export.
        let give = unsafe { self.lib.get::<UseFn>(b"code_module_use") }
            .map_err(|_| format!("nothing can be used for '{its}' of this module"))?;
        let mine: &'static Mine = Box::leak(Box::new(Mine {
            env,
            answer: Box::new(answer),
        }));
        let given = CodeHostModuleFfi {
            dispatch: Some(mine_dispatch),
            release: Some(hosted_release),
            vars: None,
            serving: None,
            ctx: mine as *const Mine as *mut c_void,
        };
        let its = std::ffi::CString::new(its).map_err(|e| e.to_string())?;
        // SAFETY: the library copies both.
        unsafe { give(its.as_ptr(), &given) };
        Ok(())
    }
}

type BaseAskFn = unsafe extern "C" fn(*mut CodeValueFfi, *const CodeValueFfi);
type BaseReleaseFn = unsafe extern "C" fn(*mut CodeValueFfi);
type SetBaseFn = unsafe extern "C" fn(BaseAskFn, BaseReleaseFn);

impl NativeModule {
    /// Be this module's base (`code_abi.h` item 14): from here on, what the
    /// module asks with `code_base_ask` is answered by `env`'s handlers,
    /// nested. A module built before item 14 exports no
    /// `code_module_set_base` and is left as it was. Must match
    /// `runtime.c`'s `open_native`.
    ///
    /// # Safety
    /// `env` must be the environment running this program, and must outlive
    /// every dispatch into this module.
    pub unsafe fn be_base(&self, env: *const crate::interpreter::Environment) {
        let Ok(set_base) = (unsafe { self.lib.get::<SetBaseFn>(b"code_module_set_base") }) else {
            return;
        };
        HOSTING.with(|h| {
            let mut hosting = h.borrow_mut();
            if hosting.env.is_none() {
                hosting.env = Some(env);
            }
        });
        unsafe { set_base(base_ask, base_release) };
    }
}

impl NativeModule {
    /// Become this module's host: from here on every `link` inside it asks
    /// `env`'s handlers instead of the filesystem. Answers the guest's row,
    /// or `None` for a module built before `code_abi.h` item 10, which
    /// exports no `code_module_set_host` — such a module can still be linked
    /// and talked to, it just cannot be furnished.
    ///
    /// # Safety
    /// `env` must be the environment running this program, and must outlive
    /// every dispatch into this module.
    pub unsafe fn host(
        &self,
        app: &str,
        env: *const crate::interpreter::Environment,
    ) -> Option<usize> {
        let set_host = unsafe { self.lib.get::<SetHostFn>(b"code_module_set_host") }.ok()?;
        let guest = HOSTING.with(|h| {
            let mut hosting = h.borrow_mut();
            hosting.env = Some(env);
            hosting.guests.push(Some(app.to_string()));
            hosting.guests.len() - 1
        });
        // Before anything else touches the module. A `.code` library runs
        // its top level lazily, on the first dispatch or the first read of
        // its values, and its own `link`s run with it — installing this
        // afterwards would be too late for exactly the statements it exists
        // to intercept.
        unsafe { set_host(&HOSTED_VTABLE, row_handle(guest)) };
        Some(guest)
    }
}
