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

/// Decode one UTF-8 scalar. A bad byte becomes U+FFFD and consumes one byte.
pub(crate) fn decode_utf8(bytes: &[u8]) -> (u32, usize) {
    let first = bytes[0];
    if first < 0x80 {
        return (u32::from(first), 1);
    }
    let (len, minimum, mut cp) = match first {
        0xc2..=0xdf => (2, 0x80, u32::from(first & 0x1f)),
        0xe0..=0xef => (3, 0x800, u32::from(first & 0x0f)),
        0xf0..=0xf4 => (4, 0x1_0000, u32::from(first & 0x07)),
        _ => return (0xfffd, 1),
    };
    if bytes.len() < len {
        return (0xfffd, 1);
    }
    for &byte in &bytes[1..len] {
        if byte & 0xc0 != 0x80 {
            return (0xfffd, 1);
        }
        cp = (cp << 6) | u32::from(byte & 0x3f);
    }
    if cp < minimum || cp > 0x10_ffff || (0xd800..=0xdfff).contains(&cp) {
        return (0xfffd, 1);
    }
    (cp, len)
}

/// Width of one Unicode code point in 8-pixel cells: 2 for a wide glyph,
/// 1 for a narrow glyph. Non-BMP code points use the U+FFFD width.
pub fn glyph_cells(codepoint: u32) -> usize {
    if glyph(codepoint).1 { 2 } else { 1 }
}

/// Width of UTF-8 text in 8-pixel cells. Bad bytes and non-BMP code points
/// follow the text op rules.
pub fn text_cells(bytes: &[u8]) -> usize {
    let mut index = 0;
    let mut cells = 0;
    while index < bytes.len() {
        let (codepoint, used) = decode_utf8(&bytes[index..]);
        index += used;
        cells += glyph_cells(codepoint);
    }
    cells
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
        for cp in [
            'あ' as u32,
            'ア' as u32,
            '日' as u32,
            '本' as u32,
            '語' as u32,
        ] {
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

    #[test]
    fn text_cells_counts_wide_glyphs_as_two() {
        assert_eq!(glyph_cells('A' as u32), 1);
        assert_eq!(glyph_cells('あ' as u32), 2);
        assert_eq!(text_cells(b"Ab"), 2);
        assert_eq!(text_cells("はじめてのアルバイト".as_bytes()), 20);
        assert_eq!(text_cells("あA".as_bytes()), 3);
        assert_eq!(text_cells(&[0xff]), 1);
        assert_eq!(text_cells("😀".as_bytes()), 1);
    }
}
