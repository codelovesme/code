// What every browser module's wasm half is made of, whether or not it ever
// asks its page: the runtime's value, null, the runtime's JSON reader, and the
// panic handler a `no_std` archive needs. `browser_half.rs` brings it with the
// door to the page; a module that answers everything itself (`math`) includes
// only this, with `browser_local.rs`, so no road to the page is linked in.

/// `CodeTag`'s `CODE_NULL`.
const NULL_TAG: i32 = 3;

/// `code_abi.h`'s `CodeValue` (ABI version 2): a tag, `heap`, and one
/// 8-byte payload. Only ever written whole here (`null`), and handed to the
/// runtime by pointer.
#[repr(C)]
pub struct CodeValue {
    pub tag: i32,
    pub heap: i32,
    pub payload: u64,
}

extern "C" {
    /// The runtime's own, so a particle is spelled on the wire exactly as the
    /// language spells it — a number included.
    fn code_json_read(text: *const u8, len: i64, out: *mut CodeValue) -> i32;
}

/// Writes null into `out` — what a module answers for a class it does not
/// handle, which is not an error: the particle may have been meant for
/// something else entirely.
///
/// # Safety
///
/// `out` must be a valid `CodeValue` slot.
pub unsafe fn null(out: *mut CodeValue) {
    let mut value = CodeValue {
        tag: NULL_TAG,
        heap: 0,
        payload: 0,
    };
    core::ptr::copy_nonoverlapping(&mut value as *mut CodeValue, out, 1);
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}
