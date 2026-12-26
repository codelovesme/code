# Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
curl -s --retry 5 --retry-connrefused http://127.0.0.1:8080/total -d '[{"count": 2, "price": 5}, {"count": 1, "price": 2}]'
echo
curl -s http://127.0.0.1:8080/total -d '[{"count": -1, "price": 5}]'
echo
curl -s http://127.0.0.1:8080/total -d '[{"count": 1, "price": "5"}]'
echo
kill "$service"
