// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
// What can be played with on the home page is Code: `pond/` and `lab/`. This
// starts those two programs, and does what belongs to the page around them.
const start = name => import("./live/host.mjs").then(({ runWasm }) => runWasm(`live/${name}.wasm`)).catch(error => console.error(error));

start("bench");
const near = new IntersectionObserver(seen => {
  if (seen.some(one => one.isIntersecting)) { near.disconnect(); start("lab"); }
}, { rootMargin: "900px" });
// One of them may be jumped over.
for (const box of document.querySelectorAll(".play-box, .race-box, .three-grid")) near.observe(box);

// A drawing that nobody sees has no size, and its program waits.
const shown = new IntersectionObserver(seen => {
  for (const one of seen) one.target.classList.toggle("unseen", !one.isIntersecting);
});
for (const box of document.querySelectorAll(".pond, .dish, .race-box")) shown.observe(box);

// The visitor's own system first; Linux where it is none of the three.
const system = /Windows/.test(navigator.userAgent) ? "windows" : /Macintosh/.test(navigator.userAgent) ? "macos" : "linux";
document.querySelector(`[name=system][value=${system}]`).checked = true;

for (const button of document.querySelectorAll("[data-copies]")) button.addEventListener("click", async () => {
  const text = document.getElementById(button.dataset.copies).textContent;
  try { await navigator.clipboard.writeText(text); button.textContent = "Copied"; } catch { getSelection().selectAllChildren(document.getElementById(button.dataset.copies)); }
});
