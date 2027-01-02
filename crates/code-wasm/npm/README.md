# code-wasm

Run [Code](https://code.codeloves.me/) — a language with no
user-defined functions, where behavior comes from emitting particles at
compiled-in or linked handlers — in any browser or JS host. A small WASM
bridge around the language's real parser and interpreter.

Try it live first: [playground](https://code.codeloves.me/).

## Install

```
npm install code-wasm
```

## Usage

Two exports — `run(src)` and `run_with_modules(src, modules)` — plus a
default init function you call once before the first run. Both `run`
functions are synchronous — no `await` on the call itself, only on
`init()`.

### In a bundler (Vite, webpack 5, Rollup, …)

```js
import init, { run } from "code-wasm";

await init();

console.log(run("a = 5\nassert a = 5\n"));
// "" (success)
```

### Directly in a browser, no bundler

```html
<script type="module">
  import init, { run } from "https://esm.sh/code-wasm";
  await init();
  console.log(run("x = 1 + 1\nassert x = 2\n"));
</script>
```

### In Node.js

`init()`'s default (no-argument) form resolves the `.wasm` file via
`import.meta.url` and `fetch()`, which works in a browser but not under
plain Node. Pass the bytes directly instead, resolved with
[`import.meta.resolve`](https://nodejs.org/api/esm.html#importmetaresolvespecifier)
(Node 20.6+):

```js
import { readFileSync } from "node:fs";
import init, { run } from "code-wasm";

const wasmUrl = import.meta.resolve("code-wasm/dist/code_wasm_bg.wasm");
await init({ module_or_path: readFileSync(new URL(wasmUrl)) });

console.log(run("a = 1\n"));
```

## `run(src)`

Runs the program and returns `""` on success or `"error: ..."` on any
failure (parse error, undefined variable, a failed `assert`, …). A
program's observable output is whatever it emits itself through a linked
module — there is no bindings dump to return. There is no structured
result type; parse the string yourself if you need one.

```js
run('a = 5\nassert a = 5\n');
// ''
```

## `run_with_modules(src, modules)`

Lets `src` `link` third-party modules — the thing plain `run` refuses (see
Scope below). `modules` is a plain JS object; each own-enumerable key is a
name your script can `link "<name>" as <alias>`, mapped to
`{ dispatch(particleJson) -> resultJson, vars?() -> varsJson }`:

- **`dispatch`** is called once per `send <particle> to <alias>` — `code`
  serializes the particle to a JSON string (its own value model already
  *is* JSON), calls your function, and parses whatever JSON string it
  returns back into a value. Both calls are synchronous.
- **`vars`** (optional) is called once, when `link` runs, and becomes
  `<alias>.<name>` field access — the same role a `.so` module's exported
  variables play natively. A module with no `vars` gets an empty object.

```js
const modules = {
  math: {
    dispatch(particleJson) {
      const p = JSON.parse(particleJson);
      if (p._class === "Double") {
        return JSON.stringify({ _class: "DoubleResult", value: p.value * 2 });
      }
      throw new Error("unknown handler");
    },
    vars() {
      return JSON.stringify({ pi: 3.14159 });
    },
  },
};

run_with_modules(
  'link "math" as m\n' +
    'send Double { value = 21 } to m get n\n' +
    "assert n.value = 42\n",
  modules,
);
```

`code` never touches WebAssembly bytes directly — turning an actual
`.wasm` file into this `{dispatch, vars}` shape (instantiating it, reading
its exports, marshaling to/from its linear memory) is entirely your job.
A minimal sketch, assuming the module exports `alloc`/`dispatch`/`dealloc`
functions that read/write UTF-8 JSON through its own memory:

```js
const { instance } = await WebAssembly.instantiateStreaming(fetch(url));
const enc = new TextEncoder(), dec = new TextDecoder();

function callWasm(fn, json) {
  const bytes = enc.encode(json);
  const ptr = instance.exports.alloc(bytes.length);
  new Uint8Array(instance.exports.memory.buffer, ptr, bytes.length).set(bytes);
  const [outPtr, outLen] = fn(ptr, bytes.length); // your module's own convention
  const result = dec.decode(new Uint8Array(instance.exports.memory.buffer, outPtr, outLen));
  instance.exports.dealloc(ptr, bytes.length);
  return result;
}

const modules = {
  mymodule: {
    dispatch: (json) => callWasm(instance.exports.dispatch, json),
  },
};
```

Because everything crosses this boundary as plain JSON text, a module
backed by a plain JS function (no WebAssembly at all, as in the first
example above) is just as valid — `code` can't tell the difference, and
doesn't need to.

`link` is resolved entirely before `run_with_modules` starts running
`src` — there is no way for a script to trigger a *new*
`WebAssembly.instantiate` mid-run (that's inherently asynchronous;
`link`ing isn't). Provide every module you might need up front.

## Scope

- `run` (no modules) has no `link` support at all, deliberately — the
  playground's plain snippets never need it.
- No native `.so`/`.a` module linking — native machine code has no
  meaning inside a WebAssembly sandbox; `.wasm`/JS
  modules are the wasm32 answer to what `.so`/`.a` are natively.

## Releasing (maintainers)

A release tag of the repository publishes this package, at the same version as
everything else (`tests/one_version.rs`), from
`.github/workflows/publish-npm-wasm.yml`. It uses npm's **Trusted Publishing**:
no token is stored anywhere. The package's **Settings → Trusted Publisher** page
on npmjs.com names the repository `codelovesme/code` and that workflow, with no
environment, and **Publishing access** refuses tokens.

Starting the workflow by hand does everything but the publishing. To try the
package on your own machine:

```bash
bash build.sh                # builds dist/ from the current Rust source
npm pack --dry-run           # what the package would hold
node smoke-test.mjs          # runs the package, not just its build
```
