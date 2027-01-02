// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
#![cfg(feature = "llvm")]
#[path = "support/utility_modules.rs"]
mod utilities;

#[test]
fn a_seed_gives_the_same_numbers_on_a_machine_and_in_a_page() {
    utilities::fixture("random", "random_seeded.code");
}

#[test]
fn without_a_seed_the_numbers_stay_within_what_was_asked() {
    utilities::fixture("random", "random_unseeded.code");
}
