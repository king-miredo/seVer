//! Draw engine: engine-owned surfaces and synchronous draw list execution.

use sver_abi::display::{color_byte_offset, color_stride, gray_byte_offset, gray_stride};
use sver_abi::draw::{
    CLIP_WORDS, COLOR_RGB_BIT, HEADER_WORDS, LIST_MAGIC, LIST_VERSION, MAX_CLIPS, MAX_LIST_LEN,
    MAX_SCALE, MAX_SURFACE_SIDE, MAX_SURFACES, OP_HEADER_WORDS, image_format, op, status,
};

use crate::bus::DisplayMode;
use crate::font::{self, decode_utf8};

/// One engine-owned surface. The pixel format follows the active screen mode.
#[derive(Debug, Clone)]
struct Surface {
    width: usize,
    height: usize,
    mode: DisplayMode,
    pixels: Vec<u8>,
}

impl Surface {
    fn new(width: usize, height: usize, mode: DisplayMode) -> Self {
        let stride = match mode {
            DisplayMode::Gray => gray_stride(width),
            DisplayMode::Color => color_stride(width),
        };
        Self {
            width,
            height,
            mode,
            pixels: vec![0; stride * height],
        }
    }

    fn stride(&self, mode: DisplayMode) -> usize {
        match mode {
            DisplayMode::Gray => gray_stride(self.width),
            DisplayMode::Color => color_stride(self.width),
        }
    }

    /// Change the format to `mode` and keep the content. Gray pixels become
    /// their ramp color in color mode. Color pixels become the nearest gray
    /// level by brightness in gray mode.
    fn reformat(&mut self, mode: DisplayMode, ramp: &[u32; 16]) {
        if self.mode == mode {
            return;
        }
        let old_mode = self.mode;
        let new_stride = self.stride(mode);
        let mut pixels = vec![0u8; new_stride * self.height];
        for y in 0..self.height {
            let row = y * new_stride;
            match (old_mode, mode) {
                (DisplayMode::Gray, DisplayMode::Color) => {
                    let old_stride = self.stride(old_mode);
                    for x in 0..self.width {
                        let byte = self.pixels[y * old_stride + x / 2];
                        let level = if x % 2 == 0 { byte & 0x0f } else { byte >> 4 };
                        let rgb = ramp[usize::from(level)] & 0x00ff_ffff;
                        let offset = row + x * 4;
                        pixels[offset..offset + 4].copy_from_slice(&rgb.to_le_bytes());
                    }
                }
                (DisplayMode::Color, DisplayMode::Gray) => {
                    let old_stride = self.stride(old_mode);
                    for x in 0..self.width {
                        let offset = y * old_stride + x * 4;
                        let rgb = u32::from_le_bytes([
                            self.pixels[offset],
                            self.pixels[offset + 1],
                            self.pixels[offset + 2],
                            self.pixels[offset + 3],
                        ]);
                        let level = rgb_to_level(rgb) & 0x0f;
                        let shift = (x % 2) * 4;
                        pixels[row + x / 2] |= level << shift;
                    }
                }
                _ => {}
            }
        }
        self.mode = mode;
        self.pixels = pixels;
    }
}

#[derive(Debug, Clone)]
struct SurfaceSlot {
    generation: u32,
    surface: Option<Surface>,
}

/// A rectangle of pixels, clipped to surface bounds. `x1` and `y1` are exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rect {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

impl Rect {
    fn intersect(self, other: Rect) -> Option<Rect> {
        let x0 = self.x0.max(other.x0);
        let y0 = self.y0.max(other.y0);
        let x1 = self.x1.min(other.x1);
        let y1 = self.y1.min(other.y1);
        (x0 < x1 && y0 < y1).then_some(Rect { x0, y0, x1, y1 })
    }
}

#[derive(Debug, Clone, Copy)]
enum Color {
    Gray(u8),
    Rgb(u32),
}

/// The engine owns the screen surface (handle 0) and all app surfaces.
#[derive(Debug, Clone)]
pub(crate) struct DrawEngine {
    slots: Vec<SurfaceSlot>,
}

impl DrawEngine {
    pub(crate) fn new(width: usize, height: usize, mode: DisplayMode) -> Self {
        Self {
            slots: vec![SurfaceSlot {
                generation: 1,
                surface: Some(Surface::new(width, height, mode)),
            }],
        }
    }

    pub(crate) fn screen_pixels(&self) -> &[u8] {
        &self.screen().pixels
    }

    pub(crate) fn screen_pixels_mut(&mut self) -> &mut [u8] {
        &mut self.slots[0]
            .surface
            .as_mut()
            .expect("screen surface always exists")
            .pixels
    }

    fn screen(&self) -> &Surface {
        self.slots[0]
            .surface
            .as_ref()
            .expect("screen surface always exists")
    }

    /// Convert every surface to `mode` for a screen mode change.
    pub(crate) fn reformat(&mut self, mode: DisplayMode, ramp: &[u32; 16]) {
        for slot in &mut self.slots {
            if let Some(surface) = slot.surface.as_mut() {
                surface.reformat(mode, ramp);
            }
        }
    }

    /// Resize the screen surface (handle 0) and clear it. App surfaces and
    /// handles stay valid.
    pub(crate) fn resize_screen(&mut self, width: usize, height: usize, mode: DisplayMode) {
        self.slots[0].surface = Some(Surface::new(width, height, mode));
    }

