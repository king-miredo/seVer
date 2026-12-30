//! Settings file format, color ramp builder and display preview rules.
//!
//! The settings file is `settings` at the volume root. It is plain text with
//! `key=value` lines. Unknown keys are ignored. A bad known value fails the
//! whole file; the caller then uses the defaults.

use crate::{DISPLAY_MAX_SCALE, DISPLAY_MAX_SIDE, DISPLAY_MODE_COLOR, DISPLAY_MODE_GRAY};

/// Path of the settings file at the volume root.
pub const SETTINGS_PATH: &[u8] = b"settings";
/// Largest settings file accepted, in bytes.
pub const SETTINGS_MAX: usize = 512;
/// Seconds a ramp or theme preview stays on screen before it reverts.
pub const PREVIEW_SECONDS: u64 = 10;
/// Words in a theme descriptor.
pub const THEME_WORDS: usize = 16;
/// Largest theme id in the settings file, in bytes.
pub const THEME_NAME_MAX: usize = 63;
/// Smallest border width in the flat theme fallback.
pub const MIN_BORDER_W: u32 = 0;
/// Largest border width in the flat theme fallback.
pub const MAX_BORDER_W: u32 = 4;
/// Smallest title bar height in the flat theme fallback.
pub const MIN_TITLE_H: u32 = 16;
/// Largest title bar height in the flat theme fallback.
pub const MAX_TITLE_H: u32 = 48;
/// Smallest task bar height in the flat theme fallback.
pub const MIN_TASKBAR_H: u32 = 16;
/// Largest task bar height in the flat theme fallback.
pub const MAX_TASKBAR_H: u32 = 48;
/// Draw-list color word of a direct RGB color.
pub const RGB_FLAG: u32 = 0x8000_0000;

/// Default dark palette stop: black.
pub const DEFAULT_DARK: u32 = 0x000000;
/// Default light palette stop: white.
pub const DEFAULT_LIGHT: u32 = 0xffffff;
/// Default screen width in pixels.
pub const DEFAULT_WIDTH: u32 = 640;
/// Default screen height in pixels.
pub const DEFAULT_HEIGHT: u32 = 360;
/// Default host pixel scale.
pub const DEFAULT_SCALE: u32 = 1;
/// Smallest screen width saved in the settings file, in pixels.
pub const MIN_WIDTH: u32 = 640;
/// Smallest screen height saved in the settings file, in pixels.
pub const MIN_HEIGHT: u32 = 360;
/// Largest screen width saved in the settings file, in pixels.
pub const MAX_WIDTH: u32 = DISPLAY_MAX_SIDE;
/// Largest screen height saved in the settings file, in pixels.
pub const MAX_HEIGHT: u32 = DISPLAY_MAX_SIDE;
/// Smallest host pixel scale saved in the settings file.
pub const MIN_SCALE: u32 = 1;
/// Largest host pixel scale saved in the settings file.
pub const MAX_SCALE: u32 = DISPLAY_MAX_SCALE;

/// Flat theme fallback sizes and colors. Colors are draw-list color words:
/// a ramp level 0 to 15, or `RGB_FLAG | 0x00RRGGBB`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    /// Desktop color.
    pub desktop: u32,
    /// Border width in pixels, 0 to 4.
    pub border_w: u32,
    /// Title bar height in pixels, 16 to 48.
    pub title_h: u32,
    /// Task bar height in pixels, 16 to 48.
    pub taskbar_h: u32,
    /// Border color of the focused window.
    pub border_on: u32,
    /// Border color of an unfocused window.
    pub border_off: u32,
    /// Title bar color of the focused window.
    pub title_on: u32,
    /// Title bar color of an unfocused window.
    pub title_off: u32,
    /// Title text color.
    pub title_fg: u32,
    /// Task bar background color.
    pub taskbar_bg: u32,
    /// Task bar text color.
    pub taskbar_fg: u32,
    /// Control background color.
    pub control_bg: u32,
    /// Control text color.
    pub control_fg: u32,
}

/// True for a valid draw-list color word.
pub const fn valid_color_word(color: u32) -> bool {
    color <= 15 || (color & 0xff00_0000) == RGB_FLAG
}

