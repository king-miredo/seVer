//! Shared drawing core for Draw, the theme editor and the image viewer.
//!
//! The core is pure pixel code with no syscalls. It handles SVI1 images
//! (version 1, format 0 gray or format 1 RGB), the canvas pixel helper, the
//! tools, undo snapshots and draw-engine strip packing.

use alloc::vec;
use alloc::vec::Vec;

/// Bytes in an SVI1 header.
pub const SVI1_HEADER_LEN: usize = 8;
/// Largest image side that fits the SVI1 width or height byte.
pub const MAX_SIDE: u32 = 255;
/// Side length of a new image.
pub const DEFAULT_SIDE: u32 = 128;
/// SVI1 format 0: 4-bit gray, two pixels per byte, high nibble first.
pub const FORMAT_GRAY: u8 = 0;
/// SVI1 format 1: one little-endian `0x00RRGGBB` word per pixel.
pub const FORMAT_RGB: u8 = 1;
/// Largest SVI1 file: 255x255 32-bit format.
pub const MAX_FILE_BYTES: usize = SVI1_HEADER_LEN + (MAX_SIDE as usize * MAX_SIDE as usize * 4);
/// Largest pixel data in one draw-engine image strip.
pub const MAX_STRIP_BYTES: usize = 12 * 1024;
/// Default number of undo snapshots.
pub const DEFAULT_UNDO_DEPTH: usize = 8;

fn valid_format(format: u8) -> bool {
    format == FORMAT_GRAY || format == FORMAT_RGB
}

fn mask_value(format: u8, value: u32) -> u32 {
    if format == FORMAT_GRAY {
        value & 0x0f
    } else {
        value & 0x00ff_ffff
    }
}

fn expected_pixels(width: u32, height: u32, format: u8) -> Option<usize> {
    match format {
        FORMAT_GRAY => Some((width as usize).div_ceil(2) * height as usize),
        FORMAT_RGB => (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4),
        _ => None,
    }
}

/// A parsed SVI1 image with its raw pixel bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SviImage {
    pub format: u8,
    pub width: u32,
    pub height: u32,
    /// Pixel bytes after the 8-byte header.
    pub pixels: Vec<u8>,
}

impl SviImage {
    /// Parse and validate an SVI1 file.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < SVI1_HEADER_LEN || &bytes[..4] != b"SVI1" || bytes[4] != 1 {
            return None;
        }
        let format = bytes[5];
        let width = u32::from(bytes[6]);
        let height = u32::from(bytes[7]);
        if width == 0
            || width > MAX_SIDE
            || height == 0
            || height > MAX_SIDE
            || !valid_format(format)
        {
            return None;
        }
        let data_len = expected_pixels(width, height, format)?;
        if bytes.len() != SVI1_HEADER_LEN + data_len {
            return None;
        }
        Some(Self {
            format,
            width,
            height,
            pixels: bytes[SVI1_HEADER_LEN..].to_vec(),
        })
    }

    /// Pixel value at `(x, y)`: gray level 0..15 or `0x00RRGGBB`.
    pub fn pixel(&self, x: u32, y: u32) -> Option<u32> {
        if x >= self.width || y >= self.height {
            return None;
        }
        match self.format {
            FORMAT_GRAY => {
                let stride = (self.width as usize).div_ceil(2);
                let byte = self.pixels[y as usize * stride + (x as usize) / 2];
                let level = if x % 2 == 0 { byte >> 4 } else { byte & 0x0f };
                Some(u32::from(level))
            }
            FORMAT_RGB => {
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

    /// Header plus pixel bytes of this image.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(SVI1_HEADER_LEN + self.pixels.len());
        out.extend_from_slice(b"SVI1");
        out.push(1);
        out.push(self.format);
        out.push(self.width as u8);
        out.push(self.height as u8);
        out.extend_from_slice(&self.pixels);
        out
    }

    /// File size in bytes for a valid size and format, or `None`.
    pub fn file_size(width: u32, height: u32, format: u8) -> Option<usize> {
        if width == 0 || width > MAX_SIDE || height == 0 || height > MAX_SIDE {
            return None;
        }
        Some(SVI1_HEADER_LEN + expected_pixels(width, height, format)?)
    }
}

/// Editable canvas pixels: one `u32` per pixel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub format: u8,
    pub pixels: Vec<u32>,
}

