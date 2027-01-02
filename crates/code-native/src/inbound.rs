// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! Inbound emissions and asking the base — the machine side's links from a
//! module back to its host. Split out of `lib.rs` so a browser build, which
//! has no threads and no host to link back to, leaves them out.

use super::*;
use std::ffi::c_void;
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

// ===========================================================================
// Inbound emissions — speaking first, rather than only answering.
// ===========================================================================

/// The host's pusher, handed over by `code_module_set_inbound`. `queue` is
/// opaque — a module only ever passes it straight back. Mirrors
/// `code_abi.h`'s `CodeEmitFn`.
pub type CodeEmitFn = unsafe extern "C" fn(queue: *mut c_void, value: *const CodeValue);

/// Where [`declare_inbound!`] parks what the host handed over. Two atomics
/// rather than a `static mut`: the host sets these before it asks, and a
/// module with a thread of its own would read them from that thread, so the
/// access wants to be well-defined even though nothing does that yet.
pub static INBOUND_QUEUE: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
/// The `CodeEmitFn` as a raw address — `AtomicPtr` cannot hold a `fn`
/// pointer directly, and this is only ever written by [`store_inbound`] and
/// read back by [`emit_inbound`].
pub static INBOUND_EMIT: AtomicUsize = AtomicUsize::new(0);

/// Record what the host handed over. Called by the export
/// [`declare_inbound!`] generates; not useful on its own.
pub fn store_inbound(queue: *mut c_void, emit: CodeEmitFn) {
    INBOUND_QUEUE.store(queue, Ordering::Release);
    INBOUND_EMIT.store(emit as usize, Ordering::Release);
}

/// Generate the optional `code_module_set_inbound` export.
///
/// A macro rather than a plain function in this crate, and that is
/// load-bearing: `#[no_mangle]` symbols defined in a dependency are not
/// reliably kept in the final `cdylib`, so the export has to be emitted in
/// *your* crate. One invocation at the top level is all it takes:
///
/// ```rust,ignore
/// code_native::declare_inbound!();
/// ```
///
/// A module that never speaks first simply doesn't invoke it — the export is
/// optional, and the host checks for it rather than requiring it.
#[macro_export]
macro_rules! declare_inbound {
    // A `.a` static module spells its own export name, because every `.a`
    // linked into one program shares a flat symbol table and the host finds
    // these by prefix (`nm`, see loader.rs's `static_module_symbols`). It is
    // spelled out rather than pasted together from a prefix because
    // `macro_rules!` cannot concatenate identifiers — and spelling it matches
    // how a static module already writes its other three exports.
    ($name:ident) => {
        /// Handed the host's queue and pusher, at link time and again when
        /// another file of the program asks.
        ///
        /// # Safety
        ///
        /// Called by the host with its own queue pointer and pusher; both
        /// stay valid for as long as the module is loaded.
        #[no_mangle]
        pub unsafe extern "C" fn $name(queue: *mut ::std::ffi::c_void, emit: $crate::CodeEmitFn) {
            $crate::store_inbound(queue, emit);
        }
    };
    () => {
        /// Handed the host's queue and pusher, at link time and again when
        /// another file of the program asks.
        ///
        /// # Safety
        ///
        /// Called by the host with its own queue pointer and pusher; both
        /// stay valid for as long as the module is loaded.
        #[no_mangle]
        pub unsafe extern "C" fn code_module_set_inbound(
            queue: *mut ::std::ffi::c_void,
            emit: $crate::CodeEmitFn,
        ) {
            $crate::store_inbound(queue, emit);
        }
    };
}