impl Theme {
    /// The classic look: 2px border, 16px title bar and 16px task bar.
    pub const fn default() -> Self {
        Self {
            desktop: 2,
            border_w: 2,
            title_h: 16,
            taskbar_h: 16,
            border_on: 4,
            border_off: 8,
            title_on: 13,
            title_off: 7,
            title_fg: 0,
            taskbar_bg: 11,
            taskbar_fg: 0,
            control_bg: 15,
            control_fg: 0,
        }
    }

    /// Pack the theme into the 16-word descriptor. Words 13 to 15 are zero.
    pub const fn to_words(&self) -> [u32; THEME_WORDS] {
        [
            self.desktop,
            self.border_w,
            self.title_h,
            self.taskbar_h,
            self.border_on,
            self.border_off,
            self.title_on,
            self.title_off,
            self.title_fg,
            self.taskbar_bg,
            self.taskbar_fg,
            self.control_bg,
            self.control_fg,
            0,
            0,
            0,
        ]
    }

    /// Read a 16-word descriptor. Returns `None` for a bad size, color or
    /// reserved word.
    pub fn from_words(words: &[u32; THEME_WORDS]) -> Option<Self> {
        let theme = Self {
            desktop: words[0],
            border_w: words[1],
            title_h: words[2],
            taskbar_h: words[3],
            border_on: words[4],
            border_off: words[5],
            title_on: words[6],
            title_off: words[7],
            title_fg: words[8],
            taskbar_bg: words[9],
            taskbar_fg: words[10],
            control_bg: words[11],
            control_fg: words[12],
        };
        if !(MIN_BORDER_W..=MAX_BORDER_W).contains(&theme.border_w)
            || !(MIN_TITLE_H..=MAX_TITLE_H).contains(&theme.title_h)
            || !(MIN_TASKBAR_H..=MAX_TASKBAR_H).contains(&theme.taskbar_h)
            || words[13] != 0
            || words[14] != 0
            || words[15] != 0
        {
            return None;
        }
        let colors = [
            theme.desktop,
            theme.border_on,
            theme.border_off,
            theme.title_on,
            theme.title_off,
            theme.title_fg,
            theme.taskbar_bg,
            theme.taskbar_fg,
            theme.control_bg,
            theme.control_fg,
        ];
        if colors.iter().any(|&color| !valid_color_word(color)) {
            return None;
        }
        Some(theme)
    }
}

/// Parse a color value from the settings file: a ramp level 0 to 15 in
/// decimal, or six hex digits for a direct RGB color.
pub fn parse_color_value(bytes: &[u8]) -> Option<u32> {
    if bytes.len() == 6 {
        return parse_hex_color(bytes).map(|rgb| RGB_FLAG | rgb);
    }
    let level = parse_u32(bytes)?;
    if level <= 15 { Some(level) } else { None }
}

/// Format a draw-list color word for the settings file. Returns the length.
pub fn format_color_value(color: u32, out: &mut [u8; 10]) -> usize {
    if color <= 15 {
        format_u32(color, out)
    } else if color & 0xff00_0000 == RGB_FLAG {
        let mut hex = [0u8; 6];
        format_hex_color(color & 0x00ff_ffff, &mut hex);
        out[..6].copy_from_slice(&hex);
        6
    } else {
        0
    }
}

