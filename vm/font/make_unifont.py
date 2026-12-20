#!/usr/bin/env python3
"""Build the VM Unifont ROM table from a GNU Unifont JP .hex.gz file.

Output layout (little-endian BMP order, one slot per code point 0..=0xFFFF):

- bytes 0 .. 2 MiB: 65,536 glyph slots of 32 bytes each.
  - An 8x16 glyph uses the first 16 bytes; each byte is one row, bit 7 is
    the leftmost pixel.
  - A 16x16 glyph uses all 32 bytes; each row is two bytes, left half first.
  - Unused bytes are zero.
- bytes 2 MiB .. 2 MiB + 8 KiB: width bitset. Bit `cp % 8` of byte `cp / 8`
  is 1 when code point `cp` has a 16x16 glyph.

Usage: make_unifont.py <unifont_jp-*.hex.gz> <output.bin>
"""

import gzip
import sys

CODEPOINTS = 65536
GLYPH_BYTES = 32
WIDE_BYTES = CODEPOINTS // 8


def main() -> int:
    if len(sys.argv) != 3:
        print(__doc__.strip().splitlines()[-1], file=sys.stderr)
        return 2
    source, target = sys.argv[1], sys.argv[2]
    glyphs = bytearray(CODEPOINTS * GLYPH_BYTES)
    wide = bytearray(WIDE_BYTES)
    seen = 0
    with gzip.open(source, "rt", encoding="ascii") as handle:
        for line_no, line in enumerate(handle, 1):
            line = line.strip()
            if not line:
                continue
            code, _, data = line.partition(":")
            try:
                cp = int(code, 16)
                raw = bytes.fromhex(data)
            except ValueError as error:
                raise SystemExit(f"{source}:{line_no}: bad line: {error}")
            if cp > 0xFFFF:
                continue
            if len(raw) == 16:
                wide_flag = False
            elif len(raw) == 32:
                wide_flag = True
            else:
                raise SystemExit(
                    f"{source}:{line_no}: glyph U+{cp:04X} has {len(raw)} bytes"
                )
            slot = cp * GLYPH_BYTES
            glyphs[slot : slot + len(raw)] = raw
            if wide_flag:
                wide[cp // 8] |= 1 << (cp % 8)
            seen += 1
    with open(target, "wb") as handle:
        handle.write(glyphs)
        handle.write(wide)
    print(f"wrote {target}: BMP glyphs {seen}, {len(glyphs) + len(wide)} bytes")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
