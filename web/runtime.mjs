// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
// The page's half — the language's own, and a slot for each browser module's.
//
// A module for the browser is two pieces of code. One is compiled into the
// `.wasm`: it takes a particle, works out what was asked, and calls a function
// it deliberately left undefined. The other is that function, written in the
// only language that can reach a page. Neither is a module on its own, so a
// module keeps both halves together — its `page.mjs` sits beside its Rust.
//
// This file is the part that belongs to nobody in particular: the four
// functions the language itself needs from a host with no operating system,
// and the wiring that lets a page fire a particle back. `code build --target
// wasm` writes it out with the halves of the modules the application actually
// linked pasted into `PARTS` below — so an application carries what it linked
// and not one line more, and both halves come out of the same build.
//
// Two rules run through all of it, this file and every module's half:
//
//   - **Nothing here interprets.** No `innerHTML`, no `eval`, no property
//     reached by name, no handler built from text. A tree built out of
//     someone's name is data all the way to the page and cannot become code
//     on the way.
//   - **Nothing trusts an address or a length that came from outside.** When
//     something has to cross, the module hands over a buffer of its own and
//     how much room it has. Containment of an honest mistake, not a boundary:
//     this file and the module share one memory.
//
// Usage:
//
//   import { runWasm } from "./host.mjs";
//   await runWasm("app.wasm");
//
// or, when the page wants to hold on to the instance:
//
//   const host = createHost();
//   const { instance } = await WebAssembly.instantiate(bytes, { env: host.env });
//   host.start(instance);

/// Every linked module's half, pasted in at build time.
///
/// Each is a function of one context returning `[name, answer]`: the module's
/// own name, and what it does with a particle. **A module speaks particles in
/// both directions** — toward the language and toward the page — so a half
/// here takes the particle its module was sent and returns the one it
/// answers. Nothing crosses as a pointer, a length, or a shape invented for
/// one module.
const DEBUG_MODULE_CALLS = false; //__CODE_WEB_DEBUG__

const PARTS = [
  //__CODE_WEB_PARTS__
];

/// How many bytes one `TextDecoder` reads before a fresh one takes over.
const DECODER_LIFE = 256 * 1024 * 1024;