impl Canvas {
    /// Make a canvas filled with `fill` (masked to its format).
    pub fn new(width: u32, height: u32, format: u8, fill: u32) -> Option<Self> {
        if width == 0
            || width > MAX_SIDE
            || height == 0
            || height > MAX_SIDE
            || !valid_format(format)
        {
            return None;
        }
        let count = (width as usize).checked_mul(height as usize)?;
        let value = mask_value(format, fill);
        Some(Self {
            width,
            height,
            format,
            pixels: vec![value; count],
        })
    }

    /// Build a canvas from SVI1 bytes.
    pub fn from_svi(bytes: &[u8]) -> Option<Self> {
        let image = SviImage::parse(bytes)?;
        let count = (image.width as usize) * (image.height as usize);
        let mut pixels = Vec::with_capacity(count);
        for y in 0..image.height {
            for x in 0..image.width {
                pixels.push(image.pixel(x, y)?);
            }
        }
        Some(Self {
            width: image.width,
            height: image.height,
            format: image.format,
            pixels,
        })
    }

    /// Encode the canvas as an SVI1 file.
    pub fn to_svi(&self) -> Vec<u8> {
        let data_len = expected_pixels(self.width, self.height, self.format).unwrap_or(0);
        let mut out = Vec::with_capacity(SVI1_HEADER_LEN + data_len);
        out.extend_from_slice(b"SVI1");
        out.push(1);
        out.push(self.format);
        out.push(self.width as u8);
        out.push(self.height as u8);
        match self.format {
            FORMAT_GRAY => {
                for y in 0..self.height {
                    let row = y as usize * self.width as usize;
                    let mut x = 0usize;
                    while x < self.width as usize {
                        let high = self.pixels[row + x] & 0x0f;
                        let low = if x + 1 < self.width as usize {
                            self.pixels[row + x + 1] & 0x0f
                        } else {
                            0
                        };
                        out.push(((high as u8) << 4) | low as u8);
                        x += 2;
                    }
                }
            }
            FORMAT_RGB => {
                for &pixel in &self.pixels {
                    out.extend_from_slice(&(pixel & 0x00ff_ffff).to_le_bytes());
                }
            }
            _ => {}
        }
        out
    }

    /// Pixel value at `(x, y)`, or `None` outside the image.
    pub fn pixel(&self, x: u32, y: u32) -> Option<u32> {
        if x >= self.width || y >= self.height {
            return None;
        }
        self.pixels
            .get(y as usize * self.width as usize + x as usize)
            .copied()
    }

    /// Pick the pixel under a click. Same as `pixel`.
    pub fn pick(&self, x: i32, y: i32) -> Option<u32> {
        if x < 0 || y < 0 {
            return None;
        }
        self.pixel(x as u32, y as u32)
    }

    /// Set one pixel. Returns true only when the pixel value changed.
    pub fn set_pixel(&mut self, x: i32, y: i32, value: u32) -> bool {
        if x < 0 || y < 0 || x as u32 >= self.width || y as u32 >= self.height {
            return false;
        }
        let index = y as usize * self.width as usize + x as usize;
        let value = mask_value(self.format, value);
        if self.pixels[index] == value {
            return false;
        }
        self.pixels[index] = value;
        true
    }

