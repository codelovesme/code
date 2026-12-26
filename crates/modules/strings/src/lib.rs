//! The `strings` native module — text operations for the Code programming
//! language, written in Rust on [`code-native`].
//!
//! First first-party module to take the Rust path: `console` stays C
//! because it is the canonical reference implementation (zero framework
//! between a reader and the ABI), while everything whose substance is logic
//! rather than syscalls goes through the crate. That split keeps both paths
//! exercised in production — if the ABI ever drifts, a C module and Rust
//! modules fail differently, which is exactly the diagnostic you want.
//!
//! Handlers (each takes `{ value = … }`, returns `<Name>Result`):
//!
//! - `Shout`   — uppercase ASCII letters, append `!` (parity with
//!   `test_math`'s original `Shout`; the split proposal moved it here)
//! - `Echo`    — unchanged passthrough, including nested Array/Object
//! - `Split`   — array of substrings on a nonempty text separator
//! - `Join`    — one string from an array of strings on a text
//!   separator
//! - `Trim`    — leading/trailing whitespace removed
//! - `Upper`   — ASCII uppercased
//! - `Lower`   — ASCII lowercased
//! - `Length`  — Unicode scalar count
//! - `Characters` — the text's characters, in order
//! - `Contains` / `StartsWith` / `EndsWith` / `IndexOf` — literal search, optional ASCII folding
//! - `Replace` — literal non-overlapping replacement
//! - `Slice` — scalar-indexed, clamped range
//! - `Compare` — which of two texts comes first
//! - `Pad` — bounded scalar-width padding
//! - `EncodeUri` / `DecodeUri` — text as one part of an address, and back
//!
//! See README.md for fields, defaults and exact separator/index contracts.
//!
//! Case conversion is ASCII-only, like `test_math`'s `Shout`: the language
//! has no Unicode story yet, and pretending otherwise would be worse than
//! being explicit about the range. Whitespace is the ASCII set
//! (space/tab/newline/carriage-return/form-feed/vertical-tab).
//!
//! `code_release` needs no code here — `code-native` links the vendored
//! `runtime.c` into the cdylib and re-exports it (see that crate's docs for
//! why the rename-and-re-export dance exists at all).

#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

/// One module for both places: the same handlers answer on a machine and,
/// built for wasm32, inside a page's program — there is no JavaScript half.
/// A page build exports under the `strings_` prefix a linked `.a` is found by.
mod handlers {
    use alloc::borrow::{Cow, ToOwned};
    use alloc::format;
    use alloc::string::String;
    use alloc::vec::Vec;
    use code_native::*;