    /// Create an app surface. Returns its handle, or `None` if dimensions are
    /// bad or no slot is free.
    pub(crate) fn create_surface(
        &mut self,
        width: u32,
        height: u32,
        mode: DisplayMode,
    ) -> Option<u32> {
        if width == 0 || height == 0 || width > MAX_SURFACE_SIDE || height > MAX_SURFACE_SIDE {
            return None;
        }
        let index = match (1..self.slots.len()).find(|&i| self.slots[i].surface.is_none()) {
            Some(index) => index,
            None => {
                if self.slots.len() >= MAX_SURFACES {
                    return None;
                }
                self.slots.push(SurfaceSlot {
                    generation: 0,
                    surface: None,
                });
                self.slots.len() - 1
            }
        };
        let slot = &mut self.slots[index];
        slot.generation = slot.generation.wrapping_add(1);
        if slot.generation == 0 {
            slot.generation = 1;
        }
        slot.surface = Some(Surface::new(width as usize, height as usize, mode));
        Some((index as u32) | (slot.generation << 16))
    }

    /// Resize an app surface and keep its pixels. Pixels outside the old size
    /// copy the nearest old edge pixel. The handle and its generation stay the
    /// same. The screen (handle 0) is not changed.
    pub(crate) fn resize_surface(
        &mut self,
        handle: u32,
        width: u32,
        height: u32,
        mode: DisplayMode,
    ) -> bool {
        if width == 0 || height == 0 || width > MAX_SURFACE_SIDE || height > MAX_SURFACE_SIDE {
            return false;
        }
        let Some(index) = self.resolve(handle) else {
            return false;
        };
        if index == 0 {
            return false;
        }
        let old = self.slots[index].surface.take();
        let mut resized = Surface::new(width as usize, height as usize, mode);
        if let Some(old) = old {
            let old_w = old.width;
            let old_h = old.height;
            if old_w > 0 && old_h > 0 && old.mode == mode {
                match mode {
                    DisplayMode::Gray => {
                        let old_stride = gray_stride(old_w);
                        let new_stride = gray_stride(resized.width);
                        for y in 0..resized.height {
                            let source_y = y.min(old_h - 1);
                            let row = y * new_stride;
                            for x in 0..resized.width {
                                let source_x = x.min(old_w - 1);
                                let byte = old.pixels[source_y * old_stride + source_x / 2];
                                let level = if source_x % 2 == 0 {
                                    byte & 0x0f
                                } else {
                                    byte >> 4
                                };
                                let offset = row + x / 2;
                                if x % 2 == 0 {
                                    resized.pixels[offset] =
                                        (resized.pixels[offset] & 0xf0) | level;
                                } else {
                                    resized.pixels[offset] =
                                        (resized.pixels[offset] & 0x0f) | (level << 4);
                                }
                            }
                        }
                    }
                    DisplayMode::Color => {
                        let old_stride = color_stride(old_w);
                        let new_stride = color_stride(resized.width);
                        for y in 0..resized.height {
                            let source_y = y.min(old_h - 1);
                            for x in 0..resized.width {
                                let source_x = x.min(old_w - 1);
                                let source = source_y * old_stride + source_x * 4;
                                let dest = y * new_stride + x * 4;
                                resized.pixels[dest..dest + 4]
                                    .copy_from_slice(&old.pixels[source..source + 4]);
                            }
                        }
                    }
                }
            }
        }
        self.slots[index].surface = Some(resized);
        true
    }

    /// Destroy an app surface. The screen (handle 0) cannot be destroyed.
    pub(crate) fn destroy_surface(&mut self, handle: u32) -> bool {
        let Some(index) = self.resolve(handle) else {
            return false;
        };
        if index == 0 {
            return false;
        }
        self.slots[index].surface = None;
        true
    }

    fn resolve(&self, handle: u32) -> Option<usize> {
        if handle == 0 {
            return Some(0);
        }
        let index = (handle & 0xffff) as usize;
        let generation = handle >> 16;
        if index == 0 || index >= self.slots.len() || generation == 0 {
            return None;
        }
        let slot = &self.slots[index];
        (slot.generation == generation && slot.surface.is_some()).then_some(index)
    }

    fn surface(&self, index: usize) -> &Surface {
        self.slots[index]
            .surface
            .as_ref()
            .expect("resolved surface exists")
    }

    /// Validate and run a draw list. Returns a `sver_abi::draw::status` code.
    pub(crate) fn run(&mut self, buffer: &[u8], mode: DisplayMode, ramp: &[u32; 16]) -> u32 {
        match self.execute(buffer, mode, ramp) {
            Ok(()) => status::OK,
            Err(code) => code,
        }
    }

