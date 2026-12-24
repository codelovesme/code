// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! The `azure_mailer` native module — send email through Azure Communication
//! Services, for the Code programming language, written in Rust on
//! [`code-native`].
//!
//! [`mailer`](../mailer) speaks SMTP, which every provider understands. This
//! speaks one provider's REST API, and exists because that provider's
//! credential is a *connection string* rather than a mailbox and a password:
//! an account can send without a password for a human mailbox existing at
//! all.
//!
//! **`Send` is `mailer`'s, field for field**, so moving between them is one
//! word in a manifest and not a line of any gene — the same promise
//! `membrane` makes to `net_server`. Only `Config` differs, because the two
//! are configured by genuinely different things.
//!
//! - `Config { connection_string, from }` → `ConfigResult { ok }` — the setup
//!   particle. `connection_string` is the one Azure hands out,
//!   `endpoint=https://….communication.azure.com/;accesskey=…`; `from` is a
//!   sender on a domain linked to that resource.
//! - `Send { recipient, subject?, text?, html?, from?, cc?, bcc?, reply_to?,
//!   attachments?, headers?, later? }` → `SendResult { ok, operation }`.
//!   `attachments` is `[{ name, content_type, base64 }]`, `headers` is
//!   `{ "List-Unsubscribe" = "<…>" }`, `reply_to` an address or a list. A
//!   malformed one is an `Exception` naming it, before anything is sent.
//!
//! Requests are signed with Azure's HMAC-SHA256 scheme: the access key signs
//! the method, the path, the date, the host and a hash of the body, so a
//! request cannot be replayed against a different body or a different route.
//!
//! `code_release` needs no code here — `code-native` links the vendored
//! `runtime.c` into the cdylib and re-exports it.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use code_native::*;
use hmac::{Hmac, Mac};
use serde_json::{json, Value as Json};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

/// One link's queue and settings. Each link of this module has its own
/// (`code_abi.h` item 13, ticket 178): a host that knows instances opens the
/// file once and makes one of these per link, and an answer pushed with
/// `later` goes to the queue of the link that asked. A host that does not
/// gets `DEFAULT`, behind the ordinary `code_module_dispatch`, and a copy of
/// the file per link as before.
struct Instance {
    inbound: Mutex<code_native::Inbound>,
    config: Mutex<Option<Config>>,
}

static DEFAULT: Instance = Instance {
    inbound: Mutex::new(code_native::Inbound::NONE),
    config: Mutex::new(None),
};

thread_local! {
    /// The instance the dispatch running on this thread is for — set for
    /// the length of one call. Null is `DEFAULT`.
    static CURRENT: std::cell::Cell<*const Instance> = const { std::cell::Cell::new(std::ptr::null()) };
}

fn current() -> &'static Instance {
    let at = CURRENT.with(std::cell::Cell::get);
    if at.is_null() {
        &DEFAULT
    } else {
        // SAFETY: set by `code_module_instance_dispatch` from a live,
        // never-freed instance.
        unsafe { &*at }
    }
}

/// A new link's own instance (`code_abi.h` item 13). Never freed: a module
/// is not unloaded.
#[no_mangle]
pub extern "C" fn code_module_instance_new() -> *mut core::ffi::c_void {
    Box::into_raw(Box::new(Instance {
        inbound: Mutex::new(code_native::Inbound::NONE),
        config: Mutex::new(None),
    })) as *mut core::ffi::c_void
}

/// The queue this link's answers go to (`code_abi.h` item 13).
///
/// # Safety
///
/// `instance` must come from `code_module_instance_new`; `queue` and `emit`
/// are the host's, valid while the module is loaded.
#[no_mangle]
pub unsafe extern "C" fn code_module_instance_set_inbound(
    instance: *mut core::ffi::c_void,
    queue: *mut core::ffi::c_void,
    emit: code_native::CodeEmitFn,
) {
    let instance = &*(instance as *const Instance);
    *instance.inbound.lock().unwrap_or_else(|e| e.into_inner()) =
        code_native::Inbound::new(queue, emit);
}

/// `code_module_dispatch` for one link's instance.
///
/// # Safety
///
/// `instance` must come from `code_module_instance_new`; the other two as
/// for `code_module_dispatch`.
#[no_mangle]
pub unsafe extern "C" fn code_module_instance_dispatch(
    instance: *mut core::ffi::c_void,
    out: *mut CodeValue,
    particle: *const CodeValue,
) {
    let instance = &*(instance as *const Instance);
    let inbound = *instance.inbound.lock().unwrap_or_else(|e| e.into_inner());
    let _inbound = code_native::InboundScope::enter(inbound);
    let previous = CURRENT.with(|c| c.replace(instance));
    code_module_dispatch(out, particle);
    CURRENT.with(|c| c.set(previous));
}

