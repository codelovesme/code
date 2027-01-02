# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
mkdir code-module-demo
cd code-module-demo
curl -fL https://github.com/codelovesme/code/releases/download/v3.0.0/code-v3.0.0-x86_64-linux.tar.gz -o code.tar.gz
tar -xzf code.tar.gz
code_cli="$PWD/code-v3.0.0-x86_64-linux/code"
"$code_cli" --version