/// Generate the optional `code_module_inbound_reply` export, which is how a
/// module hears what the program answered to something it pushed.
///
/// Takes the function to hand it to — `fn(particle: &CodeValue, result:
/// &CodeValue)`. `result` is a `CODE_NULL` value when no handler matched;
/// both references are the host's and are only valid for the duration of the
/// call, so read what you need and copy it out.
///
/// Only for a module that does something with the answer. It takes a failure
/// with it: one the program's handler ends in goes to the module, and the
/// program's own `Exception … =>` does not hear of it. A module that would
/// drop it leaves this out.
///
/// ```rust,ignore
/// fn answered(particle: &CodeValue, result: &CodeValue) { /* ... */ }
/// code_native::declare_inbound_reply!(answered);
/// ```
///
/// A macro rather than a plain function for the same reason as
/// [`declare_inbound!`]: a `#[no_mangle]` symbol defined in a dependency is
/// not reliably kept in the final `cdylib`.
#[macro_export]
macro_rules! declare_inbound_reply {
    // A `.a` static module spells its own export name — see
    // [`declare_inbound!`] for why.
    ($name:ident, $handler:path) => {
        /// Called by the host after a particle this module pushed was
        /// dispatched.
        ///
        /// # Safety
        ///
        /// Both pointers are the host's and valid for this call only.
        #[no_mangle]
        pub unsafe extern "C" fn $name(
            particle: *const $crate::CodeValue,
            result: *const $crate::CodeValue,
        ) {
            if particle.is_null() || result.is_null() {
                return;
            }
            $handler(&*particle, &*result);
        }
    };
    ($handler:path) => {
        /// Called by the host after a particle this module pushed was
        /// dispatched.
        ///
        /// # Safety
        ///
        /// Both pointers are the host's and valid for this call only.
        #[no_mangle]
        pub unsafe extern "C" fn code_module_inbound_reply(
            particle: *const $crate::CodeValue,
            result: *const $crate::CodeValue,
        ) {
            if particle.is_null() || result.is_null() {
                return;
            }
            $handler(&*particle, &*result);
        }
    };
}

/// The host's pusher that takes a number beside the particle. Mirrors
/// `code_abi.h`'s `CodeEmitToFn` (item 15).
pub type CodeEmitToFn = unsafe extern "C" fn(queue: *mut c_void, value: *const CodeValue, to: u64);

static INBOUND_TO_EMIT: AtomicUsize = AtomicUsize::new(0);

/// Record what the host handed over, for the queue [`store_inbound`] is
/// given. Called by the export [`declare_inbound_reply_to!`] generates; not
/// useful on its own.
pub fn store_inbound_to(_queue: *mut c_void, emit: CodeEmitToFn) {
    INBOUND_TO_EMIT.store(emit as usize, Ordering::Release);
}

/// Generate the two optional exports of `code_abi.h` item 15: a push with a
/// number of the module's own beside the particle ([`emit_inbound_to`]), and
/// the answer with the same number. For a module that has somebody waiting
/// for each answer, such as a door.
///
/// ```rust,ignore
/// fn answered(to: u64, particle: &CodeValue, result: &CodeValue) { /* ... */ }
/// code_native::declare_inbound!();
/// code_native::declare_inbound_reply_to!(answered);
/// ```
///
/// In place of [`declare_inbound_reply!`], not beside it: `answered` hears
/// every push of this module, with `to` 0 for one made by [`emit_inbound`].
#[macro_export]
macro_rules! declare_inbound_reply_to {
    ($handler:path) => {
        /// Handed the host's queue and numbered pusher once, at link time.
        ///
        /// # Safety
        ///
        /// Called by the host with its own queue pointer and pusher; both
        /// stay valid for as long as the module is loaded.
        #[no_mangle]
        pub unsafe extern "C" fn code_module_set_inbound_to(
            queue: *mut ::std::ffi::c_void,
            emit: $crate::CodeEmitToFn,
        ) {
            $crate::store_inbound_to(queue, emit);
        }

        /// Called by the host after a particle this module pushed was
        /// dispatched, with the number it was pushed under.
        ///
        /// # Safety
        ///
        /// Both pointers are the host's and valid for this call only.
        #[no_mangle]
        pub unsafe extern "C" fn code_module_inbound_reply_to(
            to: u64,
            particle: *const $crate::CodeValue,
            result: *const $crate::CodeValue,
        ) {
            if particle.is_null() || result.is_null() {
                return;
            }
            $handler(to, &*particle, &*result);
        }
    };
}

/// Push a particle as [`emit_inbound`] does, under `to`, a number of the
/// module's own from 1 up. The answer comes back with it, to the function
/// given to [`declare_inbound_reply_to!`]; the program never sees it.
///
/// `false` when the host cannot do that — one from before item 15 — and
/// nothing was pushed: nobody would know whose the answer is.
pub fn emit_inbound_to(to: u64, value: &CodeValue) -> bool {
    let here = inbound_here();
    if here.emit_to == 0 {
        return false;
    }
    // SAFETY: non-zero only from a real `CodeEmitToFn` (`store_inbound_to`),
    // paired with its own queue.
    let emit: CodeEmitToFn = unsafe { std::mem::transmute::<usize, CodeEmitToFn>(here.emit_to) };
    unsafe { emit(here.queue, value, to) };
    true
}