    /// Draw a 1-pixel line with both endpoints included. Endpoints clamp to
    /// the canvas. Returns true when any pixel changed.
    pub fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, value: u32) -> bool {
        if self.width == 0 || self.height == 0 {
            return false;
        }
        let mut x0 = x0.clamp(0, self.width as i32 - 1);
        let mut y0 = y0.clamp(0, self.height as i32 - 1);
        let x1 = x1.clamp(0, self.width as i32 - 1);
        let y1 = y1.clamp(0, self.height as i32 - 1);
        let dx = (x1 - x0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let dy = -(y1 - y0).abs();
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        let mut changed = false;
        loop {
            changed |= self.set_pixel(x0, y0, value);
            if x0 == x1 && y0 == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x0 += sx;
            }
            if e2 <= dx {
                err += dx;
                y0 += sy;
            }
        }
        changed
    }

    /// Draw a 1-pixel rectangle outline. Endpoints clamp to the canvas.
    pub fn rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, value: u32) -> bool {
        if self.width == 0 || self.height == 0 {
            return false;
        }
        let min_x = x0.min(x1).clamp(0, self.width as i32 - 1);
        let max_x = x0.max(x1).clamp(0, self.width as i32 - 1);
        let min_y = y0.min(y1).clamp(0, self.height as i32 - 1);
        let max_y = y0.max(y1).clamp(0, self.height as i32 - 1);
        let mut changed = false;
        for x in min_x..=max_x {
            changed |= self.set_pixel(x, min_y, value);
            changed |= self.set_pixel(x, max_y, value);
        }
        for y in (min_y + 1)..max_y {
            changed |= self.set_pixel(min_x, y, value);
            changed |= self.set_pixel(max_x, y, value);
        }
        changed
    }

    /// Fill the 4-connected area at `(x, y)` that matches its old color.
    pub fn fill(&mut self, x: i32, y: i32, value: u32) -> bool {
        if x < 0 || y < 0 || x as u32 >= self.width || y as u32 >= self.height {
            return false;
        }
        let target = self.pixels[y as usize * self.width as usize + x as usize];
        let value = mask_value(self.format, value);
        if target == value {
            return false;
        }
        let width = self.width;
        let height = self.height;
        let mut stack = Vec::new();
        stack.push(y as u32 * width + x as u32);
        while let Some(index) = stack.pop() {
            if self.pixels[index as usize] != target {
                continue;
            }
            self.pixels[index as usize] = value;
            let px = index % width;
            let py = index / width;
            if px > 0 {
                let next = index - 1;
                if self.pixels[next as usize] == target {
                    stack.push(next);
                }
            }
            if px + 1 < width {
                let next = index + 1;
                if self.pixels[next as usize] == target {
                    stack.push(next);
                }
            }
            if py > 0 {
                let next = index - width;
                if self.pixels[next as usize] == target {
                    stack.push(next);
                }
            }
            if py + 1 < height {
                let next = index + width;
                if self.pixels[next as usize] == target {
                    stack.push(next);
                }
            }
        }
        true
    }

    /// Draw-engine source format for this canvas: 0 gray, 1 RGB32.
    pub fn engine_format(&self) -> u32 {
        if self.format == FORMAT_GRAY { 0 } else { 1 }
    }

    /// Bytes per row in a draw-engine strip of width `w`.
    pub fn row_bytes(&self, w: u32) -> usize {
        if self.format == FORMAT_GRAY {
            (w as usize).div_ceil(2)
        } else {
            w as usize * 4
        }
    }

    /// Maximum source rows in one strip of width `w` that stays within
    /// `MAX_STRIP_BYTES`.
    pub fn max_strip_rows(&self, w: u32) -> u32 {
        if w == 0 {
            return 0;
        }
        let row = self.row_bytes(w);
        if row == 0 {
            return MAX_SIDE;
        }
        ((MAX_STRIP_BYTES / row).max(1).min(MAX_SIDE as usize)) as u32
    }

    /// Pack a source rectangle for `IMAGE_BLIT`. Gray strips use the draw
    /// engine's low-nibble-first order; RGB strips use little-endian words.
    pub fn pack_region(&self, x: u32, y: u32, w: u32, h: u32, out: &mut Vec<u8>) -> bool {
        if w == 0
            || h == 0
            || x.checked_add(w).is_none_or(|end| end > self.width)
            || y.checked_add(h).is_none_or(|end| end > self.height)
        {
            return false;
        }
        out.clear();
        match self.format {
            FORMAT_GRAY => {
                let stride = (w as usize).div_ceil(2);
                out.resize(stride * h as usize, 0);
                for row in 0..h {
                    for col in 0..w {
                        let level = (self.pixel(x + col, y + row).unwrap_or(0) & 0x0f) as u8;
                        let index = row as usize * stride + (col as usize) / 2;
                        if col % 2 == 0 {
                            out[index] |= level;
                        } else {
                            out[index] |= level << 4;
                        }
                    }
                }
            }
            FORMAT_RGB => {
                out.resize(w as usize * h as usize * 4, 0);
                let mut offset = 0usize;
                for row in 0..h {
                    for col in 0..w {
                        let pixel = self.pixel(x + col, y + row).unwrap_or(0) & 0x00ff_ffff;
                        out[offset..offset + 4].copy_from_slice(&pixel.to_le_bytes());
                        offset += 4;
                    }
                }
            }
            _ => return false,
        }
        true
    }

    /// Split a source rectangle into strips of at most `MAX_STRIP_BYTES`.
    /// `visit` gets `(x, y, w, h, data, engine_format)`. Stops and returns
    /// false when a rectangle is bad or `visit` returns false.
    pub fn for_each_strip<F>(&self, x: u32, y: u32, w: u32, h: u32, mut visit: F) -> bool
    where
        F: FnMut(u32, u32, u32, u32, &[u8], u32) -> bool,
    {
        if w == 0
            || h == 0
            || x.checked_add(w).is_none_or(|end| end > self.width)
            || y.checked_add(h).is_none_or(|end| end > self.height)
        {
            return false;
        }
        let rows = self.max_strip_rows(w);
        let mut buffer = Vec::new();
        let mut row = 0u32;
        while row < h {
            let take = (h - row).min(rows);
            if !self.pack_region(x, y + row, w, take, &mut buffer) {
                return false;
            }
            if !visit(x, y + row, w, take, &buffer, self.engine_format()) {
                return false;
            }
            row += take;
        }
        true
    }
}

