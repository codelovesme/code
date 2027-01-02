// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
// Starts the game on the Made with Code page, `dish/dish.code`, when it is near.
const box = document.querySelector(".play-box");
const near = new IntersectionObserver(seen => {
  if (!seen.some(one => one.isIntersecting)) return;
  near.disconnect();
  import("./live/host.mjs").then(({ runWasm }) => runWasm("live/dish.wasm")).catch(error => console.error(error));
}, { rootMargin: "600px" });
near.observe(box);

// A drawing that nobody sees has no size, and its program waits.
new IntersectionObserver(seen => {
  for (const one of seen) one.target.classList.toggle("unseen", !one.isIntersecting);
}).observe(box);
