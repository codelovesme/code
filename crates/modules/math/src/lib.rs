//! Stateless numeric utilities. See ../README.md for contracts and errors.
//!
//! The rules are written once (`rules`) and both halves answer with them:
//! the machine half over `code-native`, the browser half inside the page's
//! wasm. There is no JavaScript half: a page is never asked. The functions come
//! from `libm` on every platform, so a sine is the same number in a browser
//! and on a machine.
#![cfg_attr(target_arch = "wasm32", no_std)]

/// What each class answers, and how it refuses: the one copy of the rules.
mod rules {
    use core::ffi::CStr;
    use core::fmt::{self, Write};

    /// A particle as the rules read it, whichever half holds it.
    pub trait Particle {
        /// The field, when it is a number.
        fn number(&self, field: &str) -> Option<f64>;
        /// The field, when it is a text.
        fn text(&self, field: &str) -> Option<&str>;
        /// The field's values as numbers (None for one that is not), when
        /// the field is a list.
        fn numbers(&self, field: &str) -> Option<impl Iterator<Item = Option<f64>>>;
        /// `text`, already known to be strict decimal, as the nearest
        /// number: the platform's own reader (the language's, in a page).
        fn decimal_number(&self, text: &str) -> Option<f64>;
    }

    /// Why a class refused.
    pub enum Refusal {
        Numeric(&'static str),
        NonNegative,
        Positive,
        NonZero,
        NotFinite,
        ParseText,
        ParseDecimal,
        SumArray,
        SumNumbers,
    }

    /// The words an Exception carries for `refusal`. Pieces rather than
    /// `write!`, which would bring formatting into every page's wasm.
    pub fn describe(class: &str, refusal: &Refusal, out: &mut impl Write) -> fmt::Result {
        let pieces: [&str; 4] = match refusal {
            Refusal::Numeric(field) => [class, " requires a numeric '", field, "'"],
            Refusal::NonNegative => ["Sqrt requires a non-negative 'value'", "", "", ""],
            Refusal::Positive => ["Ln requires a positive 'value'", "", "", ""],
            Refusal::NonZero => [class, " requires a non-zero 'by'", "", ""],
            Refusal::NotFinite => [class, " result must be finite", "", ""],
            Refusal::ParseText => ["Parse requires a string 'text'", "", "", ""],
            Refusal::ParseDecimal => ["Parse requires decimal text", "", "", ""],
            Refusal::SumArray => ["Sum requires an array 'value'", "", "", ""],
            Refusal::SumNumbers => ["Sum requires an array of numbers", "", "", ""],
        };
        for piece in pieces {
            out.write_str(piece)?;
        }
        Ok(())
    }

    /// The class of `class`'s answer; None for a class this module does not
    /// answer, which is how a half tells its classes from others.
    pub fn result_class(class: &str) -> Option<&'static CStr> {
        Some(match class {
            "Double" => c"DoubleResult",
            "Sum" => c"SumResult",
            "Floor" => c"FloorResult",
            "Ceil" => c"CeilResult",
            "Round" => c"RoundResult",
            "Trunc" => c"TruncResult",
            "Div" => c"DivResult",
            "Mod" => c"ModResult",
            "Abs" => c"AbsResult",
            "Min" => c"MinResult",
            "Max" => c"MaxResult",
            "Parse" => c"ParseResult",
            "Sqrt" => c"SqrtResult",
            "Pow" => c"PowResult",
            "Sin" => c"SinResult",
            "Cos" => c"CosResult",
            "Ln" => c"LnResult",
            "Exp" => c"ExpResult",
            _ => return None,
        })
    }

    fn operand(particle: &impl Particle, field: &'static str) -> Result<f64, Refusal> {
        match particle.number(field) {
            Some(value) if value.is_finite() => Ok(value),
            _ => Err(Refusal::Numeric(field)),
        }
    }

