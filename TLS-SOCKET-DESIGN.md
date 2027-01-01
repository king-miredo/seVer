# TLS socket bridge design (plan step 31)

Status: agreed and built 2026-12-31 (plan step 31 is done).

The decisions are in `DESIGN.md` under Networking. This file fixes the
implementation shape. Step 31 adds HTTPS for guest apps. The host does the
TCP connect, DNS, TLS handshake, certificate check and SNI. The guest reads
and writes a plain stream through the existing socket calls.

Scope: TLS 1.2 and 1.3, HTTP/1.1 only (ALPN `http/1.1`), no client
certificates, no custom CA file, no HTTP/2, no new certificate store in the
image. The same `network` capability, Allow/Deny prompt, `network=off` switch
and limits as plain TCP. TLS runs on the host, never on the guest CPU.

## ABI addition

- New syscall `TLS_OPEN` = 66. It is the next free number (65 is `FILE_MKDIR`).
  Arguments are the same as `NET_OPEN`: `a0` host name or address pointer,
  `a1` byte length, `a2` port, `a3` unused.
- Return values are the same as `NET_OPEN`: a socket descriptor (1 or more),
  0 while the host waits for the Allow/Deny answer (call again), or `ERR_*`.
- New host bridge operation `net::op::TLS_OPEN` = 6. The bridge registers,
  arguments, `NET_APP`, `RESULT` and limits do not change.
- No new state bits and no new error codes. A certificate, handshake or
  protocol failure sets the existing `ERROR` state bit. The guest sees only
  the state bit, not the TLS error detail.
- `TLS_OPEN` runs the same host checks as `OPEN`: host UTF-8 and length,
  valid port, then the `network` permission check for `NET_APP`. A missing
  capability, a Deny answer or `network=off` returns `ERR_DENIED`. An app
  that has not answered yet gets the same prompt and retries `tls_open`.
- A host name that rustls refuses as a server name returns `ERR_BAD_COMMAND`
  at open time. Other start failures map as plain open: `ERR_IO`,
  `ERR_NO_SPACE`, `ERR_BAD_FD` for the shared socket calls.

Guest API:

- Rust: `sver_abi::syscall::tls_open(host: &[u8], port: u16) -> u32`.
- C: `#define SVER_SYSCALL_TLS_OPEN 66u` in `sver_syscall.h`, and
  `static inline uint32_t sver_tls_open(sver_str host, uint16_t port)` in
  `sver_net.h`.
- `abi/tests/abi_drift.rs` checks the new syscall number against the C
  header.

## Kernel and VM

- `kernel/src/net.rs`: add the TLS open path (one shared helper with `open`).
  Each process still has 8 socket slots. A TLS descriptor and a plain TCP
  descriptor use the same slot table and the same host handle pool.
- `kernel/src/main.rs`: dispatch `TLS_OPEN` to the new path.
- `vm/src/hostnet.rs`: add `fn open_tls(&mut self, host: &str, port: u16)`
  to `HostNet`. `state`, `send`, `recv` and `close` are unchanged; the
  backend moves ciphertext internally. `FakeNet` and `FailingNet` implement
  the new method.
- `vm/src/bus.rs`: `run_net_op` handles `TLS_OPEN` with the same host and
  port checks and the same `gate_net` call as `OPEN`, then calls `open_tls`.
  The guard is on new connections only; state, send, recv and close do not
  check it again.
- Plain and TLS connections share the 16 `NET_MAX_OPEN` handles in the host
  bridge. The 17th connection fails with `ERR_NO_SPACE`.
- After open, all calls behave as for plain TCP: 4096 bytes per call, 64 KiB
  buffer per direction of plaintext, same state bits.

## Runner TLS backend

### Features and dependencies

In `runner/Cargo.toml`:

```toml
rustls = { version = "0.23", default-features = false }
webpki-roots = { version = "..." }
rustls-pure = { version = "...", optional = true }

[features]
default = ["tls-aws-lc-rs"]
tls-aws-lc-rs = ["rustls/aws_lc_rs"]
tls-pure = ["dep:rustls-pure"]
```

- `aws-lc-rs` without FIPS is the default provider. It needs a C compiler.
- `tls-pure` builds with the pure-Rust provider. The docs and the design
  state its limits: TLS 1.3 only and ECDSA or Ed25519 certificates only in
  `rustls-pure`.
- One provider function in the runner has `#[cfg]` arms. A `compile_error!`
  stops the build when zero or more than one provider feature is selected.
  Every rustls config builder uses `builder_with_provider`, not the process
  default.
- Exact versions are pinned in `Cargo.lock` when the crates are added. The
  licenses come from the crate metadata and go into `THIRD_PARTY.md`; do not
  guess them.

### Client config

- Build one `Arc<ClientConfig>` per host network backend and share it across
  worker threads.
- Root store: `webpki-roots` (system roots compiled into the runner, no file
  and no setting).
- ALPN: only `http/1.1`. A server that selects no ALPN still works and uses
  plain HTTP/1.1.