struct Config {
    /// No trailing slash, so joining a path never doubles one.
    endpoint: String,
    host: String,
    access_key: Vec<u8>,
    from: String,
}

/// The API version this module was written against. Pinned rather than
/// floating: a provider changing its contract under a running program is the
/// failure this avoids.
const API_VERSION: &str = "2023-03-31";

const NOT_CONFIGURED: &str =
    "azure_mailer has no transport — send Config { connection_string, from } first";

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
    guarded(&mut *out, "azure_mailer", |out| {
        let class = read_field_str(particle, "_class").unwrap_or("");
        let outcome = match class {
            "Config" => config(out, particle),
            "Send" => send(out, particle),
            _ => {
                null(out);
                Ok(())
            }
        };
        if let Err(message) = outcome {
            exception(out, "azure_mailer", &message);
        }
    })
}

// ---------------------------------------------------------------------------
// Config
// ---------------------------------------------------------------------------

fn config(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
    let connection_string = require_str(particle, "connection_string", "Config")?;
    let from = require_str(particle, "from", "Config")?.to_string();

    let (endpoint, access_key) = parse_connection_string(connection_string)?;
    let host = host_of(&endpoint)?;

    *current().config.lock().unwrap_or_else(|e| e.into_inner()) = Some(Config {
        endpoint,
        host,
        access_key,
        from,
    });

    let mut b = SlotBuffer::new(2);
    borrowed_str(b.slot_mut(0), c"ConfigResult");
    boolean(b.slot_mut(1), true);
    object(out, &[c"_class", c"ok"], &mut b);
    b.release_all();
    Ok(())
}

/// `endpoint=https://x.communication.azure.com/;accesskey=<base64>`, in either
/// order and with whatever spacing. The key is base64 in the string and raw
/// bytes once decoded — signing with the text would produce a signature the
/// service rejects, with nothing to say why.
fn parse_connection_string(s: &str) -> Result<(String, Vec<u8>), String> {
    let mut endpoint = None;
    let mut access_key = None;

    for part in s.split(';') {
        let part = part.trim();
        // Azure writes the keys lowercase; accept any case rather than fail
        // on a string somebody retyped.
        let (name, value) = match part.split_once('=') {
            Some(pair) => pair,
            None => continue,
        };
        match name.trim().to_ascii_lowercase().as_str() {
            "endpoint" => endpoint = Some(value.trim().trim_end_matches('/').to_string()),
            "accesskey" => {
                // `split_once` stops at the first `=`, and base64 padding is
                // `=` — so the value is the rest of the part, not just up to
                // the next one.
                access_key = Some(
                    BASE64
                        .decode(value.trim())
                        .map_err(|_| "the 'accesskey' in connection_string is not valid base64")?,
                )
            }
            _ => {}
        }
    }

    match (endpoint, access_key) {
        (Some(e), Some(k)) if !e.is_empty() && !k.is_empty() => Ok((e, k)),
        _ => Err(
            "connection_string must be 'endpoint=https://…;accesskey=…', as Azure gives it"
                .to_string(),
        ),
    }
}

fn host_of(endpoint: &str) -> Result<String, String> {
    let host = endpoint
        .strip_prefix("https://")
        .or_else(|| endpoint.strip_prefix("http://"))
        .ok_or("connection_string 'endpoint' must be an https:// URL")?
        .split('/')
        .next()
        .unwrap_or("");
    if host.is_empty() {
        return Err("connection_string 'endpoint' names no host".to_string());
    }
    Ok(host.to_string())
}

// ---------------------------------------------------------------------------
// Send
// ---------------------------------------------------------------------------

