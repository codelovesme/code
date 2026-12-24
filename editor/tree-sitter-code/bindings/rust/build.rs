// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
fn main() {
    let mut build = cc::Build::new();
    build.include("src").std("c11");
    for file in ["src/parser.c", "src/scanner.c"] {
        build.file(file);
        println!("cargo:rerun-if-changed={file}");
    }
    build.warnings(false).compile("tree-sitter-code");
}
