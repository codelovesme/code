#![cfg(feature = "llvm")]
#[path = "support/utility_modules.rs"]
mod utilities;
#[test]
fn strings_utilities_agree_across_backends() {
    for name in [
        "strings_utilities.code",
        "strings_length.code",
        "strings_shout.code",
        "strings_echo_nested.code",
        "strings_split.code",
        "strings_join.code",
        "strings_trim.code",
        "strings_case.code",
        "strings_refuses_with_exception.code",
    ] {
        utilities::fixture("strings", name);
    }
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
