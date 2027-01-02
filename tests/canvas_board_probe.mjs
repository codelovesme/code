// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
// The probe for tests/canvas_board.rs: a board under node, with a canvas that
// records what was painted — the line under a finger, closer by two fingers,
// what is rubbed out, and a file written in strips.
import { readFileSync } from "node:fs";
const half = new Function("return (" + readFileSync(process.argv[2], "utf8") + ")")();
const check = (what, got, want) => {
  if (JSON.stringify(got) !== JSON.stringify(want)) {
    console.error(`${what}: got ${JSON.stringify(got)}, wanted ${JSON.stringify(want)}`);
    process.exit(1);
  }
};
// Until so many answers have come: a slow machine takes its time.
const settle = (ms = 30) => new Promise((r) => setTimeout(r, ms));
const heard = async (many) => { for (let i = 0; i < 500 && fired.length < many; i++) await settle(10); };

const calls = [];
class Context {
  constructor(canvas) { this.canvas = canvas; }
  getImageData(_x, _y, w, h) { return { data: new Uint8ClampedArray(w * h * 4).fill(200) }; }
  measureText(text) { return { width: text.length * 10 }; }
  set globalCompositeOperation(v) { calls.push(["mix", v]); }
  set font(v) { calls.push(["font", v]); }
}
for (const name of ["save", "restore", "setTransform", "transform", "clearRect", "fillRect", "strokeRect", "beginPath", "rect", "clip", "fill", "stroke", "moveTo", "lineTo", "quadraticCurveTo", "drawImage", "fillText", "strokeText"]) {
  Context.prototype[name] = function (...args) { calls.push([name, ...args]); };
}
const made = [];
const element = (tag) => {
  if (tag === "img") return { naturalWidth: 0, naturalHeight: 0, async decode() { const m = /^(\d+)x(\d+)/.exec(await (await fetch(this.src)).text()); if (!m) throw new Error("not a picture"); [this.naturalWidth, this.naturalHeight] = [Number(m[1]), Number(m[2])]; } };
  const canvas = { width: 0, height: 0, style: {}, listeners: {}, rect: { left: 0, top: 0, width: 400, height: 400 } };
  const context = new Context(canvas);
  made.push(canvas);
  return Object.assign(canvas, {
    getContext: () => context,
    getBoundingClientRect: () => canvas.rect,
    setPointerCapture() {},
    toDataURL: (type) => `data:${type};base64,/9j/2Q==`,
    addEventListener: (name, work) => (canvas.listeners[name] ||= []).push(work),
    send: (name, x, y, id = 1) => { for (const work of canvas.listeners[name] || []) work({ type: name, clientX: x, clientY: y, pointerId: id, pointerType: "touch", preventDefault() {} }); },
  });
};
const sheet = element("canvas");
const fired = [];
const ctx = { doc: { createElement: element, querySelector: (s) => (s === "#sheet" ? sheet : null) }, fire: (p) => fired.push(p), asking() { return this.fire; } };
const [, canvas] = half(ctx);
const into = "#sheet";
const said = (kind) => fired.splice(0).filter((p) => p.kind === kind);

// A picture is held, or says why it is not.
const b64 = (s) => Buffer.from(s).toString("base64");
check("a picture without a name", canvas({ _class: "Picture", image_base64: "" }).ok, false);
canvas({ _class: "Picture", name: "photo", image_base64: b64("4000x2000"), then: "Ready" });
canvas({ _class: "Picture", name: "words", image_base64: b64("words"), then: { _class: "Ready", mine: 1 } });
await heard(2);
const ready = fired.splice(0).sort((a, b) => Number(b.ok) - Number(a.ok));
check("the picture's size", [ready[0].ok, ready[0].width, ready[0].height], [true, 4000, 2000]);
check("no picture", ready[1], { _class: "Ready", mine: 1, name: "words", ok: false, reason: "unreadable" });

