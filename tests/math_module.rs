// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
#![cfg(feature = "llvm")]
#[path = "support/utility_modules.rs"]
mod utilities;
#[test]
fn numeric_utilities_agree_across_backends() {
    utilities::fixture("math", "math_utilities.code");
    utilities::fixture("math", "math_refuses_with_exception.code");
}
