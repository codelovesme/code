// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
//! The `localai_mock` native module — a drop-in for `localai` that reaches
//! no model server, for the Code programming language, written in Rust on
//! [`code-native`].
//!
//! Same particles and result shapes as `localai`. Replies are canned but
//! deterministic — echoing the prompt back — so a program's flow around an
//! AI call can be exercised without a GPU or a network.
//!
//! - `Config { endpoint, model?, … }` → `ConfigResult { ok }` — every field
//!   is accepted and ignored bar `model`, which is echoed in replies.
//! - `Chat { system?, user?, messages? }` → `ChatResult { content }` —
//!   `content` is `"[mock <model>] <last user message>"`.
//! - `ChatJson { … }` → `ChatResult { content }` — `content` is `"{}"`,
//!   valid JSON so a downstream `Parse` succeeds.
//! - `ValidateImages { images }` → `ImagesValidated { value }` — how many
//!   there are; what is in them is not looked at.
//! - `Transcribe { audio_base64, language? }` / `TranscribeWithOptions` →
//!   `TranscribeResult { text, language }` — `text` is `"[mock transcript]"`.
//! - `Speak { text }` → `SpeakResult { audio_base64, format = "wav" }` —
//!   `audio_base64` is a few bytes of silence-shaped nonsense, enough to
//!   be handed on. `later = true` works as for `Chat`.
//! - `Chat`/`ChatJson { …, later = true }` → `Sent { value = id }` at once, and
//!   the same `ChatResult` with `_request_id = id` a moment later on the
//!   program's inbound ring — the shape `localai` answers with `later`.
//!
//! `code_release` needs no code here — `code-native` links the vendored
//! `runtime.c` into the cdylib and re-exports it.

use code_native::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

static MODEL: Mutex<Option<String>> = Mutex::new(None);

/// The ABI version this module speaks. Must equal `CODE_ABI_VERSION` or the
/// host refuses to load us.
#[no_mangle]
pub extern "C" fn code_module_abi_version() -> u32 {
    CODE_ABI_VERSION
}

/// The single dispatch point: read `_class`, route to a handler. An
/// unhandled class is null; a handler that cannot do the work returns an
/// `Exception`. Neither ends the program.
///
/// # Safety
///
/// Both pointers must be valid for reads/writes for the duration of the
/// call and laid out per `code_abi.h` — the host guarantees this.
#[no_mangle]
pub unsafe extern "C" fn code_module_dispatch(out: *mut CodeValue, particle: *const CodeValue) {
    let particle = &*particle;
    guarded(&mut *out, "localai_mock", |out| {
        let outcome = match read_field_str(particle, "_class").unwrap_or("") {
            "Config" => config(out, particle),
            "ValidateImages" => validate_images(out, particle),
            "Chat" => chat(out, particle, false),
            "ChatJson" => chat(out, particle, true),
            "Transcribe" | "TranscribeWithOptions" => transcribe(out, particle),
            "Speak" => speak(out, particle),
            _ => {
                null(out);
                Ok(())
            }
        };
        if let Err(message) = outcome {
            exception(out, "localai_mock", &message);
        }
    })
}

fn config(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
    find_field(particle, "endpoint")
        .and_then(read_str)
        .filter(|s| !s.is_empty())
        .ok_or("Config requires a non-empty string 'endpoint'")?;
    *MODEL.lock().unwrap_or_else(|e| e.into_inner()) =
        Some(opt(particle, "model").unwrap_or_else(|| "mock-model".to_string()));

    let mut b = SlotBuffer::new(2);
    borrowed_str(b.slot_mut(0), c"ConfigResult");
    boolean(b.slot_mut(1), true);
    object(out, &[c"_class", c"ok"], &mut b);
    b.release_all();
    Ok(())
}