/// True for a theme id: 1 to 63 bytes of ASCII letters, digits, `-` or `_`.
pub fn valid_theme_name(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes.len() <= THEME_NAME_MAX
        && bytes
            .iter()
            .all(|&byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// Parsed settings: screen mode, palette stops, screen size, pixel scale and
/// the desktop and theme keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// `DISPLAY_MODE_GRAY` or `DISPLAY_MODE_COLOR`.
    pub mode: u32,
    /// Dark palette stop (`0x00RRGGBB`).
    pub dark: u32,
    /// Middle palette stop, or `None` for a two-color gradient.
    pub mid: Option<u32>,
    /// Light palette stop (`0x00RRGGBB`).
    pub light: u32,
    /// Screen width in pixels, `MIN_WIDTH` to `MAX_WIDTH`.
    pub width: u32,
    /// Screen height in pixels, `MIN_HEIGHT` to `MAX_HEIGHT`.
    pub height: u32,
    /// Host pixel scale, `MIN_SCALE` to `MAX_SCALE`.
    pub scale: u32,
    /// True to start the host window fullscreen at boot.
    pub fullscreen: bool,
    /// Flat theme fallback values.
    pub theme: Theme,
    /// Active theme folder id, or zeros when none is selected.
    pub theme_name: [u8; THEME_NAME_MAX],
    /// Byte length of `theme_name`.
    pub theme_name_len: usize,
    /// Global network switch from the `network` key. True allows the host
    /// network bridge; false denies every new connection.
    pub network: bool,
}

/// Default theme id: the stock `classic` theme.
const fn default_theme_name() -> ([u8; THEME_NAME_MAX], usize) {
    let mut name = [0u8; THEME_NAME_MAX];
    let bytes = b"classic";
    let mut index = 0;
    while index < bytes.len() {
        name[index] = bytes[index];
        index += 1;
    }
    (name, bytes.len())
}

impl Settings {
    /// Gray mode, a black-to-white two-color palette, 640x360 at scale 1 and
    /// the `classic` theme.
    pub const fn default() -> Self {
        let (theme_name, theme_name_len) = default_theme_name();
        Self {
            mode: DISPLAY_MODE_GRAY,
            dark: DEFAULT_DARK,
            mid: None,
            light: DEFAULT_LIGHT,
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            scale: DEFAULT_SCALE,
            fullscreen: false,
            theme: Theme::default(),
            theme_name,
            theme_name_len,
            network: true,
        }
    }

    /// Active theme id bytes, or an empty slice when none is selected.
    pub fn theme_name(&self) -> &[u8] {
        &self.theme_name[..self.theme_name_len]
    }

    /// Set the active theme id. Returns false for a bad name.
    pub fn set_theme_name(&mut self, name: &[u8]) -> bool {
        if name.is_empty() {
            self.theme_name = [0; THEME_NAME_MAX];
            self.theme_name_len = 0;
            return true;
        }
        if !valid_theme_name(name) {
            return false;
        }
        self.theme_name = [0; THEME_NAME_MAX];
        self.theme_name[..name.len()].copy_from_slice(name);
        self.theme_name_len = name.len();
        true
    }

    /// The 16-entry color ramp for this palette.
    pub fn ramp(&self) -> [u32; 16] {
        build_ramp(self.dark, self.mid, self.light)
    }
}

fn mix_channel(a: u32, b: u32, step: u32, span: u32) -> u32 {
    let a = a & 0xff;
    let b = b & 0xff;
    (a * (span - step) + b * step + span / 2) / span
}

fn mix(a: u32, b: u32, step: u32, span: u32) -> u32 {
    (mix_channel(a >> 16, b >> 16, step, span) << 16)
        | (mix_channel(a >> 8, b >> 8, step, span) << 8)
        | mix_channel(a, b, step, span)
}

/// Build the 16-entry ramp from 2 or 3 color stops.
///
/// Two stops: level `i` goes from `dark` to `light` at `i/15`. Three stops:
/// levels 0 to 7 go from `dark` to `mid`, and levels 8 to 15 go from `mid` to
/// `light`, sampled at `i/15` across the whole ramp.
pub fn build_ramp(dark: u32, mid: Option<u32>, light: u32) -> [u32; 16] {
    let mut ramp = [0u32; 16];
    for (index, entry) in ramp.iter_mut().enumerate() {
        let i = index as u32;
        *entry = match mid {
            None => mix(dark, light, i, 15),
            Some(m) => {
                if i <= 7 {
                    mix(dark, m, i * 2, 15)
                } else {
                    mix(m, light, i * 2 - 15, 15)
                }
            }
        };
    }
    ramp
}

fn trim(mut bytes: &[u8]) -> &[u8] {
    while let Some((&first, rest)) = bytes.split_first() {
        if first == b' ' || first == b'\t' || first == b'\r' {
            bytes = rest;
        } else {
            break;
        }
    }
    while let Some((&last, rest)) = bytes.split_last() {
        if last == b' ' || last == b'\t' || last == b'\r' {
            bytes = rest;
        } else {
            break;
        }
    }
    bytes
}

fn hex_digit(byte: u8) -> Option<u32> {
    match byte {
        b'0'..=b'9' => Some((byte - b'0') as u32),
        b'a'..=b'f' => Some((byte - b'a' + 10) as u32),
        b'A'..=b'F' => Some((byte - b'A' + 10) as u32),
        _ => None,
    }
}

/// Parse a 6-digit hex color (`rrggbb`) into `0x00RRGGBB`.
pub fn parse_hex_color(bytes: &[u8]) -> Option<u32> {
    if bytes.len() != 6 {
        return None;
    }
    let mut value = 0u32;
    for &byte in bytes {
        value = (value << 4) | hex_digit(byte)?;
    }
    Some(value)
}

/// Write a color as 6 lowercase hex digits into `out`.
pub fn format_hex_color(rgb: u32, out: &mut [u8; 6]) {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    for (index, slot) in out.iter_mut().enumerate() {
        let shift = (5 - index) * 4;
        *slot = DIGITS[((rgb >> shift) & 0xf) as usize];
    }
}

/// Parse a decimal number with no sign and no spaces. Leading zeros are fine.
pub fn parse_u32(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() {
        return None;
    }
    let mut value = 0u32;
    for &byte in bytes {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u32::from(byte - b'0'))?;
    }
    Some(value)
}

