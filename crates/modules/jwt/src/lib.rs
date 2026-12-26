// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
//! The `jwt` native module — HS256 and EdDSA JSON Web Tokens, for the Code
//! programming language, written in Rust on [`code-native`].
//!
//! A token is `base64url(header) . base64url(claims) . base64url(signature)`.
//! Both algorithms here are small enough to do directly, so this module
//! pulls `hmac`/`sha2`/`ed25519-dalek` rather than `jsonwebtoken` and a
//! crypto backend.
//!
//! **Two algorithms, because signing and verifying are not always the same
//! power.** With HS256 one secret does both, so everyone who can check a
//! token can also make one — fine for a program that signs its own tokens
//! and reads them back, wrong for a service that only ever needs to *check*
//! what somebody else issued. With EdDSA the signer holds a private key and
//! every verifier holds only the public one, so a service can be certain a
//! token is genuine and still be unable to forge one.
//!
//! Handlers:
//!
//! - `Config { secret, expires_in? }` → `ConfigResult { ok }` — HS256: one
//!   secret, signing and verifying both.
//! - `Config { private_key, expires_in? }` → `ConfigResult { ok }` — EdDSA:
//!   signs and verifies. The key is base64 (standard or url-safe) of the
//!   32-byte seed.
//! - `Config { public_key, expires_in? }` → `ConfigResult { ok }` — EdDSA:
//!   verifies only. `Sign` is then an `Exception`, which is the point.
//!
//!   Exactly one of the three, and a missing key is an `Exception`: nothing
//!   this module does works without one, so it is a stateful module and this
//!   is its setup particle.
//!
//! - `GenerateKeypair` → `Keypair { private_key, public_key }` — a new
//!   Ed25519 pair, base64, for an operator to put in a deployment's
//!   configuration. Needs no `Config` and changes nothing.
//! - `Sign { sub, role?, expires_in? }` → `SignResult { token }` — a signed
//!   token carrying `{ sub, role, iat, exp }`. `Config` must have run first.
//! - `Decode { token }` → `DecodeResult { valid, sub, role, exp }` — a
//!   token that fails signature or expiry checks comes back
//!   `valid = false` (an answer, not an error). `Config` must have run first;
//!   a missing `token` is an `Exception`.
//!
//!   **The algorithm is not the token's to choose.** A token whose header
//!   says `HS256` is refused by a module configured with a key pair, and the
//!   other way round — the header is read to check it matches, never to
//!   decide what to do. That is the algorithm-confusion hole this kind of
//!   module is famous for: a verifier that believes the header will happily
//!   check an `HS256` token using its own *public* key as the secret, and a
//!   public key is public.
//!
//! `code_release` needs no code here — `code-native` links the vendored
//! `runtime.c` into the cdylib and re-exports it.

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use code_native::*;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::Sha256;
use std::ffi::CStr;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

type HmacSha256 = Hmac<Sha256>;

/// `{"alg":"HS256","typ":"JWT"}`, the only header this module writes or
/// accepts — precomputed so `Sign` never re-encodes it.
const HEADER_B64: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9";

/// `{"alg":"EdDSA","typ":"JWT"}`, likewise precomputed.
const HEADER_EDDSA_B64: &str = "eyJhbGciOiJFZERTQSIsInR5cCI6IkpXVCJ9";

/// What this module was configured with — and so what it can do.
///
/// Three states rather than a key and a flag, because "can sign" is decided
/// once, at `Config`, and a `Sign` that reaches a verify-only deployment
/// should fail at the call rather than produce something nobody accepts.
enum Key {
    /// One secret, signing and verifying both.
    Shared(Vec<u8>),
    /// A private key: signs, and verifies its own.
    Signing(Box<SigningKey>),
    /// A public key and nothing else. `Sign` is an `Exception`.
    Verifying(VerifyingKey),
}

struct Config {
    key: Key,
    expires_in: u64,
}

/// One link's settings. Each link of this module has its own
/// (`code_abi.h` item 13, ticket 178): a host that knows instances opens the
/// file once and makes one of these per link; one that does not gets
/// `DEFAULT`, behind the ordinary `code_module_dispatch`, and a copy of the
/// file per link as before.
struct Instance {
    state: Mutex<Option<Config>>,
}

