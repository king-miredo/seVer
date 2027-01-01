# LLM client app - design note (plan step 12)

Status: built (2026-12-31). This is the second half of plan step 12; the host
TCP bridge and the TLS bridge (step 31) are built.

## Goal

A stock seVer app that talks to an OpenAI-compatible chat server. It works
with a local `llama-server` (including router mode, which picks the model by
name) and with remote servers such as OpenRouter over HTTPS. No new syscall,
bridge operation, capability or host HTTP helper.

## App

- **Rust app, id `llm`, name `LLM Chat`.** It uses `sver-sdk` like the other
  core apps. C stays for ports and experiments; the shared C runtime and
  porting layer come in steps 17 and 32.
- **Manifest:** `category=network`, `perm=files,network`. The app is not on
  the trusted stock list, so the first launch shows the normal Allow/Deny
  prompt. The app keeps its config in its own `apps/llm/files/config` file.
- **Window:** a terminal control like `ustm-chat`, resizable with the same
  minimum size (380x200), with a bottom status strip that shows the model
  name, the server host and `Ready` or `Waiting - Esc stops`. Transcript and
  typed input share the terminal.
- **Commands** (typed in the terminal):
  - `/help`
  - `/models` - fetch and list the model ids from `GET {base}/models`.
  - `/model <id>` - set the model and save it.
  - `/url <base>` - set the base URL and save it.
  - `/key <key>` - set the API key and save it; `/key` with no argument
    clears it.
  - `/reset` - clear the conversation and the screen transcript.
  - `/ctx` - show tokens used and the context window. `/ctx <N>` sets the
    window by hand (`16k` or `40000`); `/ctx auto` asks the server again;
    `/ctx refresh` probes the server now.
  - `/reasoning [on|off]` - show or hide model reasoning. Reasoning is on by
    default and is saved in the config file.
  - `/retry` - send the last message again.
  - `/quit` - exit. Closing the window also exits.
  - Esc stops a running reply.
- **First version has no settings dialog, no model list control, no system
  prompt and no saved conversations.** Controls and dialogs can come later.

## Config file

- Path `apps/llm/files/config`, plain UTF-8 text up to 512 bytes, one
  `key=value` line: `url=`, `model=`, `key=`, `reasoning=` (`on` or `off`).
  Unknown lines are ignored. A missing `reasoning` line means on.
- Default when the file is missing: `url=http://127.0.0.1:9931/v1`,
  `model=` empty, `key=` empty. No key means no `Authorization` header, which
  is what a local `llama-server` wants.
- The app writes the whole file on each change. If the write fails (for
  example `files` denied), the status says `not saved` and the value stays in
  RAM for this run.
- **The key is stored in plain text.** Any app with the `files` capability
  can read it, and the terminal echoes the typed `/key` line. The app never
  prints the key again.

## URL and HTTP

- Base URL forms: `http://host[:port][/path]` or `https://host[:port][/path]`.
  Default port is 80 or 443. Host is a DNS name or IPv4 address. No userinfo,
  query or fragment; such a URL is rejected with a short message. A trailing
  `/` is removed. The example endpoints are `http://127.0.0.1:9931/v1` and
  `https://openrouter.ai/api/v1`.
- `http` uses `net_open`; `https` uses `tls_open` (syscall 66). The rest of
  the socket calls are the same. TLS is done by the host; the app has no
  certificate store.
- A small HTTP/1.1 client lives in the app (`http.rs`), because the host HTTP
  helper is not planned now.
  - Requests:
    - `GET {base}/models`
    - `POST {base}/chat/completions` with JSON body
      `{"model":"...","messages":[...],"stream":true,"stream_options":{"include_usage":true}}`.
      Messages are the history plus the new user message; role and content
      are JSON-escaped. If a server rejects `stream_options`, the app sends
      the request again once without it and remembers that for this run.
  - Headers: `Host` (with `:port` when not the default), `Connection: close`,
    `Content-Type: application/json`, `Content-Length` and, when the key is
    not empty, `Authorization: Bearer <key>`.
  - The app does not send `Accept-Encoding`, so the server should not gzip.
    A gzip response is an error (`gzip not supported`).
  - Response body: chunked transfer or `Content-Length` or close-delimited.
    No redirects in the first version: a 3xx shows `Status 302` and stops.
  - A status other than 200 shows the status code and a short plain part of
    the body, with control bytes dropped.
  - Reply parsing:
    - `Content-Type: text/event-stream`: SSE `data:` lines. `[DONE]` ends the
      reply. Other lines give `choices[0].delta.content`.
    - Other content types: the whole body as JSON, giving
      `choices[0].message.content`.
    - A small JSON scanner reads the string values and decodes the standard
      escapes, including `\uXXXX` and surrogate pairs to UTF-8.
- Limits: header block 8 KiB, one SSE line 8 KiB, reply text 64 KiB per
  answer, history 512 messages and 1 MiB of text, full non-stream body
  128 KiB, request body 3 MiB (the history plus JSON escape room) and one
  socket call buffer 4 KiB (the bridge limit). All large buffers live on the
  guest heap, not on the stack. Going over a limit stops the reply with a
  short error; the app stays up.
- **Reasoning.** The app reads `choices[0].delta.reasoning_content`
  (llama-server, DeepSeek) or `delta.reasoning` (OpenRouter) in SSE replies,
  and `message.reasoning_content` or `message.reasoning` in JSON replies.
  When reasoning is on, it shows the text first under `[reasoning]`, then
  the answer under `Assistant: `. Reasoning is never saved in the history
  and is not sent back to the server. The reply size limit covers content
  and reasoning together.