- No client certificate. No custom CA. No protocol downgrade.
- Protocol versions: TLS 1.2 and TLS 1.3 for the default provider. The
  provider function owns the version list; if the pure provider accepts only
  TLS 1.3, that build lists TLS 1.3 only.
- The protocol and provider choice lives in one function, so a later backend
  change touches one place.

### Worker thread

Each TLS connection runs on its own helper thread, as plain TCP does today.

1. Validate the host as today, then parse it with rustls `ServerName`. A DNS
   name is sent as SNI and checked against the certificate. An IP literal is
   checked against the certificate as an IP and sends no SNI. A bad name is
   `NetError::BadHost` at open.
2. Resolve and connect the TCP stream with the same 20 s connect timeout.
3. Run the rustls client handshake with a deadline that covers connect plus
   handshake (20 s total). `CONNECTING` stays set during this time.
4. Any DNS, TCP, certificate, host name, handshake or deadline failure sets
   `ERROR` and stops the worker. No guest plaintext is sent before the
   handshake succeeds, and no unverified bytes reach the guest.
5. On success, clear `CONNECTING`, set `OPEN`, and run a loop: move guest
   plaintext from `tx` through the TLS stream, read decrypted bytes into
   `rx`, up to 64 KiB in each direction. Read and write timeouts of 50 ms
   and `Interrupted` mean "no data now", not an error. Other I/O errors set
   `ERROR` and close.
6. A peer `close_notify` or TCP close sets `EOF` and clears `OPEN`, after
   the last decrypted bytes are in `rx`.
7. `close` or backend drop tells the worker to stop. The worker sends
   `close_notify` on a best-effort basis, shuts down the socket and exits.
   A worker stuck in connect or handshake ends at its deadline.

### Tests

- Local TLS tests in `runner/src/net.rs` use a test-only constructor that
  trusts a fixed test root from `runner/tests/data/` (with a fixed root and a
  `localhost` leaf for `localhost` and `127.0.0.1`, long expiry). Production
  code has no root override, no CA file and no knob. The local test server
  uses a rustls server config with the same provider and the fixed cert and
  key, so no new test crate is needed.
- Local tests: TLS round trip, hostname mismatch, untrusted certificate,
  plaintext server on a TLS port, refused port, EOF and close, the shared
  16 connection limit, and Rustls handshake failure set `ERROR` with no
  plaintext delivered.
- Public host check: one test is behind an environment switch (for example
  `SVER_TLS_PUBLIC_TEST=1`) so plain `cargo test` works offline. It connects
  to one public HTTPS host, sends a `HEAD / HTTP/1.1` request with `Host` and
  `Connection: close`, and expects an `HTTP/1.1` status line. The same check
  is done by hand and written into the step 31 note. Use `example.com` for
  the fixed public host.
- The pure-Rust feature is compile-checked with
  `cargo build --no-default-features --features tls-pure`. Its TLS coverage
  limits are recorded in the docs; the full TLS test set runs on the default
  provider.

## Guest example

Add `programs/c/tls-app/` next to `programs/c/net-app/`. It is a small C
desktop app with `perm=network` that calls `sver_tls_open` for
`example.com:443`, sends a `HEAD / HTTP/1.1` request with `Host: example.com`
and `Connection: close`, logs the response status line and closes. It is a
manual guest read check under Xvfb against a public HTTPS host, and is built
and installed like `net-app` (not a trusted stock app, not in the default
image build). README and BUILD list it with the other C examples.

## Docs and checks when the code lands

- `THIRD_PARTY.md`: add the new crates and licenses.
- `README.md`: syscall 66, bridge op 6, C wrapper, TLS example and build
  commands.
- `DESIGN.md`: switch the TLS parts from planned to current in the same
  commit; keep the decisions and limits there.
- `ROADMAP.md`: tick step 31 with a short verified note and the public host
  checked, then step 12 is next.
- Checks: workspace tests, `./scripts/fmt-check.sh`, default runner build,
  pure-feature runner build, kernel build, C example builds, local TLS tests,
  one public HTTPS guest read under Xvfb, `git diff --check`. A docs-only
  step still needs no fmt run; this step changes Rust and C.

## Out of scope

- HTTP parsing or an HTTP helper syscall (plan step 35).
- Custom CA import, client certificates, HTTP/2, QUIC, session cache tuning.
- A visible TLS error reason per socket. The guest sees only `ERROR` in this
  step.
- HTTPS inside Archaic's own adapter; WRP already does HTTPS for Archaic.
- Changing the plain TCP API apart from sharing the handle pool.

## Points that need your yes

1. ABI addition: syscall 66 `TLS_OPEN` and bridge op 6 `TLS_OPEN`.
2. New runner dependencies and features: `rustls` (no default features),
   `webpki-roots`, `aws-lc-rs` by default, optional `rustls-pure`.
3. A fixed test root and leaf certificate in `runner/tests/data/`.
4. The `programs/c/tls-app/` C example and `example.com` as the fixed public
   host for the manual check.
