# Third-party components

seVer is licensed under the Apache License, Version 2.0 (see `LICENSE`).
This file lists third-party components in this repository or shipped with
the runner and apps.

| Component | Where | License | License text |
| --- | --- | --- | --- |
| GNU Unifont JP 16.0.04 glyph data | `vm/font/unifont_jp-16.0.04.bin`, built into the VM text op | SIL Open Font License 1.1 (the package also licenses the font files under GPLv2+) | `vm/font/OFL-1.1.txt` |
| USTM-1 engine, weights and tokenizer | `programs/c/ustm-chat/`, `programs/c/ustm-chat-ref/` | Apache License 2.0 | `programs/c/ustm-chat/LICENSE` |
| Archaic browser source | `programs/c/archaic/` | Apache License 2.0 | `programs/c/archaic/LICENSE` |
| SDL3 | Linked by the runner at runtime | zlib License | System library, not in this repository |
| Rust crates: `sdl3` 0.23.0, `sdl3-sys` 0.7.4+SDL-3.4.22, `libc` 0.2.191, `bitflags` 2.13.2, `pkg-config` 0.3.34, `vcpkg` 0.2.15 | Runner build dependencies (`Cargo.lock`) | MIT, Apache-2.0 or Zlib | In the crate packages |
| Rust TLS crates: `rustls` 0.23.49, `rustls-webpki` 0.103.17, `rustls-pki-types` 1.16.0, `webpki-roots` 1.0.12, `untrusted` 0.9.0, `subtle` 2.6.1, `zeroize` 1.9.2 | Runner TLS dependencies (`Cargo.lock`) | `rustls` Apache-2.0 OR ISC OR MIT; `rustls-webpki` and `untrusted` ISC; `rustls-pki-types` MIT OR Apache-2.0; `webpki-roots` CDLA-Permissive-2.0; `subtle` BSD-3-Clause; `zeroize` Apache-2.0 OR MIT | In the crate packages |
| Rust TLS default crypto crates: `aws-lc-rs` 1.20.0, `aws-lc-sys` 0.48.0, `cc` 1.16.0, `cmake` 0.1.58, `dunce` 1.0.5, `find-msvc-tools` 0.1.18, `jobserver` 0.1.36, `once_cell` 1.21.4, `shlex` 2.0.1 | Runner default TLS build (`Cargo.lock`); `aws-lc-sys` compiles C | `aws-lc-rs` ISC AND (Apache-2.0 OR ISC); `aws-lc-sys` ISC AND (Apache-2.0 OR ISC) AND Apache-2.0 AND MIT AND BSD-3-Clause AND (Apache-2.0 OR ISC OR MIT) AND (Apache-2.0 OR ISC OR MIT-0); the build helpers MIT OR Apache-2.0 (`dunce` CC0-1.0 OR MIT-0 OR Apache-2.0) | In the crate packages |
| Rust TLS pure provider crates: `rustls-pure` 0.15.6 and its RustCrypto dependencies (`aes-gcm`, `aes`, `chacha20poly1305`, `p256`, `p384`, `ed25519-dalek`, `curve25519-dalek`, `ml-kem`, `getrandom` and others) | Optional runner `tls-pure` build (`Cargo.lock`) | `rustls-pure` MIT; the RustCrypto crates Apache-2.0 OR MIT, MIT OR Apache-2.0 or BSD-3-Clause; full list with versions in `Cargo.lock` and each crate package | In the crate packages |

## Notes

- **GNU Unifont JP 16.0.04** comes from
  <https://unifoundry.com/pub/unifont/unifont-16.0.04/font-builds/unifont_jp-16.0.04.hex.gz>.
  The VM uses only the converted glyph data. `vm/font/COPYING` holds the
  GPLv2+ text for the Unifont package's non-font tools; no upstream tool
  source is included. `vm/font/make_unifont.py` is a seVer tool.
- **USTM-1 Chat** includes the USTM-1 engine, weights and tokenizer from
  <https://github.com/Mingaycat/USTM-1> (the `ustm1-pure-c` package):
  `c_engine/calcseek_engine.c`,
  `c_engine/calcseek_engine.h`, `native/calcseek_weights.c` and
  `native/calcseek_weights.h`. Upstream has no NOTICE file. See
  `programs/c/ustm-chat/NOTICE` for the changes for seVer.
- **Archaic** comes from <https://github.com/tenox7/archaic>, commit
  `d2fbd0e23f8011a7301e5f969758b9f95641d9c0`. Upstream has no NOTICE file.
  See `programs/c/archaic/NOTICE` for the changes for seVer.
- **SDL3** is not part of this repository. The runner links the host SDL3
  library through the `sdl3` and `sdl3-sys` crates. SDL3 is under the zlib
  License.
