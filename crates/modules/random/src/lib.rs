// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! Random numbers, picks and shuffles. See ../README.md for the contracts.
//!
//! What is drawn from is a **seed**, a whole number. One that the program gives
//! is followed by the one in the answer's `next`, so the module keeps nothing
//! and the same seed gives the same answers, on a machine and in a page. Without
//! a seed the module draws from a state of its own, which starts somewhere else
//! in every program: the system's hashing keys on a machine, and the page's
//! `crypto` in a browser, which is all that this module asks a page.
#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

mod draw {
    /// A seed and its `next` are whole numbers that a Number holds exactly.
    pub const SEEDS: u64 = 1 << 53;

    /// SplitMix64's last step: every bit of `z` moves every bit of the answer.
    fn mixed(mut z: u64) -> u64 {
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub enum Source {
        /// A seed, which walks through all of `SEEDS` before it is back: a
        /// linear congruential step, whose answer is mixed.
        Given(u64),
        /// The module's own state, for this many-eth draw and on.
        Own(fn() -> u64),
    }

    impl Source {
        pub fn bits(&mut self) -> u64 {
            match self {
                Source::Given(seed) => {
                    let bits = mixed(seed.wrapping_add(0x9E37_79B9_7F4A_7C15));
                    *seed = seed
                        .wrapping_mul(0x5851_F42D_4C95_7F2D)
                        .wrapping_add(0x1405_7B7E_F767_814F)
                        % SEEDS;
                    bits
                }
                Source::Own(next) => mixed(next()),
            }
        }

        /// From 0 up to 1, and never 1.
        pub fn fraction(&mut self) -> f64 {
            (self.bits() >> 11) as f64 / SEEDS as f64
        }

        /// From 0 up to `count`, every one as likely: what would make the
        /// first ones likelier is drawn again (Lemire's method).
        pub fn below(&mut self, count: u64) -> u64 {
            loop {
                let wide = u128::from(self.bits()) * u128::from(count);
                if wide as u64 >= count.wrapping_neg() % count {
                    return (wide >> 64) as u64;
                }
            }
        }

        pub fn next(&self) -> Option<u64> {
            match self {
                Source::Given(seed) => Some(*seed),
                Source::Own(_) => None,
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_seed_gives_the_same_again_and_its_neighbour_something_else() {
            let drawn = |seed| {
                let mut source = Source::Given(seed);
                [0; 8].map(|_: u64| source.below(1000))
            };
            assert_eq!(drawn(7), drawn(7));
            let (seven, eight) = (drawn(7), drawn(8));
            assert_ne!(seven, eight);
            // Nor is one the other, a step later.
            assert_ne!(seven[1..], eight[..7]);
            assert_ne!(eight[1..], seven[..7]);
        }

        #[test]
        fn every_side_of_a_die_comes_as_often() {
            for seed in [0, 1, 7, SEEDS - 1] {
                let mut source = Source::Given(seed);
                let mut sides = [0_i32; 6];
                for _ in 0..60_000 {
                    sides[source.below(6) as usize] += 1;
                }
                assert!(sides.iter().all(|n| (n - 10_000).abs() < 500), "{sides:?}");
            }
        }

        #[test]
        fn fractions_fill_the_whole_way_and_stop_before_one() {
            let mut source = Source::Given(3);
            let mut tenths = [0_i32; 10];
            for _ in 0..100_000 {
                let value = source.fraction();
                assert!((0.0..1.0).contains(&value));
                tenths[(value * 10.0) as usize] += 1;
            }
            assert!(
                tenths.iter().all(|n| (n - 10_000).abs() < 500),
                "{tenths:?}"
            );
        }

        #[test]
        fn a_seed_stays_one_that_a_number_holds() {
            let mut source = Source::Given(SEEDS - 1);
            for _ in 0..1000 {
                source.bits();
                assert!(source.next().unwrap() < SEEDS);
            }
        }
    }
}

mod handlers {
    use super::draw::{Source, SEEDS};
    use alloc::{format, string::String, vec::Vec};
    use code_native::*;
    use core::ffi::CStr;
    use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    const MOST: f64 = 100_000.0;
    /// The largest whole number with no other one beside it in a Number.
    const WHOLE: f64 = 9_007_199_254_740_991.0;

    static STATE: AtomicU64 = AtomicU64::new(0);
    static STARTED: AtomicBool = AtomicBool::new(false);

    #[cfg(not(target_arch = "wasm32"))]
    fn beginning() -> Option<u64> {
        use std::hash::{BuildHasher, Hasher};
        // Two keys of the system's, another pair in every process.
        Some(
            std::collections::hash_map::RandomState::new()
                .build_hasher()
                .finish(),
        )
    }

    #[cfg(target_arch = "wasm32")]
    fn beginning() -> Option<u64> {
        extern "C" {
            fn code_web_ask(
                name: *const u8,
                name_len: i64,
                json: *const u8,
                json_len: i64,
                out: *mut u8,
                cap: i64,
            ) -> i64;
            fn code_web_answer_text() -> *const u8;
        }
        let (name, asked) = ("random", r#"{"_class":"Beginning"}"#);
        // SAFETY: two live texts with their lengths; the page writes its answer
        // where `code_web_answer_text` says, `read` bytes of it, in UTF-8.
        let text = unsafe {
            let read = code_web_ask(
                name.as_ptr(),
                name.len() as i64,
                asked.as_ptr(),
                asked.len() as i64,
                core::ptr::null_mut(),
                0,
            );
            if read <= 0 {
                return None;
            }
            core::slice::from_raw_parts(code_web_answer_text(), read as usize)
        };
        let mut answer = CodeValue::zeroed();
        json_parse(&mut answer, core::str::from_utf8(text).ok()?).ok()?;
        let half = |field| read_field_number(&answer, field);
        let both = half("high").zip(half("low"));
        release(&mut answer);
        both.map(|(high, low)| ((high as u64) << 32) | low as u64)
    }

    fn step() -> u64 {
        STATE.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed)
    }

    fn source(p: &CodeValue, class: &str) -> Result<Source, String> {
        let Some(seed) = given_field(p, "seed").filter(|seed| seed.tag != CodeTag::Null) else {
            if !STARTED.load(Ordering::Acquire) {
                let start = beginning().ok_or("this page has no random numbers to start from")?;
                STATE.fetch_add(start, Ordering::Relaxed);
                STARTED.store(true, Ordering::Release);
            }
            return Ok(Source::Own(step));
        };
        match read_number(seed) {
            Some(n) if whole(n) && n >= 0.0 => Ok(Source::Given(n as u64)),
            _ => Err(format!(
                "{class} takes a 'seed' that is a whole number from 0 to {}",
                SEEDS - 1
            )),
        }
    }

    /// `f64::fract` is not in `core`.
    fn whole(n: f64) -> bool {
        (-WHOLE..=WHOLE).contains(&n) && (n as i64) as f64 == n
    }

    fn whole_field(p: &CodeValue, class: &str, field: &str) -> Result<i64, String> {
        match read_field_number(p, field) {
            Some(n) if whole(n) => Ok(n as i64),
            _ => Err(format!("{class} requires a whole number '{field}'")),
        }
    }

    fn list<'a>(p: &'a CodeValue, class: &str) -> Result<Vec<&'a CodeValue>, String> {
        let items = find_field(p, "value")
            .filter(|v| v.tag == CodeTag::Array)
            .ok_or_else(|| format!("{class} requires an array 'value'"))?;
        Ok(array_elems(items).collect())
    }

    /// `{ value, next }`, and `at` when there is one.
    fn answer(
        out: &mut CodeValue,
        class: &'static CStr,
        source: &Source,
        at: Option<usize>,
        value: impl FnOnce(&mut CodeValue),
    ) {
        let mut slots = SlotBuffer::new(if at.is_some() { 4 } else { 3 });
        borrowed_str(slots.slot_mut(0), class);
        value(slots.slot_mut(1));
        match source.next() {
            Some(next) => number(slots.slot_mut(2), next as f64),
            None => null(slots.slot_mut(2)),
        }
        if let Some(at) = at {
            number(slots.slot_mut(3), at as f64);
            object(out, &[c"_class", c"value", c"next", c"at"], &mut slots);
        } else {
            object(out, &[c"_class", c"value", c"next"], &mut slots);
        }
        slots.release_all();
    }

    fn dispatch(out: &mut CodeValue, p: &CodeValue) -> Result<(), String> {
        let class = read_field_str(p, "_class").unwrap_or("");
        match class {
            "Fraction" => {
                let mut from = source(p, class)?;
                let value = from.fraction();
                answer(out, c"FractionResult", &from, None, |slot| {
                    number(slot, value)
                });
            }
            "Fractions" => {
                let count = match read_field_number(p, "count") {
                    Some(n) if whole(n) && (0.0..=MOST).contains(&n) => n as usize,
                    _ => {
                        return Err(format!(
                            "Fractions requires a whole 'count' from 0 to {MOST}"
                        ))
                    }
                };
                let mut from = source(p, class)?;
                let mut items = SlotBuffer::new(count);
                for i in 0..count {
                    number(items.slot_mut(i as i64), from.fraction());
                }
                answer(out, c"FractionsResult", &from, None, |slot| {
                    array(slot, &mut items)
                });
                items.release_all();
            }
            "Whole" => {
                let (min, max) = (whole_field(p, class, "min")?, whole_field(p, class, "max")?);
                if min > max {
                    return Err("Whole requires a 'min' that is not above 'max'".into());
                }
                let mut from = source(p, class)?;
                let value = min + from.below((max - min) as u64 + 1) as i64;
                answer(out, c"WholeResult", &from, None, |slot| {
                    number(slot, value as f64)
                });
            }
            "Pick" => {
                let items = list(p, class)?;
                if items.is_empty() {
                    return Err("Pick has nothing to pick from: 'value' is empty".into());
                }
                let mut from = source(p, class)?;
                let at = from.below(items.len() as u64) as usize;
                answer(out, c"PickResult", &from, Some(at), |slot| {
                    copy(slot, items[at])
                });
            }
            "Shuffle" => {
                let mut items = list(p, class)?;
                let mut from = source(p, class)?;
                // From the last: each place takes one of those not placed yet.
                for last in (1..items.len()).rev() {
                    items.swap(last, from.below(last as u64 + 1) as usize);
                }
                let mut slots = SlotBuffer::new(items.len());
                for (i, item) in items.iter().enumerate() {
                    copy(slots.slot_mut(i as i64), item);
                }
                answer(out, c"ShuffleResult", &from, None, |slot| {
                    array(slot, &mut slots)
                });
                slots.release_all();
            }
            _ => null(out),
        }
        Ok(())
    }

    #[cfg_attr(not(target_arch = "wasm32"), export_name = "code_module_abi_version")]
    #[cfg_attr(target_arch = "wasm32", export_name = "random_code_module_abi_version")]
    pub extern "C" fn code_module_abi_version() -> u32 {
        CODE_ABI_VERSION
    }

    /// Nothing a program could tell one link from another by: each draws from
    /// the same unforeseeable numbers (`code_abi.h` item 12).
    #[cfg(not(target_arch = "wasm32"))]
    #[no_mangle]
    pub extern "C" fn code_module_stateless() -> core::ffi::c_int {
        1
    }

    /// # Safety
    /// Both pointers must be valid ABI values for the duration of dispatch.
    #[cfg_attr(not(target_arch = "wasm32"), export_name = "code_module_dispatch")]
    #[cfg_attr(target_arch = "wasm32", export_name = "random_code_module_dispatch")]
    pub unsafe extern "C" fn code_module_dispatch(out: *mut CodeValue, particle: *const CodeValue) {
        let particle = &*particle;
        guarded(&mut *out, "random", |out| {
            if let Err(message) = dispatch(out, particle) {
                exception(out, "random", &message);
            }
        });
    }
}
