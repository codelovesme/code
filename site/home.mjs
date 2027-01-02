// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
// Starts the home page's three Code programs, each when it is near or wanted:
// the page is there to read before either has arrived.
const start = name => import("./live/host.mjs").then(({ runWasm }) => runWasm(`live/${name}.wasm`)).catch(error => console.error(error));
const once = run => { let going; return () => going ??= run(); };

for (const [name, place] of [["shop", "shop"], ["game", "game"]]) {
  const run = once(() => start(name));
  new IntersectionObserver((seen, watcher) => {
    if (seen.some(one => one.isIntersecting)) { watcher.disconnect(); run(); }
  }, { rootMargin: "600px" }).observe(document.getElementById(place));
}

// Who heard the order lights up. The program draws; this only points at it.
if (!matchMedia("(prefers-reduced-motion: reduce)").matches)
  for (const card of document.querySelectorAll(".shop-card"))
    new MutationObserver(() => card.animate([{ borderColor: "#5eead4", background: "#16313a" }, {}], { duration: 1100, easing: "ease-out" }))
      .observe(card, { childList: true, subtree: true, characterData: true });

const editor = once(() => start("home"));
const box = document.getElementById("try");
for (const wanted of ["pointerdown", "focusin"]) box.addEventListener(wanted, editor, { once: true });
// By itself where the network is not a narrow or a metered one.
const network = navigator.connection;
if (!network?.saveData && !/2g|3g/.test(network?.effectiveType ?? "")) {
  const idle = globalThis.requestIdleCallback ?? (run => setTimeout(run, 800));
  if (document.readyState === "complete") idle(editor); else addEventListener("load", () => idle(editor), { once: true });
}

// The visitor's own system first; Linux where it is none of the three.
const system = /Windows/.test(navigator.userAgent) ? "windows" : /Macintosh/.test(navigator.userAgent) ? "macos" : "linux";
document.querySelector(`[name=system][value=${system}]`).checked = true;

for (const button of document.querySelectorAll("[data-copies]")) button.addEventListener("click", async () => {
  const text = document.getElementById(button.dataset.copies).textContent;
  try { await navigator.clipboard.writeText(text); button.textContent = "Copied"; } catch { getSelection().selectAllChildren(document.getElementById(button.dataset.copies)); }
});
