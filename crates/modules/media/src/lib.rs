// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! The `media` native module — the page's microphone, camera and speaker.
//!
//! Handlers:
//!
//! - `Record { until_silence_ms?, max_ms?, level_every_ms? }` — start recording audio.
//!   Answers `RecordResult { ok }` at once; the recording itself arrives
//!   later as a `Recorded` particle. With `until_silence_ms` the recording
//!   ends itself: it waits for the person to speak, then for that much
//!   quiet — one `Record`, one utterance — and `max_ms` (30 s by default)
//!   caps it either way. Quiet with no speech fires nothing. With
//!   `level_every_ms` it fires `Level { value }` that often while it
//!   records — how loud, 0 (a quiet room) to 1 (a loud voice) — for a line
//!   that moves with the voice; never more often than every 50 ms.
//! - `StopRecording {}` — stop, and fire `Recorded { audio_base64, format,
//!   ms }`. Answers `StopResult { ok }`.
//! - `StartCamera { camera_id?, facing? }` — open the camera (a camera from
//!   `CameraReady.cameras` by id, or "environment"/"user"; the rear one by
//!   default) at the most pixels it has, and fill any viewfinder in the page
//!   (see below). Answers `StartCameraResult { ok }` and fires
//!   `CameraReady { camera_id, facing, cameras, width, height, zoom }` once
//!   there is a frame: `cameras` is every camera the device has, as
//!   `{ camera_id, label, facing }`, and `zoom` is `{ kind, min, max, value }`
//!   — "track" when the camera zooms itself, "digital" when the module crops.
//! - `SwitchCamera { camera_id?, facing? }` — open that camera, or that side's,
//!   or with neither the other side's (front ↔ rear); fires `CameraReady`.
//! - `ZoomCamera { zoom }` — zoom, clamped to the range. Answers
//!   `ZoomCameraResult { ok, zoom }`. A pinch on the viewfinder zooms too,
//!   live, and fires `CameraZoomed { zoom }` where it ends.
//! - `TakePhoto { max_side?, quality?, orientation? }` — grab what the
//!   viewfinder shows and fire `Captured { image_base64, width, height,
//!   orientation }`. The longer side is cut to `max_side` (1600 by default,
//!   at most 8192) at JPEG `quality` (0.85 by default); `orientation`
//!   "portrait" or "landscape" that the frame is not takes the frame's
//!   middle in its proportions turned. Answers `TakePhotoResult { ok }`.
//! - `StopCamera {}` — release the camera. Answers `StopResult { ok }`.
//! - `Play { audio_base64, format }` — play a sound the program holds, as
//!   base64 bytes of the named subtype ("wav", "mp3", "webm"). Answers
//!   `PlayResult { ok }` at once and fires `Played {}` when it ends; a sound
//!   already playing is stopped first.
//! - `StopPlaying {}` — stop the sound. Answers `StopResult { ok }`.
//! - `Locate { precise?, timeout_ms?, max_age_ms? }` — where the device is.
//!   Answers `LocateResult { ok }` at once; the browser asks the person, and
//!   `Located { lat, lon, accuracy, at }` (degrees, metres, unix seconds of
//!   the fix) arrives later — or `Denied` / `Unavailable { device =
//!   "location" }` when it cannot be had.
//! - `Shrink { image_base64, content_type?, max_side?, quality?, ref? }` — a
//!   picture the program holds, made small (a list's preview of a photo).
//!   Answers `ShrinkResult { ok }` at once; `Shrunk { ref, image_base64,
//!   content_type, width, height }` follows — the longer side cut to
//!   `max_side` (400 by default) as JPEG at `quality` (0.8), turned the way
//!   the browser shows it — or `Unshrinkable { ref, reason }` when the
//!   browser cannot read it as a picture. `ref` is handed back untouched.
//!
//! Asking for a device is asking a *person*, and they may say no. A refusal
//! fires `Denied { device, reason }` rather than an `Exception`: a reader
//! declining the microphone is an answer, not a fault. A browser without the
//! device at all fires `Unavailable { device, reason }`.
//!
//! # Why the answer comes later
//!
//! Nothing here can hand back a recording as the answer to `Record`: the
//! recording does not exist yet, and waiting means blocking the page. So the
//! handler answers "started", and the bytes arrive as their own particle,
//! the same shape `net_client` uses for a reply that outlives the request.
//!
//! # The viewfinder
//!
//! A camera needs somewhere to show itself, and `dom` is what draws — it
//! renders a tree that is *data*, with no raw HTML and no property
//! assignment, so nothing an application writes can hand an element a
//! `MediaStream`.
//!
//! So the application marks a node and this module fills it:
//!
//! ```code
//! { tag = "video", media = "camera", attrs = { autoplay = "autoplay" } }
//! ```
//!
//! `dom` turns `media = "camera"` into a plain attribute and does nothing
//! else with it; this module watches the page for that attribute and
//! attaches the stream wherever it appears. The tree stays data, `dom` keeps
//! its one rule, and a redraw — which replaces the element — is picked up
//! again rather than losing the picture.
//!
//! # Where it works
//!
//! **A browser.** On a machine every handler answers an `Exception` saying
//! so: a microphone belongs to whoever is sitting there, and a program with
//! nobody sitting there has no business inventing one.
//!
//! For wasm it is built as an archive linked into the program:
//!
//! ```bash
//! cargo rustc --target wasm32-unknown-unknown --release --crate-type staticlib
//! ```
//!
//! Its page half is in `page.mjs`, with every other browser module's.

#![cfg_attr(target_arch = "wasm32", no_std)]

#[cfg(not(target_arch = "wasm32"))]
mod machine {
    //! Where there is no browser, and so no one to ask.
    use code_native::*;

    const NO_BROWSER: &str =
        "there is no browser here — `media` is the page's microphone and camera, and this \
         program is running on a machine. A device belongs to whoever is sitting in front of \
         it; ask `Linked` to find out which you are";

    #[no_mangle]
    pub extern "C" fn code_module_abi_version() -> u32 {
        CODE_ABI_VERSION
    }

    /// # Safety
    ///
    /// Both pointers must be valid for the duration of the call and laid out
    /// per `code_abi.h` — the host guarantees this on every dispatch.
    #[no_mangle]
    pub unsafe extern "C" fn code_module_dispatch(out: *mut CodeValue, particle: *const CodeValue) {
        let particle = &*particle;
        guarded(&mut *out, "media", |out| {
            match read_field_str(particle, "_class") {
                Some("Record") | Some("StopRecording") | Some("StartCamera")
                | Some("TakePhoto") | Some("SwitchCamera") | Some("ZoomCamera") | Some("StopCamera") | Some("Play")
                | Some("StopPlaying") | Some("Locate") | Some("Shrink") => exception(out, "media", NO_BROWSER),
                // A class this module does not handle answers null and does
                // not end the program: it may have been meant for something
                // else entirely.
                _ => null(out),
            }
        })
    }
}

#[cfg(target_arch = "wasm32")]
mod page {
    include!("../../browser_half.rs");

    browser_half!(
        "media",
        media_code_module_abi_version,
        media_code_module_dispatch
    );
}