    fn execute(&mut self, buffer: &[u8], mode: DisplayMode, ramp: &[u32; 16]) -> Result<(), u32> {
        self.validate(buffer)?;

        let clip_count = word(buffer, 3) as usize;
        let target_index = self.resolve(word(buffer, 2)).ok_or(status::BAD_SURFACE)?;
        let clips = {
            let target = self.surface(target_index);
            parse_clips(buffer, clip_count, target.width, target.height)
        };
        let mut index = HEADER_WORDS + clip_count * CLIP_WORDS;

        loop {
            let opcode = word(buffer, index);
            let size = word(buffer, index + 1) as usize;
            let field = |offset: usize| word(buffer, index + offset);

            match opcode {
                op::FILL => {
                    let color = parse_color(field(6)).map_err(|()| status::BAD_DATA)?;
                    let pixel = resolve_color(color, mode, ramp);
                    let (x, y, w, h) = rect_fields(&field, 2);
                    let target = self.target_mut(target_index);
                    fill_rect(target, mode, &clips, x, y, w, h, pixel);
                }
                op::COPY => {
                    let source_index = self.resolve(field(6)).ok_or(status::BAD_SURFACE)?;
                    let (x, y, w, h) = rect_fields(&field, 2);
                    let source_x = field(7) as i32 as i64;
                    let source_y = field(8) as i32 as i64;
                    self.copy_rect(
                        target_index,
                        source_index,
                        x,
                        y,
                        w,
                        h,
                        source_x,
                        source_y,
                        mode,
                        &clips,
                    );
                }
                op::MASK_BLIT => {
                    let color = parse_color(field(6)).map_err(|()| status::BAD_DATA)?;
                    let pixel = resolve_color(color, mode, ramp);
                    let (x, y, w, h) = rect_fields(&field, 2);
                    let data = field(7) as usize;
                    let scale = field(8);
                    let target = self.target_mut(target_index);
                    mask_blit(
                        target, mode, &clips, x, y, w as usize, h as usize, pixel, buffer, data,
                        scale,
                    );
                }
                op::TEXT => {
                    let color = parse_color(field(4)).map_err(|()| status::BAD_DATA)?;
                    let pixel = resolve_color(color, mode, ramp);
                    let x = field(2) as i32 as i64;
                    let y = field(3) as i32 as i64;
                    let data = field(5) as usize;
                    let length = field(6) as usize;
                    let scale = field(7);
                    let target = self.target_mut(target_index);
                    draw_text(
                        target,
                        mode,
                        &clips,
                        x,
                        y,
                        pixel,
                        &buffer[data..data + length],
                        scale,
                    );
                }
                op::LINE => {
                    let color = parse_color(field(6)).map_err(|()| status::BAD_DATA)?;
                    let pixel = resolve_color(color, mode, ramp);
                    let x0 = field(2) as i32 as i64;
                    let y0 = field(3) as i32 as i64;
                    let x1 = field(4) as i32 as i64;
                    let y1 = field(5) as i32 as i64;
                    let target = self.target_mut(target_index);
                    draw_line(target, mode, &clips, x0, y0, x1, y1, pixel);
                }
                op::IMAGE_BLIT => {
                    let (x, y, w, h) = rect_fields(&field, 2);
                    let data = field(6) as usize;
                    let format = field(7);
                    let scale = field(8);
                    let target = self.target_mut(target_index);
                    image_blit(
                        target, mode, &clips, x, y, w as usize, h as usize, buffer, data, format,
                        scale, ramp,
                    );
                }
                op::INVERT => {
                    let (x, y, w, h) = rect_fields(&field, 2);
                    let target = self.target_mut(target_index);
                    invert_rect(target, mode, &clips, x, y, w, h);
                }
                op::END => break,
                _ => return Err(status::BAD_OP),
            }
            index += size;
        }
        Ok(())
    }

    fn target_mut(&mut self, index: usize) -> &mut Surface {
        self.slots[index]
            .surface
            .as_mut()
            .expect("resolved surface exists")
    }

    #[allow(clippy::too_many_arguments)]
    fn copy_rect(
        &mut self,
        target_index: usize,
        source_index: usize,
        x: i64,
        y: i64,
        w: i64,
        h: i64,
        source_x: i64,
        source_y: i64,
        mode: DisplayMode,
        clips: &[Rect],
    ) {
        let (target_width, target_height) = {
            let target = self.surface(target_index);
            (target.width as i64, target.height as i64)
        };
        let dest = Rect {
            x0: x.max(0).min(target_width).max(0) as i32,
            y0: y.max(0).min(target_height).max(0) as i32,
            x1: (x + w).clamp(0, target_width) as i32,
            y1: (y + h).clamp(0, target_height) as i32,
        };
        if dest.x0 >= dest.x1 || dest.y0 >= dest.y1 {
            return;
        }
        let region_w = (dest.x1 - dest.x0) as usize;
        let region_h = (dest.y1 - dest.y0) as usize;
        const NONE: u32 = u32::MAX;
        let mut snapshot = vec![NONE; region_w * region_h];
        {
            let (source_width, source_height) = {
                let source = self.surface(source_index);
                (source.width as i64, source.height as i64)
            };
            let source = self.surface(source_index);
            for row in 0..region_h {
                for column in 0..region_w {
                    let dest_x = dest.x0 as i64 + column as i64;
                    let dest_y = dest.y0 as i64 + row as i64;
                    let sx = source_x + (dest_x - x);
                    let sy = source_y + (dest_y - y);
                    if sx >= 0 && sx < source_width && sy >= 0 && sy < source_height {
                        snapshot[row * region_w + column] =
                            get_pixel(source, mode, sx as usize, sy as usize);
                    }
                }
            }
        }
        let target = self.target_mut(target_index);
        for clip in clips {
            let Some(area) = clip.intersect(dest) else {
                continue;
            };
            for dy in area.y0..area.y1 {
                for dx in area.x0..area.x1 {
                    let pixel =
                        snapshot[(dy - dest.y0) as usize * region_w + (dx - dest.x0) as usize];
                    if pixel != NONE {
                        put_pixel(target, mode, dx as usize, dy as usize, pixel);
                    }
                }
            }
        }
    }

