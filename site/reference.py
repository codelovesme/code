# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
"""The reference's pages, from its files in docs/reference/.

README.md there is the list: its order, its groups and each page's one line.
This draws the Markdown those files use and refuses a shape it does not know,
so that nothing is shown wrong without a word.
"""

import html
import re
from pathlib import Path

HERE = "docs/reference"
PICTURES = Path(__file__).resolve().parents[1] / HERE
SOURCE = "https://github.com/codelovesme/code/blob/main/"


def slug(heading: str) -> str:
    """GitHub's name for a heading, so that one link works in both places."""
    return re.sub(r"[^\w\- ]", "", heading.strip().lower()).replace(" ", "-")


def target(link: str) -> str:
    """Where a link leads on the site."""
    if re.match(r"https?:", link) or link.startswith("#"):
        return link
    path, _, part = link.partition("#")
    part = f"#{part}" if part else ""
    if "/" not in path:
        return ("../docs.html#language-reference" if path == "README.md" else path.removesuffix(".md") + ".html") + part
    if not path.startswith("../../"):
        raise ValueError(f"a link leads out of the repository: {link}")
    return SOURCE + path.removeprefix("../../") + part


def inline(text: str) -> str:
    """Code spans first: what is in one is not Markdown."""
    kept = []

    def keep(drawn: str) -> str:
        kept.append(drawn)
        return f"\0{len(kept) - 1}\0"

    def code(match) -> str:
        inside = " ".join(match[2].split("\n"))
        if len(match[1]) > 1:
            inside = inside.strip(" ")
        return keep(f"<code>{html.escape(inside, quote=False)}</code>")

    def link(match) -> str:
        there = html.escape(target(match[2]))
        return keep(f'<a href="{there}">') + match[1] + keep("</a>")

    text = re.sub(r"(`+)(.+?)(?<!`)\1(?!`)", code, text, flags=re.S)
    text = re.sub(r"\[([^\[\]]+)\]\(([^)\s]+)\)", link, text)
    text = html.escape(text, quote=False)
    text = re.sub(r"\*\*(.+?)\*\*", r"<strong>\1</strong>", text, flags=re.S)
    text = re.sub(r"(?<![*\w])\*([^*\s][^*]*)\*(?![*\w])", r"<em>\1</em>", text)
    while "\0" in text:
        text = re.sub(r"\0(\d+)\0", lambda m: kept[int(m[1])], text)
    return text


WORDS = "and as assert base break continue core emit get if is link loop not null of or over return send this to true false type unlink"
PARTS = re.compile(r'(?P<st>"(?:\\.|[^"\\])*")|(?P<cm>\|.*)|\b(?P<kw>' + "|".join(WORDS.split()) + r")\b")


def coloured(program: str) -> str:
    """An example in the colours the site's other examples have."""
    out, end = [], 0
    for part in PARTS.finditer(program):
        out.append(html.escape(program[end : part.start()], quote=False))
        out.append(f'<span class="{part.lastgroup}">{html.escape(part[0], quote=False)}</span>')
        end = part.end()
    return "".join(out) + html.escape(program[end:], quote=False)


def cells(row: str) -> list:
    """A `\\|` is a bar in the cell, not the end of it."""
    return [cell.strip().replace("\\|", "|") for cell in re.split(r"(?<!\\)\|", row.strip()[1:-1])]


def table(rows: list) -> str:
    head, line, *body = rows
    if not re.fullmatch(r"\|(?:\s*:?-+:?\s*\|)+", line):
        raise ValueError(f"not a table: {head}")
    titles = "".join(f'<th scope="col">{inline(cell)}</th>' for cell in cells(head))
    # Its headings name it, for who hears the page: "Table" says nothing twice.
    named = html.escape(", ".join(cell.replace("`", "") for cell in cells(head) if cell))
    drawn = "\n".join(
        "<tr>" + "".join(f"<td>{inline(cell)}</td>" for cell in cells(row)) + "</tr>" for row in body
    )
    return (
        f'<div class="module-table-wrap" tabindex="0" role="region" aria-label="Table: {named}">'
        f'<table class="module-table">\n<thead><tr>{titles}</tr></thead>\n<tbody>\n{drawn}\n</tbody></table></div>'
    )


ITEM = re.compile(r"(-|\d+\.) (.*)")