// ===========================================================================
// Asking the base — `code_abi.h` item 14.
// ===========================================================================

/// The host's answerer, handed over by `code_module_set_base`: asks the
/// program that linked this module and answers in the host's heap.
pub type CodeBaseAskFn = unsafe extern "C" fn(out: *mut CodeValue, particle: *const CodeValue);
/// Frees what [`CodeBaseAskFn`] answered, in the host's heap.
pub type CodeBaseReleaseFn = unsafe extern "C" fn(v: *mut CodeValue);

/// Where [`declare_base!`] parks what the host handed over, as raw
/// addresses (an atomic cannot hold a `fn` pointer).
static BASE_ASK: AtomicUsize = AtomicUsize::new(0);
static BASE_RELEASE: AtomicUsize = AtomicUsize::new(0);

/// Record what the host handed over. Called by the export
/// [`declare_base!`] generates; not useful on its own.
pub fn store_base(ask: CodeBaseAskFn, release: CodeBaseReleaseFn) {
    BASE_ASK.store(ask as usize, Ordering::Release);
    BASE_RELEASE.store(release as usize, Ordering::Release);
}

/// Generate the `code_module_set_base` export a `.so` needs to be asked
/// nothing until it asks (`code_abi.h` item 14). A macro for the reason
/// [`declare_inbound!`] is one: the export has to be emitted in *your*
/// crate. A `.a` module needs none — it asks the host's own runtime.
#[macro_export]
macro_rules! declare_base {
    () => {
        /// Handed the host's answerer once, when the module is opened.
        ///
        /// # Safety
        ///
        /// Called by the host with functions that stay valid for as long as
        /// the module is loaded.
        #[no_mangle]
        pub unsafe extern "C" fn code_module_set_base(
            ask: $crate::CodeBaseAskFn,
            release: $crate::CodeBaseReleaseFn,
        ) {
            $crate::store_base(ask, release);
        }
    };
}

#[cfg(any(not(feature = "shared-module"), feature = "static-module"))]
extern "C" {
    fn code_base_ask(out: *mut CodeValue, particle: *const CodeValue);
}

/// Ask the program that linked this module: `particle` goes to its
/// handlers, nested, on this thread, and `read` sees their answer (null
/// when no handler takes it) for as long as it runs. `None` when nobody
/// handed this module a base — a host from before item 14.
///
/// The answer may live in the host's heap, so it is only lent to `read`:
/// copy out what you need (e.g. into your own values) before returning.
pub fn ask_base<R>(particle: &CodeValue, read: impl FnOnce(&CodeValue) -> R) -> Option<R> {
    #[cfg(any(not(feature = "shared-module"), feature = "static-module"))]
    {
        // One runtime, the host's: it answers from its own handlers.
        let mut answer = CodeValue::zeroed();
        unsafe { code_base_ask(&mut answer, particle) };
        let kept = read(&answer);
        release(&mut answer);
        Some(kept)
    }
    #[cfg(all(feature = "shared-module", not(feature = "static-module")))]
    {
        let ask = BASE_ASK.load(Ordering::Acquire);
        let free = BASE_RELEASE.load(Ordering::Acquire);
        if ask == 0 {
            return None;
        }
        // SAFETY: non-zero only from real functions (`store_base`).
        let ask: CodeBaseAskFn = unsafe { std::mem::transmute::<usize, CodeBaseAskFn>(ask) };
        let mut answer = CodeValue::zeroed();
        unsafe { ask(&mut answer, particle) };
        let kept = read(&answer);
        if free != 0 {
            let free: CodeBaseReleaseFn =
                unsafe { std::mem::transmute::<usize, CodeBaseReleaseFn>(free) };
            unsafe { free(&mut answer) };
        }
        Some(kept)
    }
}

/// Push a particle into the program, to be dispatched to *its* handlers the
/// next time the host drains (between top-level statements).
///
/// Returns `false` when the host never called `code_module_set_inbound` —
/// which happens whenever the module was loaded by something that does not
/// support inbound emissions. Pushing is therefore always best-effort from
/// the module's side, and a module must stay correct when nobody is
/// listening.
///
/// The particle is deep-copied into the host's heap by the host's own
/// pusher, so `value` may be released as soon as this returns.
///
/// **A pushed class the program has no handler for is a runtime error**, not
/// a silent drop (`tests/fail_inbound_unhandled.code` pins that). Push only
/// what the program has agreed to receive.
pub fn emit_inbound(value: &CodeValue) -> bool {
    inbound_here().emit(value)
}

