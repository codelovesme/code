// What a browser module's wasm half needs to answer a pure handler itself,
// without asking its page: reading the particle it was given, building the
// answer, and asking the page whether it may. Included after browser_half.rs
// by the modules that answer something locally (arrays and strings for
// `Length`, math for all of its classes).

use core::ffi::CStr;

#[repr(C)]
struct ListHead {
    len: i64,
    keys: *const *const core::ffi::c_char,
}

unsafe fn pointer<T>(p: *const CodeValue) -> *const T {
    // A pointer is four bytes on wasm32; the rest of the eight-byte union
    // payload is padding, not pointer bits, and need not be initialized/zero.
    core::ptr::addr_of!((*p).payload).cast::<*const T>().read()
}

#[inline(always)]
unsafe fn c_string_eq(p: *const u8, expected: &[u8]) -> bool {
    if p.is_null() {
        return false;
    }
    for (i, byte) in expected.iter().enumerate() {
        let got = p.add(i).read();
        // Stop at NUL even if a future selector contains an embedded NUL.
        if got == 0 || got != *byte {
            return false;
        }
    }
    p.add(expected.len()).read() == 0
}

unsafe fn field(p: *const CodeValue, name: &str) -> Option<*const CodeValue> {
    if (*p).tag != 5 {
        return None;
    }
    let head = pointer::<ListHead>(p);
    if head.is_null() {
        return None;
    }
    for i in 0..(*head).len as usize {
        if c_string_eq((*(*head).keys.add(i)).cast(), name.as_bytes()) {
            return Some((head.add(1) as *const u8).add(i * 16) as *const CodeValue);
        }
    }
    None
}

#[allow(dead_code)]
extern "C" {
    fn code_null(out: *mut CodeValue);
    fn code_number(out: *mut CodeValue, value: f64);
    fn code_str(out: *mut CodeValue, text: *const u8);
    fn code_object(out: *mut CodeValue, keys: *const *const u8, values: *mut CodeValue, len: i64);
    fn code_release(value: *mut CodeValue);
}

/// Whether the page lets this module answer here instead of asking it.
///
/// Capacity -1 is an optional host preflight, never a particle. The grant is
/// larger than any wasm32 buffer length; it cannot be confused with an old
/// host's JSON length or any negative "no answer" return. A page older than
/// the preflight, or a host that keeps this module's calls for itself (a
/// guest's guard), says no, and the module asks the page as it always did.
unsafe fn may_answer_here(name: &str) -> bool {
    code_web_ask(
        name.as_ptr(),
        name.len() as i64,
        core::ptr::null(),
        0,
        core::ptr::null_mut(),
        -1,
    ) == 0x1_4c4f4341
}

/// The bytes of a text.
#[allow(dead_code)]
unsafe fn text<'a>(p: *const CodeValue) -> Option<&'a [u8]> {
    // Private helper: callers keep the borrow inside this dispatch.
    if (*p).tag != 1 {
        return None;
    }
    let bytes = pointer::<core::ffi::c_char>(p);
    if bytes.is_null() {
        return Some(b"");
    }
    Some(CStr::from_ptr(bytes).to_bytes())
}

/// The number in `p`, when it is one.
#[allow(dead_code)]
unsafe fn number_of(p: *const CodeValue) -> Option<f64> {
    if (*p).tag != 0 {
        return None;
    }
    Some(f64::from_bits((*p).payload))
}

/// The values of a list, one by one.
#[allow(dead_code)]
unsafe fn items<'a>(p: *const CodeValue) -> Option<impl Iterator<Item = *const CodeValue> + 'a> {
    if (*p).tag != 4 {
        return None;
    }
    let head = pointer::<ListHead>(p);
    let len = if head.is_null() { 0 } else { (*head).len as usize };
    Some((0..len).map(move |i| (head.add(1) as *const u8).add(i * 16) as *const CodeValue))
}
