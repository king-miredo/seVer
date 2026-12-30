//! SVI1 image parsing and theme manifest parsing for the host UI service.
//!
//! Art files use the SVI1 image format: an 8-byte header
//! `[SVI1, version 1, format, width, height]` then the pixel bytes. Format 0
//! is 4-bit gray with the high nibble first; format 1 is 32-bit
//! `0x00RRGGBB` little-endian. Width and height are 1 to 128.

use sver_vm::settings::parse_u32;

/// Bytes in an SVI1 header.
pub const SVI1_HEADER_LEN: usize = 8;
/// Largest allowed image side, in pixels.
pub const MAX_IMAGE_SIDE: u32 = 128;
/// Largest allowed SVI1 file, in bytes: 128x128 32-bit format.
pub const MAX_IMAGE_BYTES: usize = SVI1_HEADER_LEN + (MAX_IMAGE_SIDE * MAX_IMAGE_SIDE * 4) as usize;
/// Largest allowed close art height, in pixels. Three cells make the width.
pub const CLOSE_MAX_HEIGHT: u32 = 42;
/// Largest theme manifest, in bytes.
pub const MANIFEST_MAX: usize = 512;
/// Largest theme file name, in bytes.
pub const FILE_NAME_MAX: usize = 255;

/// A parsed SVI1 image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SviImage {
    /// 0 = 4-bit gray (high nibble first), 1 = 32-bit `0x00RRGGBB`.
    pub format: u32,
    pub width: u32,
    pub height: u32,
    /// Pixel bytes after the 8-byte header.
    pub pixels: Vec<u8>,
}

impl SviImage {
    /// Parse and validate an SVI1 image file.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < SVI1_HEADER_LEN || &bytes[..4] != b"SVI1" || bytes[4] != 1 {
            return None;
        }
        let format = u32::from(bytes[5]);
        let width = u32::from(bytes[6]);
        let height = u32::from(bytes[7]);
        if width == 0 || width > MAX_IMAGE_SIDE || height == 0 || height > MAX_IMAGE_SIDE {
            return None;
        }
        let expected = match format {
            0 => (width as usize).div_ceil(2) * height as usize,
            1 => width as usize * height as usize * 4,
            _ => return None,
        };
        if bytes.len() != SVI1_HEADER_LEN + expected {
            return None;
        }
        Some(Self {
            format,
            width,
            height,
            pixels: bytes[SVI1_HEADER_LEN..].to_vec(),
        })
    }

    /// Pixel value at `(x, y)`: gray level 0..15 for format 0, or
    /// `0x00RRGGBB` for format 1.
    pub fn pixel(&self, x: u32, y: u32) -> Option<u32> {
        if x >= self.width || y >= self.height {
            return None;
        }
        match self.format {
            0 => {
                let stride = (self.width as usize).div_ceil(2);
                let byte = self.pixels[y as usize * stride + (x as usize) / 2];
                let level = if x % 2 == 0 { byte >> 4 } else { byte & 0x0f };
                Some(u32::from(level))
            }
            1 => {
                let offset = (y as usize * self.width as usize + x as usize) * 4;
                let rgb = u32::from_le_bytes([
                    self.pixels[offset],
                    self.pixels[offset + 1],
                    self.pixels[offset + 2],
                    self.pixels[offset + 3],
                ]);
                Some(rgb & 0x00ff_ffff)
            }
            _ => None,
        }
    }

    /// Crop a rectangle and pack it for the draw engine's `IMAGE_BLIT` op.
    /// Format 0 tiles are repacked to the engine's low-nibble-first order.
    /// Returns the tile bytes and the matching draw engine source format.
    pub fn crop(&self, x: u32, y: u32, w: u32, h: u32) -> Option<(Vec<u8>, u32)> {
        if w == 0 || h == 0 || x.checked_add(w)? > self.width || y.checked_add(h)? > self.height {
            return None;
        }
        match self.format {
            0 => {
                let stride = (w as usize).div_ceil(2);
                let mut out = vec![0u8; stride * h as usize];
                for row in 0..h {
                    for col in 0..w {
                        let level = self.pixel(x + col, y + row)? & 0x0f;
                        let index = row as usize * stride + (col as usize) / 2;
                        if col % 2 == 0 {
                            out[index] |= level as u8;
                        } else {
                            out[index] |= (level as u8) << 4;
                        }
                    }
                }
                Some((out, 0))
            }
            1 => {
                let mut out = Vec::with_capacity((w * h * 4) as usize);
                for row in 0..h {
                    let start = ((y + row) as usize * self.width as usize + x as usize) * 4;
                    out.extend_from_slice(&self.pixels[start..start + w as usize * 4]);
                }
                Some((out, 1))
            }
            _ => None,
        }
    }
}

