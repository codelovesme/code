// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
// The page's half of `random`: where to start, once. Every draw is the module's.
(_ctx) => ["random", (particle) => {
  if (particle._class !== "Beginning") return null;
  const [high, low] = globalThis.crypto.getRandomValues(new Uint32Array(2));
  return { _class: "BeginningResult", high, low };
}]
