#!/usr/bin/env python3
# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
"""Build the static Code site with a shared shell and the real fixture gallery.

The playground uses a pinned published engine, not a source-built runtime.
Native-link, stress and intentionally invalid fixtures remain excluded as
before; check_examples.mjs checks the generated collection and visible previews
against the exact engine included in the Pages artifact.

Usage: build.py <repo-root> <dist-dir>
"""
import gzip
import hashlib
import html
import itertools
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import ask
import contents
import reference
from performance import render as render_performance
import module_needs
from lessons import load_plan, road, render_lesson, lesson_assets, file_text

MODULE_SNIPPETS = {
    "SETUP": "get-cli.sh",
    "HELLO": "hello/main.code",
    "GREETER": "reuse/greeter.code",
    "CALLER": "reuse/main.code",
    "SECOND": "reuse/team.code",
    "COMPILED": "reuse/compiled.code",
}


def engine_version(repo_root: Path) -> str:
    configured = os.environ.get("PLAYGROUND_CODE_WASM_VERSION")
    if configured:
        return configured
    workflow = (repo_root / ".github/workflows/pages.yml").read_text()
    match = re.search(r'PLAYGROUND_CODE_WASM_VERSION:\s*"([^"]+)"', workflow)
    if not match:
        raise ValueError("The Pages workflow must declare its published browser-engine pin")
    return match.group(1)


# What the module catalog lists: the newest release's own index, written by
# publish-modules beside its modules. MODULE_INDEX names a local copy instead
# (a build with no network, or a check against a release not yet out).
MODULE_INDEX_URL = "https://github.com/codelovesme/code/releases/latest/download/modules-index.json"


def module_index() -> bytes:
    local = os.environ.get("MODULE_INDEX")
    if local:
        return Path(local).read_bytes()
    try:
        with urllib.request.urlopen(MODULE_INDEX_URL, timeout=60) as answer:
            data = answer.read()
    except OSError as e:
        raise SystemExit(f"build.py: could not fetch {MODULE_INDEX_URL} ({e}); set MODULE_INDEX to a local copy")
    index = json.loads(data)
    if not index.get("modules"):
        raise SystemExit("build.py: the release's modules-index.json lists no modules")
    return data


# The playground is a Code program, `playground.code`; this starts it, with the
# `host.mjs` that `code build` writes beside it. Everything else on the page is
# the program's.
PLAYGROUND_START = """\
const say = (id, text) => { document.getElementById(id).textContent = text; };
say("status", "loading…");
say("editor-help", "The editor opens in a moment.");
say("output", "Loading the browser interpreter…");
try {
  const { runWasm } = await import("./host.mjs");
  await runWasm("playground.wasm");
} catch (error) {
  say("status", "failed to load engine");
  say("editor-help", "The editor could not be opened.");
  document.getElementById("status").classList.add("err");
  say("output", "error: Could not load the browser interpreter. Check your connection and reload the page.\\n" + error);
}
"""


POND_PARTS = ("eyespot", "flagellum", "chloroplast", "nucleus")


def build_pond(code: str, site_dir: Path, live: Path) -> None:
    """Build the home page's cell once for every choice of parts: `pond.code`
    with that many of its `link` lines. `pond-1010.wasm` has the first and the
    third. A visitor's page runs the one they have put together.
    """
    source = (site_dir / "pond/pond.code").read_text()
    with tempfile.TemporaryDirectory() as made:
        shutil.copytree(site_dir / "pond", made, dirs_exist_ok=True)
        (Path(made) / ".code").symlink_to((site_dir / ".code").resolve())

        def build(choice: tuple[bool, ...]) -> None:
            text = source
            for part, there in zip(POND_PARTS, choice):
                line = f'link "{part}"\n'
                if line not in text:
                    raise SystemExit(f"build.py: pond.code does not link {part}")
                if not there:
                    text = text.replace(line, "")
            name = "pond-" + "".join("1" if there else "0" for there in choice)
            (Path(made) / f"{name}.code").write_text(text)
            # Named from where it stands: a program knows its files by what it was given.
            subprocess.run([os.path.abspath(code), "build", f"{name}.code", "--target", "wasm", "-o", str(live.resolve() / f"{name}.wasm")], cwd=made, check=True)

        with ThreadPoolExecutor(4) as pool:
            list(pool.map(build, itertools.product((False, True), repeat=len(POND_PARTS))))