    /// Check the whole list before any drawing. A bad list draws nothing.
    fn validate(&self, buffer: &[u8]) -> Result<(), u32> {
        if buffer.len() < HEADER_WORDS * 4 || buffer.len() % 4 != 0 || buffer.len() > MAX_LIST_LEN {
            return Err(status::BAD_BUFFER);
        }
        let total_words = buffer.len() / 4;
        if word(buffer, 0) != LIST_MAGIC || word(buffer, 1) != LIST_VERSION {
            return Err(status::BAD_HEADER);
        }
        if self.resolve(word(buffer, 2)).is_none() {
            return Err(status::BAD_SURFACE);
        }
        let clip_count = word(buffer, 3) as usize;
        if clip_count > MAX_CLIPS {
            return Err(status::BAD_HEADER);
        }
        let mut index = HEADER_WORDS + clip_count * CLIP_WORDS;
        if index > total_words {
            return Err(status::BAD_HEADER);
        }

        loop {
            if index + OP_HEADER_WORDS > total_words {
                return Err(status::BAD_OP);
            }
            let opcode = word(buffer, index);
            let size = word(buffer, index + 1) as usize;
            let expected = match opcode {
                op::FILL => op::FILL_WORDS,
                op::COPY => op::COPY_WORDS,
                op::MASK_BLIT => op::MASK_BLIT_WORDS,
                op::TEXT => op::TEXT_WORDS,
                op::LINE => op::LINE_WORDS,
                op::IMAGE_BLIT => op::IMAGE_BLIT_WORDS,
                op::END => op::END_WORDS,
                op::INVERT => op::INVERT_WORDS,
                _ => return Err(status::BAD_OP),
            } as usize;
            if size != expected || index + size > total_words {
                return Err(status::BAD_OP);
            }
            let field = |offset: usize| word(buffer, index + offset);
            match opcode {
                op::FILL => {
                    parse_color(field(6)).map_err(|()| status::BAD_DATA)?;
                }
                op::COPY => {
                    if self.resolve(field(6)).is_none() {
                        return Err(status::BAD_SURFACE);
                    }
                }
                op::MASK_BLIT => {
                    parse_color(field(6)).map_err(|()| status::BAD_DATA)?;
                    let width = field(4) as u64;
                    let height = field(5) as u64;
                    check_scale(field(8))?;
                    let bytes = width
                        .div_ceil(8)
                        .checked_mul(height)
                        .ok_or(status::BAD_DATA)?;
                    check_data(buffer.len(), field(7), bytes)?;
                }
                op::TEXT => {
                    parse_color(field(4)).map_err(|()| status::BAD_DATA)?;
                    check_scale(field(7))?;
                    check_data(buffer.len(), field(5), u64::from(field(6)))?;
                }
                op::LINE => {
                    parse_color(field(6)).map_err(|()| status::BAD_DATA)?;
                }
                op::IMAGE_BLIT => {
                    let width = field(4) as u64;
                    let height = field(5) as u64;
                    check_scale(field(8))?;
                    let bytes = match field(7) {
                        image_format::GRAY4 => width.div_ceil(2).checked_mul(height),
                        image_format::RGB32 => {
                            width.checked_mul(height).and_then(|p| p.checked_mul(4))
                        }
                        _ => return Err(status::BAD_DATA),
                    }
                    .ok_or(status::BAD_DATA)?;
                    check_data(buffer.len(), field(6), bytes)?;
                }
                op::INVERT => {}
                op::END => break,
                _ => return Err(status::BAD_OP),
            }
            index += size;
        }
        Ok(())
    }
}

fn word(buffer: &[u8], index: usize) -> u32 {
    let offset = index * 4;
    u32::from_le_bytes([
        buffer[offset],
        buffer[offset + 1],
        buffer[offset + 2],
        buffer[offset + 3],
    ])
}

fn rect_fields(field: &impl Fn(usize) -> u32, base: usize) -> (i64, i64, i64, i64) {
    (
        field(base) as i32 as i64,
        field(base + 1) as i32 as i64,
        i64::from(field(base + 2)),
        i64::from(field(base + 3)),
    )
}

fn check_scale(scale: u32) -> Result<(), u32> {
    if (1..=MAX_SCALE).contains(&scale) {
        Ok(())
    } else {
        Err(status::BAD_DATA)
    }
}

fn check_data(buffer_len: usize, offset: u32, bytes: u64) -> Result<(), u32> {
    let offset = offset as usize;
    if offset % 4 != 0 {
        return Err(status::BAD_DATA);
    }
    let end = (offset as u64).checked_add(bytes).ok_or(status::BAD_DATA)?;
    if end > buffer_len as u64 {
        return Err(status::BAD_DATA);
    }
    Ok(())
}

fn parse_color(word: u32) -> Result<Color, ()> {
    if word & COLOR_RGB_BIT != 0 {
        if word & 0x7f00_0000 != 0 {
            return Err(());
        }
        Ok(Color::Rgb(word & 0x00ff_ffff))
    } else if word <= 0x0f {
        Ok(Color::Gray(word as u8))
    } else {
        Err(())
    }
}

/// Reduce an RGB color to the nearest of the 16 gray levels by brightness.
fn rgb_to_level(rgb: u32) -> u8 {
    let red = (rgb >> 16) & 0xff;
    let green = (rgb >> 8) & 0xff;
    let blue = rgb & 0xff;
    let brightness = (red * 77 + green * 150 + blue * 29 + 128) >> 8;
    ((brightness * 15 + 127) / 255) as u8
}

fn resolve_color(color: Color, mode: DisplayMode, ramp: &[u32; 16]) -> u32 {
    match mode {
        DisplayMode::Gray => match color {
            Color::Gray(level) => u32::from(level),
            Color::Rgb(rgb) => u32::from(rgb_to_level(rgb)),
        },
        DisplayMode::Color => match color {
            Color::Gray(level) => ramp[usize::from(level)],
            Color::Rgb(rgb) => rgb,
        },
    }
}

