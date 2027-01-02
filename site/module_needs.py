# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
"""The published modules by what somebody needs, each need with its icon."""

import html

# Drawn on 24 by 24, in lines of the need's own colour.
NEEDS = [
    ("Text, numbers and time", "teal", '<path d="M4 7V5h11v2M9.5 5v11M7.5 16h4M15 12h6M18 12v7"/>', "strings math random regex time timer uuid"),
    ("Lists and formats", "violet", '<path d="M9 6h12M9 12h12M9 18h12M4 6h.01M4 12h.01M4 18h.01"/>', "arrays objects json csv xml markdown syntax"),
    ("Keep things", "amber", '<ellipse cx="12" cy="6" rx="8" ry="3"/><path d="M4 6v12c0 1.7 3.6 3 8 3s8-1.3 8-3V6M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3"/>', "fs json_store mongodb blob_fs blob_storage azure_blob cloud_drive vacuole"),
    ("Talk over the network", "pink", '<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3c5 5 5 13 0 18M12 3c-5 5-5 13 0 18"/>', "http_client http_server net_client net_server mqtt"),
    ("A page in the browser", "teal", '<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M3 9h18M6 6.5h.01M9 6.5h.01"/>', "dom canvas router storage indexeddb clipboard media telemetry"),
    ("Terminal and desktop", "violet", '<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M7 9l3 3-3 3M13 15h4"/>', "console tty pty window process git"),
    ("Reach people", "amber", '<rect x="3" y="5" width="18" height="14" rx="2"/><path d="M3 7l9 7 9-7"/>', "mailer azure_mailer ntfy"),
    ("Sign in and keep secrets", "pink", '<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4M12 15v2"/>', "oauth jwt crypto env"),
    ("AI and search", "teal", '<circle cx="11" cy="11" r="7"/><path d="M16 16l5 5M11 8v6M8 11h6"/>', "localai searchxng api_registry"),
    ("Programs inside programs", "violet", '<rect x="3" y="3" width="18" height="18" rx="2"/><rect x="8" y="8" width="8" height="8" rx="1"/>', "interpreter guest membrane"),
    ("Tests without the real thing", "amber", '<path d="M9 3h6M10 3v6l-5 9a2 2 0 0 0 2 3h10a2 2 0 0 0 2-3l-5-9V3M8 15h8"/>', "mongodb_mock blob_storage_mock cloud_drive_mock localai_mock mailer_mock oauth_mock git_mock"),
]


def tiles(modules):
    """A tile for each need that this release has a module for; one nobody placed is under More."""
    there = [module["name"] for module in modules if not module.get("community")]
    placed = {name for *_, names in NEEDS for name in names.split()}
    more = [name for name in there if name not in placed]
    needs = [*NEEDS, ("More", "pink", '<path d="M12 5v14M5 12h14"/>', " ".join(more))]
    drawn = []
    for title, colour, icon, names in needs:
        links = "".join(f'<li><a href="#{name}">{html.escape(name)}</a></li>' for name in names.split() if name in there)
        if links:
            drawn.append(
                f'<li class="need" style="--need: var(--{colour})"><svg viewBox="0 0 24 24" aria-hidden="true">{icon}</svg>'
                f'<h3>{title}</h3><ul>{links}</ul></li>'
            )
    drawn.append(
        '<li class="need" style="--need: var(--teal)"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 20l1-5L16 4l4 4L9 19zM13 7l4 4"/></svg>'
        "<h3>Something else</h3><p>Any file of handlers is a module. "
        '<a href="modules.html#reuse">Write yours</a>, in Code, C or Rust.</p></li>'
    )
    return '<ul class="needs">' + "".join(drawn) + "</ul>"
