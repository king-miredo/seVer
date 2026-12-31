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
