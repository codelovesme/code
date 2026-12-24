// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
#![cfg(feature = "llvm")]
#[path = "support/utility_modules.rs"]
mod utilities;
#[test]
fn arrays_agree_across_backends() {
    utilities::fixture("arrays", "arrays_utilities.code");
}

#[test]
fn core_length_is_removed_while_index_length_and_modules_work() {
    utilities::fixture("arrays", "core_length_removed.code");
}

#[test]
fn length_metadata_dispatch_agrees_across_backends() {
    utilities::fixture("arrays", "length_borrowed.code");
}

#[test]
fn strings_and_arrays_edge_cases_agree_across_backends() {
    utilities::fixture("arrays", "utility_edges.code");
}

#[test]
fn a_range_agrees_across_backends() {
    utilities::fixture("arrays", "arrays_range.code");
}

#[test]
fn comparing_and_sorting_texts_agree_across_backends() {
    utilities::fixture("arrays", "strings_compare_and_sort.code");
}
