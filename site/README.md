# The website

<https://code.codeloves.me> is static HTML, CSS and JavaScript. `build.py` puts
it together and `.github/workflows/pages.yml` publishes it from `main`. The
playground and the programs on the home page are Code programs, built with the
release that `pages.yml` names.

## Build it

```sh
npm install --prefix /tmp/engine --no-save code-wasm@3.1.0
mkdir -p /tmp/site/pkg
cp /tmp/engine/node_modules/code-wasm/dist/* /tmp/site/pkg/
CODE_CLI=/path/to/code PLAYGROUND_CODE=/path/to/code python3 site/build.py . /tmp/site
python3 -m http.server 8955 --directory /tmp/site
```

Look at what the build makes, not at the files here: they are parts of pages.

- `CODE_CLI` adds a page for each module, made by `code doc`. Without it those
  pages, and the links to them, are left out.
- `PLAYGROUND_CODE` builds the playground. Its modules are installed in `site/`
  with `code install`, or come from the folder of `<module>-wasm32.a` files that
  `CODE_MODULE_PATH` names. Without it the page says that it could not load its
  interpreter.

## What is tested

A change to `site/`, `docs/`, `skills/` or `README.md` alone runs the site's
tests, every example in the engine, and the tests that read a page; the
compiler's own are left out (`scripts/pages_only.py`). No job opens the pages in
a browser: after a change to the home page or to the programs of Learn and Made with Code, run `site/check_home.mjs` (and `site/check_cell.mjs`, which presses the microscope's parts at random) with the
address of a built site.

## Where a page comes from

| Page | Made from |
|---|---|
| Home | `index.html`, `home.mjs`, `pond/` (the microscope), `brief/` (the examples of the briefing), `six/` (the six things), `lab/` (the race), `ask.py` and `ai/` (what an AI asks; `check_ai.py` holds the answers to the command's own), `colours.code` |
| Learn and its lessons | `learn.html`, `learn.mjs`, `quiz/` (the questions), `lesson.html`, `lessons.json`, `learn/` ([how to write a lesson](learn/README.md)) |
| Playground | `playground.html`, `playground.code`, `demos.json`, `gallery.json` |
| Made with Code | `showcase.html`, `showcase.mjs`, `dish/` (the bacteria), `apps.html` (the home page has the same cards) |
| Docs | `docs.html` |
| Reference | `docs/reference/`, through `reference.py` |
| Modules | `catalog.html`, `catalog.mjs`, `module_needs.py`, `module-pictures/` |
| Using modules | `modules.html`, `module-examples/` |
| How a program runs | `execution.html`, `execution-examples/` |
| Memory | `memory.html` |
| Comparison | `compare.html`, `performance.py`, `comparison-data.json` |
| A wrong address | `404.html` |

`layout.html`, `navigation.html`, `footer.html` and `site.css` are shared by all
of them. `contents.py` makes the list of headings beside a page; a heading is in
it when it has an `id`.

- **Examples.** `gallery.json` names the programs that the playground offers,
  each with a title and one sentence. The programs are files of `tests/` and
  `site/examples/`. `demos.json` names the four that come first. A new one is
  added to the list when it teaches something that no other one does.
- **A new module** goes into one need in `module_needs.py`.
- **Addresses** in `addresses.json` are promised: a test fails when one is gone.
  To move a page, put its old and new address under `moved`, and the old one
  forwards. The home page also forwards the fragments `#playground`,
  `#examples`, `#packages`, `#features` and `#src=…`.
- **Links** in the parts are relative. A lesson writes `__ROOT__` before one.

## The numbers on Comparison

`performance.py` takes every number from the report that `comparison-data.json`
names, so none is typed by hand. To move them to another release:

1. Add its manifest to `benchmarks/website-evidence/releases/`, name it as
   `RELEASE` in `.github/workflows/website-current-release.yml`, and run that
   workflow.
2. Keep the result in `benchmarks/website-evidence/results/`, check it with
   `verify_current.py`, and point `comparison-data.json` at it.
3. Read the sentences on the page again.

## For a new release of Code

Replace the version in `site/`, in the README's first program and in
`pages.yml`. Run the checks with the published `code`. Read the sentences about
platforms: no check knows which machines a release has files for.

## Check it

```sh
python3 -m unittest discover -s site -p 'test_*.py'
node site/check_examples.mjs /tmp/site
```

The first looks at the built pages: links, addresses, titles, numbers. The
second runs every program the site shows with the engine it ships. `pages.yml`
runs both. A test of what that engine does not have yet goes on the list
`aheadOfTheEngine` there, until the engine moves.

The checks in a browser take the address of the served site, and Playwright:

```sh
PLAYWRIGHT_MODULE=/path/to/playwright/index.mjs \
  node site/check_navigation.mjs http://127.0.0.1:8955/
```

There is one for each part: `navigation`, `home`, `learn`, `first_program`,
`values`, `messages`, `cart`, `playground`, `apps`, `sharing`, `performance` and
`accessibility` (which also wants `AXE_PATH`, the `axe.min.js` of axe-core).
Those that copy to the clipboard do not run side by side.

The `check_*.py` files follow the pages that show commands, with a published
`code` in a new folder: `first_program`, `messages`, `cart`, `module_examples`,
`execution` and `memory`. `tests/lessons.rs` follows the lessons on every change,
with the `code` and the modules of the checkout.

## Pictures

`capture_apps.mjs` and `capture_playground.mjs` take the pictures of Made with
Code. `render_share.mjs` draws `share-code.png`, the picture of a shared link,
from `share-card/`.