fn send(out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
    let (endpoint, host, access_key, default_from) = {
        let guard = current().config.lock().unwrap_or_else(|e| e.into_inner());
        let cfg = guard.as_ref().ok_or(NOT_CONFIGURED)?;
        (
            cfg.endpoint.clone(),
            cfg.host.clone(),
            cfg.access_key.clone(),
            cfg.from.clone(),
        )
    };

    let from = find_field(particle, "from")
        .and_then(read_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or(default_from);

    let to = address_list(particle, "recipient")?;
    if to.is_empty() {
        return Err("Send requires at least one 'recipient'".to_string());
    }

    let subject = find_field(particle, "subject")
        .and_then(read_str)
        .unwrap_or("");
    let text = find_field(particle, "text").and_then(read_str);
    let html = find_field(particle, "html").and_then(read_str);

    // `mailer`'s rule, kept: html wins, text otherwise, and neither sends an
    // empty body rather than refusing.
    let mut content = json!({ "subject": subject });
    match (text, html) {
        (_, Some(html)) => content["html"] = json!(html),
        (Some(text), None) => content["plainText"] = json!(text),
        (None, None) => content["plainText"] = json!(""),
    }

    let mut recipients = json!({ "to": addresses(&to) });
    let cc = address_list(particle, "cc")?;
    if !cc.is_empty() {
        recipients["cC"] = addresses(&cc);
    }
    let bcc = address_list(particle, "bcc")?;
    if !bcc.is_empty() {
        recipients["bCC"] = addresses(&bcc);
    }

    let mut message = json!({
        "senderAddress": from,
        "content": content,
        "recipients": recipients,
    });
    let reply_to = address_list(particle, "reply_to")?;
    if !reply_to.is_empty() {
        message["replyTo"] = addresses(&reply_to);
    }
    let attachments = attachment_list(particle)?;
    if !attachments.is_empty() {
        message["attachments"] = Json::Array(
            attachments
                .iter()
                .map(|a| {
                    json!({
                        "name": a.name,
                        "contentType": a.content_type,
                        "contentInBase64": a.base64,
                    })
                })
                .collect(),
        );
    }
    let headers = header_list(particle)?;
    if !headers.is_empty() {
        message["headers"] = Json::Object(
            headers
                .into_iter()
                .map(|(name, value)| (name, Json::String(value)))
                .collect(),
        );
    }
    let body = message.to_string();

    let path = format!("/emails:send?api-version={API_VERSION}");
    let date = httpdate::fmt_http_date(SystemTime::now());
    let content_hash = BASE64.encode(Sha256::digest(body.as_bytes()));
    let signature = sign("POST", &path, &date, &host, &content_hash, &access_key)?;

    // `later = true` is the held-worker path: validation and signing happen
    // now, while the blocking Azure request runs on its own thread. The
    // caller gets a correlation id immediately and a `SendResult` (or
    // `Exception`) carrying that id through the inbound ring afterwards.
    if read_field_bool(particle, "later") == Some(true) {
        let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::SeqCst);
        std::thread::spawn({
            let inbound = code_native::inbound_here();
            move || {
                let _inbound = code_native::InboundScope::enter(inbound);
                let outcome = send_request(
                    &endpoint,
                    &host,
                    &path,
                    &date,
                    &content_hash,
                    &signature,
                    &body,
                );
                push_later(id, outcome);
            }
        });
        make_result(out, c"Sent", |slot| number(slot, id as f64));
        return Ok(());
    }

    let operation = send_request(
        &endpoint,
        &host,
        &path,
        &date,
        &content_hash,
        &signature,
        &body,
    )?;
    send_result(out, true, &operation, None);
    Ok(())
}

/// The only blocking part of `Send`. Keeping it separate makes the sync and
/// `later` paths byte-for-byte identical on the wire.
fn send_request(
    endpoint: &str,
    host: &str,
    path: &str,
    date: &str,
    content_hash: &str,
    signature: &str,
    body: &str,
) -> Result<String, String> {
    let mut response = ureq::post(&format!("{endpoint}{path}"))
        .config()
        .timeout_global(Some(Duration::from_secs(30)))
        .http_status_as_error(false)
        .build()
        .header("Content-Type", "application/json")
        .header("x-ms-date", date)
        .header("x-ms-content-sha256", content_hash)
        .header(
            "Authorization",
            &format!(
                "HMAC-SHA256 SignedHeaders=x-ms-date;host;x-ms-content-sha256&Signature={signature}"
            ),
        )
        .send(body)
        .map_err(|e| format!("the request to '{host}' failed: {e}"))?;

    let status = response.status().as_u16();
    let reply = response
        .body_mut()
        .read_to_string()
        .unwrap_or_else(|_| String::new());

    if !(200..300).contains(&status) {
        // Azure explains itself in the body; pass that through rather than a
        // status nobody can act on.
        return Err(format!(
            "Azure refused the message: HTTP {status}: {}",
            trim(&reply)
        ));
    }

    // Accepted for delivery, which is not delivery — a later bounce is
    // between Azure and the recipient, and this module never sees it. The
    // operation id it answers with is how that is followed up, so it is
    // handed back rather than dropped.
    Ok(serde_json::from_str::<Json>(&reply)
        .ok()
        .and_then(|v| v.get("id").and_then(Json::as_str).map(str::to_string))
        .unwrap_or_default())
}