static DEFAULT: Instance = Instance {
    state: Mutex::new(None),
};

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
    dispatch(&DEFAULT, &mut *out, &*particle)
}

/// A new link's own settings (`code_abi.h` item 13). Never freed: a module
/// is not unloaded.
#[no_mangle]
pub extern "C" fn code_module_instance_new() -> *mut core::ffi::c_void {
    Box::into_raw(Box::new(Instance {
        state: Mutex::new(None),
    })) as *mut core::ffi::c_void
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
    dispatch(&*(instance as *const Instance), &mut *out, &*particle)
}

fn dispatch(instance: &Instance, out: &mut CodeValue, particle: &CodeValue) {
    guarded(out, "jwt", |out| {
        let outcome = match read_field_str(particle, "_class").unwrap_or("") {
            "Config" => config(instance, out, particle),
            "Sign" => sign(instance, out, particle),
            "Decode" => decode(instance, out, particle),
            "GenerateKeypair" => generate_keypair(out),
            _ => {
                null(out);
                Ok(())
            }
        };
        if let Err(message) = outcome {
            exception(out, "jwt", &message);
        }
    })
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// `Config { secret | private_key | public_key, expires_in? }` →
/// `ConfigResult { ok }`. The setup particle: `Sign`/`Decode` are an
/// `Exception` until it has run.
fn config(instance: &Instance, out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
    let named = |name: &str| {
        find_field(particle, name)
            .and_then(read_str)
            .filter(|s| !s.is_empty())
    };

    // Exactly one. Two would be a deployment that means two different things
    // and a module that silently picks; better to say so.
    let given: Vec<&str> = ["secret", "private_key", "public_key"]
        .into_iter()
        .filter(|n| named(n).is_some())
        .collect();
    let key = match given.as_slice() {
        ["secret"] => Key::Shared(named("secret").unwrap().as_bytes().to_vec()),
        ["private_key"] => {
            let bytes = key_bytes(named("private_key").unwrap(), "private_key")?;
            Key::Signing(Box::new(SigningKey::from_bytes(&bytes)))
        }
        ["public_key"] => {
            let bytes = key_bytes(named("public_key").unwrap(), "public_key")?;
            Key::Verifying(
                VerifyingKey::from_bytes(&bytes)
                    .map_err(|_| "'public_key' is not a valid Ed25519 public key".to_string())?,
            )
        }
        [] => {
            return Err(
                "Config requires one of 'secret' (HS256), 'private_key' or 'public_key' (EdDSA)"
                    .to_string(),
            )
        }
        several => {
            return Err(format!(
                "Config takes one key, not {}: {}",
                several.len(),
                several.join(" and ")
            ))
        }
    };

    let expires_in = match find_field(particle, "expires_in") {
        None => 86_400,
        Some(v) => {
            let n = read_number(v).ok_or("'expires_in' must be a number")?;
            if n.fract() != 0.0 || n <= 0.0 {
                return Err("'expires_in' must be a positive whole number of seconds".to_string());
            }
            n as u64
        }
    };
    *instance.state.lock().unwrap_or_else(|e| e.into_inner()) = Some(Config { key, expires_in });
    one_field(out, c"ConfigResult", c"ok", |slot| boolean(slot, true));
    Ok(())
}

/// A base64 key, in either alphabet, as the 32 bytes Ed25519 wants.
///
/// Both alphabets because a key travels in deployment configuration written
/// by hand, and refusing one of the two spellings of the same bytes is a
/// half-hour somebody never gets back.
fn key_bytes(text: &str, name: &str) -> Result<[u8; 32], String> {
    let bytes = URL_SAFE_NO_PAD
        .decode(text.trim_end_matches('='))
        .or_else(|_| STANDARD.decode(text))
        .map_err(|_| format!("'{name}' is not base64"))?;
    bytes
        .try_into()
        .map_err(|_| format!("'{name}' must be 32 bytes of base64"))
}

/// `GenerateKeypair` → `Keypair { private_key, public_key }`.
///
/// Here rather than in a separate tool because the two halves have to be
/// generated together and an operator should never be assembling a key pair
/// out of two commands' output.
fn generate_keypair(out: &mut CodeValue) -> Result<(), String> {
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|e| format!("no randomness to make a key from: {e}"))?;
    let signing = SigningKey::from_bytes(&seed);
    let private = URL_SAFE_NO_PAD.encode(signing.to_bytes());
    let public = URL_SAFE_NO_PAD.encode(signing.verifying_key().to_bytes());

    let mut buf = SlotBuffer::new(3);
    borrowed_str(buf.slot_mut(0), c"Keypair");
    owned_str(buf.slot_mut(1), &private);
    owned_str(buf.slot_mut(2), &public);
    object(out, &[c"_class", c"private_key", c"public_key"], &mut buf);
    buf.release_all();
    Ok(())
}