def build_playground(site_dir: Path, dist_dir: Path) -> str:
    """Compile `playground.code` into the site, and answer what asks for its
    files early: the page's start would ask for one after the other.

    PLAYGROUND_CODE names the `code` that does it, a release's: its modules are
    looked for where any build looks, CODE_MODULE_PATH among them. Without one
    the site is built all the same, and its playground says it cannot load.
    """
    code = os.environ.get("PLAYGROUND_CODE")
    if not code:
        print("No PLAYGROUND_CODE: the playground is left out")
        return ""
    subprocess.run(
        [code, "build", str(site_dir / "playground.code"), "--target", "wasm", "-o", str(dist_dir / "playground.wasm")],
        check=True,
    )
    # The home page's, by themselves: a visitor there downloads no playground.
    live = dist_dir / "live"
    shutil.rmtree(live, ignore_errors=True)
    live.mkdir(parents=True)
    # Every build writes the page's `host.mjs` beside the program, with what
    # that program links in it. The page has one, of `bench.code`, which links
    # what the others need.
    with tempfile.TemporaryDirectory() as made:
        build_pond(code, site_dir, Path(made))
        for name in ("lab", "quiz", "dish"):
            subprocess.run([code, "build", str(site_dir / f"{name}/{name}.code"), "--target", "wasm", "-o", f"{made}/{name}.wasm"], check=True)
        for built in Path(made).glob("*.wasm"):
            shutil.move(built, live)
    subprocess.run([code, "build", str(site_dir / "pond/bench.code"), "--target", "wasm", "-o", str(live / "bench.wasm")], check=True)
    return (
        '<link rel="modulepreload" href="host.mjs">'
        '<link rel="preload" href="playground.wasm" as="fetch" crossorigin>'
    )


def community_modules(repo_root: Path) -> list[dict]:
    """The modules other people publish, in the shape the catalog draws."""
    listed = json.loads((repo_root / "community/modules.json").read_text())["modules"]
    return [
        {
            "name": name,
            "version": entry["version"],
            "description": entry["description"],
            "handlers": entry["handlers"],
            "setup": None,
            "platforms": entry["platforms"],
            "runs": "both" if len(entry["platforms"]) > 1 and "wasm32" in entry["platforms"]
                    else "browser" if "wasm32" in entry["platforms"] else "machine",
            "test_double": False,
            "readme": "",
            "community": entry["manifest"].split("/releases/")[0],
        }
        for name, entry in listed.items()
    ]


def module_pages(repo_root: Path, index: dict) -> dict:
    """What each module of the release takes and answers, as `code doc` says it.

    CODE_CLI names the `code` to ask. Without one there are no such pages, and
    the catalog links none. A module's contract is the release's own: read
    from its tag, not from this checkout, which may be ahead of it.
    """
    cli = os.environ.get("CODE_CLI")
    if not cli:
        return {}
    tag = f"v{index['version']}"
    git = ["git", "-C", str(repo_root)]
    if subprocess.run([*git, "rev-parse", "-q", "--verify", f"refs/tags/{tag}"], capture_output=True).returncode:
        subprocess.run([*git, "fetch", "-q", "--depth", "1", "origin", f"refs/tags/{tag}:refs/tags/{tag}"], check=True)
    pages = {}
    with tempfile.TemporaryDirectory() as scratch:
        for module in index["modules"]:
            name = module["name"]
            contract = subprocess.run(
                [*git, "show", f"{tag}:crates/modules/{name}/contract.json"], check=True, capture_output=True,
            ).stdout
            manifest = Path(scratch) / f"{name}.json"
            manifest.write_text(json.dumps({
                "name": name, "version": module["version"], "abi_version": 2, "setup": module["setup"],
                "platforms": {}, "capabilities": json.loads(contract),
            }))
            pages[name] = subprocess.run(
                [cli, "doc", str(manifest), "--fragment", "-o", "-"], check=True, capture_output=True, text=True,
            ).stdout
    return pages


SITE = "https://code.codeloves.me/"


# The files of ours that the pages load.
PAGE_FILES = ["site.css", "navigation.css", "navigation.js", "lesson.mjs", "catalog.mjs", "home.mjs", "learn.mjs", "showcase.mjs"]


