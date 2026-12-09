// Included only by arrays/strings, after browser_local.rs. These pure
// handlers need no page service. Keep all other handlers on the ordinary
// browser_half dispatch path.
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

#[inline(always)]
unsafe fn is_length(p: *const CodeValue) -> bool {
    let Some(class) = field(p, "_class") else {
        return false;
    };
    (*class).tag == 1 && c_string_eq(pointer::<u8>(class), b"Length")
}

unsafe fn try_length(
    name: &str,
    out: *mut CodeValue,
    p: *const CodeValue,
    tag: i32,
    error: &[u8],
) -> bool {
    if !may_answer_here(name) {
        return false;
    }
    let value = field(p, "value").filter(|v| (**v).tag == tag);
    let Some(value) = value else {
        null(out);
        code_json_read(error.as_ptr(), error.len() as i64, out);
        return true;
    };
    let count = if tag == 4 {
        let head = pointer::<ListHead>(value);
        if head.is_null() {
            0
        } else {
            (*head).len as usize
        }
    } else {
        text(value)
            .unwrap()
            .iter()
            .filter(|b| (**b & 0xc0) != 0x80)
            .count()
    };
    let mut slots = [
        CodeValue {
            tag: 3,
            heap: 0,
            payload: 0,
        },
        CodeValue {
            tag: 3,
            heap: 0,
            payload: 0,
        },
    ];
    code_str(&mut slots[0], c"LengthResult".as_ptr().cast());
    code_number(&mut slots[1], count as f64);
    let keys = [
        c"_class".as_ptr().cast::<u8>(),
        c"value".as_ptr().cast::<u8>(),
    ];
    code_object(out, keys.as_ptr(), slots.as_mut_ptr(), 2);
    code_release(&mut slots[0]);
    code_release(&mut slots[1]);
    true
}

macro_rules! browser_length_half {
    ($name:literal, $tag:literal, $error:literal, $abi:ident, $dispatch:ident) => {
        #[no_mangle]
        pub extern "C" fn $abi() -> u32 {
            2
        }
        /// # Safety
        /// Pointers are initialized ABI 2 values valid during dispatch.
        #[no_mangle]
        pub unsafe extern "C" fn $dispatch(out: *mut CodeValue, particle: *const CodeValue) {
            if !is_length(particle) || !try_length($name, out, particle, $tag, $error) {
                ask_the_page($name, out, particle);
            }
        }
    };
}