/// `Sign { sub, role?, expires_in? }` → `SignResult { token }`.
fn sign(instance: &Instance, out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
    let sub = find_field(particle, "sub")
        .and_then(read_str)
        .filter(|s| !s.is_empty())
        .ok_or("Sign requires a non-empty string 'sub'")?;
    let role = find_field(particle, "role")
        .and_then(read_str)
        .unwrap_or("");

    let guard = instance.state.lock().unwrap_or_else(|e| e.into_inner());
    let config = guard
        .as_ref()
        .ok_or("jwt has no secret — send Config { secret } first")?;

    let ttl = match find_field(particle, "expires_in") {
        None => config.expires_in,
        Some(v) => {
            let n = read_number(v).ok_or("'expires_in' must be a number")?;
            if n.fract() != 0.0 || n <= 0.0 {
                return Err("'expires_in' must be a positive whole number of seconds".to_string());
            }
            n as u64
        }
    };

    let now = unix_now();
    let claims = json!({ "sub": sub, "role": role, "iat": now, "exp": now + ttl });
    let payload_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap());

    let (signing_input, sig_b64) = match &config.key {
        Key::Shared(secret) => {
            let input = format!("{HEADER_B64}.{payload_b64}");
            let sig = URL_SAFE_NO_PAD.encode(hmac(secret, input.as_bytes()));
            (input, sig)
        }
        Key::Signing(signing) => {
            let input = format!("{HEADER_EDDSA_B64}.{payload_b64}");
            let sig = URL_SAFE_NO_PAD.encode(signing.sign(input.as_bytes()).to_bytes());
            (input, sig)
        }
        // The whole reason the verify-only state exists, failing where the
        // mistake is rather than producing a token nobody accepts.
        Key::Verifying(_) => {
            return Err(
                "this jwt has only a public key — it can check tokens, not make them".to_string(),
            )
        }
    };

    let token = format!("{signing_input}.{sig_b64}");
    one_field(out, c"SignResult", c"token", |slot| owned_str(slot, &token));
    Ok(())
}