def with_marks(page: str, marks: dict) -> str:
    """Each of our files is asked for by what is in it: a browser that kept the
    one from before a release would show the new page with the old styles."""
    def marked(found):
        name = found["name"]
        return f'{found["before"]}{name}?v={marks[name]}"' if name in marks else found[0]
    return re.sub(r'(?P<before>(?:href|src)="(?:/|(?:\.\./)*))(?P<name>[\w-]+\.(?:css|m?js))"', marked, page)


def address(route):
    return SITE + ("" if route == "index.html" else route)


def write_addresses(site_dir, dist_dir, pages):
    """The sitemap, and what keeps a link written down today working.

    addresses.json names the pages whose address is promised; test_build.py
    fails when one is missing. A page that has to move is listed under
    "moved", old address to new, and its old address forwards.
    """
    moved = json.loads((site_dir / "addresses.json").read_text())["moved"]
    for old, new in moved.items():
        there = html.escape(address(new))
        page = dist_dir / old
        page.parent.mkdir(parents=True, exist_ok=True)
        page.write_text(
            '<!doctype html>\n<html lang="en">\n<meta charset="utf-8">\n<title>This page has moved</title>\n'
            f'<link rel="canonical" href="{there}">\n<meta http-equiv="refresh" content="0; url={there}">\n'
            f'<p>This page is now at <a href="{there}">{there}</a>.</p>\n</html>\n'
        )
    entries = "".join(f"  <url><loc>{html.escape(address(name + '.html'))}</loc></url>\n" for name in sorted(pages) if name != "404")
    (dist_dir / "sitemap.xml").write_text(
        '<?xml version="1.0" encoding="UTF-8"?>\n'
        f'<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n{entries}</urlset>\n'
    )
    (dist_dir / "robots.txt").write_text(f"User-agent: *\nAllow: /\nSitemap: {SITE}sitemap.xml\n")


