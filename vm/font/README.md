# GNU Unifont JP ROM for the VM

The text op uses GNU Unifont JP 16.0.04, a dual-width bitmap font:
every glyph is 16 pixels tall and 8 or 16 pixels wide. It covers the
Unicode Basic Multilingual Plane (BMP), including Japanese kana and kanji.

- Source: <https://unifoundry.com/pub/unifont/unifont-16.0.04/font-builds/unifont_jp-16.0.04.hex.gz>
- License: SIL Open Font License 1.1 (`OFL-1.1.txt`). The package also
  carries GPLv2+ for its non-font tools (`COPYING`).
- Generated file: `unifont_jp-16.0.04.bin`.

The binary holds 65,536 slots of 32 bytes (one per BMP code point), then an
8 KiB width bitset. An 8x16 glyph uses the first 16 bytes of its slot; a
16x16 glyph uses all 32 bytes. Bit `cp % 8` of byte `cp / 8` in the bitset is
1 for a 16-pixel-wide glyph. Unused code points are blank.

Rebuild from a downloaded `.hex.gz`:

```sh
python3 vm/font/make_unifont.py unifont_jp-16.0.04.hex.gz vm/font/unifont_jp-16.0.04.bin
```