/// `Decode { token }` → `DecodeResult { valid, sub, role, exp }`. Signature
/// and expiry failures are `valid = false`, not exceptions — that is the
/// question `Decode` exists to answer.
fn decode(instance: &Instance, out: &mut CodeValue, particle: &CodeValue) -> Result<(), String> {
    let token = find_field(particle, "token")
        .and_then(read_str)
        .ok_or("Decode requires a string 'token'")?;

    let guard = instance.state.lock().unwrap_or_else(|e| e.into_inner());
    let config = guard
        .as_ref()
        .ok_or("jwt has no secret — send Config { secret } first")?;

    match verify(&config.key, token) {
        Some(claims) => decode_result(
            out,
            true,
            claims.get("sub").and_then(Value::as_str).unwrap_or(""),
            claims.get("role").and_then(Value::as_str).unwrap_or(""),
            claims.get("exp").and_then(Value::as_i64).unwrap_or(0),
        ),
        None => decode_result(out, false, "", "", 0),
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// HS256
// ---------------------------------------------------------------------------

fn hmac(secret: &[u8], message: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC accepts any key length");
    mac.update(message);
    mac.finalize().into_bytes().to_vec()
}

/// Verify a token's signature and expiry against the configured key.
/// `Some(claims)` only if the header is the one this configuration writes,
/// the signature matches, and `exp` (when present) is still in the future.
///
/// The header is *compared*, never consulted: which algorithm to use is
/// settled by `Config`, and a token arriving with the other one is refused
/// rather than honoured. A verifier that let the token choose would check an
/// `HS256` token with its own public key as the secret — and a public key is
/// public.
fn verify(key: &Key, token: &str) -> Option<Value> {
    let mut parts = token.split('.');
    let (header_b64, payload_b64, sig_b64) =
        match (parts.next(), parts.next(), parts.next(), parts.next()) {
            (Some(h), Some(p), Some(s), None) => (h, p, s),
            _ => return None,
        };
    let expected_header = match key {
        Key::Shared(_) => HEADER_B64,
        Key::Signing(_) | Key::Verifying(_) => HEADER_EDDSA_B64,
    };
    if header_b64 != expected_header {
        return None;
    }
    let signing_input = format!("{header_b64}.{payload_b64}");
    let presented = URL_SAFE_NO_PAD.decode(sig_b64).ok()?;

    match key {
        // `verify_slice` is a constant-time compare against the freshly
        // computed MAC — never decode the presented signature and `==` it.
        Key::Shared(secret) => {
            let mut mac = HmacSha256::new_from_slice(secret).ok()?;
            mac.update(signing_input.as_bytes());
            mac.verify_slice(&presented).ok()?;
        }
        Key::Signing(signing) => {
            let signature = Signature::from_slice(&presented).ok()?;
            signing
                .verifying_key()
                .verify(signing_input.as_bytes(), &signature)
                .ok()?;
        }
        Key::Verifying(public) => {
            let signature = Signature::from_slice(&presented).ok()?;
            public.verify(signing_input.as_bytes(), &signature).ok()?;
        }
    }

    let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload_b64).ok()?).ok()?;
    if let Some(exp) = claims.get("exp").and_then(Value::as_i64) {
        if exp <= unix_now() as i64 {
            return None;
        }
    }
    Some(claims)
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Result shapes
// ---------------------------------------------------------------------------

fn decode_result(out: &mut CodeValue, valid: bool, sub: &str, role: &str, exp: i64) {
    let mut buf = SlotBuffer::new(5);
    borrowed_str(buf.slot_mut(0), c"DecodeResult");
    boolean(buf.slot_mut(1), valid);
    owned_str(buf.slot_mut(2), sub);
    owned_str(buf.slot_mut(3), role);
    number(buf.slot_mut(4), exp as f64);
    object(
        out,
        &[c"_class", c"valid", c"sub", c"role", c"exp"],
        &mut buf,
    );
    buf.release_all();
}

/// `{ _class = <class>, <key> = <fill's result> }` — a result with one named
/// field.
fn one_field(
    out: &mut CodeValue,
    class: &'static CStr,
    key: &'static CStr,
    fill: impl FnOnce(&mut CodeValue),
) {
    let mut buf = SlotBuffer::new(2);
    borrowed_str(buf.slot_mut(0), class);
    fill(buf.slot_mut(1));
    object(out, &[c"_class", key], &mut buf);
    buf.release_all();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a token by hand, the same way `sign` does, so a test can choose
    /// its own `exp`.
    fn shared(secret: &[u8]) -> Key {
        Key::Shared(secret.to_vec())
    }

    fn token_with_exp(secret: &[u8], exp: i64) -> String {
        let claims = json!({ "sub": "u", "role": "", "iat": 0, "exp": exp });
        let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap());
        let signing_input = format!("{HEADER_B64}.{payload}");
        let sig = URL_SAFE_NO_PAD.encode(hmac(secret, signing_input.as_bytes()));
        format!("{signing_input}.{sig}")
    }

    #[test]
    fn a_valid_unexpired_token_verifies() {
        let secret = b"k";
        let t = token_with_exp(secret, unix_now() as i64 + 60);
        assert!(verify(&shared(secret), &t).is_some());
    }

    #[test]
    fn an_expired_token_does_not_verify() {
        let secret = b"k";
        let t = token_with_exp(secret, unix_now() as i64 - 1);
        assert!(verify(&shared(secret), &t).is_none());
    }

    #[test]
    fn the_wrong_secret_does_not_verify() {
        let t = token_with_exp(b"right", unix_now() as i64 + 60);
        assert!(verify(&shared(b"wrong"), &t).is_none());
    }

    #[test]
    fn a_tampered_payload_does_not_verify() {
        let secret = b"k";
        let mut t = token_with_exp(secret, unix_now() as i64 + 60);
        t.insert(HEADER_B64.len() + 2, 'A'); // corrupt the payload segment
        assert!(verify(&shared(secret), &t).is_none());
    }

    #[test]
    fn a_token_with_no_exp_claim_verifies() {
        let secret = b"k";
        let claims = json!({ "sub": "u" });
        let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap());
        let signing_input = format!("{HEADER_B64}.{payload}");
        let sig = URL_SAFE_NO_PAD.encode(hmac(secret, signing_input.as_bytes()));
        assert!(verify(&shared(secret), &format!("{signing_input}.{sig}")).is_some());
    }

    #[test]
    fn a_foreign_header_is_rejected_before_the_mac_check() {
        // `{"alg":"none"}` base64url — a classic downgrade attempt.
        let forged = "eyJhbGciOiJub25lIn0.eyJzdWIiOiJ1In0.";
        assert!(verify(&shared(b"k"), forged).is_none());
    }

    // -----------------------------------------------------------------
    // EdDSA
    // -----------------------------------------------------------------

    fn a_pair() -> SigningKey {
        SigningKey::from_bytes(&[7u8; 32])
    }

    /// The same build as `sign`'s EdDSA arm, so a test can choose `exp`.
    fn signed_with(signing: &SigningKey, exp: i64) -> String {
        let claims = json!({ "sub": "u", "role": "", "iat": 0, "exp": exp });
        let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap());
        let input = format!("{HEADER_EDDSA_B64}.{payload}");
        let sig = URL_SAFE_NO_PAD.encode(signing.sign(input.as_bytes()).to_bytes());
        format!("{input}.{sig}")
    }

    #[test]
    fn a_public_key_verifies_what_its_private_key_signed() {
        let signing = a_pair();
        let token = signed_with(&signing, unix_now() as i64 + 60);
        let public = Key::Verifying(signing.verifying_key());
        assert!(verify(&public, &token).is_some());
    }

    #[test]
    fn another_public_key_does_not() {
        let token = signed_with(&a_pair(), unix_now() as i64 + 60);
        let stranger = Key::Verifying(SigningKey::from_bytes(&[9u8; 32]).verifying_key());
        assert!(verify(&stranger, &token).is_none());
    }

    #[test]
    fn an_expired_eddsa_token_does_not_verify() {
        let signing = a_pair();
        let token = signed_with(&signing, unix_now() as i64 - 1);
        assert!(verify(&Key::Verifying(signing.verifying_key()), &token).is_none());
    }

    /// The algorithm-confusion hole, and the reason the header is compared
    /// rather than consulted: a verifier that believed the header would
    /// check this token with the public key as an HMAC secret — and the
    /// public key is public, so anybody could have made it.
    #[test]
    fn an_hs256_token_signed_with_the_public_key_is_refused() {
        let signing = a_pair();
        let public_bytes = signing.verifying_key().to_bytes();

        let claims =
            json!({ "sub": "impostor", "role": "admin", "iat": 0, "exp": unix_now() as i64 + 60 });
        let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap());
        let input = format!("{HEADER_B64}.{payload}");
        let sig = URL_SAFE_NO_PAD.encode(hmac(&public_bytes, input.as_bytes()));
        let forged = format!("{input}.{sig}");

        assert!(verify(&Key::Verifying(signing.verifying_key()), &forged).is_none());
    }

    /// And the other direction: a deployment on HS256 does not accept an
    /// EdDSA token either, whoever signed it.
    #[test]
    fn an_eddsa_token_is_refused_by_an_hs256_deployment() {
        let token = signed_with(&a_pair(), unix_now() as i64 + 60);
        assert!(verify(&shared(b"k"), &token).is_none());
    }

    /// A private key verifies its own, so one program can sign and read back
    /// without holding the public half separately.
    #[test]
    fn a_private_key_verifies_its_own() {
        let signing = a_pair();
        let token = signed_with(&signing, unix_now() as i64 + 60);
        assert!(verify(&Key::Signing(Box::new(signing)), &token).is_some());
    }

    /// Both base64 alphabets, because a key is written by hand into
    /// deployment configuration.
    #[test]
    fn a_key_is_read_in_either_alphabet() {
        let bytes = [3u8; 32];
        assert_eq!(
            key_bytes(&URL_SAFE_NO_PAD.encode(bytes), "k").unwrap(),
            bytes
        );
        assert_eq!(key_bytes(&STANDARD.encode(bytes), "k").unwrap(), bytes);
        assert!(key_bytes("not base64!", "k").is_err());
        assert!(key_bytes(&STANDARD.encode([1u8; 16]), "k").is_err());
    }
}
