# Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
mkdir code-module-demo
cd code-module-demo
curl -fL https://github.com/codelovesme/code/releases/download/v2.41.1/code-v2.41.1-x86_64-linux.tar.gz -o code.tar.gz
tar -xzf code.tar.gz
code_cli="$PWD/code-v2.41.1-x86_64-linux/code"
"$code_cli" --version