// A board of 4000 × 2000 in 400 × 400: a tenth, in the middle.
const live = (extra = {}) => ({ op: "group", layer: true, live: true, transform: [1, 0, 0, 1, 100, 0], commands: [{ op: "use", name: "ink" }], ...extra });
const board = (touch, more = {}) => canvas({ _class: "Draw", into, density: 1, board: { width: 4000, height: 2000 }, touch, commands: [{ op: "picture", name: "photo" }, live()], ...more });
const answer = board({ event: "Hand", pen: { stroke: "red", line_width: 20 } });
check("how it stands", [answer.ok, answer.zoom, answer.view_width, answer.middle_x, answer.middle_y], [true, 0.1, 400, 2000, 1000]);
check("the page does not move under a finger", sheet.style.touchAction, "none");

// A line: heard of when it is finished, in the coordinates of its group.
sheet.send("pointerdown", 100, 200);
sheet.send("pointermove", 110, 200);
sheet.send("pointermove", 110.5, 200);
sheet.send("pointermove", 120, 205);
await settle();
check("the program hears nothing meanwhile", fired.length, 0);
check("the line is under the finger", calls.some((c) => c[0] === "quadraticCurveTo" && c[1] === 1000), true);
sheet.send("pointerup", 120, 205);
check("the line", said("line").map((p) => [p._class, p.points]), [["Hand", [900, 1000, 1000, 1000, 1100, 1050]]]);
sheet.send("pointerdown", 100, 200);
sheet.send("pointerup", 100, 200);
check("a dot is a line of one place", said("line")[0].points, [900, 1000, 900, 1000]);

// Kept a line at a time, and one taken back.
canvas({ _class: "Keep", into, name: "ink", add: true, commands: [{ op: "poly", smooth: true, xy: [0, 0, 5, 5, 9, 9], stroke: "red" }] });
canvas({ _class: "Keep", into, name: "ink", add: true, commands: [{ op: "poly", xy: [7, 7, 8, 8], erase: true, stroke: "red" }] });
calls.length = 0;
board({ event: "Hand" });
check("rubbed out on a sheet of its own", calls.filter((c) => c[0] === "mix").map((c) => c[1]).includes("destination-out"), true);
canvas({ _class: "Keep", into, name: "ink", drop: 1 });
calls.length = 0;
board({ event: "Hand" });
check("one taken back", [calls.some((c) => c[0] === "mix" && c[1] === "destination-out"), calls.some((c) => c[0] === "quadraticCurveTo")], [false, true]);

// A line more costs one line: what is painted already stays on its sheet.
for (let i = 0; i < 40; i++) canvas({ _class: "Keep", into, name: "ink", add: true, commands: [{ op: "poly", xy: [i, i, i + 1, i], stroke: "red" }] });
board({ event: "Hand" });
calls.length = 0;
canvas({ _class: "Keep", into, name: "ink", add: true, commands: [{ op: "poly", xy: [7, 7, 8, 8], stroke: "red" }] });
board({ event: "Hand" });
check("only the new line is painted", calls.filter((c) => c[0] === "stroke").length, 1);
canvas({ _class: "Keep", into, name: "ink", drop: 1 });
calls.length = 0;
board({ event: "Hand" });
check("and all of them once one is taken back", calls.filter((c) => c[0] === "stroke").length, 41);

// With no pen: a tap, and something dragged.
sheet.send("pointerdown", 100, 200); sheet.send("pointerup", 102, 200);
sheet.send("pointerdown", 100, 200); sheet.send("pointermove", 130, 200); await settle(); sheet.send("pointerup", 130, 210);
check("a tap, a drag", fired.splice(0).map((p) => [p.kind, p.x, p.y]), [["tap", 1020, 1000], ["start", 1000, 1000], ["move", 1300, 1000], ["end", 1300, 1100]]);

