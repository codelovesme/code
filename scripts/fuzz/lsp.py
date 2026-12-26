#!/usr/bin/env python3
# Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
"""The editor's server must outlive any document.

    scripts/fuzz/lsp.py LSP_BIN START COUNT

One `code-lsp` is started and handed crash.py's damaged programs one after
another as edits to a single open document; after each it is asked for
semantic tokens, formatting and the outline, and at a few places for what may
be written, what is there, where else it is and what a rename changes. Every
request must be answered: a server
that dies takes the editor's checking with it for the rest of the session."""
import json, queue, random, subprocess, sys, threading
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from crash import broken_program  # noqa: E402

lsp, start, count = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
server = subprocess.Popen([lsp], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
messages = queue.Queue()


def read():
    out = server.stdout
    while True:
        length = 0
        while True:
            line = out.readline()
            if not line:
                messages.put(None)
                return
            if line == b"\r\n":
                break
            if line.startswith(b"Content-Length:"):
                length = int(line.split(b":")[1])
        messages.put(json.loads(out.read(length)))


threading.Thread(target=read, daemon=True).start()


def send(message):
    body = json.dumps(message).encode()
    server.stdin.write(b"Content-Length: %d\r\n\r\n" % len(body) + body)
    server.stdin.flush()


def answer(id_):
    while True:
        try:
            m = messages.get(timeout=30)
        except queue.Empty:
            return None
        if m is None or m.get("id") == id_:
            return m


send({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"capabilities": {}}})
assert answer(1), "no answer to initialize"
send({"jsonrpc": "2.0", "method": "initialized", "params": {}})
uri = Path("fuzz-lsp.code").resolve().as_uri()
send({"jsonrpc": "2.0", "method": "textDocument/didOpen",
      "params": {"textDocument": {"uri": uri, "languageId": "code", "version": 1, "text": ""}}})
request = 10
for seed in range(start, start + count):
    text = broken_program(seed)
    send({"jsonrpc": "2.0", "method": "textDocument/didChange",
          "params": {"textDocument": {"uri": uri, "version": seed + 2}, "contentChanges": [{"text": text}]}})
    asked = [("textDocument/semanticTokens/full", {}),
             ("textDocument/formatting", {"options": {"tabSize": 4, "insertSpaces": True}}),
             ("textDocument/documentSymbol", {})]
    lines = text.split("\n")
    place = random.Random(seed)
    for _ in range(3):
        line = place.randrange(len(lines))
        at = {"position": {"line": line, "character": place.randrange(len(lines[line]) + 2)}}
        asked += [("textDocument/completion", at), ("textDocument/hover", at), ("textDocument/definition", at),
                  ("textDocument/references", {**at, "context": {"includeDeclaration": True}}),
                  ("textDocument/prepareRename", at), ("textDocument/rename", {**at, "newName": "other"}),
                  ("textDocument/rename", {**at, "newName": "Other"})]
    for method, extra in asked:
        request += 1
        send({"jsonrpc": "2.0", "id": request, "method": method, "params": {"textDocument": {"uri": uri}, **extra}})
        if answer(request) is None:
            Path(f"lsp-dead-{seed}.code").write_text(text, encoding="utf-8")
            died = server.poll()
            print(f"DEAD at seed {seed} on {method} (exit {died}); program kept in lsp-dead-{seed}.code")
            if died is not None:
                print(server.stderr.read().decode(errors="replace")[-400:])
            sys.exit(1)
server.kill()
print(f"done {count}, server alive")