fn parse_clips(buffer: &[u8], count: usize, width: usize, height: usize) -> Vec<Rect> {
    if count == 0 {
        return vec![Rect {
            x0: 0,
            y0: 0,
            x1: width as i32,
            y1: height as i32,
        }];
    }
    let mut clips = Vec::with_capacity(count);
    for index in 0..count {
        let base = HEADER_WORDS + index * CLIP_WORDS;
        let x = word(buffer, base) as i32 as i64;
        let y = word(buffer, base + 1) as i32 as i64;
        let w = i64::from(word(buffer, base + 2));
        let h = i64::from(word(buffer, base + 3));
        let x0 = x.clamp(0, width as i64);
        let y0 = y.clamp(0, height as i64);
        let x1 = (x + w).clamp(0, width as i64);
        let y1 = (y + h).clamp(0, height as i64);
        if x0 < x1 && y0 < y1 {
            clips.push(Rect {
                x0: x0 as i32,
                y0: y0 as i32,
                x1: x1 as i32,
                y1: y1 as i32,
            });
        }
    }
    clips
}

fn get_pixel(surface: &Surface, mode: DisplayMode, x: usize, y: usize) -> u32 {
    match mode {
        DisplayMode::Gray => {
            let stride = surface.stride(mode);
            let byte = surface.pixels[gray_byte_offset(stride, x, y)];
            u32::from(if x % 2 == 0 { byte & 0x0f } else { byte >> 4 })
        }
        DisplayMode::Color => {
            let stride = surface.stride(mode);
            let offset = color_byte_offset(stride, x, y);
            u32::from_le_bytes([
                surface.pixels[offset],
                surface.pixels[offset + 1],
                surface.pixels[offset + 2],
                surface.pixels[offset + 3],
            ]) & 0x00ff_ffff
        }
    }
}

fn put_pixel(surface: &mut Surface, mode: DisplayMode, x: usize, y: usize, pixel: u32) {
    match mode {
        DisplayMode::Gray => {
            let stride = surface.stride(mode);
            let offset = gray_byte_offset(stride, x, y);
            let shift = (x & 1) * 4;
            let value = (pixel as u8 & 0x0f) << shift;
            let old = surface.pixels[offset];
            surface.pixels[offset] = (old & !(0x0f << shift)) | value;
        }
        DisplayMode::Color => {
            let stride = surface.stride(mode);
            let offset = color_byte_offset(stride, x, y);
            surface.pixels[offset..offset + 4]
                .copy_from_slice(&(pixel & 0x00ff_ffff).to_le_bytes());
        }
    }
}

/// Fill a clipped rectangle `[x, x + w) x [y, y + h)` with one physical pixel.
#[allow(clippy::too_many_arguments)]
fn fill_rect(
    surface: &mut Surface,
    mode: DisplayMode,
    clips: &[Rect],
    x: i64,
    y: i64,
    w: i64,
    h: i64,
    pixel: u32,
) {
    let x0 = x.clamp(0, surface.width as i64);
    let y0 = y.clamp(0, surface.height as i64);
    let x1 = (x + w).clamp(0, surface.width as i64);
    let y1 = (y + h).clamp(0, surface.height as i64);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let rect = Rect {
        x0: x0 as i32,
        y0: y0 as i32,
        x1: x1 as i32,
        y1: y1 as i32,
    };
    for clip in clips {
        let Some(area) = clip.intersect(rect) else {
            continue;
        };
        for dy in area.y0..area.y1 {
            for dx in area.x0..area.x1 {
                put_pixel(surface, mode, dx as usize, dy as usize, pixel);
            }
        }
    }
}

/// Invert each pixel in a rectangle, cut to the surface and clip list.
fn invert_rect(
    surface: &mut Surface,
    mode: DisplayMode,
    clips: &[Rect],
    x: i64,
    y: i64,
    w: i64,
    h: i64,
) {
    let x0 = x.clamp(0, surface.width as i64);
    let y0 = y.clamp(0, surface.height as i64);
    let x1 = (x + w).clamp(0, surface.width as i64);
    let y1 = (y + h).clamp(0, surface.height as i64);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let rect = Rect {
        x0: x0 as i32,
        y0: y0 as i32,
        x1: x1 as i32,
        y1: y1 as i32,
    };
    for clip in clips {
        let Some(area) = clip.intersect(rect) else {
            continue;
        };
        for dy in area.y0..area.y1 {
            for dx in area.x0..area.x1 {
                let pixel = get_pixel(surface, mode, dx as usize, dy as usize);
                let inverted = match mode {
                    DisplayMode::Gray => (pixel ^ 0x0f) & 0x0f,
                    DisplayMode::Color => pixel ^ 0x00ff_ffff,
                };
                put_pixel(surface, mode, dx as usize, dy as usize, inverted);
            }
        }
    }
}