/// Where a push goes: a host's queue and the pusher it handed over with it.
///
/// What a module that works on a thread of its own takes with it: the queue
/// of whoever asked. The host hands over another where another file of the
/// program asks, and a module with an instance per link (`code_abi.h` item 13)
/// has one for each. [`spawn`] does it.
#[derive(Clone, Copy)]
pub struct Inbound {
    queue: *mut c_void,
    emit: usize,
    /// For a push with a number ([`emit_inbound_to`]), 0 for none.
    emit_to: usize,
}

// SAFETY: the host's queue and pusher are made to be used from a module's
// own threads — that is what they are for (`code_abi.h`, "Inbound").
unsafe impl Send for Inbound {}

impl Inbound {
    /// What the host handed over, kept by an instance of its own.
    pub fn new(queue: *mut c_void, emit: CodeEmitFn) -> Inbound {
        Inbound {
            queue,
            emit: emit as usize,
            emit_to: 0,
        }
    }

    /// Nowhere: a push through this answers `false`.
    pub const NONE: Inbound = Inbound {
        queue: std::ptr::null_mut(),
        emit: 0,
        emit_to: 0,
    };

    /// Push `value` there, as [`emit_inbound`] says. `false` when no queue
    /// was ever handed over.
    pub fn emit(&self, value: &CodeValue) -> bool {
        if self.emit == 0 {
            return false;
        }
        // SAFETY: non-zero only from a real `CodeEmitFn` (`new`, or
        // `store_inbound`), paired with its own queue.
        let emit: CodeEmitFn = unsafe { std::mem::transmute::<usize, CodeEmitFn>(self.emit) };
        unsafe { emit(self.queue, value) };
        true
    }
}

thread_local! {
    /// The queue of the instance whose dispatch is running on this thread,
    /// set by [`with_inbound`] for the length of the call.
    static CURRENT_INBOUND: std::cell::Cell<Option<Inbound>> = const { std::cell::Cell::new(None) };
}

/// Where a push made here goes: the queue of the instance being dispatched
/// on this thread (see [`with_inbound`]), else the module's one queue
/// (`code_module_set_inbound`).
pub fn inbound_here() -> Inbound {
    if let Some(inbound) = CURRENT_INBOUND.with(std::cell::Cell::get) {
        return inbound;
    }
    Inbound {
        queue: INBOUND_QUEUE.load(Ordering::Acquire),
        emit: INBOUND_EMIT.load(Ordering::Acquire),
        emit_to: INBOUND_TO_EMIT.load(Ordering::Acquire),
    }
}

/// Makes `inbound` where pushes made on this thread go until it is dropped
/// — the first line of a thread a module starts with what it captured from
/// [`inbound_here`]:
///
/// ```rust,ignore
/// let inbound = code_native::inbound_here();
/// std::thread::spawn(move || {
///     let _inbound = code_native::InboundScope::enter(inbound);
///     // … emit_inbound(…) lands in the queue of the link that asked
/// });
/// ```
pub struct InboundScope {
    previous: Option<Inbound>,
}

impl InboundScope {
    pub fn enter(inbound: Inbound) -> InboundScope {
        InboundScope {
            previous: CURRENT_INBOUND.with(|c| c.replace(Some(inbound))),
        }
    }
}

impl Drop for InboundScope {
    fn drop(&mut self) {
        let previous = self.previous;
        CURRENT_INBOUND.with(|c| c.set(previous));
    }
}

/// Run `f` with `inbound` as where pushes made on this thread go — what a
/// module's `code_module_instance_dispatch` wraps its dispatch in, so the
/// threads that call starts capture its link's queue.
pub fn with_inbound<R>(inbound: Inbound, f: impl FnOnce() -> R) -> R {
    let previous = CURRENT_INBOUND.with(|c| c.replace(Some(inbound)));
    let result = f();
    CURRENT_INBOUND.with(|c| c.set(previous));
    result
}

/// A thread that pushes to whoever is being answered here, whenever it does:
/// what a module starts its threads with.
///
/// ```rust,ignore
/// code_native::spawn(move || {
///     // … emit_inbound(…) lands with the file that asked
/// });
/// ```
pub fn spawn<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> std::thread::JoinHandle<T> {
    let inbound = inbound_here();
    std::thread::spawn(move || {
        let _inbound = InboundScope::enter(inbound);
        work()
    })
}
