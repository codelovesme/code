# `media` — the page's microphone and camera

```code
link "media.a" as media
link "dom.a" as dom

emit Record to media get r
assert r.ok

| …later, when the reader presses stop
emit StopRecording to media

| The recording arrives on its own, because it did not exist when it was
| asked for.
Recorded { audio_base64, format, ms, … } =>
    | …hand it to whatever wants it
    return Noted {}
```

## The handlers

```
Record { until_silence_ms?, max_ms?, level_every_ms? }
                   → RecordResult      { ok }   · later: Recorded { audio_base64, format, ms }
                                                   while recording, if asked: Level { value }
StopRecording {}   → StopResult        { ok }
StartCamera { camera_id?, facing? }
                   → StartCameraResult { ok }   · later: CameraReady { camera_id, facing, cameras, width, height, zoom }
SwitchCamera { camera_id?, facing? }
                   → SwitchCameraResult { ok }  · later: CameraReady { … }
ZoomCamera { zoom } → ZoomCameraResult { ok, zoom }   · a pinch: CameraZoomed { zoom }
TakePhoto { max_side?, quality?, orientation? }
                   → TakePhotoResult   { ok }   · later: Captured { image_base64, width, height, orientation }
StopCamera {}      → StopResult        { ok }
Play { audio_base64, format } → PlayResult { ok }   · later: Played {}
StopPlaying {}     → StopResult        { ok }
Locate { precise?, timeout_ms?, max_age_ms? }
                   → LocateResult      { ok }   · later: Located { lat, lon, accuracy, at }
Shrink { image_base64, content_type?, max_side?, quality?, ref? }
                   → ShrinkResult      { ok }   · later: Shrunk { ref, image_base64, content_type, width, height }
                                                  or Unshrinkable { ref, reason }
```

`Play` is the speaker: bytes the program holds — a recording, or speech a
model made — as base64 of the named subtype (`wav`, `mp3`, `webm`). One
sound at a time; a new `Play` replaces the one playing, which then does not
get to say `Played`.

`ok = false` means the module was not in a state to do it — stopping a
recording that never started, photographing with the camera shut. It is not
an error and not a refusal.

## A recording that ends itself

`Record { until_silence_ms = 1200 }` is one utterance: the module watches the
microphone's level, waits for the person to start speaking, and stops once
they have been quiet for that long — `Recorded` then arrives as it would
after `StopRecording`. Quiet with no speech at all fires nothing; the
recorder keeps waiting (and is quietly restarted every twenty seconds so it
holds little). `max_ms` caps the recording whether or not it went quiet —
thirty seconds unless said otherwise — and `StopRecording` still ends it
early. A browser without an `AudioContext` keeps only the cap.

## How loud it is

`Record { level_every_ms = 100 }` fires `Level { value }` that often while it
records: 0 is a quiet room, 1 a loud voice (the square root of the signal's
RMS against 0.3, so quiet speech still shows). It is for a line that moves
with the voice; nothing is fired unless it is asked for, and never more often
than every 50 ms. It goes with or without `until_silence_ms`. A browser
without an `AudioContext` fires none.

## The answer comes later

A recording does not exist when `Record` is asked, and waiting for it would
mean blocking the page. So the handler answers *started* and the bytes arrive
as their own particle — the same shape `net_client` uses for a reply that
outlives its request.

## A refusal is an answer

Asking for a device is asking a **person**, and they may say no.

- `Denied { device, reason }` — they said no, or the page is not allowed to
  ask (a camera needs a secure context: `https`, or `localhost`).
- `Unavailable { device, reason }` — the browser has nothing to offer.

Neither is an `Exception`. A reader declining the microphone is the system
working, and an application should answer it rather than treat it as a fault.

## Which camera, and how big

A phone has several cameras — front, rear, often a wide and a telephoto
lens — and `CameraReady.cameras` lists every one as `{ camera_id, label,
facing }` once a camera has been allowed (a browser keeps the labels back
until then). `SwitchCamera { camera_id }` opens that one, `SwitchCamera { facing }` that
side's, and `SwitchCamera {}` still means "the other side".