/// Clip a line segment to a rectangle (Liang-Barsky), with pixel centers at
/// integer coordinates. The rectangle includes both ends: `[x0, x1 - 1]`.
fn clip_line(x0: i64, y0: i64, x1: i64, y1: i64, rect: Rect) -> Option<(i64, i64, i64, i64)> {
    let left = f64::from(rect.x0);
    let right = f64::from(rect.x1 - 1);
    let top = f64::from(rect.y0);
    let bottom = f64::from(rect.y1 - 1);
    let dx = (x1 - x0) as f64;
    let dy = (y1 - y0) as f64;
    let fx0 = x0 as f64;
    let fy0 = y0 as f64;
    let p = [-dx, dx, -dy, dy];
    let q = [fx0 - left, right - fx0, fy0 - top, bottom - fy0];
    let mut t0 = 0.0_f64;
    let mut t1 = 1.0_f64;
    for i in 0..4 {
        if p[i] == 0.0 {
            if q[i] < 0.0 {
                return None;
            }
        } else {
            let t = q[i] / p[i];
            if p[i] < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
            if t0 > t1 {
                return None;
            }
        }
    }
    let ax = (fx0 + t0 * dx).round().clamp(left, right) as i64;
    let ay = (fy0 + t0 * dy).round().clamp(top, bottom) as i64;
    let bx = (fx0 + t1 * dx).round().clamp(left, right) as i64;
    let by = (fy0 + t1 * dy).round().clamp(top, bottom) as i64;
    Some((ax, ay, bx, by))
}