fn send_result(out: &mut CodeValue, ok: bool, operation: &str, request_id: Option<u64>) {
    let mut b = SlotBuffer::new(if request_id.is_some() { 4 } else { 3 });
    borrowed_str(b.slot_mut(0), c"SendResult");
    boolean(b.slot_mut(1), ok);
    owned_str(b.slot_mut(2), operation);
    if let Some(id) = request_id {
        number(b.slot_mut(3), id as f64);
    }
    if request_id.is_some() {
        object(
            out,
            &[c"_class", c"ok", c"operation", c"_request_id"],
            &mut b,
        );
    } else {
        object(out, &[c"_class", c"ok", c"operation"], &mut b);
    }
    b.release_all();
}

fn push_later(id: u64, outcome: Result<String, String>) {
    let mut particle = CodeValue::zeroed();
    match outcome {
        Ok(operation) => send_result(&mut particle, true, &operation, Some(id)),
        Err(message) => {
            let mut b = SlotBuffer::new(5);
            borrowed_str(b.slot_mut(0), c"Exception");
            owned_str(b.slot_mut(1), "azure_mailer");
            owned_str(b.slot_mut(2), &message);
            null(b.slot_mut(3));
            number(b.slot_mut(4), id as f64);
            object(
                &mut particle,
                &[
                    c"_class",
                    c"source",
                    c"message",
                    c"innerException",
                    c"_request_id",
                ],
                &mut b,
            );
            b.release_all();
        }
    }
    emit_inbound(&particle);
    release(&mut particle);
}

static NEXT_REQUEST_ID: AtomicU64 = AtomicU64::new(1);

code_native::declare_inbound!();
code_native::declare_inbound_reply!(answered);

/// Nothing waits for the program's answer to a late send.
fn answered(_particle: &CodeValue, _result: &CodeValue) {}

/// Azure's HMAC scheme: the key signs the verb, the path, and the date, host
/// and body hash it was sent with. Signing the body's hash is what stops a
/// captured signature being reused for a different message.
fn sign(
    method: &str,
    path: &str,
    date: &str,
    host: &str,
    content_hash: &str,
    access_key: &[u8],
) -> Result<String, String> {
    type HmacSha256 = Hmac<Sha256>;
    let mut mac = HmacSha256::new_from_slice(access_key)
        .map_err(|_| "the access key in connection_string cannot sign".to_string())?;
    mac.update(format!("{method}\n{path}\n{date};{host};{content_hash}").as_bytes());
    Ok(BASE64.encode(mac.finalize().into_bytes()))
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

/// A `recipient`/`cc`/`bcc` field: a single string, an array of strings, or
/// absent. `mailer`'s rule, so the two take the same particle.
fn address_list(particle: &CodeValue, field: &str) -> Result<Vec<String>, String> {
    match find_field(particle, field) {
        None => Ok(Vec::new()),
        Some(v) if v.tag == CodeTag::Str => Ok(read_str(v)
            .filter(|s| !s.is_empty())
            .map(|s| vec![s.to_string()])
            .unwrap_or_default()),
        Some(v) if v.tag == CodeTag::Array => array_elems(v)
            .map(|e| {
                read_str(e)
                    .map(str::to_string)
                    .ok_or_else(|| format!("every '{field}' address must be a string"))
            })
            .collect(),
        Some(_) => Err(format!("'{field}' must be a string or an array of strings")),
    }
}

struct Attachment {
    name: String,
    content_type: String,
    /// Checked to decode, and sent as written: Azure wants base64 too.
    base64: String,
}

/// `attachments = [{ name, content_type, base64 }]`, or absent. Each field is
/// required and the content must decode, so a broken attachment is refused
/// here, by name, rather than by Azure or by the reader's mail program.
fn attachment_list(particle: &CodeValue) -> Result<Vec<Attachment>, String> {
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
            let attachment = Attachment {
                name: field("name")?,
                content_type: field("content_type")?,
                base64: field("base64")?,
            };
            BASE64
                .decode(attachment.base64.trim())
                .map_err(|_| format!("attachments[{i}].base64 is not valid base64"))?;
            Ok(attachment)
        })
        .collect()
}

/// `headers = { "List-Unsubscribe" = "<…>" }`, or absent: header names as
/// RFC 5322 has them (printable, no colon or space) and values on one line.
/// A line break in a value would start a header of the caller's choosing.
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

fn addresses(list: &[String]) -> Json {
    Json::Array(list.iter().map(|a| json!({ "address": a })).collect())
}

/// A provider's error body, short enough to read in a log.
fn trim(s: &str) -> String {
    let s = s.trim();
    if s.chars().count() <= 400 {
        return s.to_string();
    }
    let cut: String = s.chars().take(400).collect();
    format!("{cut}…")
}
