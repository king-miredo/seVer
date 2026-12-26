//! App launch ABI limits and names.
//!
//! The kernel looks for apps in the volume folder [`APP_FOLDER`]. Each app
//! is a folder with a manifest file [`MANIFEST_NAME`] and an entry file named
//! by the manifest.

/// Volume folder that holds app folders.
pub const APP_FOLDER: &[u8] = b"apps";
/// Manifest file name inside an app folder.
pub const MANIFEST_NAME: &[u8] = b"manifest";
/// Boot file name at the volume root. Lines list app ids to start at boot.
pub const BOOT_FILE: &[u8] = b"boot";
/// Largest boot file accepted, in bytes.
pub const BOOT_MAX: usize = 512;
/// Largest app id (folder name) in bytes.
pub const APP_ID_MAX: usize = 64;
/// Largest launch argument (file path) in bytes.
pub const APP_ARG_MAX: usize = 255;
/// Largest manifest file in bytes.
pub const MANIFEST_MAX: usize = 512;
/// Largest display name in a manifest, in bytes.
pub const APP_NAME_MAX: usize = 31;
/// Largest manifest `category` value in bytes.
pub const CATEGORY_MAX: usize = 31;
/// Size of one app icon file: 8-byte header and 128 pixel bytes.
pub const ICON_BYTES: usize = 136;
/// Header of an app icon: magic `SVI1`, version 1, flags 0, 16x16 pixels.
pub const ICON_HEADER: [u8; 8] = *b"SVI1\x01\x00\x10\x10";

/// True when `bytes` is a valid 16x16 4-bit app icon file. Each pixel byte
/// holds two pixels: the high nibble is the left pixel, and values 0 to 15
/// are gray ramp levels.
pub fn valid_icon(bytes: &[u8]) -> bool {
    bytes.len() == ICON_BYTES && bytes[..8] == ICON_HEADER
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_limits_fit_the_file_path_limit() {
        assert_eq!(APP_FOLDER, b"apps");
        assert_eq!(MANIFEST_NAME, b"manifest");
        assert_eq!(BOOT_FILE, b"boot");
        assert_eq!(BOOT_MAX, 512);
        assert_eq!(APP_ID_MAX, 64);
        assert_eq!(APP_ARG_MAX, 255);
        assert_eq!(MANIFEST_MAX, 512);
        assert_eq!(APP_NAME_MAX, 31);
        assert_eq!(CATEGORY_MAX, 31);
        assert_eq!(ICON_BYTES, 136);
    }

    #[test]
    fn icon_check_needs_the_header_and_full_length() {
        let mut icon = [0u8; ICON_BYTES];
        icon[..8].copy_from_slice(&ICON_HEADER);
        assert!(valid_icon(&icon));
        assert!(!valid_icon(&icon[..135]));
        assert!(!valid_icon(&[0u8; ICON_BYTES]));
        icon[8] = 0xff;
        assert!(valid_icon(&icon));
    }
}
