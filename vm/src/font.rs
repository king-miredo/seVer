//! GNU Unifont JP 16.0.04 ROM for the text op.
//!
//! The ROM has one 32-byte slot per BMP code point, then an 8 KiB bitset that
//! marks the 16x16 glyphs. See `vm/font/README.md` for the format.

/// Glyph data for a code point: 32 bytes, one row per line (16 rows).
const ROM: &[u8] = include_bytes!("../font/unifont_jp-16.0.04.bin");
const GLYPH_SLOT: usize = 32;
const BMP_CODEPOINTS: usize = 65_536;
const WIDE_OFFSET: usize = BMP_CODEPOINTS * GLYPH_SLOT;
/// Replacement glyph for missing and non-BMP code points (U+FFFD).
const REPLACEMENT: u32 = 0xfffd;

/// Return the ROM slot and width flag for a Unicode code point.
/// Non-BMP code points use U+FFFD.
pub(crate) fn glyph(codepoint: u32) -> (&'static [u8], bool) {
    let cp = if codepoint <= 0xffff {
        codepoint as usize
    } else {
        REPLACEMENT as usize
    };
    let start = cp * GLYPH_SLOT;
    let wide = (ROM[WIDE_OFFSET + cp / 8] >> (cp % 8)) & 1 != 0;
    (&ROM[start..start + GLYPH_SLOT], wide)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(bits: &[u8], wide: bool, x: usize, row: usize) -> u8 {
        let byte = if wide {
            bits[row * 2 + x / 8]
        } else {
            bits[row]
        };
        (byte >> (7 - (x % 8))) & 1
    }

    #[test]
    fn ascii_is_narrow() {
        let (bits, wide) = glyph('A' as u32);
        assert!(!wide);
        let ink: u32 = (0..16)
            .map(|row| (0..8).filter(|&x| pixel(bits, wide, x, row) != 0).count() as u32)
            .sum();
        assert!(ink > 0);
    }

    #[test]
    fn japanese_kana_and_kanji_are_wide() {
        for cp in ['あ' as u32, 'ア' as u32, '日' as u32, '本' as u32, '語' as u32] {
            let (bits, wide) = glyph(cp);
            assert!(wide, "U+{cp:04X} must be 16 pixels wide");
            let ink: u32 = (0..16)
                .map(|row| (0..16).filter(|&x| pixel(bits, wide, x, row) != 0).count() as u32)
                .sum();
            assert!(ink > 0, "U+{cp:04X} must have ink");
        }
    }

    #[test]
    fn non_bmp_uses_replacement() {
        let (bits, wide) = glyph(0x1f600);
        assert_eq!((bits, wide), glyph(REPLACEMENT));
    }
}