def main() -> None:
    repo_root = Path(sys.argv[1])
    dist_dir = Path(sys.argv[2])
    site_dir = repo_root / "site"

    marks = {name: hashlib.sha256((site_dir / name).read_bytes()).hexdigest()[:10] for name in PAGE_FILES}
    version = engine_version(repo_root)
    # What the playground offers: each of `examples/`, as `gallery.json` orders
    # and names them. They print with `console`, which the page supplies.
    examples = [
        {"name": name, "title": title, "category": category, "description": description,
         "code": (site_dir / "examples" / f"{name}.code").read_text()}
        for category, name, title, description in json.loads((site_dir / "gallery.json").read_text())
    ]
    unlisted = {path.stem for path in site_dir.glob("examples/*.code")} - {example["name"] for example in examples}
    if unlisted:
        raise SystemExit(f"build.py: not in gallery.json: {', '.join(sorted(unlisted))}")

    # Escaping "</" guards against an example ever containing a "</script>"
    # substring, which would otherwise close the embedding <script> tag
    # early and corrupt the page.
    examples_json = json.dumps(examples).replace("</", "<\\/")

    dist_dir.mkdir(parents=True, exist_ok=True)
    by_name = {example["name"]: example for example in examples}
    demos = [
        {**by_name[demo["name"]], **demo}
        for demo in json.loads((site_dir / "demos.json").read_text())
    ]
    # One marked "home" is the home page's own; the playground features the rest.
    previews = [demo for demo in demos if not demo.get("home")]
    home = previews[0]
    failure = next(demo for demo in demos if demo["name"] == "failure_home")
    memory = next(preview for preview in previews if preview["name"] == "value_snapshot")
    layout = (site_dir / "layout.html").read_text()
    navigation = (site_dir / "navigation.html").read_text()
    footer = (site_dir / "footer.html").read_text()
    pages = {
        "index": (
            "home", "Code — built for reuse, compiled for performance",
            "A small language made to be read. Compose programs from modules that answer messages. Use the interpreter, compile to native code, or target WebAssembly.",
        ),
        "learn": (
            "learn", "Learn Code — start with a working program",
            "Run your first Code program in the browser, then explore the language and native CLI.",
        ),
        "playground": (
            "playground", "Code playground — write and run",
            "Edit and run Code in your browser, and start from a short example.",
        ),
        "showcase": (
            "showcase", "Made with Code — applications you can open",
            "Applications built with Code, what the language does in each, a badge for yours and how to add it.",
        ),
        "docs": (
            "docs", "Code documentation — reference and integration",
            "Language reference, modules, CLI commands, WebAssembly embedding and native module authoring.",
        ),
        "modules": (
            "docs", "Code modules — install, link and reuse",
            "Install a published module, reuse your own handlers with private state, and choose native or browser capabilities.",
        ),
        "catalog": (
            "docs", "Code module catalog — every published module",
            "Search every module in the newest Code release: what it does, its handlers, where it runs and how to install it.",
        ),
        "execution": (
            "docs", "How Code runs — interpreter, native builds and WebAssembly",
            "Choose cached native execution, bytecode interpretation or a compiled application. See the two ways Code runs with WebAssembly.",
        ),
        "memory": (
            "docs", "Code memory and values — share storage, preserve snapshots",
            "See independent value updates, automatic reference counting and copy-on-write in a short runnable Code example.",
        ),
        "ai": (
            "docs", "Code for AI — a language your AI can ask",
            "One page teaches it the language. Then it asks the program what it can do, whether it is right, what happened and what a change broke.",
        ),
        "compare": (
            "performance", "Code comparison — runtime, compilation and memory",
            "Compare Code v3.0.1 with C, Rust, JavaScript and Python through runtime, compile-time and memory charts, with complete measured results.",
        ),
    }
    # What GitHub Pages answers for an address there is no page at.
    pages["404"] = ("none", "Code — no such page", "There is no page at this address.")
    plan = load_plan(site_dir)
    # A reused preview/output directory must not retain a withdrawn lesson.
    for lesson in plan:
        if not lesson['ready']:
            (dist_dir / lesson['route']).unlink(missing_ok=True)
    lesson_pages = {lesson['route'][:-5]: lesson for lesson in plan if lesson['ready']}
    for name, lesson in lesson_pages.items():
        pages[name] = ('learn', f'Learn Code — {lesson["title"]}', lesson['goal'])
    index = json.loads(module_index())
    module_docs = module_pages(repo_root, index)
    for module in index["modules"]:
        if module["name"] in module_docs:
            module["page"] = f"modules/{module['name']}.html"
            pages[f"modules/{module['name']}"] = (
                "docs", f"{module['name']} — a module for Code",
                f"Every handler of the {module['name']} module, the fields it takes and what it answers. {module['description']}".strip(),
            )
    groups = reference.listed(repo_root)
    for _, listed in groups:
        for name, label, what in listed:
            pages[f"reference/{name}"] = ("docs", f"{label} — the Code reference", what[0].upper() + what[1:].replace("`", ""))
    playground_files = build_playground(site_dir, dist_dir)
    lesson_examples = []
    assets = lesson_assets(site_dir, home["code"], plan)
    for filename, (page, title, description) in pages.items():
        # "code" alone cannot be searched for; "codelovesme code" can.
        title += " · codelovesme code"
        if filename in lesson_pages:
            content, variants = render_lesson(site_dir, plan, lesson_pages[filename], previews, assets, by_name)
            lesson_examples.extend(variants)
        elif filename.startswith("reference/"):
            content = reference.page(repo_root, filename.removeprefix("reference/"), groups)
        elif filename.startswith("modules/"):
            name = filename.removeprefix("modules/")
            content = (
                '<header class="page-intro">\n  <p class="breadcrumb"><a href="__ROOT__learn.html">Learn</a> / <a href="__ROOT__docs.html">Docs</a> / '
                '<a href="__ROOT__modules.html">Modules</a> / '
                f'<a href="__ROOT__catalog.html#{name}">Catalog</a> / {name}</p>\n</header>\n'
                f'<section class="module-section module-doc">\n{module_docs[name]}</section>\n'
            )
        else:
            content = (site_dir / f"{filename}.html").read_text()
        # The home page and the playground are one thing each, not a text with parts.
        if page not in ("home", "playground", "none"):
            content = contents.beside(content)
        output = layout.replace("__CONTENT__", content)
        nav = navigation
        # The docs are behind Learn, and two of their pages stand in the menu by themselves.
        here = {"reference/why": "why", "catalog": "modules", "modules": "modules"}.get(
            filename, "modules" if filename.startswith("modules/") else {"docs": "learn"}.get(page, page)
        )
        for key in ["home", "why", "learn", "playground", "modules"]:
            nav = nav.replace(
                f"__CURRENT_{key.upper()}__",
                'aria-current="page"' if here == key else "",
            )
        scripts = ""
        if filename in lesson_pages:
            scripts = '<script type="module" src="__ROOT__lesson.mjs"></script>'
        if filename == "catalog":
            scripts = '<script type="module" src="catalog.mjs"></script>'
            output = output.replace("__MODULE_NEEDS__", module_needs.tiles(index["modules"]))
            output = output.replace("__STEP_LINK__", reference.coloured('link "math" as math'))
            output = output.replace("__STEP_USE__", reference.coloured("send Sqrt { value = 81 } to math get root"))
        if page == "playground":
            scripts = (
                '<script id="examples-data" type="application/json">'
                + examples_json
                + '</script>\n<script id="featured-data" type="application/json">'
                + json.dumps(previews).replace("</", "<\\/")
                + '</script>\n<script type="module">\n' + PLAYGROUND_START + '</script>'
            )
        replacements = {
            "__NAVIGATION__": nav, "__FOOTER__": footer,
            "__TITLE__": html.escape(title), "__DESCRIPTION__": html.escape(description),
            "__PAGE__": page, "__SCRIPTS__": scripts,
            "__CANONICAL__": address(filename + ".html"),
            "__ENGINE_VERSION__": html.escape(version),
            "__EXAMPLE_COUNT__": str(len(examples)),
            "__APPS__": (site_dir / "apps.html").read_text(),
            "__PLAYGROUND_FILES__": playground_files,
            "__FEATURED__": "".join(
                f'<button type="submit" name="example" value="{html.escape(preview["name"])}" class="pg-feature" '
                f'data-example="{html.escape(preview["name"])}" aria-pressed="false">{html.escape(preview["title"])}</button>'
                for preview in previews
            ),
            "__HOME_CODE__": html.escape(home["code"].strip()),
            "__GIVE__": ask.GIVE,
            "__HOME_OUTPUT__": html.escape(home["output"]),
            "__FAILURE_CODE__": reference.coloured(failure["code"].strip()),
            "__FAILURE_OUTPUT__": html.escape(failure["output"]),
            "__MODULE_COUNT__": str(len(index["modules"])),
            "__MEMORY_CODE__": html.escape(memory["code"].strip()),
            "__MEMORY_OUTPUT__": html.escape(memory["output"]),
        }
        if filename in ("compare", "index"):
            replacements.update(render_performance(repo_root))
        def source(path: str) -> str:
            return file_text((site_dir / path).read_text()).strip()

        if filename == "learn":
            replacements.update({
                "__QUESTION__": reference.coloured(source("quiz/question-1.code")),
                "__QUESTIONS__": "".join(f'<pre id="question-{n}">{html.escape(source(f"quiz/question-{n}.code"))}</pre>' for n in (1, 2, 3)),
            })
            output = output.replace("__SCRIPTS__", '<script type="module" src="learn.mjs"></script>')
        if filename == "showcase":
            replacements.update({
                "__GENES__": html.escape(source("dish/genes.code")), "__GENES_COLOURED__": reference.coloured(source("dish/genes.code")),
            })
            output = output.replace("__SCRIPTS__", '<script type="module" src="showcase.mjs"></script>')
        if filename == "index":
            install = (repo_root / "docs/reference/install.md").read_text()
            # The package manager's own line for each system, and then the same one for all.
            commands = {}
            for name in ("Linux", "macOS", "Windows"):
                section = re.search(rf"^## {name}\n(.*?)^## ", install, re.M | re.S)[1]
                commands[name], code_itself = re.findall(r"^```\w+\n(.*?)\n```", section, re.M | re.S)
                if code_itself != "cdlvsm install code":
                    raise SystemExit(f"build.py: {name} installs Code with {code_itself!r}")
            # A link line is shown while the part is pressed.
            pond = reference.coloured(source("pond/pond.code"))
            for part in POND_PARTS:
                line = reference.coloured(f'link "{part}"') + "\n"
                if line not in pond:
                    raise SystemExit(f"build.py: pond.code does not link {part}")
                pond = pond.replace(line, f'<span data-link="{part}">{line}</span>')
            replacements.update({
                "__POND__": pond,
                **{f"__{part.upper()}__": reference.coloured(source(f"pond/{part}.code")) for part in POND_PARTS},
                **{f"__BRIEF_{name.upper()}__": reference.coloured(source(f"brief/{name}.code")) for name in ("head", "talk", "wait", "failure", "restart", "values", "memory")},
                **{f"__SIX_{name.upper()}__": reference.coloured(source(f"six/{name}.code")) for name in ("values", "failure", "slow", "same", "style", "wall")},
                **{f"__INSTALL_{name.upper()}__": html.escape(command) for name, command in commands.items()},
            })
            scripts = '<script type="module" src="home.mjs"></script>'
            output = output.replace("__SCRIPTS__", scripts)
            replacements["__ASK__"] = ask.box(source)
        if filename == "ai":
            replacements["__ASK_ROWS__"] = ask.rows(source)
            replacements["__GENE_CODE__"] = reference.coloured(source("ai/gene.code"))
        if filename == "modules":
            replacements.update({
                f"__MODULE_{name}__": html.escape(file_text((site_dir / "module-examples" / path).read_text()))
                for name, path in MODULE_SNIPPETS.items()
            })
        if filename == "docs":
            replacements["__REFERENCE__"] = reference.overview(groups)
            glance = next(demo for demo in demos if demo["name"] == "language_at_a_glance")
            replacements["__GLANCE_CODE__"] = reference.coloured(glance["code"].strip())
            replacements["__GLANCE_OUTPUT__"] = html.escape(glance["output"])
        replacements['__LEARNING_PATH__'] = road(plan)
        # It is shown at whatever address was asked for, so its links start at the top.
        replacements['__ROOT__'] = "/" if filename == "404" else '../' * len(Path(filename).parent.parts)
        for placeholder, value in replacements.items():
            output = output.replace(placeholder, value)
        destination = dist_dir / f'{filename}.html'
        destination.parent.mkdir(parents=True, exist_ok=True)
        destination.write_text(with_marks(output, marks))

    write_addresses(site_dir, dist_dir, pages)

    asset_dir = dist_dir / 'lesson-examples'
    for old in asset_dir.rglob('*'):
        if old.is_file() and old.relative_to(asset_dir).as_posix() not in assets:
            old.unlink()
    for name, content in assets.items():
        destination = dist_dir / 'lesson-examples' / name
        destination.parent.mkdir(parents=True, exist_ok=True)
        destination.write_text(content)
    (dist_dir / "lesson-examples.json").write_text(json.dumps(lesson_examples, indent=2) + "\n")
    (dist_dir / "examples.json").write_text(json.dumps(examples, indent=2) + "\n")
    (dist_dir / "demos.json").write_text(json.dumps(previews, indent=2) + "\n")
    index["modules"] = index["modules"] + community_modules(repo_root)
    (dist_dir / "modules-index.json").write_text(json.dumps(index, indent=1) + "\n")
    # For an agent: the language in one file, and where that file is.
    shutil.copyfile(repo_root / "skills/code-language/SKILL.md", dist_dir / "agents.md")
    (dist_dir / "llms.txt").write_text(
        "# Code\n\n> A small programming language made to be read: programs are handlers that answer messages.\n\n"
        f"- [The language in one file]({SITE}agents.md): enough to write correct programs\n"
        f"- [Code for AI]({SITE}ai.html): what to ask of a program, and how Code answers\n"
        + "".join(f"- [{label}]({SITE}reference/{name}.html): {what}\n" for _, pages in groups for name, label, what in pages)
    )
    for name in PAGE_FILES:
        shutil.copyfile(site_dir / name, dist_dir / name)
    for asset in sorted([*site_dir.glob("*.png"), *site_dir.glob("*.svg")]):
        shutil.copyfile(asset, dist_dir / asset.name)
    shutil.copytree(repo_root / reference.HERE / "images", dist_dir / "reference/images", dirs_exist_ok=True)
    shutil.copytree(site_dir / "learn/pictures", dist_dir / "learn/pictures", dirs_exist_ok=True)
    for pictures in ("module-pictures", "page-pictures"):
        shutil.copytree(site_dir / pictures, dist_dir / pictures, dirs_exist_ok=True)
    shutil.copytree(site_dir / "module-examples", dist_dir / "module-examples", dirs_exist_ok=True)
    shutil.copytree(site_dir / "execution-examples", dist_dir / "execution-examples", dirs_exist_ok=True)
    print(f"Built {len(pages)} pages and {len(examples)} examples")


if __name__ == "__main__":
    main()
