// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
// Every example the site shows has to run in the engine its playground loads,
// and so does every program of `tests/` that a page can run.
//
// The examples and the tests are this checkout's; the engine is a published
// `code-wasm` (see `.github/workflows/pages.yml`). Run after `site/build.py`,
// against the assembled `dist/`:
//
//     node site/check_examples.mjs dist
//
// An error the engine answers counts as one it throws. What a page shows as an
// example's output is what the example has to print.
import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";

const dist = resolve(process.argv[2] ?? "dist");
const { default: init, run_with_modules } = await import(`${dist}/pkg/code_wasm.js`);
await init({ module_or_path: readFileSync(`${dist}/pkg/code_wasm_bg.wasm`) });

// The same `console` the page supplies, in its smallest honest form: the
// site's own examples `link "console"`, and an engine handed no such module
// would refuse them for a reason that has nothing to do with the language.
let printed = [];
const consoleModule = {
  dispatch(particleJson) {
    const particle = JSON.parse(particleJson);
    if (particle._class !== "Print") return "null";
    const text =
      typeof particle.value === "string"
        ? particle.value
        : JSON.stringify(particle.value);
    printed.push(text);
    return JSON.stringify({ _class: "PrintResult", value: [...text].length });
  },
};

// Tests of what a program does once it runs, which nothing runs unless it is
// asked to: the page checks a program first, and refuses these.
const needsNoCheck = new Set([
  "emit_direct_call", "no_answer", "no_answer_without_handlers", "borrowed_operands", "join_once",
  "trace_handler", "failure_own_shape", "handler_runtime_errors_are_exceptions", "divide_in_a_loop",
  "null_index", "numeric_interpreter", "rule_handler_looks_when_it_comes_in", "text_append",
  "handler_return_plain_object_is_exception",
]);
// It ends itself, and a page goes on.
const notInAPage = new Set(["exit_ends_the_program"]);
// Tests of what was corrected after the pinned engine was published. Each has to
// fail there: one that passes is for the engine that has it, and leaves this list.
// Not where the engine is this checkout's own (`--built-here`, as in ci.yml).
const aheadOfTheEngine = new Set(process.argv.includes("--built-here") ? [] : ["trace_emits"]);

const tests = new URL("../tests/", import.meta.url);
const fixtures = readdirSync(tests)
  .filter((file) => file.endsWith(".code") && !/^(fail|stress)_/.test(file))
  .map((file) => ({ name: file.slice(0, -5), file, code: readFileSync(new URL(file, tests), "utf8") }))
  // A page has no modules but `console`, and a program on it has no file.
  .filter(({ name, file, code }) => !needsNoCheck.has(name) && !notInAPage.has(name)
    && !/^\s*link\s/m.test(code) && !code.includes(file));
if (fixtures.length < 100) throw new Error(`only ${fixtures.length} tests found`);

const examples = JSON.parse(readFileSync(`${dist}/examples.json`, "utf8"));
// Home/Learn/Memory previews are generated from the same checked source files.
examples.push(...JSON.parse(readFileSync(`${dist}/demos.json`, "utf8")));
examples.push(...JSON.parse(readFileSync(`${dist}/lesson-examples.json`, "utf8")));
examples.push(...fixtures);
const failures = [];
for (const example of examples) {
  const ahead = aheadOfTheEngine.has(example.name);
  try {
    printed = [];
    const result = run_with_modules(example.code, { console: consoleModule });
    const expectedError = example.error_prefix;
    if (expectedError ? !result.startsWith(expectedError) : result !== "") {
      throw new Error(result || "expected the declared error");
    }
    if (example.output !== undefined && printed.join("\n") !== example.output) {
      throw new Error(`expected output ${JSON.stringify(example.output)}, got ${JSON.stringify(printed.join("\n"))}`);
    }
    if (ahead) failures.push(`${example.name}: runs in the pinned engine, so take it off \`aheadOfTheEngine\``);
  } catch (error) {
    if (ahead) continue;
    failures.push(`${example.name}: ${String(error).split("\n")[0]}`);
  }
}

if (failures.length > 0) {
  console.error(
    `${failures.length} of ${examples.length} programs do not run in the pinned engine:`,
  );
  for (const failure of failures) console.error(`  ${failure}`);
  console.error("\nCheck the pinned code-wasm version, browser module support, and expected output.");
  process.exit(1);
}
console.log(`${examples.length} programs checked in the pinned engine, ${fixtures.length} of them from tests/`);
