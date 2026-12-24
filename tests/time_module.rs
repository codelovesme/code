// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
#![cfg(feature = "llvm")]
#[path = "support/utility_modules.rs"]
mod utilities;
#[test]
fn clock_queries_match_core_on_native_and_browser() {
    utilities::fixture("time", "time_queries.code");
}

#[test]
fn calendar_days_agree_on_native_and_browser() {
    utilities::fixture("time", "time_calendar.code");
}

#[test]
fn browser_host_value_edge_contracts() {
    let output = match std::process::Command::new("node")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/utility_page_contract.mjs"
        ))
        .output()
    {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => panic!("node: {error}"),
    };
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