/// Builds the import object a `code` wasm module needs, and the one call that
/// starts it.
///
/// `doc` is the document to draw into — passed in rather than reached for, so
/// a test can hand over a small stand-in and check what the module did
/// without a browser. `log` is where `console`'s lines go.
///
/// `store` and `address` are the same idea for what is remembered and for
/// where the reader is. Null means the browser's own, which the half that
/// needs one knows how to reach — this file does not.
///
/// `guard` stands between a module's half and the particle it was sent. Null
/// for a program that *is* the page: nothing comes between it and its own
/// modules. A program running inside another is given one, which is how its
/// host decides what it may reach.
///
/// All four together are what makes a second world on one page possible: the
/// `guest` module calls this again, with a document that stops at a
/// container, keys under a prefix, a slice of the address, and a guard that
/// asks the host program. The halves it builds cannot tell the difference.
export function createHost({
  doc = globalThis.document,
  log = (s) => console.log(s),
  store = null,
  address = null,
  guard = null,
  flowParent = null,
  program = null,
} = {}) {
  // Safari 18 counts every byte a TextDecoder has ever read and refuses all
  // text ("Bad value") once that passes 2 GiB, until the page is reloaded.
  // A fresh one long before that; browsers without the count lose nothing.
  let decoder = new TextDecoder();
  let decoded = 0;
  const decode = (bytes) => {
    decoded += bytes.length;
    if (decoded > DECODER_LIFE) {
      decoder = new TextDecoder();
      decoded = bytes.length;
    }
    return decoder.decode(bytes);
  };
  const enc = new TextEncoder();
  let memory;
  let exports = null;
  let eventAt = 0;
  let fire = () => {};
  let ask = () => null;

  const str = (ptr, len) => decode(new Uint8Array(memory.buffer, ptr, len));

  // Questions in binary (runtime.c, "The question in binary"): on once the
  // runtime agrees in `start`. `readWire` makes what `JSON.parse` would have
  // made of the same question written as JSON.
  let wireBinary = false;
  // Short texts repeat (keys, ops, colours, module names): found again by a
  // hash of their bytes and checked byte for byte.
  const shortTexts = new Map();
  const shortText = (u8, from, n) => {
    const to = from + n;
    if (n > 32) return decode(u8.subarray(from, to));
    let hash = n;
    for (let i = from; i < to; i++) {
      const c = u8[i];
      if (c >= 0x80) return decode(u8.subarray(from, to));
      hash = (Math.imul(hash, 31) + c) | 0;
    }
    const known = shortTexts.get(hash);
    if (known !== undefined && known.length === n) {
      let same = true;
      for (let i = 0; same && i < n; i++) same = known.charCodeAt(i) === u8[from + i];
      if (same) return known;
    }
    const made = String.fromCharCode.apply(null, u8.subarray(from, to));
    if (shortTexts.size >= 4096) shortTexts.clear();
    shortTexts.set(hash, made);
    return made;
  };
  const readWire = (ptr, len) => {
    const buffer = memory.buffer;
    const u8 = new Uint8Array(buffer);
    const view = new DataView(buffer);
    const end = ptr + len;
    let at = ptr + 1;
    const need = (n) => { if (at + n > end) throw new Error("a binary question ended early"); };
    const u32 = () => { need(4); const n = view.getUint32(at, true); at += 4; return n; };
    const text = () => {
      const n = u32();
      need(n);
      const from = at;
      at += n;
      return shortText(u8, from, n);
    };
    const value = () => {
      need(1);
      const tag = u8[at++];
      switch (tag) {
        case 0: { need(8); const d = view.getFloat64(at, true); at += 8; return d; }
        case 1: return text();
        case 2: return false;
        case 3: return true;
        case 4: return null;
        case 5: { const n = u32(); const list = new Array(n); for (let i = 0; i < n; i++) list[i] = value(); return list; }
        case 6: {
          const n = u32();
          const object = {};
          for (let i = 0; i < n; i++) {
            const key = text();
            const v = value();
            // As JSON.parse does: an own property, never the prototype.
            if (key === "__proto__") Object.defineProperty(object, key, { value: v, enumerable: true, writable: true, configurable: true });
            else object[key] = v;
          }
          return object;
        }
        case 7: {
          const n = u32();
          need(1);
          const pad = u8[at++];
          need(pad + 8 * n);
          at += pad;
          const list = new Array(n);
          if (at % 8 === 0) {
            const numbers = new Float64Array(buffer, at, n);
            for (let i = 0; i < n; i++) list[i] = numbers[i];
          } else {
            for (let i = 0; i < n; i++) list[i] = view.getFloat64(at + 8 * i, true);
          }
          at += 8 * n;
          return list;
        }
        default: throw new Error(`a binary question has an unknown tag ${tag}`);
      }
    };
    const read = value();
    if (at !== end) throw new Error("a binary question has bytes left over");
    return read;
  };
  // A module's question, whichever way the runtime wrote it.
  const readQuestion = (ptr, len) => (wireBinary && len > 0 && new Uint8Array(memory.buffer, ptr, 1)[0] === 1
    ? readWire(ptr, len)
    : JSON.parse(str(ptr, len)));

  // Only instrumented wasm calls flow_on. Quiet programs keep their original
  // event path; no clocks, steps or root copies are used for them.
  let flowsOn = false;
  let enableFlowEvents = () => {};
  const handled = new Set();
  const graph = flowParent?.graph ?? { active: null, delivering: false };
  const owner = () => flowParent?.owner() ?? (flowsOn ? deliverTrace : null);
  const flows = { graph, owner };
  const mono = () => performance.now();
  const round = (n) => Math.round(n * 1000) / 1000;
  const beginFlow = (target, name, particle, from) => {
    if (graph.delivering) return -1;
    let flow = graph.active;
    if (!flow) {
      const deliver = owner();
      if (!from || !deliver) return -1;
      flow = graph.active = {
        root: { from, class: name, particle, program },
        started: Date.now(), clock: mono(), steps: [], open: [], dropped: 0, deliver,
      };
    }
    if (flow.steps.length >= 500) { flow.dropped++; return -2; }
    const id = flow.steps.length;
    flow.steps.push({ id, parent: flow.open.at(-1) ?? null, target, class: name,
      at: mono() - flow.clock, ms: 0, ok: true, failure: null, program });
    flow.open.push(id);
    return id;
  };
  // `failure` is `{ message, at }` of the Exception a step answered; a program
  // built before it was sent leaves it out.
  const finishFlow = (id, ok, failure = null) => {
    const flow = graph.active;
    if (id < 0 || !flow) return;
    const now = mono() - flow.clock;
    while (flow.open.length) {
      const top = flow.open.pop();
      const step = flow.steps[top];
      step.ms = round(now - step.at);
      step.at = round(step.at);
      step.ok = top === id ? ok : false;
      step.failure = step.ok ? null : failure;
      if (top === id) break;
    }
    if (id !== 0) return;
    graph.active = null;
    const trace = { _class: "Trace", root: flow.root, started: flow.started,
      ms: flow.steps[0].ms, ok: flow.steps[0].ok, steps: flow.steps, dropped: flow.dropped };
    graph.delivering = true;
    try { flow.deliver(trace); } finally { graph.delivering = false; }
  };
  // Called directly rather than through ask's event wrapper: Trace cannot
  // trace itself, even when its handler calls a guest or a furnished module.
  const deliverTrace = (trace) => rawAsk(trace);
  let rawAsk = () => null;

  /// Writes `text` into a buffer the module owns and says how much landed.
  /// Cut rather than refused: the caller was told the capacity, and a
  /// truncated value beats a program that cannot start.
  const writeInto = (text, ptr, cap) => {
    const b = enc.encode(text);
    const n = Math.min(b.length, cap);
    new Uint8Array(memory.buffer).set(b.subarray(0, n), ptr);
    return n;
  };

  /// Writes an event into the runtime's buffer, asking for the room first,
  /// and says where it landed and how much: the buffer grows to fit and may
  /// move when it does. A runtime built before it could grow is written the
  /// old way, into what it has — a guest runs on its host's copy of this
  /// file, and the two need not be the same age.
  const writeEvent = (e, text) => {
    const b = enc.encode(text);
    const at = e.code_event_text_reserve
      ? e.code_event_text_reserve(BigInt(b.length))
      : e.code_event_text();
    const cap = Number(e.code_event_text_capacity());
    const n = Math.min(b.length, cap);
    new Uint8Array(memory.buffer).set(b.subarray(0, n), at);
    eventAt = at;
    return { at, n, cap };
  };

  const env = {
    // The language itself, on a host with no operating system: a clock, an
    // error sink, and turning a double into text and back — which a
    // freestanding build cannot compute and asks for.
    code_host_error(ptr, len) {
      throw new Error("wasm error: " + str(ptr, len));
    },
    code_host_now: () => Math.floor(Date.now() / 1000),
    code_host_flow_on: () => { flowsOn = true; enableFlowEvents(); },
    code_host_flow_quiet: on => {
      if (on >= 0) graph.delivering = !!on;
      return graph.delivering ? 1 : 0;
    },
    code_host_flow_handles: (ptr, len) => handled.add(str(ptr, len)),
    code_host_flow_begin(target, targetLen, name, nameLen, from, fromLen, json, jsonLen) {
      return BigInt(beginFlow(str(target, targetLen), str(name, nameLen),
        jsonLen ? JSON.parse(str(json, jsonLen)) : null, fromLen ? str(from, fromLen) : null));
    },
    code_host_flow_finish: (id, ok, json, jsonLen) =>
      finishFlow(Number(id), !!ok, jsonLen ? JSON.parse(str(json, jsonLen)) : null),
    // Minutes to add to UTC to get this page's clock. `getTimezoneOffset`
    // counts the other way round — minutes to add to local to get UTC — so
    // the sign is flipped here, once, rather than in every caller.
    code_host_tz_offset: () => -new Date().getTimezoneOffset(),
    code_host_number_exact(value, ptr, cap) {
      const b = enc.encode(value.toExponential(40));
      if (b.length >= cap) return -1;
      new Uint8Array(memory.buffer).set(b, ptr);
      return b.length;
    },
    code_host_number_parse: (ptr, len) => Number(str(ptr, len)),
    // The significant digits of the shortest spelling that reads back as
    // `value`: `toExponential()`'s, without its sign, point and exponent.
    code_host_number_shortest(value, ptr, cap) {
      const b = enc.encode(value.toExponential().replace(/^-|e.*$|\./g, ""));
      if (b.length >= cap) return 0;
      new Uint8Array(memory.buffer).set(b, ptr);
      return b.length;
    },
  };

  // The world every module's half is given. `fire` and `ask` are passed as
  // wrappers because they cannot be wired until the instance exists, and the
  // parts are built before it does.
  const ctx = {
    doc,
    log,
    store,
    address,
    flows,
    // Whose page half this is: the guest's name when one program runs
    // another, null for the program that is the page. `telemetry` says whose
    // trouble a line is with it.
    program,
    fire: (particle) => fire(particle),
    // A `fire` for what is said later to the one asking now: taken while a
    // question is being answered. Where several files of the program handle a
    // class, it reaches the one that asked, if that handles it.
    asking: () => {
      const file = currentAsker();
      return file < 0 ? ctx.fire : (particle) => fire(particle, file);
    },
    ask: (particle) => ask(particle),
  };
  let currentInstance = () => 0;
  let currentAsker = () => -1;
  const answering = new Map();
  for (const part of PARTS) {
    const [name, answer] = part(ctx);
    answering.set(name, { part, instances: new Map([[0, answer]]) });
  }

  const answer_here = (name, particle, instance) => {
    const entry = answering.get(name);
    if (!entry) return undefined;
    if (!entry.instances.has(instance)) {
      entry.instances.set(instance, entry.part(ctx)[1]);
    }
    return entry.instances.get(instance)(particle);
  };
  // A guarded program's modules answer to its host first, which can carry the
  // particle out, refuse it, or answer in the module's place.
  const answer_for = (name, particle, instance) => {
    const local = (name, particle) => answer_here(name, particle, instance);
    return guard ? guard(name, particle, local) : local(name, particle);
  };

  // The one door from any browser module to its half here: a particle in as
  // JSON, a particle out as JSON, under the module's name.
  //
  // **Nothing thrown escapes.** A half that throws would take the whole
  // program's dispatch down with it, from inside a handler, over something
  // as ordinary as a browser refusing storage. So every answer is caught here
  // and becomes an `Exception` particle — which is what the language reads a
  // failure as anyway, and what the same module's machine half returns.
  env.code_web_ask = (namePtr, nameLen, jsonPtr, jsonLen, outPtr, cap) => {
    const name = shortText(new Uint8Array(memory.buffer), namePtr, Number(nameLen));
    // A program built before 2.38 asked first whether its `Length` might be
    // answered in its own wasm. Nothing asks that now (math, strings and
    // arrays answer there without asking); the old question is told no.
    if (cap === -1n) return 0n;
    let result, particle;
    try {
      particle = readQuestion(jsonPtr, Number(jsonLen));
      result = answer_for(name, particle, currentInstance());
    } catch (e) {
      result = { _class: "Exception", source: name, message: String(e?.message ?? e) };
      // A half that threw is a fault in the page, not an answer the program
      // chose: kept for whoever reads the page's trouble, when someone does.
      globalThis.__code_telemetry?.trouble?.({ app: program, level: "error", kind: "module", message: `${name}: ${result.message}` });
    }
    // Nothing answered: no half for this module, or a half that had nothing
    // to say to this class. The module reads a negative length as that, and
    // hands the program null.
    if (result === null || result === undefined) {
      const flow = graph.active;
      if (flow && !graph.delivering && flow.open.length) {
        flow.steps[flow.open.at(-1)].answered = false;
      }
      if (DEBUG_MODULE_CALLS) console.warn(`[code] unanswered module call: ${name} / ${typeof particle?._class === "string" ? particle._class : "<no class>"}`);
      return -1n;
    }
    const text = JSON.stringify(result);
    // A module built with a buffer of its own says how big it is. One that
    // left the buffer to the runtime passes none, and the room is reserved
    // here for exactly what the answer needs — so an answer is never cut.
    if (Number(cap) > 0) return BigInt(writeInto(text, outPtr, Number(cap) - 1));
    const b = enc.encode(text);
    const at = exports.code_web_answer_reserve(BigInt(b.length + 1));
    const room = Number(exports.code_web_answer_capacity());
    if (b.length + 1 > room) return -1n;
    new Uint8Array(memory.buffer).set(b, at);
    return BigInt(b.length);
  };

  return {
    env,

    /// Reads the question a module wrote at `ptr` (`len` bytes) as its page
    /// half receives it, JSON or binary: for a page that wraps
    /// `env.code_web_ask` to watch what crosses.
    question: (ptr, len) => readQuestion(ptr, len),

    /// Tells the program something happened. Nothing comes back.
    fire: (particle) => fire(particle),

    /// Asks the program something and returns the particle it answered, or
    /// null when nothing did. Only meaningful after `start`.
    ask: (particle) => ask(particle),

    /// Wires the instance up and runs it.
    ///
    /// The event path is wired *before* `main`, because the first thing an
    /// application usually does is draw, and a listener fired before this
    /// would reach nothing.
    start(instance) {
      const e = instance.exports;
      exports = e;
      memory = e.memory;
      currentInstance = e.code_web_instance ?? (() => 0);
      currentAsker = e.code_web_asker ?? (() => -1);
      // A runtime older than the binary question has no `code_web_wire`
      // and keeps writing JSON.
      wireBinary = typeof e.code_web_wire === "function" && e.code_web_wire(1) === 1;
      // Under a test in node, as with any other build of a program: a failure
      // nobody takes throws, instead of being lost.
      if (globalThis.process?.env?.CODE_TEST) e.code_tell_failures?.();

      // The particle goes into a buffer the runtime owns, as JSON — one
      // that grows to fit, so a recording arrives whole.
      //
      // Nobody here waits for an answer, so a failure is the program's own to
      // take, in its `Exception … =>`. It is given back for whoever draws the
      // flow, and null when it went well.
      const tell = (particle, file = -1) => {
        const { n } = writeEvent(e, JSON.stringify(particle));
        const told = file < 0 ? e.code_event_fire(BigInt(n)) : e.code_event_fire_to(BigInt(n), file);
        const failed = Number(told ?? 0);
        return failed ? JSON.parse(str(e.code_event_text(), failed)) : null;
      };
      fire = (particle, file) => { tell(particle, file); };

      // The other kind. `fire` tells — a click has happened whether or not
      // the program has an opinion. This asks, and cannot go on without the
      // answer: it is what lets a page put the program in the middle of
      // something. Null when nothing answered.
      rawAsk = (particle) => {
        const { n, cap } = writeEvent(e, JSON.stringify(particle));
        const back = Number(e.code_event_ask(BigInt(n)));
        // Nested events update eventAt themselves. Only an answer larger
        // than the incoming capacity can move it without a JS writeEvent.
        // Avoid an extra wasm call on every quiet, ordinary-sized answer.
        if (back > cap) eventAt = e.code_event_text();
        return back === 0 ? null : JSON.parse(str(eventAt, back));
      };

      // An incoming page event is a root. A guest asking its host while
      // already running is a child under the guest's currently open step.
      const tracedAsk = (particle, from = program ? "host" : "page", send = rawAsk) => {
        if (graph.delivering || (!flowsOn && !flowParent?.owner() && !graph.active)) return send(particle);
        if (flowsOn && !handled.has(particle?._class)) return send(particle);
        const id = beginFlow("this", particle?._class ?? "", particle, from);
        try {
          const answer = send(particle);
          const failed = answer?._class === "Exception";
          finishFlow(id, !failed,
            failed ? { message: answer.message ?? null, at: answer.at ?? null } : null);
          return answer;
        } catch (e) {
          finishFlow(id, false, { message: String(e?.message ?? e), at: null });
          throw e;
        }
      };
      enableFlowEvents = () => {
        ask = tracedAsk;
        fire = (particle, file) => { tracedAsk(particle, "page", (one) => tell(one, file)); };
      };
      // A quiet standalone program uses the original raw paths. main's
      // flow_on import installs the traced paths before any statements run.
      ask = rawAsk;
      if (flowParent?.owner()) enableFlowEvents();
      const started = e.main();
      return started;
    },

    /// Lets the instance go. Nothing told or asked of it afterwards reaches
    /// it, and this host stops holding its memory — which is what lets the
    /// memory of a stopped program actually come back.
    ///
    /// There is nothing to stop for a program that is the page: it ends when
    /// the page does. It matters for one running inside another, where a
    /// timer set before it was unloaded would otherwise fire into an
    /// application that is no longer there.
    stop() {
      fire = () => {};
      ask = rawAsk = () => null;
      flowsOn = false;
      enableFlowEvents = () => {};
      handled.clear();
      memory = undefined;
      currentInstance = () => 0;
      currentAsker = () => -1;
      wireBinary = false;
      answering.clear();
    },
  };
}

/// Fetch, instantiate and start a `code` module — the whole of what a page
/// has to do.
export async function runWasm(url, options) {
  const host = createHost(options);
  const { instance } = await WebAssembly.instantiateStreaming(fetch(url), { env: host.env });
  return host.start(instance);
}