- **History size.** One MiB is about 250k tokens of text, enough for 100k
  to 200k token endpoints, and it is small on the 1008 MiB heap. The app
  does not trim by itself; it warns as the context fills (below).

## Context limit and usage

- **Window size probe.** On start, after `/models`, a model change and
  `/ctx refresh`, the app asks the server for the context window. It checks
  these in order and stops at the first number:
  1. `GET /props` on the server root: `default_generation_settings.n_ctx`
     or `n_ctx` (llama-server, one model).
  2. `GET /props?model=<id>`: the same fields (llama-server router mode,
     which forwards the call to that model's own instance).
  3. The `/v1/models` row for the model: in router mode, `--ctx-size` in
     `status.args` (also `-c`, `-ctx`, `--ctx_size`), then a `context_length`
     field (OpenRouter and others). The launch args come first because
     `context_length` is the model's maximum, not the running window.
  4. `GET /api/v0/models/<id>`: `loaded_context_length` (LM Studio).
  Probes use a 5 s timeout, because `/props?model=<id>` can make a router
  load the model before it answers.
  The server root is the base URL without a trailing `/v1` path, so
  `http://127.0.0.1:9931/v1` probes `http://127.0.0.1:9931/props`. A probe
  that fails or returns no number is skipped; the app does not guess a
  window size.
- **Token use.** The app counts tokens roughly from text: about 3.5 ASCII
  characters per token, and one token per other character. This is a
  little high on purpose. When a reply gives `usage.prompt_tokens` and
  `usage.completion_tokens`, the app uses the real prompt count for the last
  request and adds the rough count for newer messages.
- **Display and warning.** The status strip shows `ctx ~12k/40k 30%` (the
  `~` means a rough count) or `ctx ~12k` when the window is unknown. At 85%
  or more the app prints a warning line. At 100% or more it does not send;
  it prints `context full` with the numbers and `/reset` as the way out.
  The app never trims the history by itself.
- This follows your `~/bin/local_chat.py` (the `/props` checks, router args,
  LM Studio call, token estimate and 85% warning). Probes use the same
  plain or TLS socket path as the other requests.
- The app polls `net_state`, `net_recv` and window events with the same
  50 ms wait as `tls-app`. Tokens show as they arrive. Esc closes the socket
  at once and keeps the text already shown.
- On normal finish the assistant message joins the history. On stop or error
  the failed user turn is not added to the history; `/retry` remembers the
  last message text and sends it again. When the history is full, the oldest
  user and assistant pair is dropped and the app notes `[old turns dropped]`.
- The app draws its window background and status strip right after window
  creation, before the config read and the `/models` fetch. An app surface
  starts black, so waiting until the first reply would show a black border
  and status strip during startup.
- On start the app reads the config and fetches `/models` once. If the model
  is empty, the first model that is not an embedding model is used and shown
  in the status (an embedding model has `--embeddings` in its router launch
  args or `embed` in its id; if every model looks like one, the first id is
  used). If the fetch fails, the app stays ready and a request shows the
  error.
- A config read that hits the first-launch Allow/Deny prompt retries until the
  answer arrives, so an existing config is not lost. A missing config is a
  new install: defaults apply and saving works. A denied read uses the
  defaults and does not save over the file.

## No new ABI

No syscall, bridge operation, ABI constant, state bit, capability, limit
change or runner change. The app uses existing file, window, terminal and
socket calls only.

## Verification (2026-12-31)

- App and image builds, workspace tests. The C and Rust ABI tests do not
  change.
- Xvfb run of `llm` against a local mock OpenAI server on `127.0.0.1:9931`
  (plain HTTP): `/models` list, router-style model pick, streamed reply,
  non-stream JSON reply, bad status message, `/stop` with Esc, `/retry`,
  config file written and read back on restart, and the Allow/Deny prompt.
- Context checks with the local mock server: `/props` single and router,
  `/v1/models` `context_length` and `status.args`, LM Studio path, manual
  `/ctx N`, the 85% warning, the `context full` block and `/ctx auto`.
- A guest HTTPS run against a real endpoint (for example OpenRouter) when
  you can give a key and endpoint. Until then the guest HTTPS path is checked
  only by the host TLS tests, because local test certificates are not in the
  app trust store.

Verified under Xvfb against a local mock server on `127.0.0.1:19931`: startup
`/models` and `/props` probes (40k), router `status.args` (16k), `/models`
`context_length` (32k), LM Studio path (8192), non-embedding model auto pick,
multi-turn history and usage estimate (1.0k/40k 2%), streamed SSE reply,
plain JSON reply, status 400 error text, `stream_options` retry, Esc stop,
`/retry`, `/models`, `/model`, `/url`, `/key` (config file written and read
back), `/ctx` show, manual `/ctx 100` block, `/ctx auto`, and the first-launch
Allow and Deny prompts. A guest HTTPS run against OpenRouter waits for a key
and endpoint. Workspace tests were not changed (no ABI or runner change).

## Out of scope for this step

- System prompts, temperature or other sampling fields, tool calls, images,
  vision and audio.
- Redirects, gzip, HTTP/2, cookies and proxies.
- Saved conversations and text selection in the transcript.
- Host-side HTTP helper calls and the RSS/Atom feed reader.
- A separate settings window or model list control.

## Points that need your yes

1. Rust app `llm` ("LLM Chat"), not C.
2. Terminal-only UI with slash commands for the first version.
3. Default endpoint `http://127.0.0.1:9931/v1`; config in
   `apps/llm/files/config` with a plain-text key; manifest
   `perm=files,network` and the normal first-launch prompt.
4. No redirects, gzip, system prompt or saved conversations in this step.
5. Guest HTTPS check waits until you can give an endpoint and key.