    /// The ABI version this module speaks. Must equal `CODE_ABI_VERSION` or the
    /// host refuses to load us.
    #[cfg_attr(not(target_arch = "wasm32"), export_name = "code_module_abi_version")]
    #[cfg_attr(
        target_arch = "wasm32",
        export_name = "strings_code_module_abi_version"
    )]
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

    /// # Safety
    /// The view and callbacks are immutable and valid only during this call.
    #[cfg(not(target_arch = "wasm32"))]
    #[no_mangle]
    pub unsafe extern "C" fn code_module_dispatch_borrowed_v1(
        out: *mut CodeValue,
        api: *const borrowed::CodeBorrowedApi,
        particle: *const core::ffi::c_void,
    ) -> core::ffi::c_int {
        let Some(p) = borrowed::BorrowedValue::from_raw(api, particle) else {
            return 0;
        };
        if p.field("_class").and_then(|v| v.text()) != Some("Length") {
            return 0;
        }
        guarded(&mut *out, "strings", |out| {
            match p.field("value").and_then(|v| v.text()) {
                Some(value) => make_result(out, c"LengthResult", |slot| {
                    number(slot, value.chars().count() as f64)
                }),
                None => exception(out, "strings", "Length requires a string 'value'"),
            }
        });
        1
    }

    /// The single dispatch point: read the particle's `_class`, route to the
    /// matching handler. A class this module does not handle is null; a handler
    /// that cannot do the work returns an `Exception`. Neither ends the program
    /// — see `docs/todo/errors-as-particles.md`.
    ///
    /// # Safety
    ///
    /// Both pointers must be valid for reads/writes respectively for the
    /// duration of the call, and refer to values laid out per `code_abi.h` —
    /// the host guarantees this on every dispatch (see `native.rs`).
    #[cfg_attr(not(target_arch = "wasm32"), export_name = "code_module_dispatch")]
    #[cfg_attr(target_arch = "wasm32", export_name = "strings_code_module_dispatch")]
    pub unsafe extern "C" fn code_module_dispatch(out: *mut CodeValue, particle: *const CodeValue) {
        let particle = &*particle;
        // `guarded` so a panic anywhere below becomes an `Exception` rather than
        // taking the host down; the `Err` arm turns a handler's own refusal into
        // the same shape, so both kinds of failure reach the caller as a value.
        guarded(&mut *out, "strings", |out| {
            let class = read_field_str(particle, "_class").unwrap_or("");
            let outcome = match class {
                "Shout" => shout(out, particle),
                "Echo" => echo(out, particle),
                "Split" => split(out, particle),
                "Join" => join(out, particle),
                "Trim" => trim(out, particle),
                "Upper" => case(out, particle, true),
                "Lower" => case(out, particle, false),
                "Length" => length(out, particle),
                "Characters" => characters(out, particle),
                "Contains" | "StartsWith" | "EndsWith" | "IndexOf" => search(out, particle, class),
                "Compare" => compare(out, particle),
                "Replace" => replace(out, particle),
                "Slice" => slice(out, particle),
                "Pad" => pad(out, particle),
                "EncodeUri" => encode_uri(out, particle),
                "DecodeUri" => decode_uri(out, particle),
                // A class this module does not handle answers null — whether to
                // act on a particle is the recipient's business.
                _ => {
                    null(out);
                    Ok(())
                }
            };
            if let Err(message) = outcome {
                exception(out, "strings", &message);
            }
        })
    }

    // ---------------------------------------------------------------------------
    // Shared operand extraction — every handler wants `value` off the particle,
    // typed per-handler. Mirrors `test_math`'s per-field checks: a missing field
    // and a wrong-typed field are different mistakes, and the errors say which.
    // ---------------------------------------------------------------------------

    /// A field the particle does not carry is null — the same answer `.field`
    /// gives — so there is no separate "you didn't supply it" case. Emitting a
    /// particle is not a form to be validated before the handler may run
    /// (owner's rule, 2026-08-28); `net` was rewritten around this in phase 2 and
    /// this is the rest of the modules catching up.
    fn require_string<'a>(particle: &'a CodeValue, class: &str) -> Result<&'a str, String> {
        find_field(particle, "value")
            .and_then(read_str)
            .ok_or_else(|| format!("{class} requires a string 'value'"))
    }

    fn string_field<'a>(
        particle: &'a CodeValue,
        class: &str,
        field: &str,
    ) -> Result<&'a str, String> {
        find_field(particle, field)
            .and_then(read_str)
            .ok_or_else(|| format!("{class} requires a string '{field}' field"))
    }

    fn require_separator<'a>(particle: &'a CodeValue, class: &str) -> Result<&'a str, String> {
        let sep = string_field(particle, class, "separator")?;
        if class == "Split" && sep.is_empty() {
            return Err("Split requires a non-empty 'separator' field".into());
        }
        Ok(sep)
    }

    // ---------------------------------------------------------------------------
    // Handlers
    // ---------------------------------------------------------------------------

    /// Uppercase ASCII letters and append `!`. Byte-for-byte parity with
    /// `test_math`'s original `Shout` (which this module inherits in the split
    /// proposal): non-letter bytes pass through untouched, so `"whisper"` →
    /// `"WHISPER!"` but `"café"` → `"CAFé!"` (only the ASCII range moves).
    fn shout(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
        let s = require_string(particle, "Shout")?;
        let shouted: String = s
            .chars()
            .map(|c| c.to_ascii_uppercase())
            .collect::<String>()
            + "!";
        make_result(out, c"ShoutResult", |slot| owned_str(slot, &shouted));
        Ok(())
    }

    /// Unchanged passthrough, including nested Array/Object — exercises a
    /// handler that shares structure with its input rather than building
    /// something fresh, which every other handler here does. Parity with
    /// `test_math`'s `Echo`.
    fn echo(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
        // `Echo { }` echoes null: there is no value this handler cannot pass
        // through, so it has nothing to validate.
        make_result(out, c"EchoResult", |slot| {
            match find_field(particle, "value") {
                Some(value) => copy(slot, value),
                None => null(slot),
            }
        });
        Ok(())
    }

    /// Split a string on a nonempty text separator. Empty segments survive
    /// (`"a,,b"` → `["a", "", "b"]`) and a leading/trailing separator yields an
    /// empty first/last segment — the least-surprising semantics, and what
    /// `split` means in every language this user has come from.
    fn split(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
        let s = require_string(particle, "Split")?;
        let sep = require_separator(particle, "Split")?;
        let parts: Vec<&str> = s.split(sep).collect();
        let mut buf = SlotBuffer::new(parts.len());
        for (i, part) in parts.iter().enumerate() {
            owned_str(buf.slot_mut(i as i64), part);
        }
        make_result(out, c"SplitResult", |slot| {
            array(slot, &mut buf);
            buf.release_all();
        });
        Ok(())
    }

    /// Join an array of strings with a literal separator (which may be empty). Non-string
    /// elements are refused — coercing numbers into strings here would invent a
    /// number-formatting policy the language hasn't decided (that belongs to a
    /// future formatting story, not to `Join`).
    fn join(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
        let items = find_field(particle, "value")
            .filter(|v| v.tag == CodeTag::Array)
            .ok_or("Join requires an array 'value'")?;
        let sep = require_separator(particle, "Join")?;
        let parts = array_elems(items)
            .map(read_str)
            .collect::<Option<Vec<_>>>()
            .ok_or("Join requires an array of strings")?;
        let mut joined = String::new();
        for (i, part) in parts.iter().enumerate() {
            if i > 0 {
                joined.push_str(sep);
            }
            joined.push_str(part);
        }
        make_result(out, c"JoinResult", |slot| owned_str(slot, &joined));
        Ok(())
    }

    /// Remove leading and trailing whitespace — Unicode's, so a no-break
    /// space (U+00A0) and the ideographic space go too. Interior whitespace
    /// is untouched — `Trim` trims, it does not collapse.
    fn trim(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
        let s = require_string(particle, "Trim")?;
        let trimmed = s.trim();
        make_result(out, c"TrimResult", |slot| owned_str(slot, trimmed));
        Ok(())
    }

    /// Unicode case conversion shared by `Upper` and `Lower`: `café` → `CAFÉ`,
    /// `αβγ` → `ΑΒΓ`, `Straße` → `STRASSE`. Not language-aware — `I` lowers
    /// to `i` everywhere, Turkish included.
    fn case(out: &mut CodeValue, particle: &CodeValue, upper: bool) -> Result<(), String> {
        let class = if upper { "Upper" } else { "Lower" };
        let s = require_string(particle, class)?;
        let converted: String = if upper {
            s.to_uppercase()
        } else {
            s.to_lowercase()
        };
        make_result(
            out,
            if upper {
                c"UpperResult"
            } else {
                c"LowerResult"
            },
            |slot| owned_str(slot, &converted),
        );
        Ok(())
    }

    /// The characters JavaScript's `encodeURIComponent` leaves alone; every
    /// other one becomes `%XX` for each byte of its UTF-8.
    fn encode_uri(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
        let value = require_string(particle, "EncodeUri")?;
        let mut encoded = String::with_capacity(value.len());
        for byte in value.bytes() {
            if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
                encoded.push(byte as char);
            } else {
                encoded.push('%');
                for digit in [byte >> 4, byte & 15] {
                    encoded.push(b"0123456789ABCDEF"[digit as usize] as char);
                }
            }
        }
        make_result(out, c"EncodeUriResult", |slot| owned_str(slot, &encoded));
        Ok(())
    }

    /// The other way. `+` stays a plus: it means a space only in a form's
    /// query, which is not what `EncodeUri` writes.
    fn decode_uri(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
        let value = require_string(particle, "DecodeUri")?;
        let refused = || String::from("DecodeUri requires '%' to start two hex digits of UTF-8");
        let mut bytes = Vec::with_capacity(value.len());
        let mut rest = value.bytes();
        while let Some(byte) = rest.next() {
            if byte != b'%' {
                bytes.push(byte);
                continue;
            }
            let mut digit = || {
                rest.next()
                    .and_then(|b| (b as char).to_digit(16))
                    .ok_or_else(refused)
            };
            bytes.push((digit()? * 16 + digit()?) as u8);
        }
        let decoded = String::from_utf8(bytes).map_err(|_| refused())?;
        make_result(out, c"DecodeUriResult", |slot| owned_str(slot, &decoded));
        Ok(())
    }

    fn search(out: &mut CodeValue, particle: &CodeValue, class: &str) -> Result<(), String> {
        let value = require_string(particle, class)?;
        let needle = string_field(particle, class, "search")?;
        let (value, needle) = if ignores_case(particle, class)? {
            (Cow::Owned(fold(value)), Cow::Owned(fold(needle)))
        } else {
            (Cow::Borrowed(value), Cow::Borrowed(needle))
        };
        match class {
            "Contains" => make_result(out, c"ContainsResult", |slot| {
                boolean(slot, value.contains(needle.as_ref()))
            }),
            "StartsWith" => make_result(out, c"StartsWithResult", |slot| {
                boolean(slot, value.starts_with(needle.as_ref()))
            }),
            "EndsWith" => make_result(out, c"EndsWithResult", |slot| {
                boolean(slot, value.ends_with(needle.as_ref()))
            }),
            _ => {
                let index = value
                    .find(needle.as_ref())
                    .map(|i| value[..i].chars().count() as f64)
                    .unwrap_or(-1.0);
                make_result(out, c"IndexOfResult", |slot| number(slot, index));
            }
        }
        Ok(())
    }

    /// Which of two texts comes first, by Unicode scalar: the order `Sort` of
    /// `arrays` puts texts in.
    fn compare(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
        let value = require_string(particle, "Compare")?;
        let other = string_field(particle, "Compare", "other")?;
        let order = if ignores_case(particle, "Compare")? {
            fold(value).cmp(&fold(other))
        } else {
            value.cmp(other)
        };
        make_result(out, c"CompareResult", |slot| {
            number(slot, f64::from(order as i8))
        });
        Ok(())
    }

    fn ignores_case(particle: &CodeValue, class: &str) -> Result<bool, String> {
        match find_field(particle, "ignore_case") {
            None => Ok(false),
            Some(v) => read_bool(v)
                .ok_or_else(|| format!("{class} requires a boolean 'ignore_case' field")),
        }
    }

    /// One character for one character, each to its lower case (the first
    /// of it, where lowering makes more than one: `İ` → `i`). Character for
    /// character, so a position found in the folded text is the same
    /// position in the text as given — which `IndexOf` answers in.
    fn fold(text: &str) -> String {
        text.chars()
            .map(|c| c.to_lowercase().next().unwrap_or(c))
            .collect()
    }

    fn replace(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
        let value = require_string(particle, "Replace")?;
        let needle = string_field(particle, "Replace", "search")?;
        let replacement = string_field(particle, "Replace", "replacement")?;
        if needle.is_empty() {
            return Err("Replace requires a non-empty 'search' field".into());
        }
        let result = value.replace(needle, replacement);
        make_result(out, c"ReplaceResult", |slot| owned_str(slot, &result));
        Ok(())
    }

    fn integer_field(
        particle: &CodeValue,
        class: &str,
        field: &str,
        default: Option<i64>,
    ) -> Result<i64, String> {
        match find_field(particle, field) {
            None if default.is_some() => Ok(default.unwrap()),
            value => value
                .and_then(read_safe_integer)
                .ok_or_else(|| format!("{class} requires a safe integer '{field}' field")),
        }
    }

    fn slice(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
        let value = require_string(particle, "Slice")?;
        let len = value.chars().count() as i64;
        let start = integer_field(particle, "Slice", "start", Some(0))?;
        let end = integer_field(particle, "Slice", "end", Some(len))?;
        let bound = |n: i64| if n < 0 { (len + n).max(0) } else { n.min(len) };
        let (start, end) = (bound(start), bound(end));
        let result: String = value
            .chars()
            .skip(start as usize)
            .take((end - start).max(0) as usize)
            .collect();
        make_result(out, c"SliceResult", |slot| owned_str(slot, &result));
        Ok(())
    }

    fn pad(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
        let value = require_string(particle, "Pad")?;
        let width = integer_field(particle, "Pad", "width", None)?;
        if !(0..=1_000_000).contains(&width) {
            return Err("Pad requires 'width' between 0 and 1000000".into());
        }
        let fill = match find_field(particle, "fill") {
            None => " ",
            Some(_) => string_field(particle, "Pad", "fill")?,
        };
        if fill.is_empty() {
            return Err("Pad requires a non-empty 'fill' field".into());
        }
        let side = match find_field(particle, "side") {
            None => "left",
            Some(_) => string_field(particle, "Pad", "side")?,
        };
        if side != "left" && side != "right" {
            return Err("Pad requires 'side' to be left or right".into());
        }
        let needed = (width as usize).saturating_sub(value.chars().count());
        let padding: String = fill.chars().cycle().take(needed).collect();
        let result = if side == "left" {
            padding + value
        } else {
            value.to_owned() + &padding
        };
        make_result(out, c"PadResult", |slot| owned_str(slot, &result));
        Ok(())
    }

    /// Every character as a text of its own — the way to walk a long text:
    /// one pass here, where `text[i]` in a loop finds its place from the
    /// start each time.
    fn characters(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
        let text = require_string(particle, "Characters")?;
        let mut buf = SlotBuffer::new(text.chars().count());
        let mut spelled = [0u8; 4];
        for (i, c) in text.chars().enumerate() {
            owned_str(buf.slot_mut(i as i64), c.encode_utf8(&mut spelled));
        }
        make_result(out, c"CharactersResult", |slot| {
            array(slot, &mut buf);
            buf.release_all();
        });
        Ok(())
    }

    fn length(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
        let text = require_string(particle, "Length")?;
        make_result(out, c"LengthResult", |slot| {
            number(slot, text.chars().count() as f64)
        });
        Ok(())
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn native_integer_validation_and_maximum_padding() {
            for (class, field) in [(c"Pad", c"width"), (c"Slice", c"start"), (c"Slice", c"end")] {
                for n in [
                    f64::NAN,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    0.5,
                    9_007_199_254_740_992.0,
                ] {
                    let mut fields = SlotBuffer::new(3);
                    borrowed_str(fields.slot_mut(0), class);
                    borrowed_str(fields.slot_mut(1), c"x");
                    number(fields.slot_mut(2), n);
                    let mut particle = CodeValue::zeroed();
                    object(&mut particle, &[c"_class", c"value", field], &mut fields);
                    fields.release_all();
                    let mut answer = CodeValue::zeroed();
                    // SAFETY: initialized, owned ABI values.
                    unsafe {
                        code_module_dispatch(&mut answer, &particle);
                    }
                    assert_eq!(read_field_str(&answer, "_class"), Some("Exception"));
                    assert_eq!(read_field_str(&answer, "source"), Some("strings"));
                    assert_eq!(
                        read_field_str(&answer, "message"),
                        Some(
                            format!(
                                "{} requires a safe integer '{}' field",
                                class.to_str().unwrap(),
                                field.to_str().unwrap()
                            )
                            .as_str()
                        )
                    );
                    release(&mut answer);
                    release(&mut particle);
                }
            }
            let mut fields = SlotBuffer::new(4);
            borrowed_str(fields.slot_mut(0), c"Pad");
            borrowed_str(fields.slot_mut(1), c"😀");
            number(fields.slot_mut(2), 1_000_000.0);
            borrowed_str(fields.slot_mut(3), c"é😀");
            let mut particle = CodeValue::zeroed();
            object(
                &mut particle,
                &[c"_class", c"value", c"width", c"fill"],
                &mut fields,
            );
            fields.release_all();
            let mut answer = CodeValue::zeroed();
            // SAFETY: initialized, owned ABI values.
            unsafe {
                code_module_dispatch(&mut answer, &particle);
            }
            let value = read_field_str(&answer, "value").unwrap();
            assert_eq!(value.chars().count(), 1_000_000);
            assert!(value.ends_with('😀'));
            release(&mut answer);
            release(&mut particle);
        }
    }
}