**Zoom is a pinch.** Two fingers on the viewfinder zoom the camera, live —
the page itself does not zoom — and `CameraZoomed { zoom }` says where the
pinch ended (a trackpad's pinch works too). `CameraReady.zoom` is `{ kind,
min, max, value }`: "track" when the camera zooms itself (on many phones a
`min` below 1 is the wide lens), "digital" when it cannot and the module
scales the viewfinder and crops the photo to match. `ZoomCamera { zoom }`
does the same from a program. A digital zoom scales the viewfinder element,
so put it in a box with `overflow: hidden`.

The camera is asked for at the most pixels it has. Left unsaid, a browser
opens a phone's camera at 640×480 whatever its sensor can do.

## The viewfinder

A camera needs somewhere to show itself, and `dom` is what draws. `dom`
renders a tree that is **data** — no raw HTML, no property assignment — so
nothing an application writes can hand an element a live `MediaStream`.

So the application says *where*, and this module says *what*:

```code
{ tag = "video", media = "camera" }
```

`dom` turns `media = "camera"` into a plain attribute and does nothing else
with it — it does not know what a camera is. This module watches the page for
that attribute and attaches the stream wherever it appears.

**Watches, rather than attaches once.** A redraw replaces the element, and an
application redraws whenever anything changes. Attaching once would mean a
viewfinder that goes black on the next keystroke.

`TakePhoto` draws the frame the reader could see rather than what the
camera happened to be sending. It is cut down before it leaves — by default
the longer side capped at 1600 pixels, JPEG at 0.85 — because a phone's frame
is thousands of pixels across, and as base64 that is more than many services
take in one request. An application that keeps photos asks for more:
`TakePhoto { max_side = 4096, quality = 0.92 }` (at most 8192). `width` and
`height` on `Captured` are the picture's as sent.

**Its shape is picked, not guessed.** `orientation = "landscape"` (or
`"portrait"`) on `TakePhoto` that the frame is not takes the frame's middle
in its own proportions turned — a 3:4 frame gives a 4:3 photo. Show the
viewfinder in that shape with `object-fit: cover` (`CameraReady` gives the
frame's `width` and `height`) and the photo is what was seen.

## Bytes

`audio_base64` and `image_base64` are base64 with no `data:` prefix — the
same shape every other module moves bytes in, so one can be handed straight
to `blob_storage`, `azure_blob` or an API without being unwrapped first.

## Where it works

**A browser.** On a machine every handler answers an `Exception` saying so: a
microphone belongs to whoever is sitting there, and a program with nobody
sitting there has no business inventing one.

For wasm it is built as an archive linked into the program:

```bash
cargo rustc --target wasm32-unknown-unknown --release --crate-type staticlib
```

## Testing it

A headless browser will not ask a person, so it has to be told to answer for
one. Chromium takes `--use-fake-device-for-media-stream` (a synthetic camera
and microphone) and `--use-fake-ui-for-media-capture` (permission granted
without a prompt), which is how `my-euglena-apps`' browser suite drives this
for real rather than with a stub.

## Where the device is

`Locate` asks the browser where the device is; the browser asks the
person. The answer is later — `Located { lat, lon, accuracy, at }`, in
degrees, metres and unix seconds of the fix — or `Denied { device =
"location" }` when the person says no, `Unavailable` when there is no fix
(timeout, no signal, no API). `precise = true` asks for GPS rather than a
network guess; `timeout_ms` (15 s) and `max_age_ms` (a fix up to a minute
old is fine) are the browser's own. Where a photo or a recording was made
is a different question: a file says that itself (`dom`'s file box), and
where the device is *now* is no evidence of it.

## A picture made small

`Shrink` takes a picture the program already holds — a photo chosen from
the device, one downloaded from a service — and makes a small JPEG of it:
the longer side cut to `max_side` (400 by default), at `quality` (0.8). A
list of memories or files shows these, so a page of them is kilobytes
where the photos are megabytes. The browser decodes the picture, so a
phone photo's own turn (its Exif orientation) is applied as the browser
shows it, and anything it can show it can shrink. A picture already that
small is redrawn at its own size.

The answer is later, as with a recording: decoding takes time. `ref` is
whatever the program passed, handed back on `Shrunk` or `Unshrinkable {
ref, reason }` (not a picture the browser can read), so a program shrinking
several at once knows which is which. No device is asked for, so there is
no `Denied`.
