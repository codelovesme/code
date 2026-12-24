// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! The `mailer_mock` native module — a drop-in for `mailer` that never
//! touches an SMTP server, for the Code programming language, written in
//! Rust on [`code-native`].
//!
//! Same particles as `mailer` — `Config { host, from, … }` → `ConfigResult
//! { ok }`, `Send { recipient, subject?, text?, html?, cc?, bcc?, reply_to?,
//! attachments?, headers? }` → `SendResult { ok }` — but `Send` files the
//! message into an in-memory outbox rather than delivering it. Every SMTP
//! field on `Config` is accepted and ignored. Attachments and headers are
//! checked as `mailer` and `azure_mailer` check them, so a broken one fails
//! here too.
//!
//! One handler beyond `mailer`'s surface, for tests:
//!
//! - `Outbox {}` → `Outbox { messages, count }` — everything `Send` has
//!   captured since load, newest last. A message is `SentMessage { from,
//!   recipient, cc, bcc, reply_to, subject, body, attachments, headers }`;
//!   `attachments` is `[{ name, content_type, size }]` (`size` in decoded
//!   bytes), `headers` the object as sent. `Outbox { clear = true }` empties it
//!   after reading.
//!
//! `code_release` needs no code here — `code-native` links the vendored
//! `runtime.c` into the cdylib and re-exports it.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use code_native::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

#[derive(Clone, Default)]
struct Sent {
    from: String,
    recipient: String,
    cc: String,
    bcc: String,
    reply_to: String,
    subject: String,
    body: String,
    html: bool,
    /// `(name, content_type, decoded size)`.
    attachments: Vec<(String, String, usize)>,
    headers: Vec<(String, String)>,
}

static CONFIGURED: Mutex<Option<String>> = Mutex::new(None); // the `from` address
static OUTBOX: Mutex<Vec<Sent>> = Mutex::new(Vec::new());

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
    guarded(&mut *out, "mailer_mock", |out| {
        let outcome = match read_field_str(particle, "_class").unwrap_or("") {
            "Config" => config(out, particle),
            "Send" => send(out, particle),
            "Outbox" => outbox(out, particle),
            _ => {
                null(out);
                Ok(())
            }
        };
        if let Err(message) = outcome {
            exception(out, "mailer_mock", &message);
        }
    })
}

fn config(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
    // `mailer` requires both; a mock that accepted less would let a broken
    // manifest pass in dev and fail in prod.
    require_str(particle, "host", "Config")?;
    let from = require_str(particle, "from", "Config")?.to_string();
    *CONFIGURED.lock().unwrap_or_else(|e| e.into_inner()) = Some(from);

    let mut b = SlotBuffer::new(2);
    borrowed_str(b.slot_mut(0), c"ConfigResult");
    boolean(b.slot_mut(1), true);
    object(out, &[c"_class", c"ok"], &mut b);
    b.release_all();
    Ok(())
}

fn send(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
    let default_from = CONFIGURED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .ok_or("mailer_mock has no transport — send Config { host, from } first")?;

    let recipient = joined(particle, "recipient");
    if recipient.is_empty() {
        return Err("Send needs a 'recipient'".to_string());
    }
    let html = find_field(particle, "html").and_then(read_str);
    let text = find_field(particle, "text").and_then(read_str);

    let message = Sent {
        from: opt(particle, "from").unwrap_or(default_from),
        recipient,
        cc: joined(particle, "cc"),
        bcc: joined(particle, "bcc"),
        reply_to: joined(particle, "reply_to"),
        subject: opt(particle, "subject").unwrap_or_default(),
        body: html.or(text).unwrap_or("").to_string(),
        html: html.is_some(),
        attachments: attachment_list(particle)?,
        headers: header_list(particle)?,
    };

    if read_field_bool(particle, "later") == Some(true) {
        let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::SeqCst);
        std::thread::spawn(move || {
            // Keep the mock asynchronous without making the fixture's loop
            // depend on a scheduler race.
            std::thread::sleep(std::time::Duration::from_millis(5));
            OUTBOX
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(message);
            let mut reply = CodeValue::zeroed();
            let mut b = SlotBuffer::new(4);
            borrowed_str(b.slot_mut(0), c"SendResult");
            boolean(b.slot_mut(1), true);
            owned_str(b.slot_mut(2), "mock-operation");
            number(b.slot_mut(3), id as f64);
            object(
                &mut reply,
                &[c"_class", c"ok", c"operation", c"_request_id"],
                &mut b,
            );
            b.release_all();
            emit_inbound(&reply);
            release(&mut reply);
        });
        make_result(out, c"Sent", |slot| number(slot, id as f64));
        return Ok(());
    }

    OUTBOX
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(message);

    let mut b = SlotBuffer::new(3);
    borrowed_str(b.slot_mut(0), c"SendResult");
    boolean(b.slot_mut(1), true);
    owned_str(b.slot_mut(2), "mock-operation");
    object(out, &[c"_class", c"ok", c"operation"], &mut b);
    b.release_all();
    Ok(())
}

static NEXT_REQUEST_ID: AtomicU64 = AtomicU64::new(1);

code_native::declare_inbound!();
code_native::declare_inbound_reply!(answered);

/// Nothing waits for the program's answer to a late send.
fn answered(_particle: &CodeValue, _result: &CodeValue) {}