/// Undo and redo stacks of full pixel snapshots.
#[derive(Clone, Debug)]
pub struct Undo {
    depth: usize,
    past: Vec<Vec<u32>>,
    future: Vec<Vec<u32>>,
}

impl Undo {
    pub const fn new() -> Self {
        Self {
            depth: DEFAULT_UNDO_DEPTH,
            past: Vec::new(),
            future: Vec::new(),
        }
    }

    pub const fn with_depth(depth: usize) -> Self {
        Self {
            depth,
            past: Vec::new(),
            future: Vec::new(),
        }
    }

    pub fn clear(&mut self) {
        self.past.clear();
        self.future.clear();
    }

    /// Store a snapshot from before a new edit and clear redo.
    pub fn push(&mut self, snapshot: Vec<u32>) {
        self.future.clear();
        if self.depth == 0 {
            return;
        }
        self.past.push(snapshot);
        if self.past.len() > self.depth {
            self.past.remove(0);
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// Replace `current` with the last snapshot. The old `current` goes to
    /// the redo stack.
    pub fn undo(&mut self, current: &mut Vec<u32>) -> bool {
        let Some(snapshot) = self.past.pop() else {
            return false;
        };
        self.future.push(core::mem::replace(current, snapshot));
        true
    }

    /// Replace `current` with the next redo snapshot.
    pub fn redo(&mut self, current: &mut Vec<u32>) -> bool {
        let Some(snapshot) = self.future.pop() else {
            return false;
        };
        let old = core::mem::replace(current, snapshot);
        if self.depth > 0 {
            self.past.push(old);
            if self.past.len() > self.depth {
                self.past.remove(0);
            }
        }
        true
    }
}

impl Default for Undo {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gray_file(width: u8, height: u8, pixels: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"SVI1");
        out.push(1);
        out.push(0);
        out.push(width);
        out.push(height);
        out.extend_from_slice(pixels);
        out
    }

    fn rgb_file(width: u8, height: u8, pixels: &[u32]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"SVI1");
        out.push(1);
        out.push(1);
        out.push(width);
        out.push(height);
        for &pixel in pixels {
            out.extend_from_slice(&pixel.to_le_bytes());
        }
        out
    }

    #[test]
    fn svi1_parse_and_encode_round_trip_gray_and_rgb() {
        let bytes = gray_file(3, 2, &[0x12, 0x30, 0x45, 0x60]);
        let image = SviImage::parse(&bytes).unwrap();
        assert_eq!((image.format, image.width, image.height), (0, 3, 2));
        assert_eq!(image.pixel(0, 0), Some(1));
        assert_eq!(image.pixel(1, 0), Some(2));
        assert_eq!(image.pixel(2, 0), Some(3));
        assert_eq!(image.pixel(1, 1), Some(5));
        assert_eq!(image.pixel(3, 0), None);
        assert_eq!(image.encode(), bytes);

        let bytes = rgb_file(2, 1, &[0x0011_2233, 0x00aabb_cc]);
        let image = SviImage::parse(&bytes).unwrap();
        assert_eq!(image.pixel(0, 0), Some(0x112233));
        assert_eq!(image.pixel(1, 0), Some(0xaabbcc));
        assert_eq!(image.encode(), bytes);
        assert_eq!(SviImage::file_size(2, 1, FORMAT_RGB), Some(8 + 8));
        assert_eq!(SviImage::file_size(255, 255, FORMAT_RGB), Some(260_108));
        assert_eq!(
            SviImage::file_size(255, 255, FORMAT_GRAY),
            Some(8 + 128 * 255)
        );
        assert_eq!(SviImage::file_size(0, 1, FORMAT_GRAY), None);
        assert_eq!(SviImage::file_size(1, 1, 2), None);
    }

