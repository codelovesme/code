// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
// Preserve published homepage anchors and source shares after the page split.
function followLegacyLink() {
  if (document.body.dataset.page !== "home") return;
  const routes = {
    "#playground": "playground.html#playground",
    "#examples": "playground.html#examples",
    "#packages": "docs.html#packages",
    "#built-with-code": "showcase.html#applications",
    "#features": "docs.html#features",
  };
  const destination = location.hash.startsWith("#src=")
    ? "playground.html" + location.hash
    : routes[location.hash];
  if (!destination) return;
  const target = new URL(destination, location.href);
  target.search = location.search;
  location.replace(target);
}
followLegacyLink();
window.addEventListener("hashchange", followLegacyLink);

// A link to a part that is folded in finds it open.
function unfold() {
  document.getElementById(decodeURIComponent(location.hash.slice(1)))?.querySelector(":scope > details")?.setAttribute("open", "");
}
if (location.hash) unfold();
addEventListener("hashchange", unfold);

// A button that copies what it names; where that is refused, it is selected instead.
for (const button of document.querySelectorAll("[data-copies]")) button.addEventListener("click", async () => {
  const text = document.getElementById(button.dataset.copies).textContent;
  try { await navigator.clipboard.writeText(text); button.textContent = "Copied"; } catch { getSelection().selectAllChildren(document.getElementById(button.dataset.copies)); }
});

// The list of the page's headings says which one is being read, and closes once one is chosen.
const listed = document.getElementById("page-contents");
if (listed) {
  const links = [...listed.querySelectorAll("a")];
  const parts = links.map(link => document.getElementById(decodeURIComponent(link.hash.slice(1))));
  let waiting = false, reading = null;
  function follow() {
    waiting = false;
    const atEnd = innerHeight + scrollY >= document.documentElement.scrollHeight - 2;
    let now = 0;
    parts.forEach((part, at) => { if (part.getBoundingClientRect().top <= 60) now = at; });
    // The last parts of a page may be too short to reach the top.
    if (atEnd) now = Math.max(now, parts.findLastIndex(part => part.id === location.hash.slice(1)));
    if (links[now] === reading) return;
    reading?.removeAttribute("aria-current");
    reading = links[now];
    reading.setAttribute("aria-current", "true");
    for (const row of listed.querySelectorAll("li")) row.classList.toggle("here", row.contains(reading));
    const seen = listed.getBoundingClientRect(), row = reading.getBoundingClientRect();
    if (row.top < seen.top || row.bottom > seen.bottom) listed.scrollTop += row.top - seen.top - seen.height / 3;
  }
  const soon = () => { if (!waiting) { waiting = true; requestAnimationFrame(follow); } };
  addEventListener("scroll", soon, { passive: true });
  addEventListener("resize", soon);
  addEventListener("hashchange", soon);
  listed.addEventListener("toggle", soon);
  listed.addEventListener("click", event => { if (event.target.closest("a") && listed.matches(":popover-open")) listed.hidePopover(); });
  listed.classList.add("follows");
  follow();
}
