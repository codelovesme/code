// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
#![cfg(feature = "llvm")]
#[path = "support/utility_modules.rs"]
mod utilities;

/// Parse and Stringify, in every backend.
#[test]
fn csv_agrees_across_backends() {
    utilities::fixture("csv", "csv_utilities.code");
}
