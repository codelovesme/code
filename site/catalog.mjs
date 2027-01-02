// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
// The module catalog: every module of the newest release, from the
// modules-index.json the release itself published (copied in when the site
// is built). Nothing is asked of anyone while the page is open.

const query = document.getElementById("catalog-query");
const list = document.getElementById("catalog-list");
const detail = document.getElementById("catalog-detail");
const count = document.getElementById("catalog-count");
const filters = [...document.querySelectorAll(".catalog-filters button")];

let index = { version: "", modules: [] };
let filter = "all";
let chosen = null;

const el = (tag, attrs = {}, ...children) => {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(attrs)) {
    if (key === "class") node.className = value;
    else if (key.startsWith("on")) node.addEventListener(key.slice(2), value);
    else node.setAttribute(key, value);
  }
  for (const child of children.flat()) {
    if (child !== null && child !== undefined && child !== false) node.append(child);
  }
  return node;
};

const where = (m) => {
  if (m.community) return "Community";
  if (m.test_double) return "Test double";
  if (m.runs === "browser") return "Browser";
  if (m.runs === "both") return "Machine and browser";
  return "Machine";
};

// A README's Markdown, drawn with the few shapes module READMEs use:
// headings, fenced code, lists of handlers, lists, tables, paragraphs, `code`,
// **bold**, [links](…). Built from nodes, never from HTML strings.
const inline = (text) => {
  const out = [];
  const pattern = /(`[^`]+`|\*\*[^*]+\*\*|\[[^\]]+\]\([^)]+\))/g;
  let last = 0;
  for (const found of text.matchAll(pattern)) {
    if (found.index > last) out.push(text.slice(last, found.index));
    const piece = found[0];
    if (piece.startsWith("`")) out.push(el("code", {}, piece.slice(1, -1)));
    else if (piece.startsWith("**")) out.push(el("strong", {}, piece.slice(2, -2)));
    else {
      const [, label, href] = piece.match(/\[([^\]]+)\]\(([^)]+)\)/);
      const safe = /^(https?:|#|\.{0,2}\/)/.test(href) ? href : null;
      out.push(safe ? el("a", { href: safe }, label) : label);
    }
    last = found.index + piece.length;
  }
  if (last < text.length) out.push(text.slice(last));
  return out;
};