/// Pair of frame images with the same size and inner rectangle.
#[derive(Clone, Debug)]
pub struct FrameArt {
    pub focus: SviImage,
    pub unfocused: SviImage,
    pub inner_x: u32,
    pub inner_y: u32,
    pub inner_w: u32,
    pub inner_h: u32,
}

impl FrameArt {
    /// Validate a focused and unfocused frame pair. Both rectangles must match
    /// and each inner rectangle must fit its image, with the top strip height
    /// (the title bar height) from 16 to 48 pixels.
    pub fn new(
        focus: SviImage,
        unfocused: SviImage,
        focus_inner: [u32; 4],
        unfocused_inner: [u32; 4],
    ) -> Option<Self> {
        if focus_inner != unfocused_inner
            || focus.width != unfocused.width
            || focus.height != unfocused.height
        {
            return None;
        }
        let [inner_x, inner_y, inner_w, inner_h] = focus_inner;
        if !(16..=48).contains(&inner_y) || inner_w == 0 || inner_h == 0 {
            return None;
        }
        if inner_x.checked_add(inner_w)? > focus.width
            || inner_y.checked_add(inner_h)? > focus.height
        {
            return None;
        }
        Some(Self {
            focus,
            unfocused,
            inner_x,
            inner_y,
            inner_w,
            inner_h,
        })
    }

    /// Width of the right corner and right side, in pixels.
    pub fn right(&self) -> u32 {
        self.focus.width - self.inner_x - self.inner_w
    }

    /// Height of the bottom corner and bottom side, in pixels.
    pub fn bottom(&self) -> u32 {
        self.focus.height - self.inner_y - self.inner_h
    }
}

/// Close box art: one row of three equal square cells (normal, hover, press).
#[derive(Clone, Debug)]
pub struct CloseArt {
    pub image: SviImage,
    /// Width and height of one cell in pixels.
    pub cell: u32,
}

impl CloseArt {
    pub fn new(image: SviImage) -> Option<Self> {
        let cell = image.height;
        if cell == 0 || cell > CLOSE_MAX_HEIGHT || image.width != cell * 3 {
            return None;
        }
        Some(Self { image, cell })
    }
}

/// Frame file name and inner rectangle from a theme manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameSpec {
    pub file: String,
    pub inner: [u32; 4],
}

/// Parsed theme manifest with all four required keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeManifest {
    pub frame_focus: FrameSpec,
    pub frame_unfocused: FrameSpec,
    pub close_focus: String,
    pub close_unfocused: String,
}

/// True for a theme file name: no `/`, not `.` or `..`, at most 255 bytes.
pub fn valid_file_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= FILE_NAME_MAX
        && name != "."
        && name != ".."
        && !bytes.iter().any(|&byte| byte == b'/' || byte == 0)
}