fn chat(out: &mut CodeValue, particle: &CodeValue, json_mode: bool) -> Result<(), String> {
    let model = MODEL
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .ok_or("localai_mock has no endpoint — send Config { endpoint } first")?;

    let last_user = last_user_message(particle);
    if last_user.is_none() && opt(particle, "system").is_none() {
        return Err("Chat needs 'system', 'user' or a non-empty 'messages'".to_string());
    }

    let content = if json_mode {
        "{}".to_string()
    } else {
        format!("[mock {model}] {}", last_user.unwrap_or_default())
    };
    if read_field_bool(particle, "later") == Some(true) {
        let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::SeqCst);
        code_native::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(5));
            let mut reply = CodeValue::zeroed();
            let mut b = SlotBuffer::new(3);
            borrowed_str(b.slot_mut(0), c"ChatResult");
            owned_str(b.slot_mut(1), &content);
            number(b.slot_mut(2), id as f64);
            object(&mut reply, &[c"_class", c"content", c"_request_id"], &mut b);
            b.release_all();
            emit_inbound(&reply);
            release(&mut reply);
        });
        make_result(out, c"Sent", |slot| number(slot, id as f64));
        return Ok(());
    }
    one_str(out, c"ChatResult", c"content", &content);
    Ok(())
}

/// One number per `later` ask, as in `localai`.
static NEXT_REQUEST_ID: AtomicU64 = AtomicU64::new(1);

code_native::declare_inbound!();

fn validate_images(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
    let count = match given_field(particle, "images") {
        None => 0,
        Some(images) if images.tag == CodeTag::Array => array_elems(images).count(),
        Some(_) => return Err("images must be an array".into()),
    };
    make_result(out, c"ImagesValidated", |slot| number(slot, count as f64));
    Ok(())
}

fn transcribe(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
    find_field(particle, "audio_base64")
        .and_then(read_str)
        .filter(|s| !s.is_empty())
        .ok_or("Transcribe requires a base64 string 'audio_base64'")?;
    let language = opt(particle, "language").unwrap_or_default();

    let mut b = SlotBuffer::new(3);
    borrowed_str(b.slot_mut(0), c"TranscribeResult");
    borrowed_str(b.slot_mut(1), c"[mock transcript]");
    owned_str(b.slot_mut(2), &language);
    object(out, &[c"_class", c"text", c"language"], &mut b);
    b.release_all();
    Ok(())
}

fn speak(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
    find_field(particle, "text")
        .and_then(read_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("Speak requires a non-empty string 'text'")?;
    if read_field_bool(particle, "later") == Some(true) {
        let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::SeqCst);
        code_native::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(5));
            let mut reply = CodeValue::zeroed();
            let mut b = SlotBuffer::new(4);
            borrowed_str(b.slot_mut(0), c"SpeakResult");
            borrowed_str(b.slot_mut(1), c"UklGRg==");
            borrowed_str(b.slot_mut(2), c"wav");
            number(b.slot_mut(3), id as f64);
            object(&mut reply, &[c"_class", c"audio_base64", c"format", c"_request_id"], &mut b);
            b.release_all();
            emit_inbound(&reply);
            release(&mut reply);
        });
        make_result(out, c"Sent", |slot| number(slot, id as f64));
        return Ok(());
    }
    let mut b = SlotBuffer::new(3);
    borrowed_str(b.slot_mut(0), c"SpeakResult");
    borrowed_str(b.slot_mut(1), c"UklGRg==");
    borrowed_str(b.slot_mut(2), c"wav");
    object(out, &[c"_class", c"audio_base64", c"format"], &mut b);
    b.release_all();
    Ok(())
}

// ---------------------------------------------------------------------------
// Shared
// ---------------------------------------------------------------------------

/// The content of the last `user`-role message — from `messages` if present,
/// otherwise the `user` field.
fn last_user_message(particle: &CodeValue) -> Option<String> {
    if let Some(field) = find_field(particle, "messages") {
        if field.tag == CodeTag::Array {
            return array_elems(field)
                .filter(|m| find_field(m, "role").and_then(read_str) == Some("user"))
                .filter_map(|m| find_field(m, "content").and_then(read_str))
                .last()
                .map(str::to_string);
        }
    }
    opt(particle, "user")
}

fn opt(particle: &CodeValue, name: &str) -> Option<String> {
    find_field(particle, name)
        .and_then(read_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn one_str(
    out: &mut CodeValue,
    class: &'static std::ffi::CStr,
    key: &'static std::ffi::CStr,
    value: &str,
) {
    let mut b = SlotBuffer::new(2);
    borrowed_str(b.slot_mut(0), class);
    owned_str(b.slot_mut(1), value);
    object(out, &[c"_class", key], &mut b);
    b.release_all();
}