fn outbox(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
    let mut guard = OUTBOX.lock().unwrap_or_else(|e| e.into_inner());

    let mut arr = CodeValue::zeroed();
    let mut buf = SlotBuffer::new(guard.len());
    for (i, m) in guard.iter().enumerate() {
        message_value(buf.slot_mut(i as i64), m);
    }
    array(&mut arr, &mut buf);
    buf.release_all();

    let count = guard.len() as f64;
    if read_field_bool(particle, "clear").unwrap_or(false) {
        guard.clear();
    }
    drop(guard);

    let mut b = SlotBuffer::new(3);
    borrowed_str(b.slot_mut(0), c"Outbox");
    copy(b.slot_mut(1), &arr);
    number(b.slot_mut(2), count);
    object(out, &[c"_class", c"messages", c"count"], &mut b);
    b.release_all();
    release(&mut arr);
    Ok(())
}

fn message_value(out: &mut CodeValue, m: &Sent) {
    let mut b = SlotBuffer::new(10);
    borrowed_str(b.slot_mut(0), c"SentMessage");
    owned_str(b.slot_mut(1), &m.from);
    owned_str(b.slot_mut(2), &m.recipient);
    owned_str(b.slot_mut(3), &m.cc);
    owned_str(b.slot_mut(4), &m.bcc);
    owned_str(b.slot_mut(5), &m.reply_to);
    owned_str(b.slot_mut(6), &m.subject);
    owned_str(b.slot_mut(7), &m.body);

    let mut files = SlotBuffer::new(m.attachments.len());
    for (i, (name, content_type, size)) in m.attachments.iter().enumerate() {
        let mut f = SlotBuffer::new(3);
        owned_str(f.slot_mut(0), name);
        owned_str(f.slot_mut(1), content_type);
        number(f.slot_mut(2), *size as f64);
        object(
            files.slot_mut(i as i64),
            &[c"name", c"content_type", c"size"],
            &mut f,
        );
        f.release_all();
    }
    array(b.slot_mut(8), &mut files);
    files.release_all();

    let names: Vec<&str> = m.headers.iter().map(|(n, _)| n.as_str()).collect();
    let mut values = SlotBuffer::new(m.headers.len());
    for (i, (_, value)) in m.headers.iter().enumerate() {
        owned_str(values.slot_mut(i as i64), value);
    }
    object_dyn(b.slot_mut(9), &names, &mut values);
    values.release_all();

    object(
        out,
        &[
            c"_class",
            c"from",
            c"recipient",
            c"cc",
            c"bcc",
            c"reply_to",
            c"subject",
            c"body",
            c"attachments",
            c"headers",
        ],
        &mut b,
    );
    b.release_all();
    let _ = m.html;
}

// ---------------------------------------------------------------------------
// Shared
// ---------------------------------------------------------------------------

fn require_str<'a>(particle: &'a CodeValue, name: &str, class: &str) -> Result<&'a str, String> {
    find_field(particle, name)
        .and_then(read_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{class} requires a non-empty string '{name}'"))
}

fn opt(particle: &CodeValue, name: &str) -> Option<String> {
    find_field(particle, name)
        .and_then(read_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// `attachments = [{ name, content_type, base64 }]`, or absent — checked as
/// the real modules check it, and kept as name, type and decoded size.
fn attachment_list(particle: &CodeValue) -> Result<Vec<(String, String, usize)>, String> {
    let list = match find_field(particle, "attachments") {
        None => return Ok(Vec::new()),
        Some(v) if v.tag == CodeTag::Null => return Ok(Vec::new()),
        Some(v) if v.tag == CodeTag::Array => v,
        Some(_) => {
            return Err(
                "'attachments' must be an array of { name, content_type, base64 }".to_string(),
            )
        }
    };
    array_elems(list)
        .enumerate()
        .map(|(i, item)| {
            let field = |name: &str| {
                (item.tag == CodeTag::Object)
                    .then(|| find_field(item, name).and_then(read_str))
                    .flatten()
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .ok_or_else(|| format!("attachments[{i}] needs a non-empty string '{name}'"))
            };
            let (name, content_type, base64) =
                (field("name")?, field("content_type")?, field("base64")?);
            let bytes = BASE64
                .decode(base64.trim())
                .map_err(|_| format!("attachments[{i}].base64 is not valid base64"))?;
            Ok((name, content_type, bytes.len()))
        })
        .collect()
}

/// `headers = { "List-Unsubscribe" = "<…>" }`, or absent — names as RFC 5322
/// has them, values on one line, as the real modules require.
fn header_list(particle: &CodeValue) -> Result<Vec<(String, String)>, String> {
    let headers = match find_field(particle, "headers") {
        None => return Ok(Vec::new()),
        Some(v) if v.tag == CodeTag::Null => return Ok(Vec::new()),
        Some(v) if v.tag == CodeTag::Object => v,
        Some(_) => return Err("'headers' must be an object of string values".to_string()),
    };
    object_entries(headers)
        .filter(|(name, _)| *name != "_class")
        .map(|(name, value)| {
            if name.is_empty() || !name.bytes().all(|b| (33..=126).contains(&b) && b != b':') {
                return Err(format!("headers: '{name}' is not a header name"));
            }
            let value =
                read_str(value).ok_or_else(|| format!("headers.{name} must be a string"))?;
            if value.contains(['\r', '\n']) {
                return Err(format!("headers.{name} must be one line"));
            }
            Ok((name.to_string(), value.to_string()))
        })
        .collect()
}

/// A `recipient`/`cc`/`bcc` field — a string, or an array of strings —
/// flattened to a comma-separated list, the shape a test wants to assert on.
fn joined(particle: &CodeValue, name: &str) -> String {
    match find_field(particle, name) {
        Some(v) if v.tag == CodeTag::Str => read_str(v).unwrap_or("").to_string(),
        Some(v) if v.tag == CodeTag::Array => array_elems(v)
            .filter_map(read_str)
            .collect::<Vec<_>>()
            .join(", "),
        _ => String::new(),
    }
}