    #[test]
    fn svi1_rejects_bad_headers_formats_and_sizes() {
        let good = gray_file(4, 4, &[0; 8]);
        assert!(SviImage::parse(&good).is_some());
        assert!(SviImage::parse(&good[..good.len() - 1]).is_none());
        let mut extra = good.clone();
        extra.push(0);
        assert!(SviImage::parse(&extra).is_none());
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
        bad[7] = 0;
        assert!(SviImage::parse(&bad).is_none());
        // Odd width gray needs ceil(width / 2) bytes per row.
        let odd = gray_file(3, 1, &[0x12, 0x03]);
        assert!(SviImage::parse(&odd).is_some());
        assert!(SviImage::parse(&odd[..odd.len() - 1]).is_none());
        assert!(SviImage::parse(&[]).is_none());
    }

    #[test]
    fn canvas_round_trips_svi1_and_masks_pixels() {
        let mut canvas = Canvas::new(3, 1, FORMAT_GRAY, 0).unwrap();
        assert!(canvas.set_pixel(0, 0, 1));
        assert!(canvas.set_pixel(1, 0, 18));
        assert!(canvas.set_pixel(2, 0, 3));
        assert!(!canvas.set_pixel(0, 0, 1));
        assert!(!canvas.set_pixel(3, 0, 4));
        assert!(!canvas.set_pixel(-1, 0, 4));
        assert_eq!(canvas.to_svi(), gray_file(3, 1, &[0x12, 0x30]));
        let parsed = Canvas::from_svi(&canvas.to_svi()).unwrap();
        assert_eq!(parsed, canvas);

        let mut rgb = Canvas::new(2, 1, FORMAT_RGB, 0).unwrap();
        rgb.set_pixel(0, 0, 0xff11_2233);
        rgb.set_pixel(1, 0, 0x00aa_bbcc);
        let encoded = rgb.to_svi();
        assert_eq!(encoded, rgb_file(2, 1, &[0x0011_2233, 0x00aabbcc]));
        assert_eq!(Canvas::from_svi(&encoded).unwrap(), rgb);

        let max = Canvas::new(255, 255, FORMAT_RGB, 0x0012_3456).unwrap();
        let encoded = max.to_svi();
        assert_eq!(encoded.len(), MAX_FILE_BYTES);
        let parsed = Canvas::from_svi(&encoded).unwrap();
        assert_eq!(parsed.width, 255);
        assert_eq!(parsed.height, 255);
        assert_eq!(parsed.pixel(254, 254), Some(0x123456));
    }

    #[test]
    fn line_and_rectangle_tools_draw_and_clip() {
        let mut canvas = Canvas::new(5, 5, FORMAT_GRAY, 0).unwrap();
        assert!(canvas.line(0, 0, 4, 0, 1));
        assert!(!canvas.line(0, 0, 4, 0, 1));
        for x in 0..5 {
            assert_eq!(canvas.pixel(x, 0), Some(1));
        }
        assert!(canvas.line(0, 0, 4, 4, 2));
        for i in 0..5 {
            assert_eq!(canvas.pixel(i, i), Some(2));
        }
        // Out-of-bounds endpoints clamp.
        let mut c = Canvas::new(3, 3, FORMAT_GRAY, 0).unwrap();
        assert!(c.line(-5, 5, 9, 5, 3));
        for x in 0..3 {
            assert_eq!(c.pixel(x, 2), Some(3));
        }
        let mut rect = Canvas::new(5, 5, FORMAT_GRAY, 0).unwrap();
        assert!(rect.rect(1, 1, 3, 3, 4));
        assert_eq!(rect.pixel(2, 2), Some(0));
        assert_eq!(rect.pixel(1, 1), Some(4));
        assert_eq!(rect.pixel(3, 1), Some(4));
        assert_eq!(rect.pixel(1, 3), Some(4));
        assert_eq!(rect.pixel(3, 3), Some(4));
        assert_eq!(rect.pixel(2, 1), Some(4));
        assert_eq!(rect.pixel(2, 3), Some(4));
        assert_eq!(rect.pixel(1, 2), Some(4));
        assert_eq!(rect.pixel(3, 2), Some(4));
        assert!(!rect.rect(1, 1, 3, 3, 4));
    }