fn bresenham(
    surface: &mut Surface,
    mode: DisplayMode,
    x0: i64,
    y0: i64,
    x1: i64,
    y1: i64,
    pixel: u32,
) {
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut error = dx + dy;
    let mut x = x0;
    let mut y = y0;
    loop {
        put_pixel(surface, mode, x as usize, y as usize, pixel);
        if x == x1 && y == y1 {
            break;
        }
        let twice = 2 * error;
        if twice >= dy {
            error += dy;
            x += sx;
        }
        if twice <= dx {
            error += dx;
            y += sy;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_line(
    surface: &mut Surface,
    mode: DisplayMode,
    clips: &[Rect],
    x0: i64,
    y0: i64,
    x1: i64,
    y1: i64,
    pixel: u32,
) {
    for clip in clips {
        if let Some((ax, ay, bx, by)) = clip_line(x0, y0, x1, y1, *clip) {
            bresenham(surface, mode, ax, ay, bx, by, pixel);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn mask_blit(
    surface: &mut Surface,
    mode: DisplayMode,
    clips: &[Rect],
    x: i64,
    y: i64,
    width: usize,
    height: usize,
    pixel: u32,
    buffer: &[u8],
    data: usize,
    scale: u32,
) {
    if width == 0 || height == 0 {
        return;
    }
    let scale = i64::from(scale);
    let dest = Rect {
        x0: x.clamp(0, surface.width as i64) as i32,
        y0: y.clamp(0, surface.height as i64) as i32,
        x1: (x + width as i64 * scale).clamp(0, surface.width as i64) as i32,
        y1: (y + height as i64 * scale).clamp(0, surface.height as i64) as i32,
    };
    let row_bytes = width.div_ceil(8);
    for clip in clips {
        let Some(area) = clip.intersect(dest) else {
            continue;
        };
        for dy in area.y0..area.y1 {
            let source_y = ((i64::from(dy) - y) / scale) as usize;
            let mask_row = data + source_y * row_bytes;
            for dx in area.x0..area.x1 {
                let source_x = ((i64::from(dx) - x) / scale) as usize;
                let byte = buffer[mask_row + source_x / 8];
                if (byte >> (source_x % 8)) & 1 != 0 {
                    put_pixel(surface, mode, dx as usize, dy as usize, pixel);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn image_blit(
    surface: &mut Surface,
    mode: DisplayMode,
    clips: &[Rect],
    x: i64,
    y: i64,
    width: usize,
    height: usize,
    buffer: &[u8],
    data: usize,
    format: u32,
    scale: u32,
    ramp: &[u32; 16],
) {
    if width == 0 || height == 0 {
        return;
    }
    let scale = i64::from(scale);
    let dest = Rect {
        x0: x.clamp(0, surface.width as i64) as i32,
        y0: y.clamp(0, surface.height as i64) as i32,
        x1: (x + width as i64 * scale).clamp(0, surface.width as i64) as i32,
        y1: (y + height as i64 * scale).clamp(0, surface.height as i64) as i32,
    };
    for clip in clips {
        let Some(area) = clip.intersect(dest) else {
            continue;
        };
        for dy in area.y0..area.y1 {
            let source_y = ((i64::from(dy) - y) / scale) as usize;
            for dx in area.x0..area.x1 {
                let source_x = ((i64::from(dx) - x) / scale) as usize;
                let (value, is_gray) = match format {
                    image_format::GRAY4 => {
                        let stride = width.div_ceil(2);
                        let byte = buffer[data + source_y * stride + source_x / 2];
                        let level = if source_x % 2 == 0 {
                            byte & 0x0f
                        } else {
                            byte >> 4
                        };
                        (u32::from(level), true)
                    }
                    image_format::RGB32 => {
                        let offset = data + (source_y * width + source_x) * 4;
                        let rgb = u32::from_le_bytes([
                            buffer[offset],
                            buffer[offset + 1],
                            buffer[offset + 2],
                            buffer[offset + 3],
                        ]) & 0x00ff_ffff;
                        (rgb, false)
                    }
                    _ => unreachable!("format was validated"),
                };
                let pixel = match (mode, is_gray) {
                    (DisplayMode::Gray, true) => value,
                    (DisplayMode::Gray, false) => u32::from(rgb_to_level(value)),
                    (DisplayMode::Color, true) => ramp[value as usize],
                    (DisplayMode::Color, false) => value,
                };
                put_pixel(surface, mode, dx as usize, dy as usize, pixel);
            }
        }
    }
}

/// Set one `scale` x `scale` block of pixels, clipped to the clip list.
fn put_block(
    surface: &mut Surface,
    mode: DisplayMode,
    clips: &[Rect],
    x: i64,
    y: i64,
    scale: i64,
    pixel: u32,
) {
    fill_rect(surface, mode, clips, x, y, scale, scale, pixel);
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    surface: &mut Surface,
    mode: DisplayMode,
    clips: &[Rect],
    x: i64,
    y: i64,
    pixel: u32,
    text: &[u8],
    scale: u32,
) {
    let scale = i64::from(scale);
    let mut cursor_x = x;
    let mut index = 0;
    while index < text.len() {
        let (codepoint, used) = decode_utf8(&text[index..]);
        index += used;
        let (glyph, wide) = font::glyph(codepoint);
        let glyph_width = if wide { 16 } else { 8 };
        for row in 0..16 {
            for column in 0..glyph_width {
                let byte = if wide {
                    glyph[row * 2 + column / 8]
                } else {
                    glyph[row]
                };
                if (byte >> (7 - (column % 8))) & 1 != 0 {
                    put_block(
                        surface,
                        mode,
                        clips,
                        cursor_x + column as i64 * scale,
                        y + row as i64 * scale,
                        scale,
                        pixel,
                    );
                }
            }
        }
        cursor_x += glyph_width as i64 * scale;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sver_abi::draw::NO_SURFACE;

    #[test]
    fn rgb_reduces_to_nearest_gray_level() {
        assert_eq!(rgb_to_level(0x000000), 0);
        assert_eq!(rgb_to_level(0xffffff), 15);
        // Brightness below the midpoint between levels 7 and 8 stays at 7.
        assert_eq!(rgb_to_level(0x000000), 0);
        assert_eq!(rgb_to_level(0x808080), 8);
        assert_eq!(rgb_to_level(0x00ff00), 9);
    }

    #[test]
    fn utf8_decoding_handles_good_and_bad_bytes() {
        assert_eq!(decode_utf8(b"A"), ('A' as u32, 1));
        assert_eq!(decode_utf8("あ".as_bytes()), ('あ' as u32, 3));
        assert_eq!(decode_utf8(&[0xff]), (0xfffd, 1));
        assert_eq!(decode_utf8(&[0xe3, 0x81]), (0xfffd, 1));
    }

    #[test]
    fn surface_handles_have_generations() {
        let mut engine = DrawEngine::new(8, 8, DisplayMode::Gray);
        let first = engine.create_surface(4, 4, DisplayMode::Gray).unwrap();
        assert_ne!(first, 0);
        assert!(engine.destroy_surface(first));
        assert!(!engine.destroy_surface(first));
        let second = engine.create_surface(4, 4, DisplayMode::Gray).unwrap();
        assert_ne!(first, second);
        assert!(!engine.destroy_surface(0));
        assert!(!engine.destroy_surface(NO_SURFACE));
    }

    fn list_bytes(words: &[u32]) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(words.len() * 4);
        for word in words {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn bad_draw_lists_are_rejected_and_draw_nothing() {
        use sver_abi::draw::{LIST_MAGIC, LIST_VERSION, MAX_CLIPS, op};
        let ramp = [0u32; 16];
        let mut engine = DrawEngine::new(8, 8, DisplayMode::Gray);
        let other = engine.create_surface(8, 8, DisplayMode::Gray).unwrap();
        let before = engine.screen_pixels().to_vec();

        // A header with only END is accepted and changes nothing.
        let ok = list_bytes(&[LIST_MAGIC, LIST_VERSION, 0, 0, op::END, 2]);
        assert_eq!(engine.run(&ok, DisplayMode::Gray, &ramp), status::OK);
        assert_eq!(engine.screen_pixels(), &before[..]);

        let cases: Vec<(Vec<u8>, u32)> = vec![
            (Vec::new(), status::BAD_BUFFER),
            (list_bytes(&[LIST_MAGIC, LIST_VERSION]), status::BAD_BUFFER),
            (vec![0u8; MAX_LIST_LEN + 4], status::BAD_BUFFER),
            (
                list_bytes(&[0, LIST_VERSION, 0, 0, op::END, 2]),
                status::BAD_HEADER,
            ),
            (
                list_bytes(&[LIST_MAGIC, LIST_VERSION + 1, 0, 0, op::END, 2]),
                status::BAD_HEADER,
            ),
            (
                list_bytes(&[LIST_MAGIC, LIST_VERSION, 0x00ff_0001, 0, op::END, 2]),
                status::BAD_SURFACE,
            ),
            (
                list_bytes(&[
                    LIST_MAGIC,
                    LIST_VERSION,
                    0,
                    MAX_CLIPS as u32 + 1,
                    op::END,
                    2,
                ]),
                status::BAD_HEADER,
            ),
            (
                list_bytes(&[LIST_MAGIC, LIST_VERSION, 0, 1]),
                status::BAD_HEADER,
            ),
            (
                list_bytes(&[LIST_MAGIC, LIST_VERSION, 0, 0]),
                status::BAD_OP,
            ),
            (
                list_bytes(&[LIST_MAGIC, LIST_VERSION, 0, 0, 99, 2]),
                status::BAD_OP,
            ),
            (
                list_bytes(&[LIST_MAGIC, LIST_VERSION, 0, 0, op::END, 3]),
                status::BAD_OP,
            ),
            (
                list_bytes(&[LIST_MAGIC, LIST_VERSION, 0, 0, op::END, 1]),
                status::BAD_OP,
            ),
            (
                list_bytes(&[LIST_MAGIC, LIST_VERSION, 0, 0, op::FILL, 6]),
                status::BAD_OP,
            ),
            (
                list_bytes(&[LIST_MAGIC, LIST_VERSION, 0, 0, op::INVERT, 7]),
                status::BAD_OP,
            ),
            (
                list_bytes(&[
                    LIST_MAGIC,
                    LIST_VERSION,
                    0,
                    0,
                    op::FILL,
                    7,
                    0,
                    0,
                    8,
                    8,
                    0x10,
                    op::END,
                    2,
                ]),
                status::BAD_DATA,
            ),
            (
                // A valid FILL followed by a bad op draws nothing.
                list_bytes(&[
                    LIST_MAGIC,
                    LIST_VERSION,
                    0,
                    0,
                    op::FILL,
                    7,
                    0,
                    0,
                    8,
                    8,
                    15,
                    op::FILL,
                    7,
                    0,
                    0,
                    8,
                    8,
                    0x8000_0000 | 0x0100_0000,
                    op::END,
                    2,
                ]),
                status::BAD_DATA,
            ),
            (
                // Bad mask scale.
                list_bytes(&[
                    LIST_MAGIC,
                    LIST_VERSION,
                    0,
                    0,
                    op::MASK_BLIT,
                    9,
                    0,
                    0,
                    8,
                    8,
                    0,
                    0,
                    0,
                    op::END,
                    2,
                ]),
                status::BAD_DATA,
            ),
            (
                // Mask data outside the buffer.
                list_bytes(&[
                    LIST_MAGIC,
                    LIST_VERSION,
                    0,
                    0,
                    op::MASK_BLIT,
                    9,
                    0,
                    0,
                    0xffff_ffff,
                    2,
                    0,
                    0,
                    1,
                    op::END,
                    2,
                ]),
                status::BAD_DATA,
            ),
            (
                // Text data offset not a multiple of 4.
                list_bytes(&[
                    LIST_MAGIC,
                    LIST_VERSION,
                    0,
                    0,
                    op::TEXT,
                    8,
                    0,
                    0,
                    0,
                    3,
                    1,
                    1,
                    op::END,
                    2,
                ]),
                status::BAD_DATA,
            ),
            (
                // Text length beyond the buffer.
                list_bytes(&[
                    LIST_MAGIC,
                    LIST_VERSION,
                    0,
                    0,
                    op::TEXT,
                    8,
                    0,
                    0,
                    0,
                    0,
                    0xffff_ffff,
                    1,
                    op::END,
                    2,
                ]),
                status::BAD_DATA,
            ),
            (
                // Image format out of range.
                list_bytes(&[
                    LIST_MAGIC,
                    LIST_VERSION,
                    0,
                    0,
                    op::IMAGE_BLIT,
                    9,
                    0,
                    0,
                    8,
                    8,
                    0,
                    99,
                    1,
                    op::END,
                    2,
                ]),
                status::BAD_DATA,
            ),
            (
                // Image size overflow.
                list_bytes(&[
                    LIST_MAGIC,
                    LIST_VERSION,
                    0,
                    0,
                    op::IMAGE_BLIT,
                    9,
                    0,
                    0,
                    0xffff_ffff,
                    0xffff_ffff,
                    0,
                    1,
                    1,
                    op::END,
                    2,
                ]),
                status::BAD_DATA,
            ),
            (
                // COPY source surface is not valid.
                list_bytes(&[
                    LIST_MAGIC,
                    LIST_VERSION,
                    0,
                    0,
                    op::COPY,
                    9,
                    0,
                    0,
                    8,
                    8,
                    0xffff_ffff,
                    0,
                    0,
                    op::END,
                    2,
                ]),
                status::BAD_SURFACE,
            ),
            (
                // COPY from another valid surface is allowed by the engine.
                list_bytes(&[
                    LIST_MAGIC,
                    LIST_VERSION,
                    0,
                    0,
                    op::COPY,
                    9,
                    0,
                    0,
                    8,
                    8,
                    other,
                    0,
                    0,
                    op::END,
                    2,
                ]),
                status::OK,
            ),
            (
                // Invalid UTF-8 text becomes replacement glyphs, not a fault.
                list_bytes(&[
                    LIST_MAGIC,
                    LIST_VERSION,
                    0,
                    0,
                    op::TEXT,
                    8,
                    0,
                    0,
                    0,
                    56,
                    2,
                    1,
                    op::END,
                    2,
                    0x0000_ffff,
                ]),
                status::OK,
            ),
        ];
        for (index, (bytes, expected)) in cases.iter().enumerate() {
            assert_eq!(
                engine.run(bytes, DisplayMode::Gray, &ramp),
                *expected,
                "case {index}"
            );
            if *expected != status::OK {
                assert_eq!(engine.screen_pixels(), &before[..], "case {index}");
            }
        }
    }

    #[test]
    fn resize_surface_keeps_pixels_and_extends_edges() {
        let mut engine = DrawEngine::new(8, 8, DisplayMode::Gray);
        let handle = engine.create_surface(2, 2, DisplayMode::Gray).unwrap();
        let index = engine.resolve(handle).unwrap();
        let pixels = &mut engine.slots[index].surface.as_mut().unwrap().pixels;
        // 2x2 gray surface, stride 1: row 0 is 1,2 and row 1 is 3,4.
        pixels[0] = 0x21;
        pixels[1] = 0x43;
        assert!(engine.resize_surface(handle, 4, 3, DisplayMode::Gray));
        let surface = engine.slots[index].surface.as_ref().unwrap();
        assert_eq!((surface.width, surface.height), (4, 3));
        assert_eq!(surface.pixels, vec![0x21, 0x22, 0x43, 0x44, 0x43, 0x44]);
    }
}
