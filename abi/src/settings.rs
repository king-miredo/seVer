//! Settings file format, color ramp builder and display preview rules.
//!
//! The settings file is `settings` at the volume root. It is plain text with
//! `key=value` lines. Unknown keys are ignored. A bad known value fails the
//! whole file; the caller then uses the defaults.

use crate::{DISPLAY_MODE_COLOR, DISPLAY_MODE_GRAY};

/// Path of the settings file at the volume root.
pub const SETTINGS_PATH: &[u8] = b"settings";
/// Largest settings file accepted, in bytes.
pub const SETTINGS_MAX: usize = 256;
/// Seconds a ramp preview stays on screen before the kernel reverts it.
pub const PREVIEW_SECONDS: u64 = 10;
/// Default dark palette stop: black.
pub const DEFAULT_DARK: u32 = 0x000000;
/// Default light palette stop: white.
pub const DEFAULT_LIGHT: u32 = 0xffffff;

/// Parsed settings: screen mode and palette stops.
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
}

impl Settings {
    /// Gray mode and a black-to-white two-color palette.
    pub const fn default() -> Self {
        Self {
            mode: DISPLAY_MODE_GRAY,
            dark: DEFAULT_DARK,
            mid: None,
            light: DEFAULT_LIGHT,
        }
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
        }
    }
    Some(settings)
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
        && push(out, &mut len, b"\n");
    if ok { len } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_settings_are_gray_black_to_white() {
        let settings = Settings::default();
        assert_eq!(settings.mode, DISPLAY_MODE_GRAY);
        assert_eq!(settings.mid, None);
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
        };
        let mut text = [0u8; SETTINGS_MAX];
        let len = format(&settings, &mut text);
        assert_eq!(&text[..len], b"mode=color\nramp=102030,abcdef,fedcba\n");
        assert_eq!(parse(&text[..len]), Some(settings));

        let two = Settings {
            mid: None,
            ..settings
        };
        let len = format(&two, &mut text);
        assert_eq!(&text[..len], b"mode=color\nramp=102030,fedcba\n");
        assert_eq!(parse(&text[..len]), Some(two));
    }

    #[test]
    fn parse_ignores_unknown_keys_and_rejects_bad_values() {
        let settings = parse(b"# comment\nmode=color\nscale=2\nramp=112233,445566\n").unwrap();
        assert_eq!(settings.mode, DISPLAY_MODE_COLOR);
        assert_eq!(settings.dark, 0x112233);
        assert_eq!(settings.mid, None);
        assert_eq!(settings.light, 0x445566);

        assert_eq!(parse(b"mode=sepia\n"), None);
        assert_eq!(parse(b"ramp=112233\n"), None);
        assert_eq!(parse(b"ramp=11223g,445566\n"), None);
        assert_eq!(parse(b"ramp=112233,445566,778899,000000\n"), None);
        assert_eq!(parse(b"no equals sign\n"), None);
        assert_eq!(parse(b""), Some(Settings::default()));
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
