// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! The clock of a wasm32 build. There is none in the platform, so somebody
//! else has to be asked, and who that is depends on what the interpreter was
//! built into.

/// Driven from JavaScript (`crates/code-wasm`): JavaScript itself.
#[cfg(feature = "js-clock")]
mod asked {
    pub fn now_ms() -> f64 {
        js_sys::Date::now()
    }

    /// JavaScript counts minutes to add to *local* to get UTC, so the sign is
    /// flipped to match every other backend.
    pub fn tz_offset_minutes() -> f64 {
        -js_sys::Date::new_0().get_timezone_offset()
    }
}

/// Inside a program `code build --target wasm` made (the `interpreter`
/// module): the page, through the functions that program already imports
/// (`wasm_shim.h`, `web/runtime.mjs`). Whole seconds, which is what `core`'s
/// `Timestamp` answers.
#[cfg(not(feature = "js-clock"))]
mod asked {
    extern "C" {
        fn code_host_now() -> f64;
        fn code_host_tz_offset() -> f64;
    }

    pub fn now_ms() -> f64 {
        // SAFETY: imported by every page program, and neither takes nor
        // keeps anything of ours.
        unsafe { code_host_now() * 1000.0 }
    }

    pub fn tz_offset_minutes() -> f64 {
        // SAFETY: as above.
        unsafe { code_host_tz_offset() }
    }
}

pub use asked::{now_ms, tz_offset_minutes};
