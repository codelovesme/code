"$code_cli" init hello
cd hello
"$code_cli" install console
cat > main.code <<'CODE'
__HOME_CODE__
CODE