fn parse_frame_spec(value: &str) -> Option<FrameSpec> {
    let mut parts = value
        .split(|c: char| c == ' ' || c == '\t')
        .filter(|part| !part.is_empty());
    let file = parts.next()?;
    let rect = parts.next()?;
    if parts.next().is_some() || !valid_file_name(file) {
        return None;
    }
    let mut numbers = rect.split(',');
    let mut inner = [0u32; 4];
    for slot in &mut inner {
        *slot = parse_u32(numbers.next()?.as_bytes())?;
    }
    if numbers.next().is_some() || inner[2] == 0 || inner[3] == 0 {
        return None;
    }
    inner[0].checked_add(inner[2])?;
    inner[1].checked_add(inner[3])?;
    Some(FrameSpec {
        file: file.to_string(),
        inner,
    })
}

/// Parse a theme manifest. Returns `None` for bad UTF-8, a file over the
/// limit, a missing key, a duplicate key, an unknown key, a bad file name or
/// a bad rectangle.
pub fn parse_manifest(bytes: &[u8]) -> Option<ThemeManifest> {
    if bytes.len() > MANIFEST_MAX {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let mut frame_focus = None;
    let mut frame_unfocused = None;
    let mut close_focus = None;
    let mut close_unfocused = None;
    for raw in text.split('\n') {
        let line = raw.trim_matches(|c| c == ' ' || c == '\t' || c == '\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line.split_once('=')?;
        let key = key.trim_matches(|c| c == ' ' || c == '\t');
        let value = value.trim_matches(|c| c == ' ' || c == '\t');
        match key {
            "frame_focus" => {
                if frame_focus.is_some() {
                    return None;
                }
                frame_focus = Some(parse_frame_spec(value)?);
            }
            "frame_unfocused" => {
                if frame_unfocused.is_some() {
                    return None;
                }
                frame_unfocused = Some(parse_frame_spec(value)?);
            }
            "close_focus" => {
                if close_focus.is_some() || !valid_file_name(value) {
                    return None;
                }
                close_focus = Some(value.to_string());
            }
            "close_unfocused" => {
                if close_unfocused.is_some() || !valid_file_name(value) {
                    return None;
                }
                close_unfocused = Some(value.to_string());
            }
            _ => return None,
        }
    }
    Some(ThemeManifest {
        frame_focus: frame_focus?,
        frame_unfocused: frame_unfocused?,
        close_focus: close_focus?,
        close_unfocused: close_unfocused?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gray_image(width: u32, height: u32, pixel: impl Fn(u32, u32) -> u8) -> Vec<u8> {
        let stride = (width as usize).div_ceil(2);
        let mut bytes = vec![0u8; SVI1_HEADER_LEN + stride * height as usize];
        bytes[..4].copy_from_slice(b"SVI1");
        bytes[4] = 1;
        bytes[5] = 0;
        bytes[6] = width as u8;
        bytes[7] = height as u8;
        for y in 0..height {
            for x in 0..width {
                let level = pixel(x, y) & 0x0f;
                let index = SVI1_HEADER_LEN + y as usize * stride + (x as usize) / 2;
                if x % 2 == 0 {
                    bytes[index] |= level << 4;
                } else {
                    bytes[index] |= level;
                }
            }
        }
        bytes
    }

    #[test]
    fn svi1_parse_accepts_valid_gray_and_rgb_images() {
        let gray = gray_image(3, 2, |x, y| (x + y * 3 + 1) as u8);
        let image = SviImage::parse(&gray).unwrap();
        assert_eq!((image.format, image.width, image.height), (0, 3, 2));
        assert_eq!(image.pixel(0, 0), Some(1));
        assert_eq!(image.pixel(2, 0), Some(3));
        assert_eq!(image.pixel(1, 1), Some(5));
        assert_eq!(image.pixel(3, 0), None);
        // Crop repacks high-nibble SVI1 pixels into low-nibble draw engine order.
        let (tile, format) = image.crop(0, 0, 3, 2).unwrap();
        assert_eq!(format, 0);
        assert_eq!(tile, vec![0x21, 0x03, 0x54, 0x06]);

        let mut rgb = vec![0u8; SVI1_HEADER_LEN + 2 * 2 * 4];
        rgb[..4].copy_from_slice(b"SVI1");
        rgb[4] = 1;
        rgb[5] = 1;
        rgb[6] = 2;
        rgb[7] = 2;
        rgb[SVI1_HEADER_LEN..SVI1_HEADER_LEN + 4].copy_from_slice(&[0x33, 0x22, 0x11, 0x00]);
        rgb[SVI1_HEADER_LEN + 4..SVI1_HEADER_LEN + 8].copy_from_slice(&[0xaa, 0xbb, 0xcc, 0x00]);
        let image = SviImage::parse(&rgb).unwrap();
        assert_eq!(image.pixel(0, 0), Some(0x112233));
        assert_eq!(image.pixel(1, 0), Some(0xccbbaa));
        assert_eq!(
            image.crop(1, 0, 1, 1),
            Some((vec![0xaa, 0xbb, 0xcc, 0x00], 1))
        );
    }

    #[test]
    fn svi1_parse_rejects_bad_headers_and_sizes() {
        let good = gray_image(4, 4, |_, _| 0);
        assert!(SviImage::parse(&good).is_some());
        assert!(SviImage::parse(&good[..good.len() - 1]).is_none());
        let mut bad = good.clone();
        bad[0] = b'X';
        assert!(SviImage::parse(&bad).is_none());
        let mut bad = good.clone();
        bad[4] = 2;
        assert!(SviImage::parse(&bad).is_none());
        let mut bad = good.clone();
        bad[5] = 2;
        assert!(SviImage::parse(&bad).is_none());
        let mut bad = good.clone();
        bad[6] = 0;
        assert!(SviImage::parse(&bad).is_none());
        let mut bad = good.clone();
        bad[6] = 129;
        assert!(SviImage::parse(&bad).is_none());
        // Odd width gray image needs ceil(width / 2) bytes per row.
        let odd = gray_image(3, 1, |_, _| 0);
        assert_eq!(odd.len(), SVI1_HEADER_LEN + 2);
        assert!(SviImage::parse(&odd).is_some());
    }

    #[test]
    fn manifest_parse_reads_all_keys_and_rejects_bad_input() {
        let text = b"# classic\n\nframe_focus = focus.svi 2,16,4,4\nframe_unfocused=unfocused.svi 2,16,4,4\nclose_focus=cf.svi\nclose_unfocused = cu.svi\r\n";
        let manifest = parse_manifest(text).unwrap();
        assert_eq!(manifest.frame_focus.file, "focus.svi");
        assert_eq!(manifest.frame_focus.inner, [2, 16, 4, 4]);
        assert_eq!(manifest.frame_unfocused.inner, [2, 16, 4, 4]);
        assert_eq!(manifest.close_focus, "cf.svi");
        assert_eq!(manifest.close_unfocused, "cu.svi");
        assert!(parse_manifest(b"frame_focus=focus.svi 2,16,4,4\n").is_none());
        assert!(parse_manifest(
            b"frame_focus=focus.svi 2,16,4,4\nframe_unfocused=u.svi 2,16,4,4\nclose_focus=c.svi\nclose_unfocused=c.svi\nbogus=1\n"
        )
        .is_none());
        assert!(parse_manifest(
            b"frame_focus=focus.svi 2,16,4,4\nframe_focus=focus.svi 2,16,4,4\nframe_unfocused=u.svi 2,16,4,4\nclose_focus=c.svi\nclose_unfocused=u.svi\n"
        )
        .is_none());
        assert!(parse_manifest(
            b"frame_focus=dir/focus.svi 2,16,4,4\nframe_unfocused=u.svi 2,16,4,4\nclose_focus=c.svi\nclose_unfocused=u.svi\n"
        )
        .is_none());
        assert!(parse_manifest(
            b"frame_focus=focus.svi 2,16,0,4\nframe_unfocused=u.svi 2,16,4,4\nclose_focus=c.svi\nclose_unfocused=u.svi\n"
        )
        .is_none());
        assert!(parse_manifest(
            b"frame_focus=focus.svi 2,16,4\nframe_unfocused=u.svi 2,16,4,4\nclose_focus=c.svi\nclose_unfocused=u.svi\n"
        )
        .is_none());
        assert!(parse_manifest(
            b"frame_focus=focus.svi 2,16,4,4\nframe_unfocused=u.svi 2,16,4,4\nclose_focus=..\nclose_unfocused=u.svi\n"
        )
        .is_none());
    }

    #[test]
    fn frame_and_close_art_validate_shapes() {
        let image = SviImage::parse(&gray_image(8, 22, |_, _| 0)).unwrap();
        assert!(
            FrameArt::new(image.clone(), image.clone(), [2, 16, 4, 4], [2, 16, 4, 4]).is_some()
        );
        assert!(
            FrameArt::new(image.clone(), image.clone(), [2, 15, 4, 4], [2, 15, 4, 4]).is_none()
        );
        assert!(
            FrameArt::new(image.clone(), image.clone(), [2, 49, 4, 4], [2, 49, 4, 4]).is_none()
        );
        assert!(
            FrameArt::new(image.clone(), image.clone(), [2, 16, 4, 4], [2, 16, 5, 4]).is_none()
        );
        assert!(
            FrameArt::new(image.clone(), image.clone(), [2, 16, 4, 7], [2, 16, 4, 7]).is_none()
        );
        let other = SviImage::parse(&gray_image(9, 22, |_, _| 0)).unwrap();
        assert!(FrameArt::new(image.clone(), other, [2, 16, 4, 4], [2, 16, 4, 4]).is_none());
        assert!(
            FrameArt::new(image.clone(), image.clone(), [2, 16, 4, 4], [2, 16, 4, 4])
                .unwrap()
                .right()
                == 2
        );

        let close = SviImage::parse(&gray_image(36, 12, |_, _| 0)).unwrap();
        let art = CloseArt::new(close).unwrap();
        assert_eq!(art.cell, 12);
        let not_square = SviImage::parse(&gray_image(36, 13, |_, _| 0)).unwrap();
        assert!(CloseArt::new(not_square).is_none());
        let too_tall = SviImage {
            format: 0,
            width: 129,
            height: 43,
            pixels: Vec::new(),
        };
        assert!(CloseArt::new(too_tall).is_none());
    }

    #[test]
    fn hostile_svi_and_manifest_bytes_never_panic() {
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 32) as u32
        };
        for case in 0..600 {
            let len = (next() as usize) % 600;
            let mut bytes: Vec<u8> = (0..len).map(|_| next() as u8).collect();
            if case % 3 == 0 && len >= 4 {
                bytes[..4].copy_from_slice(b"SVI1");
            }
            if let Some(image) = SviImage::parse(&bytes) {
                let x = next() % (image.width + 4);
                let y = next() % (image.height + 4);
                let w = next() % (image.width + 4);
                let h = next() % (image.height + 4);
                let _ = image.crop(x, y, w, h);
                let _ = image.pixel(next(), next());
            }
            let _ = parse_manifest(&bytes);
        }
        // Every truncation and single-byte change of a valid image is safe.
        let good = gray_image(5, 3, |x, y| (x + y) as u8);
        for cut in 0..good.len() {
            if let Some(image) = SviImage::parse(&good[..cut]) {
                assert!(image.pixels.len() >= image.width as usize * image.height as usize);
            }
        }
        for byte in 0..good.len() {
            let mut bad = good.clone();
            bad[byte] ^= 0x5a;
            if let Some(image) = SviImage::parse(&bad) {
                let _ = image.crop(0, 0, image.width + 1, image.height + 1);
            }
        }
    }
}
