# `localai` — chat and transcription over an OpenAI-compatible endpoint

Points at a local model server — LocalAI, llama.cpp's `server`, Ollama's
OpenAI shim, vLLM, anything that speaks `/v1/chat/completions` and
`/v1/audio/transcriptions`.

```code
link "localai.so" as ai

emit Config { endpoint = "<LOCALAI_ENDPOINT>", api_key = "<LOCALAI_API_KEY>", model = "<LOCALAI_MODEL>" } to ai get c
assert c.ok

emit Chat { system = "You are terse.", user = "Capital of France?" } to ai get r
assert r.content ≠ ""
```

## Handlers

```
Config   { endpoint, api_key?, model?, max_tokens?, temperature?, timeout_seconds? }  → ConfigResult { ok }
Chat     { system?, user?, messages?, model?, temperature?, max_tokens? }   → ChatResult   { content }
ChatJson { … same … }                                                      → ChatResult   { content }
Transcribe { audio_base64, language?, model?, audio_format? }               → TranscribeResult { text, language }
```

`TranscribeWithOptions` is an alias for `Transcribe`. `Config` is the setup
particle — everything else is an `Exception` until it has run.

## Config

- **`endpoint`** — the server root (`http://host:8080`). `/v1` is appended
  unless it's already there.
- **`api_key`** — sent as `Authorization: Bearer …` on every request. A
  LocalAI started with `API_KEY` set refuses everything without it; leave it
  out for a server with no auth.
- **`model` / `max_tokens` / `temperature`** — defaults (`gpt-4`, `4096`,
  `0.3`) that every `Chat` and `Transcribe` can override per call.
- **`timeout_seconds`** — whole-request budget, default `300`. Local models
  on CPU are slow; a language with no way to interrupt itself needs the
  ceiling to be generous but real.

## Chat

`messages` is an array of `{ role, content }` for a multi-turn conversation:

```code
emit Chat { messages = [
    { role = "system", content = "You are a helpful assistant." }
    { role = "user", content = "Remember the number 7." }
    { role = "assistant", content = "Got it — 7." }
    { role = "user", content = "What was the number?" }
] } to ai get r
```

Without `messages`, `system` + `user` are the whole conversation (the euglena
organelle took only these two). At least one of the three must be non-empty.

`<think>…</think>` blocks — reasoning models (Qwen3, DeepSeek-R1) emit them
ahead of the answer — are stripped from every reply.

## ChatJson

The same request, but `content` is the reply with one wrapping
```` ```json … ``` ```` fence removed and then **validated as JSON**. A reply
that isn't JSON is an `Exception` — if the model can't be trusted to return
JSON, that's a fact worth stopping on. `content` comes back as canonical
JSON text (re-serialised, so the model's whitespace doesn't leak through);
parse it with the `json` module if you want a value.

## Transcribe

`audio_base64` is the audio file, base64-encoded (the language holds text,
not bytes). `audio_format` names the container for the multipart part
(`webm` default, `mp3`, `wav`, `m4a`, …). `language` is an optional hint,
echoed back on the result.

## The decisions, and why

**Ported from `euglena-language`'s `localai` organelle**, with these
changes:

- **`Sap` became `Config`**, and it no longer pings `/models` on the way in —
  "connect" and "is it up?" are different questions, and the first `Chat`
  answers the second.
- **A failed call is an `Exception`**, where the organelle returned
  `{ ok: false, content: <message> }` on every result — so a caller that
  forgot to check `ok` fed an error string to the model as if it were a
  reply.
- **`Chat` takes a `messages` array** for multi-turn. The organelle's
  callers concatenated the history into one `user` string by hand.
- **`Transcribe` and `TranscribeWithOptions` are one handler.** The split
  bought nothing — the options were all optional.
- **Code fences come off only for `ChatJson`.** The organelle stripped them
  from plain `Chat` too, which mangled any reply that legitimately contained
  a code block.

**No streaming, no function calling, no embeddings.** Each is
a real feature to add when asked; the euglena apps needed a completion and a
transcript.

## Build

```sh
cargo build --release        # -> target/release/liblocalai.so
```

## Answering later

`later = true` on `Chat` or `ChatJson` asks the model on a thread of its
own and answers `Sent { value = id }` at once; the `ChatResult { content }`
— or the `Exception` — arrives afterwards carrying `_request_id = id`. A
minute of model time then never holds the program's thread.


## How long the server worked

A `ChatResult` carries `work_seconds` when the server says how long it worked:
reading the prompt and writing the reply, without the time the request waited
for its turn. LocalAI says it when asked with the header `Extra-Usage: true`,
which every chat request sends; llama.cpp's server says it in `timings`. From
any other server the field is not there.

## Bounded images and thinking (ticket 185, unreleased)

Chat/ChatJson accept `images = [{ mime_type, data_base64 }]`: at most three
PNG/JPEG files, 2 MiB decoded each and 4 MiB total. Images must decode with the declared format,
within 8192x8192 and a 64 MiB decode allocation limit. They are attached to the
last user message as OpenAI-compatible text/image_url parts. No remote image
URL is fetched. `ValidateImages { images }` performs the same checks without
configuration or a model request, returning `ImagesValidated { value = count }`.
Apps must separately check whether their selected model accepts images.

Optional `thinking` is off/low/medium/high. It sends `reasoning_effort`
(none/low/medium/high) and `chat_template_kwargs.enable_thinking` (false/true).
Absent means no new fields, preserving the provider default. These are request
controls, not guarantees for an arbitrary model/backend: advertise them only
for configured compatible models. Replies still arrive whole; no streaming
support is added. Public module assets require a later explicit release.