    /// The answer of `class`, one `result_class` knows; zero is never
    /// negative.
    pub fn evaluate(class: &str, particle: &impl Particle) -> Result<f64, Refusal> {
        let value = if class == "Parse" {
            let text = particle.text("text").ok_or(Refusal::ParseText)?;
            if !decimal(text) {
                return Err(Refusal::ParseDecimal);
            }
            particle.decimal_number(text).ok_or(Refusal::ParseDecimal)?
        } else if class == "Sum" {
            let items = particle.numbers("value").ok_or(Refusal::SumArray)?;
            let mut sum = 0.0;
            for item in items {
                match item {
                    Some(n) if n.is_finite() => sum += n,
                    _ => return Err(Refusal::SumNumbers),
                }
            }
            sum
        } else {
            let n = operand(particle, "value")?;
            match class {
                "Double" => n * 2.0,
                "Floor" => libm::floor(n),
                "Ceil" => libm::ceil(n),
                "Round" => libm::round(n),
                "Trunc" => libm::trunc(n),
                "Abs" => libm::fabs(n),
                "Sqrt" => {
                    if n < 0.0 {
                        return Err(Refusal::NonNegative);
                    }
                    libm::sqrt(n)
                }
                "Ln" => {
                    if n <= 0.0 {
                        return Err(Refusal::Positive);
                    }
                    libm::log(n)
                }
                "Exp" => libm::exp(n),
                "Sin" => libm::sin(n),
                "Cos" => libm::cos(n),
                "Pow" => libm::pow(n, operand(particle, "exponent")?),
                "Min" => n.min(operand(particle, "other")?),
                "Max" => n.max(operand(particle, "other")?),
                "Div" | "Mod" => {
                    let divisor = operand(particle, "by")?;
                    if divisor == 0.0 {
                        return Err(Refusal::NonZero);
                    }
                    if class == "Div" {
                        libm::floor(n / divisor)
                    } else {
                        let remainder = libm::fmod(n, divisor);
                        if remainder != 0.0
                            && remainder.is_sign_negative() != divisor.is_sign_negative()
                        {
                            remainder + divisor
                        } else {
                            remainder
                        }
                    }
                }
                // Not one of this module's classes: no half asks.
                _ => return Err(Refusal::NotFinite),
            }
        };
        if !value.is_finite() {
            return Err(Refusal::NotFinite);
        }
        Ok(if value == 0.0 { 0.0 } else { value })
    }

    /// Strict ASCII decimal text, exponent form included.
    pub fn decimal(text: &str) -> bool {
        let bytes = text.as_bytes();
        let mut i = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
        let mut digits = 0;
        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
            digits += 1;
        }
        if bytes.get(i) == Some(&b'.') {
            i += 1;
            while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
                digits += 1;
            }
        }
        if digits == 0 {
            return false;
        }
        if matches!(bytes.get(i), Some(b'e' | b'E')) {
            i += 1;
            if matches!(bytes.get(i), Some(b'+' | b'-')) {
                i += 1;
            }
            let start = i;
            while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            if i == start {
                return false;
            }
        }
        i == bytes.len()
    }
}

/// The rules' edge cases, read the way either half reads a particle: what the
/// page half's JavaScript once checked, now that there is none.
#[cfg(test)]
mod rule_tests {
    use super::rules::{self, Particle};

    enum V {
        N(f64),
        T(&'static str),
        L(Vec<V>),
        B,
        Null,
    }

