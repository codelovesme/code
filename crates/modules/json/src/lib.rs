// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! The `json` native module — JSON text in and out, for the Code programming
//! language, written in Rust on [`code-native`].
//!
//! The language already renders any value as compact JSON through string
//! interpolation (`"$value"`), so this module is the two things interpolation
//! cannot do: **parse** a JSON string back into a value, and **pretty-print**
//! one. Handlers:
//!
//! - `Parse { text }` → `ParseResult { value }` — the parsed value. Invalid
//!   JSON, or a missing/non-string `text`, comes back as an `Exception`.
//! - `Stringify { value, pretty? }` → `StringifyResult { value }` — JSON
//!   text. `pretty = true` indents with two spaces; the default is compact
//!   and byte-for-byte what `"$value"` produces.
//!
//! ## `_class` is dropped
//!
//! Every particle and handler result carries a `_class` field the language
//! injects. `Stringify` drops it — from the top-level object and from nested
//! ones — so `Stringify { value = received }` gives the data the program is
//! actually carrying, not the plumbing. No other `_`-prefixed key is
//! touched: `_id` from a database row survives.
//!
//! ## Numbers
//!
//! The value model is JSON's, so there is one number type (`f64`). A whole
//! one is written without a fractional part (`1`, not `1.0`) — the same rule
//! interpolation follows — and `Parse` maps both `1` and `1.0` to the same
//! value. A whole number a Number would turn into another one is refused, or
//! read as a String (`wide_as_text`). There is no bignum and no NaN/Infinity: JSON has no way to spell
//! them, and neither does this language.
//!
//! ## One reader, one writer
//!
//! Both handlers are the runtime's (`code_json_parse`, `code_json_text`), so
//! the module is one dispatch over `code-native` that answers the same on a
//! machine and, built `no_std` for wasm32, inside a page — there is no
//! JavaScript half, and a page can read back what `storage` kept for it
//! without asking anyone.
//!
//! ```bash
//! cargo rustc --target wasm32-unknown-unknown --release --crate-type staticlib
//! ```
//!

#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

mod handlers {
    use alloc::format;
    use alloc::string::String;
    use code_native::*;

    /// The ABI version this module speaks. Must equal `CODE_ABI_VERSION` or the
    /// host refuses to load us.
    #[cfg_attr(not(target_arch = "wasm32"), export_name = "code_module_abi_version")]
    #[cfg_attr(target_arch = "wasm32", export_name = "json_code_module_abi_version")]
    pub extern "C" fn code_module_abi_version() -> u32 {
        CODE_ABI_VERSION
    }

    /// This module keeps no state, so every link of it may share one instance
    /// (`code_abi.h` item 12, ticket 177).
    #[cfg(not(target_arch = "wasm32"))]
    #[no_mangle]
    pub extern "C" fn code_module_stateless() -> core::ffi::c_int {
        1
    }

    /// The single dispatch point: read `_class`, route to a handler. An
    /// unhandled class is null; a handler that cannot do the work returns an
    /// `Exception`. Neither ends the program.
    ///
    /// # Safety
    ///
    /// Both pointers must be valid for reads/writes for the duration of the
    /// call and laid out per `code_abi.h` — the host guarantees this.
    #[cfg_attr(not(target_arch = "wasm32"), export_name = "code_module_dispatch")]
    #[cfg_attr(target_arch = "wasm32", export_name = "json_code_module_dispatch")]
    pub unsafe extern "C" fn code_module_dispatch(out: *mut CodeValue, particle: *const CodeValue) {
        let particle = &*particle;
        guarded(&mut *out, "json", |out| {
            let outcome = match read_field_str(particle, "_class").unwrap_or("") {
                "Parse" => parse(out, particle),
                "Stringify" => {
                    stringify(out, particle);
                    Ok(())
                }
                _ => {
                    null(out);
                    Ok(())
                }
            };
            if let Err(message) = outcome {
                exception(out, "json", &message);
            }
        })
    }

    /// `Parse { text, wide_as_text? }` → `ParseResult { value }`.
    fn parse(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
        let text = find_field(particle, "text")
            .and_then(read_str)
            .ok_or("Parse requires a string 'text'")?;
        let mut value = CodeValue::zeroed();
        let wide_as_text = read_field_bool(particle, "wide_as_text").unwrap_or(false);
        json_parse_whole(&mut value, text, wide_as_text).map_err(|refusal| match refusal {
            JsonRefusal::Malformed(at) => format!("invalid JSON at byte {at}"),
            JsonRefusal::Wide(at) => {
                // `get`, not `[]`: a slice that can panic brings its own
                // message's machinery into every page.
                let rest = text.get(at..).unwrap_or_default();
                let digits = |b: &u8| *b == b'-' || b.is_ascii_digit();
                let end = rest.bytes().take_while(digits).count();
                let number = rest.get(..end).unwrap_or_default();
                format!(
                    "a Number cannot hold {number} (byte {at}); `wide_as_text = true` reads it \
                     as a String"
                )
            }
        })?;
        make_result(out, c"ParseResult", |slot| copy(slot, &value));
        release(&mut value);
        Ok(())
    }

    /// `Stringify { value, pretty? }` → `StringifyResult { value }`.
    /// `Stringify { }` stringifies null — there is no value this cannot
    /// render, so there is nothing to reject.
    fn stringify(out: &mut CodeValue, particle: &CodeValue) {
        let mut absent = CodeValue::zeroed();
        null(&mut absent);
        let value = find_field(particle, "value").unwrap_or(&absent);
        let pretty = read_field_bool(particle, "pretty").unwrap_or(false);
        let mut text = CodeValue::zeroed();
        json_text(&mut text, value, pretty, true);
        make_result(out, c"StringifyResult", |slot| copy(slot, &text));
        release(&mut text);
    }
}