def blocks(lines: list):
    """Each block of a page: its tag and its drawing."""
    at = 0
    while at < len(lines):
        line = lines[at]
        if not line.strip() or re.fullmatch(r"<!--.*-->", line):
            at += 1
        elif fence := re.fullmatch(r"```(\S+)( .*)?", line):
            end = lines.index("```", at + 1)
            text = "\n".join(lines[at + 1 : end])
            text = coloured(text) if fence[1] == "code" else html.escape(text, quote=False)
            marked = (fence[2] or "").strip()
            note = '<p class="reference-note">This one fails, on purpose:</p>\n' if marked == "fails" else ""
            drawn = f'{note}<pre class="codeblock" tabindex="0"><code>{text}</code></pre>'
            at = end + 1
            if fence[1] == "js":
                # The familiar form, beside the Code that comes next.
                (_, code), *_ = blocks(lines[at : lines.index("```", at + 2) + 1])
                at = lines.index("```", at + 2) + 1
                drawn = (
                    '<div class="reference-pair">'
                    f"<div><p>JavaScript</p>{drawn}</div>\n<div><p>Code</p>{code}</div></div>"
                )
            yield "pre", drawn
        elif heading := re.fullmatch(r"(#{1,4}) (.+)", line):
            level = len(heading[1])
            plain = heading[2].replace("`", "")
            yield f"h{level}", (plain, f'<h{level} id="{slug(plain)}">{inline(heading[2])}</h{level}>')
            at += 1
        elif picture := re.fullmatch(r"!\[(.+)\]\((images/[\w-]+\.svg)\)", line):
            wide, high = re.search(r'viewBox="0 0 (\d+) (\d+)"', (PICTURES / picture[2]).read_text()).groups()
            yield "img", (
                f'<p class="reference-picture"><img src="{picture[2]}" width="{wide}" height="{high}" '
                f'alt="{html.escape(picture[1])}" /></p>'
            )
            at += 1
        elif line.startswith("|"):
            end = at
            while end < len(lines) and lines[end].startswith("|"):
                end += 1
            yield "table", table(lines[at:end])
            at = end
        elif item := ITEM.fullmatch(line):
            tag = "ul" if item[1] == "-" else "ol"
            drawn = []
            while at < len(lines) and (item := ITEM.fullmatch(lines[at])) and (item[1] == "-") == (tag == "ul"):
                inside = " " * (len(item[1]) + 1)
                body = [item[2]]
                at += 1
                while at < len(lines) and (lines[at].startswith(inside) or not lines[at].strip()):
                    body.append(lines[at][len(inside) :])
                    at += 1
                parts = [shape for _, shape in blocks(body)]
                # An item of one paragraph is that paragraph's text.
                if len(parts) == 1:
                    parts = [parts[0].removeprefix("<p>").removesuffix("</p>")]
                drawn.append(f"<li>{''.join(parts)}</li>")
            yield tag, f"<{tag}>\n" + "\n".join(drawn) + f"\n</{tag}>"
        elif re.match(r"\s|>|<|```|#|!\[|\* ", line):
            raise ValueError(f"the reference's pages do not draw this: {line}")
        else:
            end = at
            while end < len(lines) and lines[end].strip() and not re.match(r"```|\||- |#{1,4} ", lines[end]):
                end += 1
            text = "\n".join(lines[at:end])
            # A paragraph that is all bold is what the part has to say, in one line.
            claim = ' class="reference-claim"' if re.fullmatch(r"\*\*[^*]+\*\*", text) else ""
            yield "p", f"<p{claim}>{inline(text)}</p>"
            at = end


def listed(root: Path) -> list:
    """The groups of docs/reference/README.md, each with its pages."""
    groups = []
    for line in (root / HERE / "README.md").read_text().splitlines():
        if group := re.fullmatch(r"\*\*(.+)\*\*", line):
            groups.append((group[1], []))
        elif page := re.fullmatch(r"- \[(.+)\]\((.+)\.md\): (.+)", line):
            groups[-1][1].append((page[2], page[1], page[3]))
    names = {name for _, pages in groups for name, _, _ in pages}
    files = {path.stem for path in (root / HERE).glob("*.md")} - {"README"}
    if names != files:
        raise ValueError(f"docs/reference/README.md does not list exactly its files: {sorted(names ^ files)}")
    return groups


def overview(groups: list) -> str:
    """The list, for the documentation page."""
    out = []
    for title, pages in groups:
        rows = "\n".join(
            f'<li><a href="reference/{name}.html">{html.escape(label)}</a><p>{inline(what[0].upper() + what[1:])}</p></li>'
            for name, label, what in pages
        )
        out.append(f'<h3>{html.escape(title)}</h3>\n<ul class="reference-list">\n{rows}\n</ul>')
    return "\n".join(out)


def page(root: Path, name: str, groups: list) -> str:
    source = (root / HERE / f"{name}.md").read_text()
    drawn = list(blocks(source.splitlines()))
    kind, (title, _) = drawn[0]
    if kind != "h1" or any(kind == "h1" for kind, _ in drawn[1:]):
        raise ValueError(f"{name}.md starts with its one title")
    body = "\n".join(shape[1] if kind.startswith("h") else shape for kind, shape in drawn[1:])
    order = [(each, label) for _, pages in groups for each, label, _ in pages]
    at = [each for each, _ in order].index(name)
    around = ""
    if at > 0:
        around += f'<a href="{order[at - 1][0]}.html">← {html.escape(order[at - 1][1])}</a>'
    if at + 1 < len(order):
        around += f'<a href="{order[at + 1][0]}.html">{html.escape(order[at + 1][1])} →</a>'
    return (
        '<header class="page-intro">\n'
        f'  <p class="breadcrumb"><a href="__ROOT__learn.html">Learn</a> / <a href="__ROOT__docs.html">Docs</a> / {html.escape(title)}</p>\n'
        f"  <h1>{html.escape(title)}</h1>\n</header>\n"
        '<section class="reference-page">\n'
        + body
        + f'\n<nav class="section-links" aria-label="The reference">{around}</nav>\n'
        f'<p class="reference-note">This page is <a href="{SOURCE}{HERE}/{name}.md">a file in the repository</a>, '
        "where every example in it is run.</p>\n</section>\n"
    )
