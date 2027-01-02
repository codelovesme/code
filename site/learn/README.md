# Writing a lesson

`../lessons.json` is the list, in order. Quick start comes first and runs in the
browser; the lessons after it are numbered. A lesson that is not `ready` is named
on the Learn page without a link, and no page is made for it. Set `ready` when
its text and its commands were followed from start to end.

## The page

Write the content in `site/learn/<name>.html`; `../lesson.html` puts the goal, the
place in the course and the links to the lessons beside it around it.

- Short `<section>`s with an `id` and a heading: what it is, the program, what
  comes out.
- Links to the rest of the site begin with `__ROOT__`
  (`__ROOT__playground.html`). `#step` stays on the page.
- A block that is copied is a focusable `<pre id="…" tabindex="0">` and a button
  with `data-copy="…"`. Leave the button hidden; `../lesson.mjs` shows it where
  copying works. `data-copy-type` is `shell` for commands and `file` for a file
  to save.
- The page reads well without JavaScript, and loads no engine.

## The programs

A program is written once, in a file, and the page takes it from there, so that
what is shown is what is checked.

- `example` and `edit`: a program and one change to it.
- `steps`, for a lesson in the browser: each has an `id`, the `example` in
  `site/examples/`, a `title` and its `output`, and may have `edits` (`find`,
  `replace`, `output`). `__STEP_ID__` draws it, and `__STEP_ID_OUTPUT__` only the
  output.
- `checks`: programs in `site/lesson-checks/` that are meant to fail, with their
  output and the `error_prefix`.
- `snippets`: commands and files in `site/lesson-examples/`, shown and offered
  for download.
- `downloads`: a file to download, and the example it is.
- `project`, for a lesson on the reader's machine: its `steps` go in order in the
  folder `name`. A step has the `files` to save, or one `edit` that is tried and
  taken back; the `run` script; the `output`, errors included; `fails` when it
  must not succeed; and `keep` when what it starts goes on in the next step's
  terminal. `__PROJECT_ID__` draws all of it. Two lessons may share a project.

`check_examples.mjs` runs the programs of the browser with the engine the site
ships, and `tests/lessons.rs` follows the projects with the checkout's own `code`
and modules.
