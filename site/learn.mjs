// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
// Starts the questions of the Learn page, `quiz/quiz.code`, when they are near.
const near = new IntersectionObserver(seen => {
  if (!seen.some(one => one.isIntersecting)) return;
  near.disconnect();
  import("./live/host.mjs").then(({ runWasm }) => runWasm("live/quiz.wasm")).catch(error => console.error(error));
}, { rootMargin: "600px" });
near.observe(document.getElementById("quiz"));