// Two fingers: twice as close about the middle, and no line of it.
board({ event: "Hand", pen: { stroke: "red", line_width: 20 } });
sheet.send("pointerdown", 150, 200, 1); sheet.send("pointerdown", 250, 200, 2);
sheet.send("pointermove", 100, 200, 1); sheet.send("pointermove", 300, 200, 2);
sheet.send("pointerup", 100, 200, 1); sheet.send("pointerup", 300, 200, 2);
check("closer", fired.splice(0).map((p) => [p.kind, Math.round(p.zoom * 1000)]), [["view", 200]]);
sheet.send("pointerdown", 200, 200); sheet.send("pointerup", 200, 200);
check("a line where one looks", said("line")[0].points.slice(0, 2), [1900, 1000]);
check("the whole again", canvas({ _class: "Draw", into, board: { width: 4000, height: 2000, whole: true }, commands: [] }).zoom, 0.1);

// What stands above the board, and goes beyond it, is painted last.
calls.length = 0;
canvas({ _class: "Draw", into, board: { width: 4000, height: 2000 }, commands: [{ op: "rect", x: 1, y: 1, width: 9, height: 9, fill: "red" }], above: [{ op: "rect", x: -50, y: -50, width: 9, height: 9, fill: "red" }] });
check("above", calls.filter((c) => c[0] === "rect" || c[0] === "fillRect").at(-1)[1], -50);

// A frame without a board is as it always was.
canvas({ _class: "Draw", into, width: 100, height: 100, commands: [] });
sheet.send("pointerdown", 100, 200); sheet.send("pointerup", 100, 200);
check("no fingers without a board", [fired.length, sheet.style.touchAction], [0, ""]);
check("a line's width", canvas({ _class: "Measure", text: "four", size: 20, weight: 700 }).width, 40);

// A file, and one too large for a canvas: whole strips, a whole JPEG, and
// what the photo said of itself.
const exif = Buffer.concat([Buffer.from([0xff, 0xd8, 0xff, 0xe1, 0, 58]), Buffer.from("Exif\0\0MM\0*\0\0\0\x08", "latin1"),
  Buffer.from([0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 99]), Buffer.from([0xff, 0xd9])]);
const plainDecode = globalThis.fetch;
globalThis.fetch = async (url, options) => (url === "/photo.jpg" ? new Response(new Blob([Buffer.from("40x30 "), exif], { type: "image/jpeg" })) : plainDecode(url, options));
canvas({ _class: "Picture", name: "phone", url: "/photo.jpg", then: "Ready" });
await heard(1);
check("a picture by its address", fired.splice(0)[0].ok, true);
const file = async (more) => {
  canvas({ _class: "Export", into, width: 40, height: 200, like: "phone", then: "Made", commands: [{ op: "picture", name: "phone" }], ...more });
  await heard(1);
  const told = fired.splice(0)[0];
  return { told, bytes: told.ok ? Buffer.from(await ctx.files.get(told.handle).arrayBuffer()) : null };
};
const whole = await file({});
check("the file", [whole.told.ok, whole.told.content_type, whole.told.width], [true, "image/jpeg", 40]);
const at = whole.bytes.indexOf("Exif");
check("it stands upright, and no small picture is said", [...whole.bytes.subarray(at + 6 + 18, at + 6 + 26)], [0, 1, 0, 0, 0, 0, 0, 0]);
const before = made.length;
const strips = await file({ most_points: 4096, content_type: "image/png" });
check("in strips, a JPEG", [strips.told.ok, strips.told.content_type], [true, "image/jpeg"]);
check("each strip whole blocks", made[before].width === 0 && made.length - before, 1);
const frame = strips.bytes.indexOf(Buffer.from([0xff, 0xc0]));
check("its size is the whole's", [strips.bytes.readUInt16BE(frame + 5), strips.bytes.readUInt16BE(frame + 7)], [200, 40]);
check("it begins and ends", [strips.bytes.readUInt16BE(0), strips.bytes.readUInt16BE(strips.bytes.length - 2)], [0xffd8, 0xffd9]);
check("nobody to tell", canvas({ _class: "Export", into, width: 4, height: 4, commands: [] }).ok, false);
