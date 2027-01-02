# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
"""The list of a page's headings, beside it: the same on every page.

A heading leads by its own `id`, or by that of the section or article it opens.
One with neither is not listed.
"""

import re

PARTS = re.compile(
    r'<(?P<box>section|article|header)\b(?P<at>[^>]*)>|<(?P<level>h[23])\b(?P<own>[^>]*)>(?P<text>.*?)</(?P=level)>|(?P<end></header>)',
    re.S,
)


def named(attributes: str) -> str | None:
    found = re.search(r'\bid="([^"]+)"', attributes)
    return found and found[1]


def headings(content: str) -> list:
    """Each h2 with the h3s under it: (address, words, those under it)."""
    out, waiting, intro = [], None, False
    for part in PARTS.finditer(content):
        if part["end"]:
            intro = False
        elif part["box"] == "header":
            intro = True
        elif part["box"]:
            waiting = named(part["at"])
        elif not intro:
            there, waiting = named(part["own"]) or waiting, None
            words = re.sub(r"<[^>]+>", "", part["text"]).strip().removesuffix(".")
            if not there:
                continue
            if part["level"] == "h2":
                out.append((there, words, []))
            elif out:
                out[-1][2].append((there, words))
    return out


def beside(content: str) -> str:
    """The page with its list. One with a single part has none."""
    found = headings(content)
    if len(found) < 2:
        return content
    rows = []
    for there, words, under in found:
        inside = "".join(f'<li><a href="#{each}">{text}</a></li>' for each, text in under)
        rows.append(f'<li><a href="#{there}">{words}</a>' + (f"<ul>{inside}</ul>" if inside else "") + "</li>")
    return (
        '<div class="with-contents">\n'
        '<button class="contents-open" type="button" popovertarget="page-contents"><span>On this page</span></button>\n'
        '<nav class="page-contents" id="page-contents" popover aria-label="On this page">'
        f'<p>On this page</p>\n<ul>\n' + "\n".join(rows) + "\n</ul></nav>\n"
        f'<div class="page-body">{content}</div>\n</div>'
    )