/// Write a decimal number into `out` with no sign. Returns the byte count.
pub fn format_u32(mut value: u32, out: &mut [u8; 10]) -> usize {
    let mut digits = [0u8; 10];
    let mut len = 0usize;
    loop {
        digits[len] = b'0' + (value % 10) as u8;
        len += 1;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    for index in 0..len {
        out[index] = digits[len - 1 - index];
    }
    len
}

/// Fit a requested screen size and scale to the host screen.
///
/// `host_width` and `host_height` are the usable host screen size in host
/// physical pixels; 0 means unknown and skips the fit. Returns `None` when the
/// screen size does not fit the host even at scale 1. Otherwise returns the
/// size and the largest scale up to `scale` that fits, at least 1.
pub fn fit_geometry(
    width: u32,
    height: u32,
    scale: u32,
    host_width: u32,
    host_height: u32,
) -> Option<(u32, u32, u32)> {
    if width == 0
        || height == 0
        || width > MAX_WIDTH
        || height > MAX_HEIGHT
        || scale == 0
        || scale > MAX_SCALE
    {
        return None;
    }
    if host_width == 0 || host_height == 0 {
        return Some((width, height, scale));
    }
    if width > host_width || height > host_height {
        return None;
    }
    let fit = (host_width / width).min(host_height / height);
    let scale = scale.min(fit).clamp(MIN_SCALE, MAX_SCALE);
    Some((width, height, scale))
}

/// Parse the settings file. Returns `None` for a bad known value.
pub fn parse(bytes: &[u8]) -> Option<Settings> {
    let mut settings = Settings::default();
    for raw_line in bytes.split(|&byte| byte == b'\n') {
        let line = trim(raw_line);
        if line.is_empty() || line[0] == b'#' {
            continue;
        }
        let eq = line.iter().position(|&byte| byte == b'=')?;
        let key = trim(&line[..eq]);
        let value = trim(&line[eq + 1..]);
        if key == b"mode" {
            settings.mode = if value == b"gray" {
                DISPLAY_MODE_GRAY
            } else if value == b"color" {
                DISPLAY_MODE_COLOR
            } else {
                return None;
            };
        } else if key == b"width" || key == b"height" || key == b"scale" {
            let value = parse_u32(value)?;
            if key == b"width" {
                if !(MIN_WIDTH..=MAX_WIDTH).contains(&value) {
                    return None;
                }
                settings.width = value;
            } else if key == b"height" {
                if !(MIN_HEIGHT..=MAX_HEIGHT).contains(&value) {
                    return None;
                }
                settings.height = value;
            } else {
                if !(MIN_SCALE..=MAX_SCALE).contains(&value) {
                    return None;
                }
                settings.scale = value;
            }
        } else if key == b"fullscreen" {
            settings.fullscreen = if value == b"on" {
                true
            } else if value == b"off" {
                false
            } else {
                return None;
            };
        } else if key == b"ramp" {
            let mut parts = value.split(|&byte| byte == b',');
            let dark = parse_hex_color(parts.next()?)?;
            let second = parts.next()?;
            match parts.next() {
                None => {
                    settings.dark = dark;
                    settings.mid = None;
                    settings.light = parse_hex_color(second)?;
                }
                Some(third) => {
                    if parts.next().is_some() {
                        return None;
                    }
                    settings.dark = dark;
                    settings.mid = Some(parse_hex_color(second)?);
                    settings.light = parse_hex_color(third)?;
                }
            }
        } else if key == b"theme" {
            if !settings.set_theme_name(value) {
                return None;
            }
        } else if key == b"desktop" {
            settings.theme.desktop = parse_color_value(value)?;
        } else if key == b"border_w" {
            let parsed = parse_u32(value)?;
            if !(MIN_BORDER_W..=MAX_BORDER_W).contains(&parsed) {
                return None;
            }
            settings.theme.border_w = parsed;
        } else if key == b"title_h" {
            let parsed = parse_u32(value)?;
            if !(MIN_TITLE_H..=MAX_TITLE_H).contains(&parsed) {
                return None;
            }
            settings.theme.title_h = parsed;
        } else if key == b"taskbar_h" {
            let parsed = parse_u32(value)?;
            if !(MIN_TASKBAR_H..=MAX_TASKBAR_H).contains(&parsed) {
                return None;
            }
            settings.theme.taskbar_h = parsed;
        } else if key == b"border_on" {
            settings.theme.border_on = parse_color_value(value)?;
        } else if key == b"border_off" {
            settings.theme.border_off = parse_color_value(value)?;
        } else if key == b"title_on" {
            settings.theme.title_on = parse_color_value(value)?;
        } else if key == b"title_off" {
            settings.theme.title_off = parse_color_value(value)?;
        } else if key == b"title_fg" {
            settings.theme.title_fg = parse_color_value(value)?;
        } else if key == b"taskbar_bg" {
            settings.theme.taskbar_bg = parse_color_value(value)?;
        } else if key == b"taskbar_fg" {
            settings.theme.taskbar_fg = parse_color_value(value)?;
        } else if key == b"control_bg" {
            settings.theme.control_bg = parse_color_value(value)?;
        } else if key == b"control_fg" {
            settings.theme.control_fg = parse_color_value(value)?;
        } else if key == b"network" {
            settings.network = if value == b"on" {
                true
            } else if value == b"off" {
                false
            } else {
                return None;
            };
        }
    }
    Some(settings)
}

/// True when the settings file allows the network bridge. A missing or bad
/// file gives the defaults, which allow the network.
pub fn network_enabled(bytes: &[u8]) -> bool {
    parse(bytes)
        .map(|settings| settings.network)
        .unwrap_or(true)
}

fn push(out: &mut [u8], len: &mut usize, bytes: &[u8]) -> bool {
    if *len + bytes.len() > out.len() {
        return false;
    }
    out[*len..*len + bytes.len()].copy_from_slice(bytes);
    *len += bytes.len();
    true
}

fn push_color(out: &mut [u8], len: &mut usize, rgb: u32) -> bool {
    let mut hex = [0u8; 6];
    format_hex_color(rgb, &mut hex);
    push(out, len, &hex)
}

/// Format settings as file text. Returns the byte count, or 0 if `out` is too
/// small (`SETTINGS_MAX` always fits).
pub fn format(settings: &Settings, out: &mut [u8]) -> usize {
    let mut len = 0usize;
    let ok = push(
        out,
        &mut len,
        if settings.mode == DISPLAY_MODE_COLOR {
            b"mode=color\nramp="
        } else {
            b"mode=gray\nramp="
        },
    ) && push_color(out, &mut len, settings.dark)
        && match settings.mid {
            Some(mid) => push(out, &mut len, b",") && push_color(out, &mut len, mid),
            None => true,
        }
        && push(out, &mut len, b",")
        && push_color(out, &mut len, settings.light)
        && push_decimal(out, &mut len, b"\nwidth=", settings.width)
        && push_decimal(out, &mut len, b"\nheight=", settings.height)
        && push_decimal(out, &mut len, b"\nscale=", settings.scale)
        && push(
            out,
            &mut len,
            if settings.fullscreen {
                b"\nfullscreen=on"
            } else {
                b"\nfullscreen=off"
            },
        )
        && push(
            out,
            &mut len,
            if settings.network {
                b"\nnetwork=on"
            } else {
                b"\nnetwork=off"
            },
        )
        && push(out, &mut len, b"\ntheme=")
        && push(out, &mut len, settings.theme_name())
        && push_color_value(out, &mut len, b"\ndesktop=", settings.theme.desktop)
        && push_decimal(out, &mut len, b"\nborder_w=", settings.theme.border_w)
        && push_decimal(out, &mut len, b"\ntitle_h=", settings.theme.title_h)
        && push_decimal(out, &mut len, b"\ntaskbar_h=", settings.theme.taskbar_h)
        && push_color_value(out, &mut len, b"\nborder_on=", settings.theme.border_on)
        && push_color_value(out, &mut len, b"\nborder_off=", settings.theme.border_off)
        && push_color_value(out, &mut len, b"\ntitle_on=", settings.theme.title_on)
        && push_color_value(out, &mut len, b"\ntitle_off=", settings.theme.title_off)
        && push_color_value(out, &mut len, b"\ntitle_fg=", settings.theme.title_fg)
        && push_color_value(out, &mut len, b"\ntaskbar_bg=", settings.theme.taskbar_bg)
        && push_color_value(out, &mut len, b"\ntaskbar_fg=", settings.theme.taskbar_fg)
        && push_color_value(out, &mut len, b"\ncontrol_bg=", settings.theme.control_bg)
        && push_color_value(out, &mut len, b"\ncontrol_fg=", settings.theme.control_fg)
        && push(out, &mut len, b"\n");
    if ok { len } else { 0 }
}

fn push_decimal(out: &mut [u8], len: &mut usize, prefix: &[u8], value: u32) -> bool {
    let mut digits = [0u8; 10];
    let count = format_u32(value, &mut digits);
    push(out, len, prefix) && push(out, len, &digits[..count])
}

fn push_color_value(out: &mut [u8], len: &mut usize, prefix: &[u8], color: u32) -> bool {
    let mut text = [0u8; 10];
    let count = format_color_value(color, &mut text);
    count > 0 && push(out, len, prefix) && push(out, len, &text[..count])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_settings_are_gray_black_to_white() {
        let settings = Settings::default();
        assert_eq!(settings.mode, DISPLAY_MODE_GRAY);
        assert_eq!(settings.mid, None);
        assert_eq!(settings.theme_name(), b"classic");
        let ramp = settings.ramp();
        assert_eq!(ramp[0], 0x000000);
        assert_eq!(ramp[7], 0x777777);
        assert_eq!(ramp[15], 0xffffff);
    }

    #[test]
    fn two_stop_ramp_interpolates_linearly() {
        let ramp = build_ramp(0x000000, None, 0xffffff);
        for (index, &entry) in ramp.iter().enumerate() {
            let gray = index as u32 * 17;
            assert_eq!(entry, gray | (gray << 8) | (gray << 16), "at {index}");
        }
        let ramp = build_ramp(0x000000, None, 0x0000ff);
        assert_eq!(ramp[0], 0x000000);
        assert_eq!(ramp[15], 0x0000ff);
    }

    #[test]
    fn three_stop_ramp_passes_near_the_middle_stop() {
        let ramp = build_ramp(0x000000, Some(0xff0000), 0xffffff);
        assert_eq!(ramp[0], 0x000000);
        assert_eq!(ramp[7], 0xee0000);
        assert_eq!(ramp[8], 0xff1111);
        assert_eq!(ramp[15], 0xffffff);
    }

    #[test]
    fn parse_and_format_round_trip() {
        let settings = Settings {
            mode: DISPLAY_MODE_COLOR,
            dark: 0x102030,
            mid: Some(0xabcdef),
            light: 0xfedcba,
            width: 960,
            height: 600,
            scale: 2,
            ..Settings::default()
        };
        let theme_text = b"theme=classic\ndesktop=2\nborder_w=2\ntitle_h=16\ntaskbar_h=16\nborder_on=4\nborder_off=8\ntitle_on=13\ntitle_off=7\ntitle_fg=0\ntaskbar_bg=11\ntaskbar_fg=0\ncontrol_bg=15\ncontrol_fg=0\n";
        let mut text = [0u8; SETTINGS_MAX];
        let len = format(&settings, &mut text);
        let mut expected =
            b"mode=color\nramp=102030,abcdef,fedcba\nwidth=960\nheight=600\nscale=2\nfullscreen=off\nnetwork=on\n"
                .to_vec();
        expected.extend_from_slice(theme_text);
        assert_eq!(&text[..len], &expected[..]);
        assert_eq!(parse(&text[..len]), Some(settings));

        let two = Settings {
            mid: None,
            ..settings
        };
        let len = format(&two, &mut text);
        let mut expected =
            b"mode=color\nramp=102030,fedcba\nwidth=960\nheight=600\nscale=2\nfullscreen=off\nnetwork=on\n"
                .to_vec();
        expected.extend_from_slice(theme_text);
        assert_eq!(&text[..len], &expected[..]);
        assert_eq!(parse(&text[..len]), Some(two));
    }

    #[test]
    fn parse_ignores_unknown_keys_and_rejects_bad_values() {
        let settings = parse(b"# comment\nmode=color\nscale=2\nramp=112233,445566\n").unwrap();
        assert_eq!(settings.mode, DISPLAY_MODE_COLOR);
        assert_eq!(settings.dark, 0x112233);
        assert_eq!(settings.mid, None);
        assert_eq!(settings.light, 0x445566);
        assert_eq!((settings.width, settings.height), (640, 360));
        assert_eq!(settings.scale, 2);

        let sized = parse(b"width=960\nheight=600\nscale=1\nbogus=ignored\n").unwrap();
        assert_eq!((sized.width, sized.height, sized.scale), (960, 600, 1));

        assert_eq!(parse(b"mode=sepia\n"), None);
        assert_eq!(parse(b"ramp=112233\n"), None);
        assert_eq!(parse(b"ramp=11223g,445566\n"), None);
        assert_eq!(parse(b"ramp=112233,445566,778899,000000\n"), None);
        assert_eq!(parse(b"no equals sign\n"), None);
        assert_eq!(parse(b"width=639\n"), None);
        assert_eq!(parse(b"width=8193\n"), None);
        assert_eq!(parse(b"height=359\n"), None);
        assert_eq!(parse(b"width=wide\n"), None);
        assert_eq!(parse(b"width=-640\n"), None);
        assert_eq!(parse(b"scale=0\n"), None);
        assert_eq!(parse(b"scale=9\n"), None);
        assert_eq!(parse(b""), Some(Settings::default()));
    }

    #[test]
    fn decimal_numbers_round_trip() {
        let mut out = [0u8; 10];
        for value in [0, 7, 42, 640, 8192, 4_294_967_295] {
            let len = format_u32(value, &mut out);
            assert_eq!(parse_u32(&out[..len]), Some(value));
        }
        assert_eq!(parse_u32(b""), None);
        assert_eq!(parse_u32(b"12a"), None);
        assert_eq!(parse_u32(b" 12"), None);
        assert_eq!(parse_u32(b"99999999999"), None);
    }

    #[test]
    fn fit_geometry_uses_the_same_rule_as_the_host() {
        // 960x600 at scale 2 fits a 1920x1200 screen.
        assert_eq!(fit_geometry(960, 600, 2, 1920, 1200), Some((960, 600, 2)));
        // On 1280x1024 the scale drops to 1.
        assert_eq!(fit_geometry(960, 600, 2, 1280, 1024), Some((960, 600, 1)));
        // 960x600 does not fit 800x600 at scale 1.
        assert_eq!(fit_geometry(960, 600, 2, 800, 600), None);
        // Height can be the limit.
        assert_eq!(fit_geometry(640, 360, 4, 1920, 1000), Some((640, 360, 2)));
        // Unknown host size skips the fit.
        assert_eq!(fit_geometry(960, 600, 2, 0, 0), Some((960, 600, 2)));
        // Bad values are rejected.
        assert_eq!(fit_geometry(0, 360, 1, 1920, 1200), None);
        assert_eq!(fit_geometry(640, 360, 0, 1920, 1200), None);
        assert_eq!(fit_geometry(640, 360, 9, 1920, 1200), None);
        assert_eq!(fit_geometry(8193, 360, 1, 0, 0), None);
    }

    #[test]
    fn theme_keys_parse_and_validate() {
        let settings = parse(
            b"theme=classic\ndesktop=ff0000\nborder_w=4\ntitle_h=48\ntaskbar_h=16\nborder_on=0000ff\nborder_off=15\ntitle_fg=0\n",
        )
        .unwrap();
        assert_eq!(settings.theme_name(), b"classic");
        assert_eq!(settings.theme.desktop, RGB_FLAG | 0xff0000);
        assert_eq!(settings.theme.border_w, 4);
        assert_eq!(settings.theme.title_h, 48);
        assert_eq!(settings.theme.taskbar_h, 16);
        assert_eq!(settings.theme.border_on, RGB_FLAG | 0x0000ff);
        assert_eq!(settings.theme.border_off, 15);
        assert_eq!(settings.theme.border_on & 0xff00_0000, RGB_FLAG);
        assert_eq!(settings.theme.border_on & 0x00ff_ffff, 0x0000ff);
        // A missing theme key keeps the default classic theme; an empty value
        // means no theme.
        assert_eq!(parse(b"desktop=2\n").unwrap().theme_name(), b"classic");
        let empty = parse(b"theme=\n").unwrap();
        assert!(empty.theme_name().is_empty());
        let mut text = [0u8; SETTINGS_MAX];
        let len = format(&empty, &mut text);
        assert!(text[..len].windows(7).any(|window| window == b"theme=\n"));
        assert_eq!(parse(&text[..len]), Some(empty));
        assert_eq!(parse(b"theme=bad/name\n"), None);
        assert_eq!(parse(b"border_w=5\n"), None);
        assert_eq!(parse(b"title_h=15\n"), None);
        assert_eq!(parse(b"taskbar_h=49\n"), None);
        assert_eq!(parse(b"desktop=16\n"), None);
        assert_eq!(parse(b"desktop=12345\n"), None);
        assert!(valid_color_word(15));
        assert!(!valid_color_word(16));
        assert!(valid_color_word(RGB_FLAG | 0x123456));
        assert!(!valid_color_word(0x0100_0000));
        let mut text = [0u8; SETTINGS_MAX];
        let len = format(&settings, &mut text);
        assert_eq!(parse(&text[..len]), Some(settings));
        let mut words = Theme::default().to_words();
        words[1] = 5;
        assert_eq!(Theme::from_words(&words), None);
        let mut words = Theme::default().to_words();
        words[13] = 1;
        assert_eq!(Theme::from_words(&words), None);
        assert_eq!(
            Theme::from_words(&Theme::default().to_words()),
            Some(Theme::default())
        );
    }

    #[test]
    fn fullscreen_key_defaults_off_and_round_trips() {
        assert!(!Settings::default().fullscreen);
        assert!(!parse(b"").unwrap().fullscreen);
        assert!(!parse(b"fullscreen=off\n").unwrap().fullscreen);
        let on = parse(b"fullscreen=on\n").unwrap();
        assert!(on.fullscreen);
        assert_eq!(parse(b"fullscreen=yes\n"), None);
        let mut text = [0u8; SETTINGS_MAX];
        let len = format(&on, &mut text);
        assert!(
            text[..len]
                .windows(14)
                .any(|window| window == b"\nfullscreen=on")
        );
        assert_eq!(parse(&text[..len]), Some(on));
    }

    #[test]
    fn network_switch_defaults_on_and_parses_off() {
        let settings = Settings::default();
        assert!(settings.network);
        assert!(network_enabled(b""));
        assert!(network_enabled(b"mode=color\n"));
        assert!(network_enabled(b"network=on\n"));
        assert!(!network_enabled(b"network=off\n"));
        assert!(network_enabled(b"network=maybe\n"));
        let off = parse(b"network=off\n").unwrap();
        assert!(!off.network);
        let on = parse(b"network=on\n").unwrap();
        assert!(on.network);
        let mut text = [0u8; SETTINGS_MAX];
        let len = format(&off, &mut text);
        assert!(
            text[..len]
                .windows(13)
                .any(|window| window == b"\nnetwork=off\n")
        );
        assert_eq!(parse(&text[..len]), Some(off));
    }

    #[test]
    fn hex_colors_round_trip() {
        assert_eq!(parse_hex_color(b"00ffAa"), Some(0x00ffaa));
        assert_eq!(parse_hex_color(b"00ffa"), None);
        let mut hex = [0u8; 6];
        format_hex_color(0x00ffaa, &mut hex);
        assert_eq!(&hex, b"00ffaa");
    }
}
