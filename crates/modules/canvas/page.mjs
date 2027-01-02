// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
// The page's half of `canvas`: a bounded command list painted to Canvas 2D.
(ctx) => {
  const { doc } = ctx;
  const attached = new WeakMap();
  // Named drawings a canvas keeps between frames: `Keep` stores one, a
  // `use` command paints it. Bounded, like everything else here.
  const keptBy = new WeakMap();
  const MAX_KEPT = 1024;
  const MAX_BOARD_COMMANDS = 20000;
  const MAX_DIMENSION = 4096;
  const MAX_COMMANDS = 4000;
  const MAX_DEPTH = 8;
  const finite = (value) => typeof value === "number" && Number.isFinite(value);
  const number = (value, fallback = 0) => finite(value) ? value : fallback;
  const clamp = (value, low, high) => Math.max(low, Math.min(high, value));
  const result = (ok, fields = {}) => ({ _class: "CanvasResult", ok, ...fields });

  // A colour, or a gradient described as data: `linear` runs from (x0, y0) to
  // (x1, y1); `radial` from the circle (x0, y0, r0) to the circle (x1, y1, r1).
  // A gradient is made once per description: a kept drawing hands the same
  // description back every frame, and its gradient is reused with it.
  const gradients = new WeakMap();
  function style(ctx2d, value) {
    if (typeof value === "string") return value;
    if (!value || typeof value !== "object" || !Array.isArray(value.stops)) return null;
    const made = gradients.get(value);
    if (made !== undefined) return made;
    let gradient;
    try {
      if (value.type === "linear") {
        gradient = ctx2d.createLinearGradient(
          number(value.x0), number(value.y0), number(value.x1), number(value.y1),
        );
      } else if (value.type === "radial") {
        gradient = ctx2d.createRadialGradient(
          number(value.x0), number(value.y0), Math.max(0, number(value.r0)),
          number(value.x1), number(value.y1), Math.max(0, number(value.r1)),
        );
      } else {
        gradient = null;
      }
    } catch {
      gradient = null;
    }
    if (gradient !== null) {
      for (const stop of value.stops.slice(0, 16)) {
        if (!stop || typeof stop.color !== "string" || !finite(stop.at)) continue;
        try { gradient.addColorStop(clamp(stop.at, 0, 1), stop.color); } catch { /* ignore an invalid stop */ }
      }
    }
    gradients.set(value, gradient);
    return gradient;
  }

  // A flat path: SVG's letters, each followed by its numbers —
  // M x y, L x y, Q cx cy x y, C cx1 cy1 cx2 cy2 x y, Z.
  function tracePath(ctx2d, d) {
    const n = Math.min(d.length, 16384);
    let i = 0;
    while (i < n) {
      const letter = d[i];
      if (letter === "M" && finite(d[i + 1]) && finite(d[i + 2])) { ctx2d.moveTo(d[i + 1], d[i + 2]); i += 3; }
      else if (letter === "L" && finite(d[i + 1]) && finite(d[i + 2])) { ctx2d.lineTo(d[i + 1], d[i + 2]); i += 3; }
      else if (letter === "Q" && finite(d[i + 1]) && finite(d[i + 2]) && finite(d[i + 3]) && finite(d[i + 4])) {
        ctx2d.quadraticCurveTo(d[i + 1], d[i + 2], d[i + 3], d[i + 4]); i += 5;
      } else if (letter === "C" && finite(d[i + 1]) && finite(d[i + 2]) && finite(d[i + 3]) && finite(d[i + 4]) && finite(d[i + 5]) && finite(d[i + 6])) {
        ctx2d.bezierCurveTo(d[i + 1], d[i + 2], d[i + 3], d[i + 4], d[i + 5], d[i + 6]); i += 7;
      }
      else if (letter === "Z") { ctx2d.closePath(); i += 1; }
      else return;
    }
  }

  // What one frame has set on the context, so a setting is only made when it
  // changes. Nothing is saved or restored: a group's transform is multiplied
  // in and the one before it put back, and alpha is carried down as a number.
  // (Saving and restoring around every command cost more than the drawing.)
  const frameState = (matrix) => ({
    matrix, alpha: 1, globalAlpha: 1,
    lineWidth: null, lineJoin: null, lineCap: null, fillStyle: null, strokeStyle: null,
    font: null, textAlign: null, textBaseline: null, globalCompositeOperation: null,
  });
  const set = (ctx2d, state, key, value) => {
    if (state[key] !== value) { ctx2d[key] = value; state[key] = value; }
  };
  const isMatrix = (m) => Array.isArray(m) && m.length === 6
    && finite(m[0]) && finite(m[1]) && finite(m[2]) && finite(m[3]) && finite(m[4]) && finite(m[5]);
  const times = (a, b) => [
    a[0] * b[0] + a[2] * b[1], a[1] * b[0] + a[3] * b[1],
    a[0] * b[2] + a[2] * b[3], a[1] * b[2] + a[3] * b[3],
    a[0] * b[4] + a[2] * b[5] + a[4], a[1] * b[4] + a[3] * b[5] + a[5],
  ];

  // `budget.left` counts every command painted in one frame, nested ones too,
  // so a group cannot carry more than a flat frame could.
  function paint(ctx2d, command, budget, depth, kept, state) {
    if (!command || typeof command !== "object" || typeof command.op !== "string") return;
    if (budget.left <= 0) return;
    budget.left -= 1;
    const op = command.op;
    const outerMatrix = state.matrix;
    const outerAlpha = state.alpha;
    const matrix = command.transform;
    const moved = isMatrix(matrix);
    if (moved) {
      ctx2d.transform(matrix[0], matrix[1], matrix[2], matrix[3], matrix[4], matrix[5]);
      state.matrix = times(outerMatrix, matrix);
    }
    if (command.alpha !== undefined) state.alpha = outerAlpha * clamp(number(command.alpha, 1), 0, 1);
    if (op === "group" || op === "use") {
      const children = op === "group" ? command.commands : kept?.get(String(command.name));
      if (command.layer === true && Array.isArray(children) && depth < MAX_DEPTH) {
        layered(ctx2d, children, budget, depth, kept, state);
      } else if (Array.isArray(children) && depth < MAX_DEPTH) {
        for (const child of children) paint(ctx2d, child, budget, depth + 1, kept, state);
      }
    } else {
      draw(ctx2d, command, op, state);
    }
    if (moved) {
      ctx2d.setTransform(outerMatrix[0], outerMatrix[1], outerMatrix[2], outerMatrix[3], outerMatrix[4], outerMatrix[5]);
      state.matrix = outerMatrix;
    }
    state.alpha = outerAlpha;
  }

  const makeCanvas = (width, height) => {
    const made = doc.createElement("canvas");
    made.width = width; made.height = height;
    return made;
  };
  // Given back at once: a phone's browser holds only so many points at a time.
  const freeCanvas = (made) => { made.width = 0; made.height = 0; };

  // A group painted on a sheet of its own and laid over the frame whole, so
  // an `erase` in it takes away what the group painted and nothing under it.
  function layered(ctx2d, children, budget, depth, kept, state) {
    const sheet = makeCanvas(ctx2d.canvas.width, ctx2d.canvas.height);
    const own = sheet.getContext("2d");
    if (!own) return;
    own.setTransform(...state.matrix);
    const inner = frameState(state.matrix);
    for (const child of children) paint(own, child, budget, depth + 1, kept, inner);
    lay(ctx2d, sheet, state);
    freeCanvas(sheet);
  }

  // A sheet of the frame's own size, laid over it.
  function lay(ctx2d, sheet, state) {
    set(ctx2d, state, "globalAlpha", state.alpha);
    set(ctx2d, state, "globalCompositeOperation", "source-over");
    ctx2d.setTransform(1, 0, 0, 1, 0, 0);
    ctx2d.drawImage(sheet, 0, 0);
    ctx2d.setTransform(...state.matrix);
  }

  // The corners of a line, as they are or with every corner rounded: the
  // curve goes through the middles, which is how a finger's points become a
  // line that looks drawn.
  function traceLine(ctx2d, xy, smooth) {
    const n = Math.min(xy.length - xy.length % 2, 65536);
    ctx2d.moveTo(number(xy[0]), number(xy[1]));
    let i = 2;
    if (smooth) {
      for (; i + 3 < n; i += 2) {
        const x = number(xy[i]), y = number(xy[i + 1]);
        ctx2d.quadraticCurveTo(x, y, (x + number(xy[i + 2])) / 2, (y + number(xy[i + 3])) / 2);
      }
    }
    for (; i + 1 < n; i += 2) {
      const x = number(xy[i]), y = number(xy[i + 1]);
      // A line to where it is already would paint nothing: a dot is a line.
      ctx2d.lineTo(n === 4 && x === xy[0] && y === xy[1] ? x + 0.01 : x, y);
    }
  }

  function drawPicture(ctx2d, command, state) {
    const held = pictures.get(String(command.name));
    if (!held || !held.image) return;
    const x = number(command.x), y = number(command.y);
    const width = number(command.width, held.width), height = number(command.height, held.height);
    // Far smaller than it is, the smaller copy is painted: the whole of a
    // photo sixty times a second is more than a phone has.
    const shown = Math.hypot(state.matrix[0], state.matrix[1]) * width;
    ctx2d.drawImage(held.small && shown <= held.small.width * 1.1 ? held.small : held.image, x, y, width, height);
  }

  const fontOf = ({ size, weight, font }) => `${finite(weight) ? `${clamp(Math.round(weight), 100, 900)} ` : ""}${clamp(number(size, 14), 1, 4096)}px ${typeof font === "string" ? font.slice(0, 80) : "system-ui, sans-serif"}`;

  function draw(ctx2d, command, op, state) {
    set(ctx2d, state, "globalAlpha", state.alpha);
    set(ctx2d, state, "globalCompositeOperation", command.erase === true ? "destination-out" : "source-over");
    if (op === "picture") { drawPicture(ctx2d, command, state); return; }
    const join = command.line_join;
    const cap = command.line_cap;
    set(ctx2d, state, "lineWidth", clamp(number(command.line_width, 1), 0.01, 1024));
    set(ctx2d, state, "lineJoin", join === "bevel" || join === "miter" ? join : "round");
    set(ctx2d, state, "lineCap", cap === "butt" || cap === "square" ? cap : "round");
    const fill = style(ctx2d, command.fill);
    if (fill !== null) set(ctx2d, state, "fillStyle", fill);
    const stroke = style(ctx2d, command.stroke);
    if (stroke !== null) set(ctx2d, state, "strokeStyle", stroke);

    if (op === "rect" && finite(command.x) && finite(command.y) && finite(command.width) && finite(command.height)) {
      if (fill !== null) ctx2d.fillRect(command.x, command.y, command.width, command.height);
      if (stroke !== null) ctx2d.strokeRect(command.x, command.y, command.width, command.height);
    } else if (op === "ellipse" && finite(command.x) && finite(command.y) && finite(command.rx) && finite(command.ry)) {
      ctx2d.beginPath();
      ctx2d.ellipse(command.x, command.y, Math.max(0, command.rx), Math.max(0, command.ry), number(command.rotation), 0, Math.PI * 2);
      if (fill !== null) ctx2d.fill();
      if (stroke !== null) ctx2d.stroke();
    } else if (op === "poly" && Array.isArray(command.xy) && command.xy.length > 3) {
      ctx2d.beginPath();
      traceLine(ctx2d, command.xy, command.smooth === true);
      if (command.closed === true) ctx2d.closePath();
      if (fill !== null && command.closed === true) ctx2d.fill();
      if (stroke !== null) ctx2d.stroke();
    } else if (op === "poly" && Array.isArray(command.points) && command.points.length > 1) {
      const points = command.points.slice(0, 2048).filter((point) => point && finite(point.x) && finite(point.y));
      if (points.length > 1) {
        ctx2d.beginPath();
        ctx2d.moveTo(points[0].x, points[0].y);
        for (const point of points.slice(1)) ctx2d.lineTo(point.x, point.y);
        if (command.closed === true) ctx2d.closePath();
        if (fill !== null && command.closed === true) ctx2d.fill();
        if (stroke !== null) ctx2d.stroke();
      }
    } else if (op === "path" && Array.isArray(command.d)) {
      ctx2d.beginPath();
      tracePath(ctx2d, command.d);
      if (fill !== null) ctx2d.fill();
      if (stroke !== null) ctx2d.stroke();
    } else if (op === "path" && Array.isArray(command.path)) {
      ctx2d.beginPath();
      for (const segment of command.path.slice(0, 2048)) {
        if (!segment || typeof segment.op !== "string") continue;
        if ((segment.op === "move" || segment.op === "line") && finite(segment.x) && finite(segment.y)) {
          if (segment.op === "move") ctx2d.moveTo(segment.x, segment.y);
          else ctx2d.lineTo(segment.x, segment.y);
        } else if (segment.op === "bezier" && [segment.cx1, segment.cy1, segment.cx2, segment.cy2, segment.x, segment.y].every(finite)) {
          ctx2d.bezierCurveTo(segment.cx1, segment.cy1, segment.cx2, segment.cy2, segment.x, segment.y);
        } else if (segment.op === "quad" && [segment.cx, segment.cy, segment.x, segment.y].every(finite)) {
          ctx2d.quadraticCurveTo(segment.cx, segment.cy, segment.x, segment.y);
        } else if (segment.op === "close") {
          ctx2d.closePath();
        }
      }
      if (fill !== null) ctx2d.fill();
      if (stroke !== null) ctx2d.stroke();
    } else if (op === "text" && typeof command.text === "string" && finite(command.x) && finite(command.y)) {
      const align = command.align;
      set(ctx2d, state, "font", fontOf(command));
      set(ctx2d, state, "textAlign", align === "center" || align === "right" ? align : "left");
      set(ctx2d, state, "textBaseline", "alphabetic");
      if (stroke !== null) ctx2d.strokeText(command.text.slice(0, 512), command.x, command.y);
      if (fill !== null) ctx2d.fillText(command.text.slice(0, 512), command.x, command.y);
    }
  }

  function keep(particle) {
    const selector = typeof particle.into === "string" && particle.into ? particle.into : "#aquarium-canvas";
    const canvas = typeof doc.querySelector === "function" ? doc.querySelector(selector) : null;
    if (!canvas) return result(false, { reason: "the canvas selector matched no canvas" });
    if (typeof particle.name !== "string" || !particle.name) return result(false, { reason: "a kept drawing needs a name" });
    // The last ones let go: a step taken back, without sending the rest again.
    if (finite(particle.drop)) {
      const had = keptBy.get(canvas)?.get(particle.name);
      if (had) had.length = Math.max(0, had.length - Math.max(0, Math.round(particle.drop)));
      return result(true, { kept: keptBy.get(canvas)?.size ?? 0 });
    }
    if (!Array.isArray(particle.commands) || particle.commands.length > MAX_COMMANDS) {
      return result(false, { reason: `commands must be an array of at most ${MAX_COMMANDS} items` });
    }
    let kept = keptBy.get(canvas);
    if (!kept) { kept = new Map(); keptBy.set(canvas, kept); }
    if (!kept.has(particle.name) && kept.size >= MAX_KEPT) return result(false, { reason: `a canvas keeps at most ${MAX_KEPT} drawings` });
    if (particle.add === true) {
      const had = kept.get(particle.name);
      if (had && had.length + particle.commands.length > MAX_BOARD_COMMANDS) return result(false, { reason: `a drawing holds at most ${MAX_BOARD_COMMANDS} items` });
      if (had) had.push(...particle.commands);
      else kept.set(particle.name, [...particle.commands]);
    } else if (particle.commands.length === 0) kept.delete(particle.name);
    else kept.set(particle.name, particle.commands);
    return result(true, { kept: kept.size });
  }

  // ----- Pictures -----------------------------------------------------------

  const pictures = new Map(); // name -> { image, small, width, height, blob, address, turn }
  const MAX_PICTURES = 8;
  const SMALL_SIDE = 2048;
  let pictureTurn = 0;
  const asParticle = (wanted) => typeof wanted === "string" && wanted ? { _class: wanted }
    : wanted && typeof wanted === "object" && typeof wanted._class === "string" ? wanted : null;

  function letGo(name) {
    const held = pictures.get(name);
    if (!held) return false;
    if (held.small) freeCanvas(held.small);
    if (held.address) URL.revokeObjectURL(held.address);
    return pictures.delete(name);
  }

  const refusal = (reason) => Object.assign(new Error(reason), { reason });

  async function bytesOf(particle) {
    if (typeof particle.handle === "string") {
      const file = ctx.files?.get(particle.handle);
      if (!file) throw refusal("missing");
      return file;
    }
    if (typeof particle.image_base64 === "string") {
      const text = atob(particle.image_base64), bytes = new Uint8Array(text.length);
      for (let i = 0; i < text.length; i++) bytes[i] = text.charCodeAt(i);
      return new Blob([bytes], { type: typeof particle.content_type === "string" ? particle.content_type : "image/jpeg" });
    }
    let answer;
    try { answer = await fetch(particle.url, { credentials: "same-origin" }); } catch { throw refusal("unreachable"); }
    if (!answer.ok) throw refusal(answer.status >= 500 ? "unreachable" : "missing");
    try { return await answer.blob(); } catch { throw refusal("unreachable"); }
  }

  function picture(particle) {
    const name = particle.name;
    if (typeof name !== "string" || !name) return result(false, { reason: "a picture needs a name" });
    const from = ["url", "handle", "image_base64"].some((key) => typeof particle[key] === "string");
    if (!from) return result(true, { existed: letGo(name) });
    if (!pictures.has(name) && pictures.size >= MAX_PICTURES) return result(false, { reason: `at most ${MAX_PICTURES} pictures are held` });
    letGo(name);
    const turn = ++pictureTurn;
    pictures.set(name, { turn });
    const then = asParticle(particle.then);
    const mine = () => pictures.get(name)?.turn === turn;
    const fire = ctx.asking();
    (async () => {
      const blob = await bytesOf(particle);
      const image = doc.createElement("img");
      const address = URL.createObjectURL(blob);
      try {
        image.src = address;
        await image.decode();
        if (!image.naturalWidth || !image.naturalHeight) throw new Error("no size");
      } catch { URL.revokeObjectURL(address); throw refusal("unreadable"); }
      if (!mine()) { URL.revokeObjectURL(address); return; }
      const width = image.naturalWidth, height = image.naturalHeight;
      const held = { turn, image, small: null, width, height, blob, address };
      const less = SMALL_SIDE / Math.max(width, height);
      if (less < 0.75) {
        const small = makeCanvas(Math.round(width * less), Math.round(height * less));
        const own = small.getContext("2d");
        if (own) { own.imageSmoothingQuality = "high"; own.drawImage(image, 0, 0, small.width, small.height); held.small = small; }
      }
      pictures.set(name, held);
      if (then) fire({ ...then, name, ok: true, width, height, size: blob.size, content_type: blob.type });
    })().catch((why) => {
      if (!mine()) return;
      pictures.delete(name);
      if (then) fire({ ...then, name, ok: false, reason: why?.reason ?? "unreadable" });
    });
    return result(true);
  }

  let ruler = null;
  function measure(particle) {
    ruler ??= makeCanvas(1, 1).getContext("2d");
    if (!ruler) return result(false, { reason: "Canvas 2D is unavailable" });
    ruler.font = fontOf(particle);
    return result(true, { width: ruler.measureText(String(particle.text ?? "").slice(0, 512)).width });
  }

  // ----- A board: a drawing of its own size, looked at and touched ----------
  //
  // The module holds how it is looked at — whole, or closer and moved by two
  // fingers — and paints the line under a finger as it is drawn. A program
  // hears of a line once it is finished, in the drawing's own coordinates.

  const boards = new WeakMap();
  const NEAR = 6; // CSS px a finger may move and still be a tap

  function drawBoard(canvas, particle) {
    const width = number(particle.board.width), height = number(particle.board.height);
    if (width < 1 || height < 1 || width > 32768 || height > 32768) return result(false, { reason: "a board is between 1 and 32768 on each side" });
    for (const list of [particle.commands, particle.above ?? []]) {
      if (!Array.isArray(list) || list.length > MAX_COMMANDS) return result(false, { reason: `commands must be an array of at most ${MAX_COMMANDS} items` });
    }
    let b = boards.get(canvas);
    if (!b) { b = { canvas, zoom: 1, x: 0, y: 0, fingers: new Map(), points: null }; boards.set(canvas, b); }
    b.on = true;
    const other = b.width !== width || b.height !== height;
    Object.assign(b, { width, height, margin: clamp(number(particle.board.margin), 0, 400), frame: particle });
    b.touch = particle.touch && typeof particle.touch === "object" ? particle.touch : null;
    b.fire = ctx.asking();
    if (other || particle.board.whole === true) b.zoom = 1;
    if (!canvas.getContext("2d")) return result(false, { reason: "Canvas 2D is unavailable" });
    hold(b);
    b.sheets = drop(b.sheets);
    // A line on its way goes on over the new frame; one let go is in it.
    if (!b.drawing) b.points = null;
    render(b);
    const time = typeof globalThis.performance?.now === "function" ? globalThis.performance.now() : Date.now();
    return result(true, { width, height, view_width: b.seenWidth, view_height: b.seenHeight, zoom: b.scale,
      middle_x: (b.seenWidth / 2 - b.x) / b.scale, middle_y: (b.seenHeight / 2 - b.y) / b.scale, time });
  }

  function leaveBoard(canvas) {
    const b = boards.get(canvas);
    if (!b) return;
    b.on = false; b.touch = null; b.points = null; b.drawing = false;
    b.sheets = drop(b.sheets);
    if (b.ink) { freeCanvas(b.ink.sheet); b.ink = null; }
    if (canvas.style) canvas.style.touchAction = "";
  }

  const drop = (sheets) => { if (sheets) { freeCanvas(sheets.under); if (sheets.own) freeCanvas(sheets.own); } return null; };

  // How the board stands in the element: whole and in the middle, or closer,
  // and never further away than its own edges.
  function place(b) {
    const r = b.canvas.getBoundingClientRect();
    b.seenWidth = Math.max(1, Math.round(r.width)); b.seenHeight = Math.max(1, Math.round(r.height));
    const roomWidth = Math.max(1, b.seenWidth - 2 * b.margin), roomHeight = Math.max(1, b.seenHeight - 2 * b.margin);
    b.fit = Math.min(roomWidth / b.width, roomHeight / b.height, 4);
    b.closest = clamp(3 / b.fit, 4, 24);
    b.zoom = clamp(b.zoom, 1, b.closest);
    b.scale = b.fit * b.zoom;
    const inside = (at, size, seen) => size <= seen - 2 * b.margin + 0.5 ? (seen - size) / 2 : clamp(at, seen - b.margin - size, b.margin);
    b.x = inside(b.x, b.width * b.scale, b.seenWidth);
    b.y = inside(b.y, b.height * b.scale, b.seenHeight);
    const asked = b.frame.density;
    b.dots = finite(asked) ? clamp(asked, 0.25, 3) : clamp(number(globalThis.devicePixelRatio, 1), 1, 2);
    return [b.scale * b.dots, 0, 0, b.scale * b.dots, b.x * b.dots, b.y * b.dots];
  }

  // A line being drawn, as the command the program will send for it.
  const lineOf = (b) => ({ op: "poly", xy: b.points.length === 2 ? [...b.points, ...b.points] : b.points, smooth: true,
    stroke: b.touch?.pen?.stroke ?? "#000", line_width: b.touch?.pen?.line_width, erase: b.touch?.pen?.erase === true });

  const clipped = (ctx2d, b, matrix, work) => {
    ctx2d.save();
    ctx2d.setTransform(...matrix);
    ctx2d.beginPath(); ctx2d.rect(0, 0, b.width, b.height); ctx2d.clip();
    work(frameState(matrix));
    ctx2d.restore();
  };

  // A drawing grows a line at a time: what the live group's one kept drawing
  // has painted already stays on a sheet, and only what is new is added, so
  // the thousandth line costs what the first did. Null for any other group.
  function inked(b, group, matrix, kept, budget) {
    const one = group?.layer === true && group.alpha === undefined && group.commands?.length === 1 ? group.commands[0] : null;
    if (one?.op !== "use" || one.transform || one.alpha !== undefined || one.layer) return null;
    const list = kept?.get(String(one.name)) ?? [];
    const key = JSON.stringify([matrix, group.transform, b.canvas.width, b.canvas.height, b.width, b.height, one.name]);
    let ink = b.ink;
    if (!ink || ink.key !== key || ink.count > list.length || (ink.count && ink.last !== list[ink.count - 1])) {
      if (ink) freeCanvas(ink.sheet);
      ink = b.ink = { key, count: 0, last: null, sheet: makeCanvas(b.canvas.width, b.canvas.height) };
    }
    if (ink.count < list.length) {
      const to = ink.sheet.getContext("2d"), own = isMatrix(group.transform) ? times(matrix, group.transform) : matrix;
      clipped(to, b, matrix, () => {
        to.setTransform(...own);
        const state = frameState(own);
        for (const child of list.slice(ink.count)) paint(to, child, budget, 2, kept, state);
      });
      ink.count = list.length;
      ink.last = list[ink.count - 1];
    }
    return ink.sheet;
  }

  function render(b) {
    const canvas = b.canvas, matrix = place(b);
    const wide = Math.min(8192, Math.round(b.seenWidth * b.dots)), high = Math.min(8192, Math.round(b.seenHeight * b.dots));
    if (canvas.width !== wide) canvas.width = wide;
    if (canvas.height !== high) canvas.height = high;
    const ctx2d = canvas.getContext("2d");
    const kept = keptBy.get(canvas), commands = b.frame.commands, above = b.frame.above ?? [];
    const budget = { left: MAX_BOARD_COMMANDS };
    const all = (to, list, state) => { for (const one of list) paint(to, one, budget, 0, kept, state); };
    ctx2d.setTransform(1, 0, 0, 1, 0, 0);
    ctx2d.clearRect(0, 0, wide, high);
    const at = commands.findIndex((one) => one?.live === true && one.op === "group");
    const ink = at < 0 ? null : inked(b, commands[at], matrix, kept, budget);
    const under = at < 0 ? commands : commands.slice(0, at);
    if (b.points && b.points.length) {
      // Everything under the line and everything beside it is painted once;
      // each move of the finger then lays two sheets and one line.
      const group = at < 0 ? { commands: [] } : commands[at];
      const own = isMatrix(group.transform) ? times(matrix, group.transform) : matrix;
      if (!b.sheets) {
        b.sheets = { under: makeCanvas(wide, high), own: ink ? null : makeCanvas(wide, high) };
        clipped(b.sheets.under.getContext("2d"), b, matrix, (state) => all(b.sheets.under.getContext("2d"), under, state));
        if (!ink) clipped(b.sheets.own.getContext("2d"), b, matrix, (state) => all(b.sheets.own.getContext("2d"), [{ op: "group", transform: group.transform, commands: group.commands }], state));
      }
      ctx2d.drawImage(b.sheets.under, 0, 0);
      const sheet = makeCanvas(wide, high), to = sheet.getContext("2d");
      to.drawImage(ink ?? b.sheets.own, 0, 0);
      clipped(to, b, matrix, () => { to.setTransform(...own); all(to, [lineOf(b)], frameState(own)); });
      ctx2d.drawImage(sheet, 0, 0);
      freeCanvas(sheet);
      if (at >= 0) clipped(ctx2d, b, matrix, (state) => all(ctx2d, commands.slice(at + 1), state));
    } else if (ink) {
      clipped(ctx2d, b, matrix, (state) => all(ctx2d, under, state));
      ctx2d.drawImage(ink, 0, 0);
      clipped(ctx2d, b, matrix, (state) => all(ctx2d, commands.slice(at + 1), state));
    } else {
      clipped(ctx2d, b, matrix, (state) => all(ctx2d, commands, state));
    }
    ctx2d.setTransform(...matrix);
    all(ctx2d, above, frameState(matrix));
    ctx2d.setTransform(1, 0, 0, 1, 0, 0);
    ctx2d.globalAlpha = 1;
    ctx2d.globalCompositeOperation = "source-over";
  }

  const soon = (b) => {
    if (b.framed) return;
    b.framed = true;
    const next = globalThis.requestAnimationFrame ?? ((work) => setTimeout(work, 16));
    next(() => {
      b.framed = false;
      if (!b.on) return;
      const moved = b.moved; b.moved = null;
      if (b.stale) { b.stale = false; render(b); }
      if (moved) tell(b, { kind: "move", ...moved });
    });
  };
  const repaint = (b) => { b.stale = true; soon(b); };
  const tell = (b, said) => { const to = asParticle(b.touch?.event); if (to) b.fire({ ...to, ...said, zoom: b.scale }); };

  // A point of the page, in the board's coordinates; for a line in those of
  // the group it is drawn into.
  function pointAt(b, e, forLine) {
    const r = b.canvas.getBoundingClientRect();
    let x = (e.clientX - r.left - b.x) / b.scale, y = (e.clientY - r.top - b.y) / b.scale;
    const m = forLine ? b.frame.commands.find((one) => one?.live === true)?.transform : null;
    if (isMatrix(m)) {
      const whole = m[0] * m[3] - m[1] * m[2];
      if (whole) { x -= m[4]; y -= m[5]; [x, y] = [(m[3] * x - m[2] * y) / whole, (m[0] * y - m[1] * x) / whole]; }
    }
    // Eighths: a finger is no finer, and they cross to the program cheaply.
    return { x: Math.round(x * 8) / 8, y: Math.round(y * 8) / 8 };
  }

  function lookFrom(b) {
    const [p, q] = [...b.fingers.values()], r = b.canvas.getBoundingClientRect();
    const mid = { x: (p.x + q.x) / 2 - r.left, y: (p.y + q.y) / 2 - r.top };
    return { mid, apart: Math.max(1, Math.hypot(p.x - q.x, p.y - q.y)) };
  }

  function closer(b, zoom, from, onto) {
    // What was under `from` is under `onto`.
    const bx = (from.x - b.x) / b.scale, by = (from.y - b.y) / b.scale;
    b.zoom = clamp(zoom, 1, b.closest);
    b.scale = b.fit * b.zoom;
    b.x = onto.x - bx * b.scale; b.y = onto.y - by * b.scale;
    b.sheets = drop(b.sheets);
    place(b);
    repaint(b);
  }

  function hold(b) {
    if (b.canvas.style) b.canvas.style.touchAction = b.touch ? "none" : "";
    if (b.held) return;
    b.held = true;
    const canvas = b.canvas;
    const on = (name, work) => canvas.addEventListener(name, (e) => { if (b.on && b.touch) work(e); }, { passive: false });
    const stop = (e) => { if (e.cancelable !== false && e.preventDefault) e.preventDefault(); };
    // A finger here is ours: no page moved, nothing magnified, no menu.
    on("touchstart", stop);
    on("contextmenu", stop);
    on("pointerdown", (e) => {
      if (e.pointerType === "mouse" && e.button !== 0) return;
      // A hand resting beside a pencil that is drawing.
      if (b.drawing && b.by === "pen" && e.pointerType === "touch") return;
      stop(e);
      try { canvas.setPointerCapture(e.pointerId); } catch { /* it has gone already */ }
      b.fingers.set(e.pointerId, { x: e.clientX, y: e.clientY });
      if (b.fingers.size === 1) {
        b.by = e.pointerType; b.one = e.pointerId; b.from = { x: e.clientX, y: e.clientY };
        b.far = false; b.looked = false; b.shut = false;
        if (b.touch.pen) {
          const p = pointAt(b, e, true);
          b.drawing = true; b.points = [p.x, p.y]; b.last = b.from;
          repaint(b);
        }
        return;
      }
      if (b.fingers.size !== 2 || b.shut) return;
      // The second finger: the first was not drawing after all, unless its
      // line is well on its way.
      if (b.drawing && b.points.length > 24) return;
      if (b.drawing) { b.drawing = false; b.points = null; b.sheets = drop(b.sheets); }
      else if (b.far) { b.moved = null; tell(b, { kind: "end", ...pointAt(b, e) }); }
      b.far = false; b.shut = true; b.looked = true;
      b.look = { ...lookFrom(b), zoom: b.zoom };
      repaint(b);
    });
    on("pointermove", (e) => {
      const finger = b.fingers.get(e.pointerId);
      if (!finger) return;
      stop(e);
      finger.x = e.clientX; finger.y = e.clientY;
      if (b.look) {
        if (b.fingers.size < 2) return;
        const now = lookFrom(b);
        closer(b, b.look.zoom * now.apart / b.look.apart, b.look.mid, now.mid);
        b.look = { mid: now.mid, apart: now.apart, zoom: b.zoom };
        return;
      }
      if (e.pointerId !== b.one || b.shut) return;
      if (b.drawing) {
        const every = typeof e.getCoalescedEvents === "function" ? e.getCoalescedEvents() : [];
        for (const one of every.length ? every : [e]) {
          if (Math.hypot(one.clientX - b.last.x, one.clientY - b.last.y) < 1.5) continue;
          b.last = { x: one.clientX, y: one.clientY };
          const p = pointAt(b, one, true);
          b.points.push(p.x, p.y);
        }
        repaint(b);
        return;
      }
      if (!b.far) {
        if (Math.hypot(e.clientX - b.from.x, e.clientY - b.from.y) < NEAR) return;
        b.far = true;
        tell(b, { kind: "start", ...pointAt(b, { clientX: b.from.x, clientY: b.from.y }) });
      }
      b.moved = pointAt(b, e);
      soon(b);
    });
    const lifted = (e) => {
      if (!b.fingers.delete(e.pointerId)) return;
      if (b.look) {
        if (b.fingers.size < 2) { b.look = null; tell(b, { kind: "view" }); }
        return;
      }
      if (e.pointerId !== b.one || b.shut) return;
      const gone = e.type === "pointercancel";
      if (b.drawing) {
        b.drawing = false;
        const points = b.points.length === 2 ? [...b.points, ...b.points] : b.points;
        // The line stays as it is until the program's next frame holds it.
        if (gone) { b.points = null; b.sheets = drop(b.sheets); repaint(b); } else tell(b, { kind: "line", points });
        return;
      }
      b.moved = null;
      if (b.far) tell(b, { kind: "end", ...pointAt(b, e) });
      else if (!gone) tell(b, { kind: "tap", ...pointAt(b, e) });
    };
    on("pointerup", lifted);
    on("pointercancel", lifted);
    on("wheel", (e) => {
      if (b.drawing) { stop(e); return; }
      const r = canvas.getBoundingClientRect(), at = { x: e.clientX - r.left, y: e.clientY - r.top };
      const turn = e.deltaMode === 1 ? 16 : 1;
      stop(e);
      if (e.ctrlKey || e.metaKey) closer(b, b.zoom * Math.exp(-clamp(e.deltaY * turn, -100, 100) * 0.005), at, at);
      else closer(b, b.zoom, at, { x: at.x - e.deltaX * turn, y: at.y - e.deltaY * turn });
      clearTimeout(b.wheeled);
      b.wheeled = setTimeout(() => { if (b.on) tell(b, { kind: "view" }); }, 150);
    });
    if (typeof globalThis.ResizeObserver === "function") {
      new ResizeObserver(() => {
        const r = canvas.getBoundingClientRect();
        if (!b.on || !r.width || !r.height || (Math.round(r.width) === b.seenWidth && Math.round(r.height) === b.seenHeight)) return;
        b.sheets = drop(b.sheets);
        render(b);
        tell(b, { kind: "view" });
      }).observe(canvas);
    }
  }

  // ----- Out of here: the drawing as a file ----------------------------------

  // The most points one canvas may have: an iPhone's browser refuses more,
  // so a larger drawing is painted in strips and written by `jpegWriter`.
  const MOST_POINTS = 16_000_000;
  const STRIP_POINTS = 6_000_000;

  // The canvas as a file's bytes, now. `toBlob` waits for the page to have
  // nothing to do: up to seven seconds in Chromium while anything moves.
  // Null when the browser cannot give one this large.
  function fileOf(canvas, type, quality) {
    const [head, held] = canvas.toDataURL(type, quality).split(",");
    if (!held) return null;
    const text = atob(held), bytes = new Uint8Array(text.length);
    for (let i = 0; i < text.length; i++) bytes[i] = text.charCodeAt(i);
    return new Blob([bytes], { type: head.slice(5).split(";")[0] });
  }

  function exported(particle) {
    const width = Math.round(number(particle.width)), height = Math.round(number(particle.height));
    if (width < 1 || height < 1 || width > 32768 || height > 32768) return result(false, { reason: "a file is between 1 and 32768 on each side" });
    if (!Array.isArray(particle.commands) || particle.commands.length > MAX_COMMANDS) {
      return result(false, { reason: `commands must be an array of at most ${MAX_COMMANDS} items` });
    }
    const then = asParticle(particle.then);
    if (!then) return result(false, { reason: "Export needs `then`, who is told of the file" });
    const selector = typeof particle.into === "string" && particle.into ? particle.into : "#aquarium-canvas";
    const kept = keptBy.get(doc.querySelector(selector));
    const png = particle.content_type === "image/png";
    const quality = clamp(number(particle.quality, 0.92), 0.1, 1);
    const paintAll = (ctx2d, matrix) => {
      ctx2d.setTransform(...matrix);
      if (typeof particle.background === "string" || !png) {
        ctx2d.fillStyle = typeof particle.background === "string" ? particle.background : "#fff";
        ctx2d.fillRect(0, 0, width, height);
      }
      ctx2d.imageSmoothingQuality = "high";
      const state = frameState(matrix), budget = { left: MAX_BOARD_COMMANDS };
      for (const command of particle.commands) paint(ctx2d, command, budget, 0, kept, state);
    };
    const fire = ctx.asking();
    (async () => {
      let blob = null;
      await new Promise((next) => setTimeout(next, 0)); // what was just said is shown first
      const most = finite(particle.most_points) ? Math.max(4096, particle.most_points) : MOST_POINTS;
      if (width * height <= most) {
        const whole = makeCanvas(width, height), ctx2d = whole.getContext("2d");
        if (ctx2d) {
          paintAll(ctx2d, [1, 0, 0, 1, 0, 0]);
          blob = fileOf(whole, png ? "image/png" : "image/jpeg", quality);
        }
        freeCanvas(whole);
      }
      if (!blob) {
        const writer = jpegWriter(width, height, quality);
        const rows = Math.max(16, Math.floor(Math.min(STRIP_POINTS, most) / width / 16) * 16);
        const strip = makeCanvas(width, Math.min(rows, height)), ctx2d = strip.getContext("2d", { willReadFrequently: true });
        if (!ctx2d) throw refusal("too large");
        for (let top = 0; top < height; top += rows) {
          const tall = Math.min(rows, height - top);
          ctx2d.setTransform(1, 0, 0, 1, 0, 0);
          ctx2d.globalAlpha = 1; ctx2d.globalCompositeOperation = "source-over";
          paintAll(ctx2d, [1, 0, 0, 1, 0, -top]);
          writer.rows(ctx2d.getImageData(0, 0, width, tall).data, tall);
          await new Promise((next) => setTimeout(next, 0)); // the page goes on
        }
        freeCanvas(strip);
        blob = writer.done();
      }
      if (blob.type === "image/jpeg" && typeof particle.like === "string") {
        const facts = await exifOf(pictures.get(particle.like)?.blob, width, height);
        if (facts) blob = await withExif(blob, facts);
      }
      const files = (ctx.files ??= new Map());
      const handle = `canvas-${++madeCount}`;
      files.set(handle, blob);
      while (files.size > 16) files.delete(files.keys().next().value);
      fire({ ...then, ok: true, handle, width, height, size: blob.size, content_type: blob.type });
    })().catch((why) => fire({ ...then, ok: false, reason: why?.reason ?? "too large" }));
    return result(true);
  }
  let madeCount = 0;

  // What a photo says of itself — when, where, by which camera — for the one
  // made of it: its Exif block, with the turn taken out (the drawing stands
  // upright), its new size, and without the small picture of the old one.
  async function exifOf(blob, width, height) {
    try {
      const bytes = new Uint8Array(await blob.slice(0, 4 * 1024 * 1024).arrayBuffer());
      // "Exif\0\0" and a TIFF header: in a JPEG's APP1, in a HEIC's own item.
      let tiff = -1;
      for (let i = 0; i + 14 < bytes.length; i++) {
        if (bytes[i] !== 0x45 || bytes[i + 1] !== 0x78 || bytes[i + 2] !== 0x69 || bytes[i + 3] !== 0x66 || bytes[i + 4] || bytes[i + 5]) continue;
        const a = bytes[i + 6], b = bytes[i + 7];
        if ((a === 0x49 && b === 0x49 && bytes[i + 8] === 42) || (a === 0x4d && b === 0x4d && bytes[i + 9] === 42)) { tiff = i + 6; break; }
      }
      if (tiff < 0) return null;
      const out = bytes.slice(tiff, tiff + 65500), v = new DataView(out.buffer), little = out[0] === 0x49;
      const u16 = (o) => v.getUint16(o, little), u32 = (o) => v.getUint32(o, little);
      const SIZES = [0, 1, 1, 2, 4, 8, 1, 1, 2, 4, 8, 4, 8];
      let end = 8;
      const walk = (ifd, first) => {
        if (!ifd || ifd + 2 > out.length) return;
        const n = u16(ifd);
        end = Math.max(end, ifd + 2 + n * 12 + 4);
        for (let k = 0; k < n; k++) {
          const e = ifd + 2 + k * 12, tag = u16(e), type = u16(e + 2), size = (SIZES[type] ?? 1) * u32(e + 4);
          if (size > 4) end = Math.max(end, u32(e + 8) + size);
          const put = (value) => { if (type === 3) { v.setUint16(e + 8, value, little); v.setUint16(e + 10, 0, little); } else if (type === 4) v.setUint32(e + 8, value, little); };
          if (first && tag === 0x0112) put(1);
          if (tag === 0xa002) put(width);
          if (tag === 0xa003) put(height);
          if (first && (tag === 0x8769 || tag === 0x8825)) walk(u32(e + 8), false);
        }
        if (first) v.setUint32(ifd + 2 + n * 12, 0, little);
      };
      walk(u32(4), true);
      return end <= out.length ? out.slice(0, end) : null;
    } catch {
      return null; // a photo that says nothing, or not readably
    }
  }

  async function withExif(blob, tiff) {
    const head = new Uint8Array(await blob.slice(0, 2).arrayBuffer());
    if (head[0] !== 0xff || head[1] !== 0xd8) return blob;
    const length = tiff.length + 8;
    const app1 = new Uint8Array([0xff, 0xe1, length >> 8, length & 255, 0x45, 0x78, 0x69, 0x66, 0, 0]);
    return new Blob([head, app1, tiff, blob.slice(2)], { type: blob.type });
  }

  // A baseline JPEG written a strip at a time (colour at half size, the
  // standard's own Huffman tables), so no picture ever stands whole in memory.
  function jpegWriter(width, height, quality) {
    const ZIGZAG = [0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63];
    const LIGHT = [16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56, 14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113, 92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99];
    const COLOUR = [17, 18, 24, 47, 18, 21, 26, 66, 24, 26, 56, 99, 47, 66, 99, 99];
    const DC = [[0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0], [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0]];
    const DC_VALUES = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
    const AC = [[0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 125], [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 119]];
    const hex = (text) => text.match(/../g).map((two) => parseInt(two, 16));
    const AC_VALUES = [
      hex("01020300041105122131410613516107227114328191a1082342b1c11552d1f02433627282090a161718191a25262728292a3435363738393a434445464748494a535455565758595a636465666768696a737475767778797a838485868788898a92939495969798999aa2a3a4a5a6a7a8a9aab2b3b4b5b6b7b8b9bac2c3c4c5c6c7c8c9cad2d3d4d5d6d7d8d9dae1e2e3e4e5e6e7e8e9eaf1f2f3f4f5f6f7f8f9fa"),
      hex("0001020311040521310612415107617113223281081442 91a1b1c109233352f0156272d10a162434e125f11718191a262728292a35363738393a434445464748494a535455565758595a636465666768696a737475767778797a82838485868788898a92939495969798999aa2a3a4a5a6a7a8a9aab2b3b4b5b6b7b8b9bac2c3c4c5c6c7c8c9cad2d3d4d5d6d7d8d9dae2e3e4e5e6e7e8e9eaf2f3f4f5f6f7f8f9fa".replace(" ", "")),
    ];
    const codes = (counts, values) => {
      const table = new Int32Array(256 * 2);
      let code = 0, k = 0;
      for (let bits = 1; bits <= 16; bits++) {
        for (let i = 0; i < counts[bits - 1]; i++) { table[values[k] * 2] = code++; table[values[k] * 2 + 1] = bits; k++; }
        code <<= 1;
      }
      return table;
    };
    const q = Math.round(quality * 100), scale = q < 50 ? 5000 / Math.max(1, q) : 200 - q * 2;
    const steps = (base) => Uint8Array.from({ length: 64 }, (_, i) => clamp(Math.floor((base(i) * scale + 50) / 100), 1, 255));
    const tables = [steps((i) => LIGHT[i]), steps((i) => (i >> 3) < 4 && (i & 7) < 4 ? COLOUR[(i >> 3) * 4 + (i & 7)] : 99)];
    // The transform leaves each number larger by these; the division is one.
    const A = [1, 1.387039845, 1.306562965, 1.175875602, 1, 0.785694958, 0.541196100, 0.275899379];
    const divide = tables.map((t) => Float32Array.from({ length: 64 }, (_, i) => 1 / (t[i] * A[i >> 3] * A[i & 7] * 8)));
    const dc = DC.map((counts) => codes(counts, DC_VALUES)), ac = AC.map((counts, i) => codes(counts, AC_VALUES[i]));

    const parts = [];
    let out = new Uint8Array(1 << 20), at = 0, held = 0, bits = 0;
    const byte = (n) => { if (at === out.length) { parts.push(out); out = new Uint8Array(1 << 20); at = 0; } out[at++] = n; };
    const word = (n) => { byte(n >> 8); byte(n & 255); };
    const put = (value, size) => {
      held = (held << size) | (value & ((1 << size) - 1)); bits += size;
      while (bits >= 8) { const n = (held >> (bits - 8)) & 255; byte(n); if (n === 255) byte(0); bits -= 8; }
      held &= (1 << bits) - 1;
    };

    word(0xffd8);
    word(0xffe0); word(16); for (const n of [0x4a, 0x46, 0x49, 0x46, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0]) byte(n);
    tables.forEach((t, id) => { word(0xffdb); word(67); byte(id); for (const i of ZIGZAG) byte(t[i]); });
    word(0xffc0); word(17); byte(8); word(height); word(width); byte(3);
    for (const [id, sampling, table] of [[1, 0x22, 0], [2, 0x11, 1], [3, 0x11, 1]]) { byte(id); byte(sampling); byte(table); }
    for (const id of [0, 1]) for (const [kind, counts, values] of [[0, DC[id], DC_VALUES], [16, AC[id], AC_VALUES[id]]]) {
      word(0xffc4); word(19 + values.length); byte(kind | id); counts.forEach(byte); values.forEach(byte);
    }
    word(0xffda); word(12); byte(3); for (const [id, table] of [[1, 0], [2, 0x11], [3, 0x11]]) { byte(id); byte(table); }
    byte(0); byte(63); byte(0);

    // Arai, Agui and Nakajima's transform, rows and then columns.
    const pass = (d, i, s) => {
      const a0 = d[i] + d[i + 7 * s], a7 = d[i] - d[i + 7 * s], a1 = d[i + s] + d[i + 6 * s], a6 = d[i + s] - d[i + 6 * s];
      const a2 = d[i + 2 * s] + d[i + 5 * s], a5 = d[i + 2 * s] - d[i + 5 * s], a3 = d[i + 3 * s] + d[i + 4 * s], a4 = d[i + 3 * s] - d[i + 4 * s];
      const b0 = a0 + a3, b3 = a0 - a3, b1 = a1 + a2, b2 = a1 - a2;
      d[i] = b0 + b1; d[i + 4 * s] = b0 - b1;
      const z1 = (b2 + b3) * 0.707106781;
      d[i + 2 * s] = b3 + z1; d[i + 6 * s] = b3 - z1;
      const c0 = a4 + a5, c1 = a5 + a6, c2 = a6 + a7;
      const z5 = (c0 - c2) * 0.382683433, z2 = 0.541196100 * c0 + z5, z4 = 1.306562965 * c2 + z5, z3 = c1 * 0.707106781;
      const z11 = a7 + z3, z13 = a7 - z3;
      d[i + 5 * s] = z13 + z2; d[i + 3 * s] = z13 - z2; d[i + s] = z11 + z4; d[i + 7 * s] = z11 - z4;
    };
    const sizeOf = (n) => 32 - Math.clz32(n < 0 ? -n : n);
    const level = new Int32Array(64);
    const block = (d, table, before) => {
      for (let i = 0; i < 64; i += 8) pass(d, i, 1);
      for (let i = 0; i < 8; i++) pass(d, i, 8);
      const by = divide[table];
      for (let k = 0; k < 64; k++) { const n = d[ZIGZAG[k]] * by[ZIGZAG[k]]; level[k] = n < 0 ? Math.ceil(n - 0.5) : Math.floor(n + 0.5); }
      const step = level[0] - before, first = sizeOf(step);
      put(dc[table][first * 2], dc[table][first * 2 + 1]);
      if (first) put(step < 0 ? step - 1 : step, first);
      let last = 63;
      while (last > 0 && level[last] === 0) last--;
      let zeros = 0;
      for (let k = 1; k <= last; k++) {
        const n = level[k];
        if (n === 0) { zeros++; continue; }
        while (zeros > 15) { put(ac[table][0xf0 * 2], ac[table][0xf0 * 2 + 1]); zeros -= 16; }
        const size = sizeOf(n), both = (zeros << 4) | size;
        put(ac[table][both * 2], ac[table][both * 2 + 1]);
        put(n < 0 ? n - 1 : n, size);
        zeros = 0;
      }
      if (last < 63) put(ac[table][0], ac[table][1]);
      return level[0];
    };

    const Y = [0, 1, 2, 3].map(() => new Float32Array(64)), U = new Float32Array(64), V = new Float32Array(64);
    let wasY = 0, wasU = 0, wasV = 0;
    return {
      // `tall` rows of RGBA; every strip but the last is a multiple of 16.
      rows(data, tall) {
        for (let top = 0; top < tall; top += 16) {
          for (let left = 0; left < width; left += 16) {
            U.fill(0); V.fill(0);
            for (let y = 0; y < 16; y++) {
              const row = Math.min(top + y, tall - 1) * width;
              for (let x = 0; x < 16; x++) {
                const o = (row + Math.min(left + x, width - 1)) * 4, r = data[o], g = data[o + 1], b = data[o + 2];
                Y[(y >> 3) * 2 + (x >> 3)][(y & 7) * 8 + (x & 7)] = 0.299 * r + 0.587 * g + 0.114 * b - 128;
                const c = (y >> 1) * 8 + (x >> 1);
                U[c] += (-0.168736 * r - 0.331264 * g + 0.5 * b) / 4;
                V[c] += (0.5 * r - 0.418688 * g - 0.081312 * b) / 4;
              }
            }
            for (const one of Y) wasY = block(one, 0, wasY);
            wasU = block(U, 1, wasU);
            wasV = block(V, 1, wasV);
          }
        }
      },
      done() {
        if (bits) put(0x7f, 8 - bits);
        word(0xffd9);
        return new Blob([...parts, out.subarray(0, at)], { type: "image/jpeg" });
      },
    };
  }

  return ["canvas", (particle) => {
    if (particle._class === "Keep") return keep(particle);
    if (particle._class === "Picture") return picture(particle);
    if (particle._class === "Measure") return measure(particle);
    if (particle._class === "Export") return exported(particle);
    if (particle._class !== "Draw") return null;
    const selector = typeof particle.into === "string" && particle.into ? particle.into : "#aquarium-canvas";
    const canvas = typeof doc.querySelector === "function" ? doc.querySelector(selector) : null;
    if (!canvas || typeof canvas.getContext !== "function") return result(false, { reason: "the canvas selector matched no canvas" });
    if (particle.board && typeof particle.board === "object") return drawBoard(canvas, particle);
    leaveBoard(canvas);
    const width = Math.round(number(particle.width));
    const height = Math.round(number(particle.height));
    if (width < 1 || height < 1 || width > MAX_DIMENSION || height > MAX_DIMENSION) {
      return result(false, { reason: `logical size must be between 1 and ${MAX_DIMENSION}` });
    }
    if (!Array.isArray(particle.commands) || particle.commands.length > MAX_COMMANDS) {
      return result(false, { reason: `commands must be an array of at most ${MAX_COMMANDS} items` });
    }
    const rect = typeof canvas.getBoundingClientRect === "function" ? canvas.getBoundingClientRect() : null;
    const cssWidth = Math.max(1, Math.round(number(rect?.width, width)));
    const cssHeight = Math.max(1, Math.round(number(rect?.height, height)));
    // Backing pixels per CSS pixel: the device's ratio (at most 2) unless the
    // frame names its own — `density = 1` is a canvas sized in CSS pixels.
    const dpr = finite(particle.density) ? clamp(particle.density, 0.25, 2) : clamp(number(globalThis.devicePixelRatio, 1), 1, 2);
    const pixelWidth = Math.min(8192, Math.round(cssWidth * dpr));
    const pixelHeight = Math.min(8192, Math.round(cssHeight * dpr));
    if (canvas.width !== pixelWidth) canvas.width = pixelWidth;
    if (canvas.height !== pixelHeight) canvas.height = pixelHeight;
    let ctx2d;
    try { ctx2d = canvas.getContext("2d"); } catch { return result(false, { reason: "Canvas 2D is unavailable" }); }
    if (!ctx2d) return result(false, { reason: "Canvas 2D is unavailable" });
    const frame = [pixelWidth / width, 0, 0, pixelHeight / height, 0, 0];
    ctx2d.setTransform(frame[0], frame[1], frame[2], frame[3], frame[4], frame[5]);
    ctx2d.globalAlpha = 1;
    // `clear = false` paints over what is there, so one scene can be sent as
    // several smaller frames — a scene built a piece at a time never has to
    // assemble one large list.
    if (particle.clear !== false) ctx2d.clearRect(0, 0, width, height);
    const budget = { left: MAX_COMMANDS };
    const kept = keptBy.get(canvas);
    const state = frameState(frame);
    for (const command of particle.commands) paint(ctx2d, command, budget, 0, kept, state);

    const eventClass = typeof particle.event === "string" ? particle.event : "";
    const config = { eventClass, width, height, fire: ctx.asking() };
    if (!attached.has(canvas)) {
      canvas.addEventListener("click", (event) => {
        const current = attached.get(canvas);
        if (!current?.eventClass || !event || !finite(event.clientX) || !finite(event.clientY)) return;
        const bounds = canvas.getBoundingClientRect();
        if (!bounds.width || !bounds.height) return;
        current.fire({
          _class: current.eventClass,
          x: (event.clientX - bounds.left) * current.width / bounds.width,
          y: (event.clientY - bounds.top) * current.height / bounds.height,
          pointer_type: typeof event.pointerType === "string" ? event.pointerType : "mouse",
        });
      });
    }
    attached.set(canvas, config);
    // The element's own size, so a scene can lay itself out for the screen it
    // is on, and the page's clock, so it can move by time rather than by frame.
    const time = typeof globalThis.performance?.now === "function" ? globalThis.performance.now() : Date.now();
    return result(true, { width, height, view_width: cssWidth, view_height: cssHeight, time });
  }];
}