// A module's handlers, as its README lists them: one to an entry, what it takes
// before the arrow and what it answers after, lined up with spaces for a wide
// page. Answers the entries, or null for a block that is something else.
const contract = (lines) => {
  const entries = [];
  for (const line of lines) {
    if (line.trim() === "") continue;
    if (/^[A-Z]/.test(line)) entries.push(line.trim());
    else if (entries.length === 0) return null;
    else {
      // A note that goes on repeats its bar on the next line.
      const goesOn = /[,;]$/.test(entries.at(-1));
      entries.push(entries.pop() + " " + (goesOn ? line.trim().replace(/^\|\s*/, "") : line.trim()));
    }
  }
  if (entries.length === 0 || !entries.every((entry) => entry.includes("→"))) return null;
  return entries.map((entry) => {
    const text = entry.replace(/\s+/g, " ");
    const arrow = text.indexOf("→");
    const answer = text.slice(arrow + 1).trim();
    const end = answerEnd(answer);
    // A bar or a dot before a remark only kept it apart from the answer; a bar
    // before another particle with fields, or an Exception, says "or".
    const note = answer.slice(end).trim()
      .replace(/^\|\s*(?=Exception\b|[A-Z]\w* \{ )/, "or ")
      .replace(/^[·|]\s*/, "");
    return { takes: text.slice(0, arrow).trim(), answers: answer.slice(0, end).trim(), note };
  });
};

// Where the answer's own particle ends: at the brace that closes it, or, for
// one written without fields, at the first remark.
const answerEnd = (answer) => {
  if (/^[A-Z]\w*( \/ [A-Z]\w*)* \{/.test(answer)) {
    let depth = 0;
    for (let i = 0; i < answer.length; i++) {
      if (answer[i] === "{") depth++;
      if (answer[i] === "}" && --depth === 0) return i + 1;
    }
  }
  const remark = answer.search(/ [|·] /);
  return remark < 0 ? answer.length : remark;
};

// A particle's name, its fields, and the mark of a field that may be left out.
// The last field keeps the closing brace with it, on whichever line it lands.
const particle = (text) => {
  const last = text.match(/\S+ \}$/);
  return last
    ? [...pieces(text.slice(0, last.index)), el("span", { class: "contract-field" }, pieces(last[0]))]
    : pieces(text);
};

const pieces = (text) =>
  text.split(/(\b[A-Z]\w*(?= \{)|^[A-Z]\w*|\w+\?)/).filter(Boolean).map((piece) => {
    if (/^[A-Z]\w*$/.test(piece)) return el("span", { class: "contract-name" }, piece);
    if (/^\w+\?$/.test(piece)) return el("span", { class: "contract-field" }, piece.slice(0, -1), el("span", { class: "contract-optional" }, "?"));
    return piece;
  });

const contractList = (entries) => [
  el("ul", { class: "catalog-contract" }, entries.map(({ takes, answers, note }) =>
    el("li", {},
      el("code", { class: "contract-takes" }, particle(takes)),
      el("code", { class: "contract-answers" }, el("span", { class: "contract-arrow" }, "→ "), particle(answers)),
      note ? el("span", { class: "contract-note" }, note) : null,
    ))),
  entries.some(({ takes }) => /\w\?/.test(takes)) ? el("p", { class: "contract-key" }, el("span", { class: "contract-optional" }, "?"), " may be left out") : null,
].filter(Boolean);

const cells = (row) =>
  row.trim().replace(/^\|/, "").replace(/\|$/, "").split(/(?<!\\)\|/).map((cell) => cell.trim().replaceAll("\\|", "|"));

const table = (rows) => {
  const [head, , ...body] = rows.map(cells);
  return el("div", { class: "catalog-table", tabindex: "0" }, el("table", {},
    el("thead", {}, el("tr", {}, head.map((cell) => el("th", { scope: "col" }, inline(cell))))),
    el("tbody", {}, body.map((row) => el("tr", {}, row.map((cell) => el("td", {}, inline(cell)))))),
  ));
};

const markdown = (source) => {
  const root = el("div", { class: "catalog-readme" });
  const lines = source.split("\n");
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    if (line.startsWith("```")) {
      const code = [];
      i++;
      while (i < lines.length && !lines[i].startsWith("```")) code.push(lines[i++]);
      i++;
      const entries = line.trim() === "```" ? contract(code) : null;
      if (entries) root.append(...contractList(entries));
      else root.append(el("pre", { class: "codeblock" }, el("code", {}, code.join("\n"))));
      continue;
    }
    const heading = line.match(/^(#{1,4})\s+(.*)$/);
    if (heading) {
      // The README's own title is the detail's heading already.
      const level = Math.min(6, heading[1].length + 2);
      root.append(el("h" + level, {}, inline(heading[2])));
      i++;
      continue;
    }
    if (/^\s*[-*]\s+/.test(line)) {
      const items = [];
      while (i < lines.length && /^\s*[-*]\s+/.test(lines[i])) {
        let item = lines[i++].replace(/^\s*[-*]\s+/, "");
        while (i < lines.length && /^\s{2,}\S/.test(lines[i]) && !/^\s*[-*]\s+/.test(lines[i])) item += " " + lines[i++].trim();
        items.push(el("li", {}, inline(item)));
      }
      root.append(el("ul", {}, items));
      continue;
    }
    if (line.startsWith("|")) {
      const rows = [];
      while (i < lines.length && lines[i].startsWith("|")) rows.push(lines[i++]);
      if (rows.length > 2 && /^[|\s:-]+$/.test(rows[1])) root.append(table(rows));
      else root.append(el("pre", { class: "codeblock" }, el("code", {}, rows.join("\n"))));
      continue;
    }
    if (line.trim() === "") {
      i++;
      continue;
    }
    const para = [];
    while (i < lines.length && lines[i].trim() !== "" && !/^(#{1,4}\s|```|\s*[-*]\s|\|)/.test(lines[i])) para.push(lines[i++]);
    root.append(el("p", {}, inline(para.join(" "))));
  }
  return root;
};

const copyButton = (text) =>
  el("button", {
    type: "button",
    class: "catalog-copy",
    onclick: async (e) => {
      try {
        await navigator.clipboard.writeText(text);
        e.target.textContent = "Copied";
      } catch {
        e.target.textContent = "Select and copy";
      }
      setTimeout(() => (e.target.textContent = "Copy"), 1500);
    },
  }, "Copy");

const wide = () => !window.matchMedia("(max-width: 860px)").matches;

// `asked` is false for the one that is open before anybody has chosen.
const showDetail = (m, asked = true) => {
  chosen = m.name;
  detail.hidden = false;
  detail.replaceChildren();
  const browserOnly = m.runs === "browser";
  const install = browserOnly
    ? `cdlvsm code install ${m.name} --platform wasm32`
    : `cdlvsm code install ${m.name}`;
  const link = `link "${m.name}" as ${m.name}`;
  detail.append(...[
    el("h2", {}, m.name),
    el("p", { class: "catalog-lede" }, inline(m.description || "")),
    m.runs === "both" ? el("p", { class: "catalog-note" }, "On a machine install as below; for a browser build add ", el("code", {}, "--platform wasm32"), ".") : null,
    el("dl", { class: "catalog-facts" },
      el("dt", {}, "Version"), el("dd", {}, m.version),
      m.community ? [el("dt", {}, "Published by"), el("dd", {}, m.community.split("/")[3] + ", not by the Code project")] : null,
      el("dt", {}, "Runs"), el("dd", {}, where({ ...m, community: null })),
      el("dt", {}, "Platforms"), el("dd", {}, m.platforms.join(", ")),
      m.setup ? [el("dt", {}, "First send"), el("dd", {}, el("code", {}, m.setup))] : null,
    ),
    el("h3", {}, "Install"),
    el("div", { class: "catalog-command" }, el("pre", { class: "codeblock" }, el("code", {}, install)), copyButton(install)),
    el("div", { class: "catalog-command" }, el("pre", { class: "codeblock" }, el("code", {}, link)), copyButton(link)),
    el("h3", {}, `Handlers (${m.handlers.length})`),
    el("ul", { class: "catalog-handlers" }, m.handlers.map((h) => el("li", {}, m.page ? el("a", { href: `${m.page}#${h}` }, el("code", {}, h)) : el("code", {}, h)))),
    m.page ? el("p", {}, el("a", { href: m.page }, "What each takes and answers →")) : null,
    m.readme ? [el("h3", {}, "README"), markdown(m.readme.replace(/^#[^\n]*\n/, ""))] : null,
    el("p", { class: "catalog-source" },
      m.community ? el("a", { href: m.community }, "Its repository on GitHub") : [
        el("a", { href: `https://github.com/codelovesme/code/tree/v${m.version}/crates/modules/${m.name}` }, "Source on GitHub"),
        " · ",
        el("a", { href: `https://github.com/codelovesme/code/releases/tag/v${m.version}` }, `Release v${m.version}`),
      ],
    ),
  ].flat().filter(Boolean));
  for (const item of list.querySelectorAll("button")) item.setAttribute("aria-current", item.dataset.name === m.name ? "true" : "false");
  if (!asked) return;
  try { history.replaceState(null, "", "#" + m.name); } catch {}
  if (!wide()) detail.scrollIntoView({ behavior: "smooth", block: "start" });
};

const matches = (m, words) => {
  if (filter === "machine" && m.runs === "browser") return false;
  if (filter === "machine" && m.test_double) return false;
  if (filter === "browser" && m.runs === "machine") return false;
  if (filter === "test" && !m.test_double) return false;
  if (filter === "community" && !m.community) return false;
  const hay = (m.name + " " + m.description + " " + m.handlers.join(" ")).toLowerCase();
  return words.every((w) => hay.includes(w));
};

const draw = () => {
  const words = query.value.toLowerCase().split(/\s+/).filter(Boolean);
  const shown = index.modules.filter((m) => matches(m, words));
  list.replaceChildren(
    ...shown.map((m) =>
      el("li", {},
        el("button", { type: "button", "data-name": m.name, "aria-current": m.name === chosen ? "true" : "false", onclick: () => showDetail(m) },
          el("span", { class: "catalog-name" }, m.name),
          el("span", { class: "catalog-kind" }, where(m)),
          el("span", { class: "catalog-desc" }, inline(m.description || "")),
        ),
      ),
    ),
  );
  const all = index.modules.some((m) => m.community)
    ? `modules: Code v${index.version} and the community's`
    : `modules in Code v${index.version}`;
  count.textContent = shown.length === index.modules.length
    ? `${shown.length} ${all}`
    : `${shown.length} of ${index.modules.length} ${all}`;
  if (shown.length === 0) list.append(el("li", { class: "catalog-empty" }, filter === "community" && words.length === 0
    ? ["None listed yet. ", el("a", { href: "https://github.com/codelovesme/code/blob/main/community/README.md" }, "List yours"), "."]
    : "No module matches. Try a handler name, like Send or Parse."));
};

query.addEventListener("input", draw);
for (const button of filters) {
  button.addEventListener("click", () => {
    filter = button.dataset.filter;
    for (const other of filters) other.setAttribute("aria-pressed", other === button ? "true" : "false");
    draw();
  });
}

// `catalog.html#net_client` opens that module, on arrival and when the
// address changes to another one.
const openAsked = () => {
  const asked = decodeURIComponent(location.hash.slice(1));
  const found = index.modules.find((m) => m.name === asked);
  if (!found) return;
  showDetail(found);
  document.getElementById("catalog").scrollIntoView();
};
window.addEventListener("hashchange", openAsked);

fetch("modules-index.json")
  .then((r) => (r.ok ? r.json() : Promise.reject(new Error(String(r.status)))))
  .then((loaded) => {
    index = loaded;
    draw();
    openAsked();
    const first = index.modules.find((m) => m.name === "console") ?? index.modules[0];
    if (!chosen && first && wide()) showDetail(first, false);
  })
  .catch(() => {
    count.textContent = "The catalog could not be loaded. Every module is also listed on the release page on GitHub.";
  });