    #[test]
    fn fill_is_four_connected_and_pick_reads_values() {
        let mut canvas = Canvas::new(3, 3, FORMAT_GRAY, 0).unwrap();
        canvas.set_pixel(0, 1, 5);
        canvas.set_pixel(1, 0, 5);
        assert!(canvas.fill(0, 0, 7));
        assert_eq!(canvas.pixel(0, 0), Some(7));
        assert_eq!(canvas.pixel(1, 1), Some(0));
        assert_eq!(canvas.pixel(2, 2), Some(0));
        assert!(!canvas.fill(0, 0, 7));
        assert!(!canvas.fill(9, 9, 7));
        assert_eq!(canvas.pick(0, 0), Some(7));
        assert_eq!(canvas.pick(-1, 0), None);
        assert!(canvas.fill(1, 1, 2));
        assert_eq!(canvas.pixel(2, 2), Some(2));
        assert_eq!(canvas.pixel(0, 0), Some(7));
        assert_eq!(canvas.pixels.iter().filter(|&&p| p == 2).count(), 6);
        assert_eq!(canvas.pixel(0, 1), Some(5));
        assert_eq!(canvas.pixel(1, 0), Some(5));
    }

    #[test]
    fn undo_keeps_depth_and_redo_clears_on_new_edit() {
        let mut undo = Undo::new();
        let mut current = vec![0u32];
        for state in 1..=4u32 {
            undo.push(current.clone());
            current = vec![state];
        }
        assert!(undo.can_undo());
        assert!(!undo.can_redo());
        for expected in (0..=3u32).rev() {
            assert!(undo.undo(&mut current));
            assert_eq!(current, vec![expected]);
        }
        assert!(!undo.undo(&mut current));
        assert!(undo.can_redo());
        for expected in 1..=4u32 {
            assert!(undo.redo(&mut current));
            assert_eq!(current, vec![expected]);
        }
        assert!(!undo.redo(&mut current));
        // A new edit clears redo.
        undo.undo(&mut current);
        assert!(undo.can_redo());
        undo.push(current.clone());
        assert!(!undo.can_redo());

        let mut small = Undo::with_depth(2);
        let mut value = vec![0u32];
        for next in 1..=4u32 {
            small.push(value.clone());
            value = vec![next];
        }
        assert!(small.undo(&mut value));
        assert_eq!(value, vec![3]);
        assert!(small.undo(&mut value));
        assert_eq!(value, vec![2]);
        assert!(!small.undo(&mut value));
        let mut zero = Undo::with_depth(0);
        zero.push(vec![1]);
        assert!(!zero.can_undo());
    }

    #[test]
    fn region_packs_engine_nibble_order_and_strips_stay_small() {
        let mut gray = Canvas::new(3, 2, FORMAT_GRAY, 0).unwrap();
        for (i, value) in [1u32, 2, 3, 4, 5, 6].iter().enumerate() {
            gray.set_pixel((i % 3) as i32, (i / 3) as i32, *value);
        }
        let mut out = Vec::new();
        assert!(gray.pack_region(0, 0, 3, 2, &mut out));
        assert_eq!(out, vec![0x21, 0x03, 0x54, 0x06]);
        assert!(!gray.pack_region(1, 0, 3, 1, &mut out));

        let mut rgb = Canvas::new(2, 2, FORMAT_RGB, 0).unwrap();
        rgb.set_pixel(0, 0, 0x0011_2233);
        rgb.set_pixel(1, 0, 0x0044_5566);
        rgb.set_pixel(0, 1, 0x0077_8899);
        assert!(rgb.pack_region(0, 0, 2, 2, &mut out));
        assert_eq!(out.len(), 16);
        assert_eq!(&out[..4], &[0x33, 0x22, 0x11, 0x00]);
        assert_eq!(&out[8..12], &[0x99, 0x88, 0x77, 0x00]);

        assert_eq!(rgb.max_strip_rows(255), 12);
        assert_eq!(gray.max_strip_rows(255), 96);
        let big = Canvas::new(255, 255, FORMAT_RGB, 0x0012_3456).unwrap();
        let mut rows = 0u32;
        let mut calls = 0u32;
        let ok = big.for_each_strip(0, 0, 255, 255, |x, y, w, h, data, format| {
            assert_eq!((x, w, format), (0, 255, 1));
            assert!(data.len() <= MAX_STRIP_BYTES);
            rows += h;
            calls += 1;
            y + h <= 255
        });
        assert!(ok);
        assert_eq!(rows, 255);
        assert!(calls > 1);
        assert!(!big.for_each_strip(0, 0, 256, 1, |_, _, _, _, _, _| true));
        assert!(!big.for_each_strip(0, 0, 1, 1, |_, _, _, _, _, _| false));
    }
}
