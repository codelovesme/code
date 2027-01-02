// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
// The page's half of `media`: the microphone, the camera and the speaker.
//
// A particle in, a particle out — but the interesting answers cannot be the
// return value. A recording does not exist when `Record` is asked, and
// waiting for it would mean blocking the page, so the handler answers
// "started" and the bytes arrive later as their own particle. The same shape
// `net_client` uses for a reply that outlives its request.
//
// Asking for a device is asking a person. A refusal is `Denied`, not an
// exception: a reader saying no is an answer.
//
// A recording can end itself: `Record { until_silence_ms }` watches the
// microphone's level, waits for the person to start speaking, and stops
// once they have been quiet for that long — one `Record`, one utterance.
// Quiet with no speech at all fires nothing; the recorder keeps waiting.
//
// A recording can also say how loud it is: `Record { level_every_ms }`
// fires `Level { value }` that often while it records — 0 a quiet room,
// 1 a loud voice — for a line that moves with the voice. Unasked, nothing.
(ctx) => {
  const { doc } = ctx;

  // The attribute `dom` writes for `media = "camera"`. Read here rather than
  // agreed in prose: the two modules never call each other, and this string
  // is the whole of what passes between them.
  const SINK = "data-code-media";

  // What a photograph is cut down to before it leaves, unless `TakePhoto`
  // says otherwise: the longer side in pixels, and the JPEG quality. 1600 at
  // 0.85 is a few hundred KB — a task-sized picture. A keepsake asks for
  // more with `max_side` / `quality`, up to these bounds.
  const PHOTO_MAX_SIDE = 1600;
  const PHOTO_QUALITY = 0.85;
  const PHOTO_LARGEST_SIDE = 8192;

  // What the camera is asked for. Left unsaid, a browser opens a phone's
  // camera at 640×480 whatever the sensor can do, and every photo is
  // that small; asked for this much, it gives the most it has. 4:3 is a
  // photo sensor's own shape.
  const CAMERA_IDEAL = { width: { ideal: 4096 }, height: { ideal: 3072 } };

  let recorder = null;      // MediaRecorder, while recording
  let restarting = false;   // the recorder is being replaced, not finished
  let level = null;         // { ctx, timer }, while the level is watched
  let opening = false;      // the microphone asked for and not yet given
  let stopEarly = false;    // Stop came while it was still being asked for
  let chunks = [];          // what it has handed over so far
  let startedAt = 0;
  let micStream = null;
  let camStream = null;
  let camFacingMode = "environment";
  let camDeviceId = null;   // the camera asked for by id, if one was
  let camFire = ctx.fire;  // for who started the camera
  let camZoom = 1;          // the zoom now: the camera's own, or the module's crop
  let zoomPending = false;  // a camera zoom is on its way to the track
  let watching = null;      // MutationObserver, while the camera is open
  let playing = null;       // HTMLAudioElement, while a sound plays

  // The module's own view of the camera, off the page and never drawn.
  //
  // A photo is taken from this and never from the element the application is
  // showing. That element belongs to `dom`, which replaces it on every
  // redraw — and an application redraws whenever anything changes, so a
  // photo taken just after one would be of an element that had existed for a
  // millisecond and seen no frames. This one is attached once, when the
  // camera opens, and outlives every redraw.
  let ownView = null;

  const ok = (klass, value = true) => ({ _class: klass, ok: value });

  // What counts as speech: the RMS of the signal over this, for at least
  // this long. A room's hum and a breath sit well under it; a voice at a
  // normal distance sits well over.
  const SPEECH_LEVEL = 0.02;
  const ONSET_MS = 150;
  const LEVEL_EVERY_MS = 50;
  // A recorder waiting for a first word is restarted this often so the
  // bytes it holds stay small; nothing is fired when it is.
  const WAITING_RESTART_MS = 20000;
  const DEFAULT_MAX_MS = 30000;
  // What `Level` reports, on a scale a person sees: the RMS at this reads
  // 1, and the square root lifts quiet speech off the floor.
  const LEVEL_FULL = 0.3;
  const levelOf = (rms) => Math.round(Math.sqrt(Math.min(1, rms / LEVEL_FULL)) * 100) / 100;

  /// Watch the microphone's level and stop the recorder when the person
  /// has spoken and then gone quiet for `silenceMs` (when it is > 0), or at
  /// `maxMs` whether or not they have, and fire `Level` every
  /// `reportEveryMs` (when it is > 0). Without an `AudioContext` only the
  /// cap applies and no `Level` is fired.
  function watchLevel(stream, silenceMs, maxMs, reportEveryMs, fire) {
    const AC = globalThis.AudioContext ?? globalThis.webkitAudioContext;
    let analyser = null;
    let audio = null;
    let buffer = null;
    if (typeof AC === "function") {
      try {
        audio = new AC();
        analyser = audio.createAnalyser();
        analyser.fftSize = 2048;
        audio.createMediaStreamSource(stream).connect(analyser);
        buffer = new Float32Array(analyser.fftSize);
      } catch {
        audio = null;
        analyser = null;
      }
    }
    let loudFor = 0;
    let quietFor = 0;
    let waitingFor = 0;
    let spoke = false;
    let sinceReport = reportEveryMs;
    const begun = Date.now();
    const timer = setInterval(() => {
      if (!recorder) return;
      if (Date.now() - begun >= maxMs) {
        stopRecorder();
        return;
      }
      if (!analyser) return;
      analyser.getFloatTimeDomainData(buffer);
      let sum = 0;
      for (let i = 0; i < buffer.length; i++) sum += buffer[i] * buffer[i];
      const rms = Math.sqrt(sum / buffer.length);
      if (reportEveryMs > 0) {
        sinceReport += LEVEL_EVERY_MS;
        if (sinceReport >= reportEveryMs) {
          sinceReport = 0;
          fire({ _class: "Level", value: levelOf(rms) });
        }
      }
      if (silenceMs <= 0) return;
      if (rms >= SPEECH_LEVEL) {
        loudFor += LEVEL_EVERY_MS;
        quietFor = 0;
        if (loudFor >= ONSET_MS) spoke = true;
      } else {
        loudFor = 0;
        quietFor += LEVEL_EVERY_MS;
      }
      if (spoke) {
        if (quietFor >= silenceMs) stopRecorder();
        return;
      }
      waitingFor += LEVEL_EVERY_MS;
      if (waitingFor >= WAITING_RESTART_MS) {
        waitingFor = 0;
        restartRecorder();
      }
    }, LEVEL_EVERY_MS);
    level = { timer, audio };
  }

  function stopWatchingLevel() {
    if (!level) return;
    clearInterval(level.timer);
    const closed = level.audio?.close?.();
    if (closed && typeof closed.catch === "function") closed.catch(() => {});
    level = null;
  }

  function stopRecorder() {
    try {
      recorder?.stop();
    } catch {
      // Already stopped; `onstop` has fired or is about to.
    }
  }

  /// Drop what the recorder holds and start it again on the same stream,
  /// without firing: `onstop` sees `restarting` and starts over.
  function restartRecorder() {
    if (!recorder) return;
    restarting = true;
    stopRecorder();
  }

  /// A recorder on the stream: the pieces it hands over are kept, and its
  /// stop is either the recording's end or, while `restarting`, a fresh
  /// start with nothing kept.
  function startRecorder(stream, fire) {
    chunks = [];
    startedAt = Date.now();
    recorder = new globalThis.MediaRecorder(stream);
    recorder.ondataavailable = (e) => {
      if (e.data && e.data.size) chunks.push(e.data);
    };
    // A recorder that fails mid-way says so through here and then
    // stops; `onstop` still runs, with whatever was handed over.
    recorder.onerror = (e) => {
      fire({
        _class: "Unavailable",
        device: "microphone",
        reason: `the recording failed: ${e?.error?.message ?? e?.error ?? "unknown"}`,
      });
    };
    recorder.onstop = async () => {
      if (restarting && micStream === stream) {
        restarting = false;
        startRecorder(stream, fire);
        return;
      }
      restarting = false;
      const type = recorder?.mimeType || "audio/webm";
      const blob = new Blob(chunks, { type });
      const ms = Date.now() - startedAt;
      recorder = null;
      chunks = [];
      stopWatchingLevel();
      letGo(micStream);
      micStream = null;
      try {
        fire({
          _class: "Recorded",
          audio_base64: await toBase64(blob),
          // The subtype is what a caller needs — "webm", "mp4" —
          // and every browser spells the rest of it differently.
          format: String(type).split(";")[0].split("/")[1] || "webm",
          ms,
        });
      } catch (e) {
        fire({
          _class: "Unavailable",
          device: "microphone",
          reason: `the recording could not be read: ${e}`,
        });
      }
    };
    recorder.start();
  }

  /// A device that could not be had. `Denied` when the person said no,
  /// `Unavailable` when the browser has nothing to offer — different
  /// answers because they call for different next moves.
  function refused(device, error, fire) {
    const name = String(error?.name ?? "");
    const klass =
      name === "NotAllowedError" || name === "SecurityError" ? "Denied" : "Unavailable";
    fire({ _class: klass, device, reason: String(error?.message ?? name ?? "refused") });
  }

  /// Bytes as base64, without a data: prefix — the same shape every other
  /// module moves bytes in, so an application can hand one to another.
  function toBase64(blob) {
    return new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onerror = () => reject(reader.error);
      reader.onload = () => {
        const text = String(reader.result || "");
        const comma = text.indexOf(",");
        resolve(comma < 0 ? text : text.slice(comma + 1));
      };
      reader.readAsDataURL(blob);
    });
  }

  /// The viewfinder the application is showing, if it is showing one.
  ///
  /// `querySelector` and never `querySelectorAll`: hosted inside another
  /// application, `doc` is not the page but a stand-in scoped to this
  /// guest's own container, and it offers exactly what `dom` reaches for —
  /// which is the singular. Reaching for more works standing alone and
  /// fails the moment the application is hosted, which is a bad way to find
  /// out. One viewfinder is also all a camera has to show.
  const sink = () => doc.querySelector(`[${SINK}="camera"]`);

  /// Put the live stream into it.
  ///
  /// `srcObject` is a property, not an attribute, which is exactly why this
  /// is here and not in `dom`: a tree that is data cannot carry a live
  /// object. The application says *where*, this says *what*.
  function fillSinks() {
    if (!camStream) return;
    const el = sink();
    watchPinch(el);
    showDigitalZoom(el);
    if (!el || el.srcObject === camStream) return;
    el.srcObject = camStream;
    // A viewfinder nobody asked to hear, and one that plays without being
    // told to: an application should not have to know either.
    el.muted = true;
    el.playsInline = true;
    const played = el.play?.();
    if (played && typeof played.catch === "function") played.catch(() => {});
  }

  /// A redraw replaces the element the stream was attached to, so attaching
  /// once is attaching until the next keystroke. Watching the page costs
  /// nothing while the camera is shut and is the only way to survive a
  /// redraw the application did not tell us about.
  function watchForSinks() {
    if (watching || !doc.body) return;
    watching = new MutationObserver(() => fillSinks());
    watching.observe(doc.body, { childList: true, subtree: true });
  }

  function stopWatching() {
    watching?.disconnect();
    watching = null;
  }

  function letGo(stream) {
    for (const track of stream?.getTracks?.() ?? []) track.stop();
  }

  /// Attach the stream to the module's own element and wait until it is
  /// actually showing something. `videoWidth` is 0 until the first frame
  /// lands, and a canvas drawn from it before then is a blank rectangle —
  /// which encodes to a perfectly valid, perfectly empty photograph.
  function ownViewReady(stream) {
    if (!ownView) {
      ownView = doc.createElement("video");
      ownView.muted = true;
      ownView.playsInline = true;
    }
    if (ownView.srcObject !== stream) ownView.srcObject = stream;
    const played = ownView.play?.();
    if (played && typeof played.catch === "function") played.catch(() => {});
    if (ownView.videoWidth > 0) return Promise.resolve(ownView);
    return new Promise((resolve) => {
      const done = () => resolve(ownView);
      ownView.addEventListener("loadeddata", done, { once: true });
      // Belt and braces: some browsers have the frame before the event.
      setTimeout(done, 2000);
    });
  }

  const devices = () => globalThis.navigator?.mediaDevices ?? null;

  /// The camera, opened: the one asked for by id, or the one facing the
  /// way asked for — exactly, then as near as the browser has, then any.
  /// Each step asks for the most pixels the camera has.
  function openCamera(media) {
    if (camDeviceId) {
      return media
        .getUserMedia({ video: { deviceId: { exact: camDeviceId }, ...CAMERA_IDEAL } })
        .catch(() => media.getUserMedia({ video: { deviceId: { exact: camDeviceId } } }));
    }
    return media
      .getUserMedia({ video: { facingMode: { exact: camFacingMode }, ...CAMERA_IDEAL } })
      .catch(() => media.getUserMedia({ video: { facingMode: { ideal: camFacingMode }, ...CAMERA_IDEAL } }))
      .catch(() => media.getUserMedia({ video: true }));
  }

  /// Which way a camera looks: "user" (at the person), "environment"
  /// (away), or "" when the browser does not say. Its capabilities say
  /// when they can; a label ("camera2 0, facing back", "Front Camera")
  /// otherwise.
  function facingOf(info) {
    const caps = typeof info?.getCapabilities === "function" ? info.getCapabilities() : null;
    const said = Array.isArray(caps?.facingMode) ? caps.facingMode[0] : caps?.facingMode;
    if (said === "user" || said === "environment") return said;
    const label = String(info?.label ?? "").toLowerCase();
    if (/front|user|selfie|facetime/.test(label)) return "user";
    if (/back|rear|environment|world/.test(label)) return "environment";
    return "";
  }

  /// Every camera the device has. Labels are only there once a camera has
  /// been allowed, which is why this is said when one opens.
  async function camerasNow(media) {
    if (typeof media?.enumerateDevices !== "function") return [];
    try {
      const all = await media.enumerateDevices();
      return all
        .filter((d) => d.kind === "videoinput" && d.deviceId)
        .map((d, i) => ({ camera_id: d.deviceId, label: d.label || `Camera ${i + 1}`, facing: facingOf(d) }));
    } catch {
      return [];
    }
  }

  /// `CameraReady`, with what the application needs to offer a choice:
  /// which camera is open, every camera there is, the picture's size, and
  /// the zoom it allows (a phone whose wide lens is one camera with the
  /// others says so as a zoom below 1).
  async function cameraReady(media, stream) {
    const track = stream?.getVideoTracks?.()[0] ?? null;
    const settings = typeof track?.getSettings === "function" ? track.getSettings() : {};
    const caps = typeof track?.getCapabilities === "function" ? track.getCapabilities() : {};
    const cameras = await camerasNow(media);
    const id = settings.deviceId || camDeviceId || "";
    const known = cameras.find((c) => c.camera_id === id);
    const facing = settings.facingMode || known?.facing || "";
    if (facing === "user" || facing === "environment") camFacingMode = facing;
    const range = zoomRange();
    camZoom = range.kind === "track" ? settings.zoom ?? range.min : 1;
    const zoom = { kind: range.kind, min: range.min, max: range.max, value: camZoom };
    showDigitalZoom(sink());
    return {
      _class: "CameraReady",
      camera_id: id,
      facing,
      cameras,
      width: ownView?.videoWidth || settings.width || 0,
      height: ownView?.videoHeight || settings.height || 0,
      zoom,
    };
  }

  // A camera that cannot zoom is zoomed by the module: the viewfinder is
  // scaled and the photo cropped to match, up to this far.
  const DIGITAL_ZOOM_MAX = 5;
  const CAMERA_ZOOM_MAX = 10;

  const videoTrack = () => camStream?.getVideoTracks?.()[0] ?? null;

  /// How far the open camera zooms: the camera's own range when it has one
  /// ("track"), else the module's crop ("digital").
  function zoomRange() {
    const track = videoTrack();
    const caps = typeof track?.getCapabilities === "function" ? track.getCapabilities() : {};
    if (caps?.zoom && typeof caps.zoom.min === "number" && caps.zoom.max > caps.zoom.min) {
      return { kind: "track", min: caps.zoom.min, max: Math.min(caps.zoom.max, CAMERA_ZOOM_MAX) };
    }
    return { kind: "digital", min: 1, max: DIGITAL_ZOOM_MAX };
  }

  /// Zoom to `want`, clamped: the camera's own zoom when it has one (at
  /// most one change on its way at a time — a pinch asks far faster than a
  /// camera moves), else the viewfinder scaled and the photo cropped.
  function zoomTo(want) {
    const range = zoomRange();
    const z = Math.min(range.max, Math.max(range.min, Number(want) || 1));
    camZoom = z;
    if (range.kind === "track") {
      if (zoomPending) return z;
      zoomPending = true;
      const send = () => {
        const asked = camZoom;
        const applied = videoTrack()?.applyConstraints?.({ advanced: [{ zoom: asked }] });
        const done = () => {
          zoomPending = false;
          if (camZoom !== asked && camStream) {
            zoomPending = true;
            send();
          }
        };
        if (applied && typeof applied.then === "function") applied.then(done, done);
        else done();
      };
      send();
    } else {
      showDigitalZoom(sink());
    }
    return z;
  }

  function showDigitalZoom(el) {
    if (!el?.style) return;
    const digital = zoomRange().kind === "digital" && camZoom > 1;
    el.style.transform = digital ? `scale(${camZoom})` : "";
  }

  /// Pinch on the viewfinder zooms the camera, live; a trackpad's pinch
  /// (a wheel with ctrl) does too. `CameraZoomed { zoom }` says where the
  /// pinch ended. Two fingers are the camera's, not the page's zoom.
  function watchPinch(el) {
    if (!el || el.__codePinch || typeof el.addEventListener !== "function") return;
    el.__codePinch = true;
    let start = null;
    const apart = (t) => Math.hypot(t[0].clientX - t[1].clientX, t[0].clientY - t[1].clientY);
    el.addEventListener("touchstart", (e) => {
      if (e.touches?.length === 2) {
        start = { d: apart(e.touches) || 1, z: camZoom };
        e.preventDefault?.();
      }
    }, { passive: false });
    el.addEventListener("touchmove", (e) => {
      if (!start || e.touches?.length !== 2) return;
      e.preventDefault?.();
      zoomTo(start.z * (apart(e.touches) / start.d));
    }, { passive: false });
    const end = (e) => {
      if (!start || (e.touches?.length ?? 0) >= 2) return;
      start = null;
      camFire({ _class: "CameraZoomed", zoom: camZoom });
    };
    el.addEventListener("touchend", end);
    el.addEventListener("touchcancel", end);
    // Safari's own pinch gesture would zoom the page.
    for (const name of ["gesturestart", "gesturechange"]) {
      el.addEventListener(name, (e) => e.preventDefault?.(), { passive: false });
    }
    el.addEventListener("wheel", (e) => {
      if (!e.ctrlKey) return;
      e.preventDefault?.();
      zoomTo(camZoom * Math.exp(-e.deltaY / 100));
      camFire({ _class: "CameraZoomed", zoom: camZoom });
    }, { passive: false });
  }

  // A picture the program already holds, made small: a list's preview of a
  // photo that is megabytes, so a page of them is kilobytes. The longer side
  // is cut to `max_side` (400 by default) at JPEG `quality` (0.8); a picture
  // already that small is redrawn as it is. The browser decodes it, so what
  // it can show it can shrink, and a phone photo's own turn (its Exif
  // orientation) is applied the way the browser shows it.
  const SHRINK_MAX_SIDE = 400;
  const SHRINK_QUALITY = 0.8;

  function bytesOf(b64) {
    const raw = atob(b64);
    const bytes = new Uint8Array(raw.length);
    for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
    return bytes;
  }

  async function decoded(blob) {
    if (typeof createImageBitmap === "function") {
      try {
        return await createImageBitmap(blob, { imageOrientation: "from-image" });
      } catch (_) {
        // Some browsers refuse the option; the plain call still decodes.
        return await createImageBitmap(blob);
      }
    }
    const url = URL.createObjectURL(blob);
    try {
      const img = new Image();
      await new Promise((done, fail) => {
        img.onload = done;
        img.onerror = () => fail(new Error("the browser could not read it as a picture"));
        img.src = url;
      });
      return img;
    } finally {
      URL.revokeObjectURL(url);
    }
  }

  async function shrink(particle, fire) {
    const ref = particle.ref ?? null;
    const refuse = (reason) => fire({ _class: "Unshrinkable", ref, reason });
    try {
      const picture = await decoded(new Blob([bytesOf(particle.image_base64)], { type: particle.content_type || "image/jpeg" }));
      const width = picture.width || picture.naturalWidth;
      const height = picture.height || picture.naturalHeight;
      if (!width || !height) return refuse("the picture has no size");
      const asked = Number(particle.max_side);
      const maxSide = asked > 0 ? Math.min(PHOTO_LARGEST_SIDE, asked) : SHRINK_MAX_SIDE;
      const q = Number(particle.quality);
      const quality = q > 0 && q <= 1 ? q : SHRINK_QUALITY;
      const scale = Math.min(1, maxSide / Math.max(width, height));
      const w = Math.max(1, Math.round(width * scale));
      const h = Math.max(1, Math.round(height * scale));
      const canvas = doc.createElement("canvas");
      canvas.width = w;
      canvas.height = h;
      const pen = canvas.getContext("2d");
      if (!pen) return refuse("this browser has no 2d canvas to draw on");
      pen.drawImage(picture, 0, 0, w, h);
      picture.close?.();
      const blob = await new Promise((done) => canvas.toBlob(done, "image/jpeg", quality));
      if (!blob) return refuse("the picture could not be encoded");
      fire({ _class: "Shrunk", ref, image_base64: await toBase64(blob), content_type: "image/jpeg", width: w, height: h });
    } catch (e) {
      refuse(String(e?.message ?? e));
    }
  }

  return [
    "media",
    (particle) => {
      const fire = ctx.asking();
      switch (particle._class) {
        case "Record": {
          if (recorder || opening) return ok("RecordResult", false);
          const media = devices();
          if (!media) {
            fire({
              _class: "Unavailable",
              device: "microphone",
              reason: "this browser offers no media devices",
            });
            return ok("RecordResult", false);
          }
          // Optional: end the recording itself. `until_silence_ms` waits
          // for speech and then for that much quiet; `max_ms` caps it
          // either way (thirty seconds when only silence was asked for).
          const untilSilence = Number(particle.until_silence_ms) > 0 ? Number(particle.until_silence_ms) : 0;
          // Optional: how loud it is, as `Level`, this often — never more
          // often than the level is read.
          const reportEvery =
            Number(particle.level_every_ms) > 0 ? Math.max(LEVEL_EVERY_MS, Number(particle.level_every_ms)) : 0;
          const maxMs =
            Number(particle.max_ms) > 0 ? Number(particle.max_ms) : untilSilence > 0 ? DEFAULT_MAX_MS : Infinity;
          opening = true;
          stopEarly = false;
          media
            .getUserMedia({ audio: true })
            .then((stream) => {
              opening = false;
              // Stopped before the microphone was given — a press and a
              // release quicker than a permission prompt. Nothing was
              // recorded, and the answer says so rather than never coming;
              // and the microphone is let go, not left on.
              if (stopEarly) {
                stopEarly = false;
                letGo(stream);
                fire({ _class: "Recorded", audio_base64: "", format: "none", ms: 0 });
                return;
              }
              micStream = stream;
              startRecorder(stream, fire);
              if (untilSilence > 0 || maxMs !== Infinity || reportEvery > 0)
                watchLevel(stream, untilSilence, maxMs, reportEvery, fire);
            })
            .catch((e) => {
              opening = false;
              stopEarly = false;
              refused("microphone", e, fire);
            });
          return ok("RecordResult");
        }

        case "StopRecording": {
          // Asked for and not yet given: the stop is kept and honoured the
          // moment the microphone arrives. `ok` — a `Recorded` will follow.
          if (opening) {
            stopEarly = true;
            return ok("StopResult");
          }
          if (!recorder) return ok("StopResult", false);
          // `onstop` is what fires `Recorded`; stopping is all this has to
          // do — and a stop asked for is the recording's end even while
          // the recorder was about to be restarted.
          restarting = false;
          stopRecorder();
          return ok("StopResult");
        }

        case "StartCamera": {
          if (camStream) {
            fillSinks();
            return ok("StartCameraResult");
          }
          const media = devices();
          if (!media) {
            fire({
              _class: "Unavailable",
              device: "camera",
              reason: "this browser offers no media devices",
            });
            return ok("StartCameraResult", false);
          }
          if (typeof particle.camera_id === "string" && particle.camera_id) camDeviceId = particle.camera_id;
          if (particle.facing === "user" || particle.facing === "environment") {
            camFacingMode = particle.facing;
            if (!particle.camera_id) camDeviceId = null;
          }
          openCamera(media)
            .then(async (stream) => {
              camStream = stream;
              camFire = fire;
              watchForSinks();
              fillSinks();
              // Ready means there is a frame to photograph, not merely that
              // permission was given — otherwise the first `TakePhoto` after
              // it is a race the application cannot see.
              await ownViewReady(stream);
              fire(await cameraReady(media, stream));
            })
            .catch((e) => refused("camera", e, fire));
          return ok("StartCameraResult");
        }

        case "SwitchCamera": {
          if (!camStream) return ok("SwitchCameraResult", false);
          const media = devices();
          if (!media) return ok("SwitchCameraResult", false);
          const shown = sink();
          if (shown) shown.srcObject = null;
          if (ownView) ownView.srcObject = null;
          letGo(camStream);
          camStream = null;
          camZoom = 1;
          showDigitalZoom(shown);
          // A camera named by id is that camera; none named is the other
          // side's, the way a front/back button means.
          if (typeof particle.camera_id === "string" && particle.camera_id) {
            camDeviceId = particle.camera_id;
          } else if (particle.facing === "user" || particle.facing === "environment") {
            camDeviceId = null;
            camFacingMode = particle.facing;
          } else {
            camDeviceId = null;
            camFacingMode = camFacingMode === "environment" ? "user" : "environment";
          }
          openCamera(media)
            .then(async (stream) => {
              camStream = stream;
              fillSinks();
              await ownViewReady(stream);
              fire(await cameraReady(media, stream));
            })
            .catch((e) => refused("camera", e, fire));
          return ok("SwitchCameraResult");
        }

        case "ZoomCamera": {
          const want = Number(particle.zoom);
          if (!camStream || !Number.isFinite(want)) return ok("ZoomCameraResult", false);
          return { _class: "ZoomCameraResult", ok: true, zoom: zoomTo(want) };
        }

        case "Shrink": {
          if (typeof particle.image_base64 !== "string" || particle.image_base64 === "") return ok("ShrinkResult", false);
          shrink(particle, fire);
          return ok("ShrinkResult");
        }
        case "TakePhoto": {
          if (!camStream) return ok("TakePhotoResult", false);
          const stream = camStream;
          ownViewReady(stream).then((view) => {
            const width = view.videoWidth;
            const height = view.videoHeight;
            if (!width || !height) {
              fire({
                _class: "Unavailable",
                device: "camera",
                reason: "the camera has not produced a frame yet",
              });
              return;
            }
            // A phone's frame is several thousand pixels across, and as JPEG
            // then base64 that is more than a service takes in one request.
            // Nothing here needs it: the photograph is kept, not printed.
            // So the longer side is capped, the way the application this
            // replaced did before sending — a task-sized picture, in a
            // request-sized body.
            const asked = Number(particle.max_side);
            const maxSide = asked > 0 ? Math.min(PHOTO_LARGEST_SIDE, asked) : PHOTO_MAX_SIDE;
            const q = Number(particle.quality);
            const quality = q > 0 && q <= 1 ? q : PHOTO_QUALITY;
            // What the viewfinder shows: the module's zoom is a centred
            // crop, and a shape asked for ("portrait", "landscape") that
            // the frame is not is the frame's own proportions turned — a
            // centred crop the viewfinder shows as `object-fit: cover`.
            const dz = zoomRange().kind === "digital" ? Math.max(1, camZoom) : 1;
            let sw = width / dz;
            let sh = height / dz;
            const wantWide = particle.orientation === "landscape";
            const wantTall = particle.orientation === "portrait";
            if ((wantWide && sh > sw) || (wantTall && sw > sh)) {
              const aspect = sh / sw;
              if (sw / sh > aspect) sw = sh * aspect;
              else sh = sw / aspect;
            }
            const sx = (width - sw) / 2;
            const sy = (height - sh) / 2;
            const scale = Math.min(1, maxSide / Math.max(sw, sh));
            const w = Math.max(1, Math.round(sw * scale));
            const h = Math.max(1, Math.round(sh * scale));
            const canvas = doc.createElement("canvas");
            canvas.width = w;
            canvas.height = h;
            const pen = canvas.getContext("2d");
            if (!pen) {
              fire({
                _class: "Unavailable",
                device: "camera",
                reason: "this browser has no 2d canvas to draw the frame on",
              });
              return;
            }
            pen.drawImage(view, sx, sy, sw, sh, 0, 0, w, h);
            canvas.toBlob(async (blob) => {
            if (!blob) {
              fire({
                _class: "Unavailable",
                device: "camera",
                reason: "the frame could not be encoded",
              });
              return;
            }
            try {
              fire({
                _class: "Captured",
                image_base64: await toBase64(blob),
                width: w,
                height: h,
                orientation: w > h ? "landscape" : "portrait",
              });
            } catch (e) {
              fire({
                _class: "Unavailable",
                device: "camera",
                reason: `the frame could not be read: ${e}`,
              });
            }
            }, "image/jpeg", quality);
          });
          return ok("TakePhotoResult");
        }

        case "Play": {
          const audio = typeof particle.audio_base64 === "string" ? particle.audio_base64 : "";
          const format = typeof particle.format === "string" && particle.format ? particle.format : "wav";
          if (!audio || typeof globalThis.Audio !== "function") return ok("PlayResult", false);
          // One sound at a time: a new one replaces what was playing, and
          // the replaced one does not get to say it ended.
          if (playing) {
            playing.onended = null;
            playing.onerror = null;
            try { playing.pause(); } catch { /* already stopped */ }
            playing = null;
          }
          const sound = new globalThis.Audio(`data:audio/${format};base64,${audio}`);
          const done = () => {
            if (playing !== sound) return;
            playing = null;
            fire({ _class: "Played" });
          };
          sound.onended = done;
          sound.onerror = () => {
            if (playing !== sound) return;
            playing = null;
            fire({ _class: "Unavailable", device: "speaker", reason: "the sound could not be played" });
          };
          playing = sound;
          const started = sound.play?.();
          if (started && typeof started.catch === "function") {
            started.catch((e) => {
              if (playing !== sound) return;
              playing = null;
              refused("speaker", e, fire);
            });
          }
          return ok("PlayResult");
        }

        case "StopPlaying": {
          if (!playing) return ok("StopResult", false);
          const sound = playing;
          playing = null;
          sound.onended = null;
          sound.onerror = null;
          try { sound.pause(); } catch { /* already stopped */ }
          return ok("StopResult");
        }

        // Where the device is, when the person lets the page know. The
        // answer is later, like a recording: the browser asks the person
        // first, and a fix can take seconds. `Located { lat, lon, accuracy,
        // at }` — degrees, metres, unix seconds of the fix — or `Denied` /
        // `Unavailable { device = "location" }`, never an Exception.
        case "Locate": {
          const geo = globalThis.navigator?.geolocation;
          if (!geo || typeof geo.getCurrentPosition !== "function") {
            fire({ _class: "Unavailable", device: "location", reason: "this browser cannot say where it is" });
            return ok("LocateResult", false);
          }
          const timeout = Number.isFinite(particle.timeout_ms) ? Math.max(1000, particle.timeout_ms) : 15000;
          const maximumAge = Number.isFinite(particle.max_age_ms) ? Math.max(0, particle.max_age_ms) : 60000;
          geo.getCurrentPosition(
            (position) => {
              const c = position.coords;
              fire({
                _class: "Located",
                lat: c.latitude,
                lon: c.longitude,
                accuracy: Number.isFinite(c.accuracy) ? c.accuracy : null,
                at: Math.floor((position.timestamp || Date.now()) / 1000),
              });
            },
            (error) => {
              const denied = error && error.code === 1;
              fire({
                _class: denied ? "Denied" : "Unavailable",
                device: "location",
                reason: String(error?.message || (denied ? "the person said no" : "no position could be had")),
              });
            },
            { enableHighAccuracy: particle.precise === true, timeout, maximumAge },
          );
          return ok("LocateResult");
        }

        case "StopCamera": {
          if (!camStream) return ok("StopResult", false);
          const shown = sink();
          if (shown) shown.srcObject = null;
          if (ownView) ownView.srcObject = null;
          letGo(camStream);
          camStream = null;
          stopWatching();
          camZoom = 1;
          return ok("StopResult");
        }

        default:
          return null;
      }
    },
  ];
}
