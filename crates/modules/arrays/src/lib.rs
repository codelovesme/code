// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! Stateless array utilities; README.md defines fields, equality and ordering.
#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

/// One module for both places: the same handlers answer on a machine and,
/// built for wasm32, inside a page's program — there is no JavaScript half.
/// A page build exports under the `arrays_` prefix a linked `.a` is found by.
mod handlers {
    use alloc::collections::BTreeMap;
    use alloc::format;
    use alloc::string::String;
    use alloc::vec::Vec;
    use code_native::*;
    use core::{cmp::Ordering, ffi::CStr};

    /// A number equal values share (`values_equal`'s equality): an object's
    /// does not depend on its fields' order, and `-0` has `0`'s. Unequal
    /// values may share one too. Looks `DEEP` levels in, no further, so a
    /// deeply nested value cannot run the stack out.
    fn fingerprint(v: &CodeValue, depth: u32) -> u64 {
        const DEEP: u32 = 4;
        // FNV-1a, with a final mix so that sums of these stay spread out.
        fn mix(seed: u64, bytes: &[u8]) -> u64 {
            let mut h = 0xcbf2_9ce4_8422_2325u64 ^ seed;
            for b in bytes {
                h = (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
            }
            h ^= h >> 32;
            h = h.wrapping_mul(0xd6e8_feb8_6659_fd93);
            h ^ (h >> 32)
        }
        match v.tag {
            CodeTag::Number => {
                let n = read_number(v).unwrap_or(0.0);
                let n = if n == 0.0 { 0.0 } else { n };
                mix(1, &n.to_bits().to_le_bytes())
            }
            CodeTag::Str => mix(2, read_str(v).unwrap_or("").as_bytes()),
            CodeTag::Bool => mix(3, &[u8::from(read_bool(v).unwrap_or(false))]),
            CodeTag::Array => {
                let mut h = mix(4, &v.len().to_le_bytes());
                if depth < DEEP {
                    for item in array_elems(v) {
                        h = mix(h, &fingerprint(item, depth + 1).to_le_bytes());
                    }
                }
                h
            }
            CodeTag::Object => {
                let mut h = mix(5, &v.len().to_le_bytes());
                if depth < DEEP {
                    for (key, field) in object_entries(v) {
                        let named = mix(fingerprint(field, depth + 1), key.as_bytes());
                        h = h.wrapping_add(named);
                    }
                }
                h
            }
            _ => 0,
        }
    }

    #[cfg_attr(not(target_arch = "wasm32"), export_name = "code_module_abi_version")]
    #[cfg_attr(target_arch = "wasm32", export_name = "arrays_code_module_abi_version")]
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
        guarded(&mut *out, "arrays", |out| {
            match p
                .field("value")
                .map(|v| v.info())
                .filter(|v| v.tag == CodeTag::Array as i32)
            {
                Some(value) => make_result(out, c"LengthResult", |slot| {
                    number(slot, value.length as f64)
                }),
                None => exception(out, "arrays", "Length requires an array 'value'"),
            }
        });
        1
    }

    /// # Safety
    /// The host supplies valid initialized ABI values for the duration of dispatch.
    #[cfg_attr(not(target_arch = "wasm32"), export_name = "code_module_dispatch")]
    #[cfg_attr(target_arch = "wasm32", export_name = "arrays_code_module_dispatch")]
    pub unsafe extern "C" fn code_module_dispatch(out: *mut CodeValue, particle: *const CodeValue) {
        guarded(&mut *out, "arrays", |out| {
            if let Err(message) = dispatch(out, &*particle) {
                exception(out, "arrays", &message);
            }
        });
    }

    fn array_result(out: &mut CodeValue, class: &'static CStr, items: &[&CodeValue]) {
        let mut slots = SlotBuffer::new(items.len());
        for (i, item) in items.iter().enumerate() {
            copy(slots.slot_mut(i as i64), item);
        }
        make_result(out, class, |slot| {
            array(slot, &mut slots);
            slots.release_all();
        });
    }