    struct P(Vec<(&'static str, V)>);

    impl P {
        fn get(&self, name: &str) -> Option<&V> {
            self.0.iter().find(|(n, _)| *n == name).map(|(_, v)| v)
        }
    }

    fn as_number(v: &V) -> Option<f64> {
        match v {
            V::N(n) => Some(*n),
            _ => None,
        }
    }

    impl Particle for P {
        fn number(&self, name: &str) -> Option<f64> {
            self.get(name).and_then(as_number)
        }
        fn text(&self, name: &str) -> Option<&str> {
            match self.get(name)? {
                V::T(t) => Some(t),
                _ => None,
            }
        }
        fn numbers(&self, name: &str) -> Option<impl Iterator<Item = Option<f64>>> {
            match self.get(name)? {
                V::L(items) => Some(items.iter().map(as_number)),
                _ => None,
            }
        }
        fn decimal_number(&self, text: &str) -> Option<f64> {
            text.parse().ok()
        }
    }

    fn refused(class: &str, particle: P) -> String {
        match rules::evaluate(class, &particle) {
            Ok(value) => panic!("{class} answered {value}"),
            Err(refusal) => {
                let mut message = String::new();
                rules::describe(class, &refusal, &mut message).unwrap();
                message
            }
        }
    }

    fn answered(class: &str, particle: P) -> f64 {
        rules::evaluate(class, &particle).unwrap_or_else(|_| panic!("{class} refused"))
    }

    fn not_a_number() -> [V; 6] {
        [
            V::N(f64::NAN),
            V::N(f64::INFINITY),
            V::N(f64::NEG_INFINITY),
            V::Null,
            V::B,
            V::T("2"),
        ]
    }

    #[test]
    fn operands_that_are_not_finite_numbers_are_refused() {
        for v in not_a_number() {
            assert_eq!(
                refused("Floor", P(vec![("value", v)])),
                "Floor requires a numeric 'value'"
            );
        }
        for v in not_a_number() {
            let p = P(vec![("value", V::N(2.0)), ("exponent", v)]);
            assert_eq!(refused("Pow", p), "Pow requires a numeric 'exponent'");
        }
        for v in not_a_number() {
            let p = P(vec![("value", V::L(vec![V::N(1.0), v]))]);
            assert_eq!(refused("Sum", p), "Sum requires an array of numbers");
        }
    }

    #[test]
    fn results_that_overflow_are_refused() {
        let max = || V::N(f64::MAX);
        assert_eq!(
            refused("Double", P(vec![("value", max())])),
            "Double result must be finite"
        );
        let sum = P(vec![("value", V::L(vec![max(), max()]))]);
        assert_eq!(refused("Sum", sum), "Sum result must be finite");
        let div = P(vec![
            ("value", max()),
            ("by", V::N(f64::MIN_POSITIVE * f64::EPSILON)),
        ]);
        assert_eq!(refused("Div", div), "Div result must be finite");
    }

    #[test]
    fn parse_reads_strict_decimal_text_only() {
        for text in [
            "1\n", "1\r\n", " 1", "1 ", "0x20", "NaN", "Infinity", "", "+", ".",
        ] {
            assert_eq!(
                refused("Parse", P(vec![("text", V::T(text))])),
                "Parse requires decimal text"
            );
        }
    }

    #[test]
    fn round_goes_half_away_from_zero_and_zero_is_never_negative() {
        for (n, wanted) in [
            (-2.5, -3.0),
            (-0.5, -1.0),
            (-0.49999999999999994, 0.0),
            (0.49999999999999994, 0.0),
            (2.5, 3.0),
        ] {
            assert_eq!(
                answered("Round", P(vec![("value", V::N(n))])),
                wanted,
                "{n}"
            );
        }
        for class in ["Round", "Trunc", "Sin", "Abs"] {
            let value = answered(class, P(vec![("value", V::N(-0.0))]));
            assert!(value == 0.0 && value.is_sign_positive(), "{class}");
        }
    }

    #[test]
    fn a_class_math_does_not_have_gets_no_answer_class() {
        assert!(rules::result_class("Unknown").is_none());
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod machine {
    use super::rules;
    use code_native::*;

    #[no_mangle]
    pub extern "C" fn code_module_abi_version() -> u32 {
        CODE_ABI_VERSION
    }

    /// This module keeps no state, so every link of it may share one instance
    /// (`code_abi.h` item 12, ticket 177).
    #[no_mangle]
    pub extern "C" fn code_module_stateless() -> core::ffi::c_int {
        1
    }

    struct Native<'a>(&'a CodeValue);

    impl rules::Particle for Native<'_> {
        fn number(&self, field: &str) -> Option<f64> {
            find_field(self.0, field).and_then(read_number)
        }
        fn text(&self, field: &str) -> Option<&str> {
            find_field(self.0, field).and_then(read_str)
        }
        fn numbers(&self, field: &str) -> Option<impl Iterator<Item = Option<f64>>> {
            find_field(self.0, field)
                .filter(|v| v.tag == CodeTag::Array)
                .map(|items| array_elems(items).map(read_number))
        }
        fn decimal_number(&self, text: &str) -> Option<f64> {
            text.parse::<f64>().ok()
        }
    }

    /// # Safety
    /// Both pointers must be valid ABI values for the duration of dispatch.
    #[no_mangle]
    pub unsafe extern "C" fn code_module_dispatch(out: *mut CodeValue, particle: *const CodeValue) {
        let particle = &*particle;
        guarded(&mut *out, "math", |out| {
            let class = read_field_str(particle, "_class").unwrap_or("");
            let Some(answer_class) = rules::result_class(class) else {
                null(out);
                return;
            };
            match rules::evaluate(class, &Native(particle)) {
                Ok(value) => make_result(out, answer_class, |slot| number(slot, value)),
                Err(refusal) => {
                    let mut message = String::new();
                    let _ = rules::describe(class, &refusal, &mut message);
                    exception(out, "math", &message);
                }
            }
        });
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn native_dispatch_refuses_non_finite_operands_and_overflow() {
            for (class, n, message) in [
                (c"Floor", f64::NAN, "Floor requires a numeric 'value'"),
                (
                    c"Double",
                    f64::INFINITY,
                    "Double requires a numeric 'value'",
                ),
                (c"Double", f64::MAX, "Double result must be finite"),
            ] {
                let mut fields = SlotBuffer::new(2);
                borrowed_str(fields.slot_mut(0), class);
                number(fields.slot_mut(1), n);
                let mut particle = CodeValue::zeroed();
                object(&mut particle, &[c"_class", c"value"], &mut fields);
                fields.release_all();
                let mut answer = CodeValue::zeroed();
                // SAFETY: both arguments are initialized ABI values we own.
                unsafe {
                    code_module_dispatch(&mut answer, &particle);
                }
                assert_eq!(read_field_str(&answer, "_class"), Some("Exception"));
                assert_eq!(read_field_str(&answer, "message"), Some(message));
                release(&mut answer);
                release(&mut particle);
            }
        }

        #[test]
        fn strict_decimal_grammar() {
            for text in ["0", "-0", "+.5", "1.", "-12.25e+3", "1e-999"] {
                assert!(rules::decimal(text), "{text}");
            }
            for text in [
                "", "+", ".", " 1", "1 ", "1_000", "0xff", "NaN", "Infinity", "1e", "1e+", "１２",
            ] {
                assert!(!rules::decimal(text), "{text}");
            }
        }
    }
}

/// The browser half: the same rules, answered inside the page's wasm. Math
/// has no page half: nothing here asks the page, whoever hosts the program.
#[cfg(target_arch = "wasm32")]
mod page {
    include!("../../browser_value.rs");
    include!("../../browser_local.rs");
    use super::rules;

    struct Wasm(*const CodeValue);

    impl rules::Particle for Wasm {
        fn number(&self, name: &str) -> Option<f64> {
            unsafe { field(self.0, name).and_then(|v| number_of(v)) }
        }
        fn text(&self, name: &str) -> Option<&str> {
            unsafe {
                let v = field(self.0, name)?;
                if (*v).tag != 1 || pointer::<u8>(v).is_null() {
                    return None;
                }
                core::str::from_utf8(text(v)?).ok()
            }
        }
        fn numbers(&self, name: &str) -> Option<impl Iterator<Item = Option<f64>>> {
            unsafe {
                let list = field(self.0, name)?;
                Some(items(list)?.map(|v| number_of(v)))
            }
        }
        fn decimal_number(&self, text: &str) -> Option<f64> {
            // The page's reader, which the language's own numbers use here.
            Some(unsafe { code_host_number_parse(text.as_ptr(), text.len() as u32) })
        }
    }

    extern "C" {
        fn code_host_number_parse(text: *const u8, len: u32) -> f64;
    }

    /// The text of `class` when the particle has one.
    unsafe fn class_of<'a>(p: *const CodeValue) -> Option<&'a str> {
        let class = field(p, "_class")?;
        if (*class).tag != 1 || pointer::<u8>(class).is_null() {
            return None;
        }
        core::str::from_utf8(text(class)?).ok()
    }

    /// Room for an Exception's JSON: the message is at most a class name
    /// and a sentence.
    struct Json {
        bytes: [u8; 256],
        len: usize,
    }

    impl core::fmt::Write for Json {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            for &b in s.as_bytes() {
                // Escaped as JSON needs; the messages hold neither today.
                let escaped: &[u8] = match b {
                    b'"' => b"\\\"",
                    b'\\' => b"\\\\",
                    _ => core::slice::from_ref(&b),
                };
                self.raw(escaped);
            }
            Ok(())
        }
    }

    impl Json {
        /// Bytes as they are; past the room they are left off, never a
        /// panic (which would bring its formatting into every page).
        fn raw(&mut self, s: &[u8]) {
            for &b in s {
                if let Some(slot) = self.bytes.get_mut(self.len) {
                    *slot = b;
                    self.len += 1;
                }
            }
        }
    }

    unsafe fn answer(
        out: *mut CodeValue,
        class: &str,
        answer_class: &'static core::ffi::CStr,
        particle: *const CodeValue,
    ) {
        match rules::evaluate(class, &Wasm(particle)) {
            Ok(value) => {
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
                code_str(&mut slots[0], answer_class.as_ptr().cast());
                code_number(&mut slots[1], value);
                let keys = [
                    c"_class".as_ptr().cast::<u8>(),
                    c"value".as_ptr().cast::<u8>(),
                ];
                code_object(out, keys.as_ptr(), slots.as_mut_ptr(), 2);
                code_release(&mut slots[0]);
                code_release(&mut slots[1]);
            }
            Err(refusal) => {
                // The machine half's `exception`, field for field.
                let mut json = Json {
                    bytes: [0; 256],
                    len: 0,
                };
                json.raw(br#"{"_class":"Exception","source":"math","message":""#);
                let _ = rules::describe(class, &refusal, &mut json);
                json.raw(br#"","innerException":null}"#);
                code_null(out);
                code_json_read(json.bytes.as_ptr(), json.len as i64, out);
            }
        }
    }

    #[no_mangle]
    pub extern "C" fn math_code_module_abi_version() -> u32 {
        2
    }

    /// # Safety
    /// Pointers are initialized ABI 2 values valid during dispatch.
    #[no_mangle]
    pub unsafe extern "C" fn math_code_module_dispatch(
        out: *mut CodeValue,
        particle: *const CodeValue,
    ) {
        let class = class_of(particle).unwrap_or("");
        match rules::result_class(class) {
            Some(answer_class) => answer(out, class, answer_class, particle),
            // Not one of math's classes: null, as the machine half answers.
            None => null(out),
        }
    }
}