    fn bound(p: &CodeValue, field: &str, default: i64, len: i64) -> Result<usize, String> {
        let n = match find_field(p, field) {
            None => default,
            Some(v) => read_safe_integer(v)
                .ok_or_else(|| format!("Slice requires a safe integer '{field}' field"))?,
        };
        Ok(if n < 0 { (len + n).max(0) } else { n.min(len) } as usize)
    }

    fn dispatch(out: &mut CodeValue, p: &CodeValue) -> Result<(), String> {
        let name = read_field_str(p, "_class").unwrap_or("");
        if ![
            "Length", "Contains", "IndexOf", "Reverse", "Slice", "Unique", "Sort", "Sum", "Min",
            "Max", "Range",
        ]
        .contains(&name)
        {
            null(out);
            return Ok(());
        }
        if name == "Range" {
            return range(out, p);
        }
        let value = find_field(p, "value")
            .filter(|v| v.tag == CodeTag::Array)
            .ok_or_else(|| format!("{name} requires an array 'value'"))?;
        if name == "Length" {
            make_result(out, c"LengthResult", |slot| {
                number(slot, value.len() as f64)
            });
            return Ok(());
        }
        let mut items: Vec<&CodeValue> = array_elems(value).collect();
        match name {
            "Contains" | "IndexOf" => {
                // Missing fields read as null, just like Code field access and Echo.
                let mut absent = CodeValue::zeroed();
                null(&mut absent);
                let item = find_field(p, "item").unwrap_or(&absent);
                let found = items.iter().position(|v| values_equal(v, item));
                if name == "Contains" {
                    make_result(out, c"ContainsResult", |slot| {
                        boolean(slot, found.is_some())
                    });
                } else {
                    make_result(out, c"IndexOfResult", |slot| {
                        number(slot, found.map(|i| i as f64).unwrap_or(-1.0))
                    });
                }
            }
            "Reverse" => {
                items.reverse();
                array_result(out, c"ReverseResult", &items);
            }
            "Slice" => {
                let start = bound(p, "start", 0, items.len() as i64)?;
                let end = bound(p, "end", items.len() as i64, items.len() as i64)?;
                array_result(out, c"SliceResult", &items[start..end.max(start)]);
            }
            "Unique" => {
                // Only values with the same fingerprint can be equal, so each
                // is compared with those alone; `values_equal` still decides.
                let mut unique: Vec<&CodeValue> = Vec::new();
                let mut alike: BTreeMap<u64, Vec<&CodeValue>> = BTreeMap::new();
                for item in items {
                    let seen = alike.entry(fingerprint(item, 0)).or_default();
                    if !seen.iter().any(|v| values_equal(v, item)) {
                        seen.push(item);
                        unique.push(item);
                    }
                }
                array_result(out, c"UniqueResult", &unique);
            }
            "Sort" => sort(out, p, items)?,
            _ => {
                let mut answer: Option<f64> = if name == "Sum" { Some(0.0) } else { None };
                for item in items {
                    let n = read_number(item)
                        .filter(|n| n.is_finite())
                        .ok_or_else(|| format!("{name} requires an array of finite numbers"))?;
                    answer = Some(match (name, answer) {
                        ("Sum", Some(a)) => a + n,
                        ("Min", Some(a)) => a.min(n),
                        ("Max", Some(a)) => a.max(n),
                        _ => n,
                    });
                }
                if answer.is_some_and(|n| !n.is_finite()) {
                    return Err(format!("{name} result must be finite"));
                }
                let class = match name {
                    "Sum" => c"SumResult",
                    "Min" => c"MinResult",
                    _ => c"MaxResult",
                };
                make_result(out, class, |slot| match answer {
                    Some(n) => number(slot, if n == 0.0 { 0.0 } else { n }),
                    None => null(slot),
                });
            }
        }
        Ok(())
    }

    /// The longest list `Range` makes: 16 MB of it.
    const LONGEST_RANGE: u64 = 1_000_000;

    /// The numbers a counting loop walks: `from`, and on by `step`, for as
    /// long as they are before `until`.
    fn range(out: &mut CodeValue, p: &CodeValue) -> Result<(), String> {
        let whole = |field: &str, default: Option<i64>| match (find_field(p, field), default) {
            (None, Some(n)) => Ok(n),
            (value, _) => value
                .and_then(read_safe_integer)
                .ok_or_else(|| format!("Range requires a whole number '{field}' field")),
        };
        let (from, until) = (whole("from", Some(0))?, whole("until", None)?);
        let step = whole("step", Some(1))?;
        if step == 0 {
            return Err(
                "Range requires a 'step' that is not 0 — it would never reach 'until'".into(),
            );
        }
        // Both ends are within 2^53, so neither this nor an element overflows.
        let far = if step > 0 { until - from } else { from - until };
        let count = (far.max(0) as u64).div_ceil(step.unsigned_abs());
        if count > LONGEST_RANGE {
            return Err(format!(
                "Range makes at most {LONGEST_RANGE} numbers, and this is {count} — count that \
                 far with a loop and a variable"
            ));
        }
        let mut slots = SlotBuffer::new(count as usize);
        for i in 0..count as i64 {
            number(slots.slot_mut(i), (from + i * step) as f64);
        }
        make_result(out, c"RangeResult", |slot| {
            array(slot, &mut slots);
            slots.release_all();
        });
        Ok(())
    }

    fn sort(out: &mut CodeValue, p: &CodeValue, items: Vec<&CodeValue>) -> Result<(), String> {
        let by = match find_field(p, "by") {
            None => None,
            Some(v) => Some(read_str(v).ok_or("Sort requires a string 'by' field")?),
        };
        let descending = match find_field(p, "descending") {
            None => false,
            Some(v) => read_bool(v).ok_or("Sort requires a boolean 'descending' field")?,
        };
        let mut keyed = Vec::with_capacity(items.len());
        let mut kind = None;
        for item in items {
            let key = match by {
                None => item,
                Some(field) => find_field(item, field)
                    .ok_or("Sort requires object items with the 'by' field")?,
            };
            if !(key.tag == CodeTag::Str || read_number(key).is_some_and(f64::is_finite)) {
                return Err("Sort requires finite number or string keys".into());
            }
            if kind.is_some_and(|tag| tag != key.tag) {
                return Err("Sort requires keys of one type".into());
            }
            kind = Some(key.tag);
            keyed.push((item, key));
        }
        // Validation precedes sorting so the comparator is total. sort_by is
        // stable; reverse only comparison, preserving equal-key input order.
        keyed.sort_by(|(_, a), (_, b)| {
            let order = match (read_number(a), read_number(b)) {
                (Some(a), Some(b)) => a.partial_cmp(&b).unwrap_or(Ordering::Equal),
                _ => read_str(a).unwrap().cmp(read_str(b).unwrap()),
            };
            if descending {
                order.reverse()
            } else {
                order
            }
        });
        let items: Vec<_> = keyed.into_iter().map(|(item, _)| item).collect();
        array_result(out, c"SortResult", &items);
        Ok(())
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn abi_rejects_non_finite_sort_keys_and_aggregates() {
            for class in [c"Sum", c"Min", c"Max", c"Sort"] {
                for n in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                    let mut elements = SlotBuffer::new(1);
                    number(elements.slot_mut(0), n);
                    let mut fields = SlotBuffer::new(2);
                    borrowed_str(fields.slot_mut(0), class);
                    array(fields.slot_mut(1), &mut elements);
                    elements.release_all();
                    let mut particle = CodeValue::zeroed();
                    object(&mut particle, &[c"_class", c"value"], &mut fields);
                    fields.release_all();
                    let mut answer = CodeValue::zeroed();
                    // SAFETY: initialized, owned ABI values.
                    unsafe {
                        code_module_dispatch(&mut answer, &particle);
                    }
                    assert_eq!(read_field_str(&answer, "_class"), Some("Exception"));
                    let name = class.to_str().unwrap();
                    let message = if name == "Sort" {
                        "Sort requires finite number or string keys".to_owned()
                    } else {
                        format!("{name} requires an array of finite numbers")
                    };
                    assert_eq!(read_field_str(&answer, "message"), Some(message.as_str()));
                    release(&mut answer);
                    release(&mut particle);
                }
            }
        }
    }
}
