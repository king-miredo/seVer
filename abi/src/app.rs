//! App launch ABI limits and names.
//!
//! The kernel looks for apps in the volume folder [`APP_FOLDER`]. Each app
//! is a folder with a manifest file [`MANIFEST_NAME`] and an entry file named
//! by the manifest.

/// Volume folder that holds app folders.
pub const APP_FOLDER: &[u8] = b"apps";
/// Manifest file name inside an app folder.
pub const MANIFEST_NAME: &[u8] = b"manifest";
/// Permissions answers file at the volume root.
pub const PERMISSIONS_FILE: &str = "permissions";
/// Largest permissions answers file accepted, in bytes.
pub const PERMISSIONS_MAX: usize = 4096;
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

/// Capability names and bits. The manifest `perm` key lists names separated
/// by commas with no spaces. An empty value means no capabilities.
pub mod perm {
    /// Read and write volume files, not the shared folder.
    pub const FILES: u32 = 1 << 0;
    /// Read and write the shared `host` folder and see `host/` in file dialogs.
    pub const SHARE: u32 = 1 << 1;
    /// Read and write the host clipboard, including text control copy and paste.
    pub const CLIPBOARD: u32 = 1 << 2;
    /// Host network bridge when it exists.
    pub const NETWORK: u32 = 1 << 3;
    /// Play sound when it exists.
    pub const SOUND: u32 = 1 << 4;
    /// Write under `apps/` outside the app's own `apps/<id>/files/` folder,
    /// and access `host/apps` together with `share`.
    pub const INSTALL: u32 = 1 << 5;
    /// Every capability bit.
    pub const ALL: u32 = FILES | SHARE | CLIPBOARD | NETWORK | SOUND | INSTALL;
    /// Number of capability names.
    pub const COUNT: usize = 6;
    /// Capability names in bit order.
    pub const NAMES: [&[u8]; COUNT] = [
        b"files",
        b"share",
        b"clipboard",
        b"network",
        b"sound",
        b"install",
    ];

    /// Parse a manifest `perm` value. Returns `None` for an unknown name,
    /// an empty item or a space. An empty value gives `0` (no capabilities).
    pub fn parse(bytes: &[u8]) -> Option<u32> {
        if bytes.is_empty() {
            return Some(0);
        }
        let mut bits = 0u32;
        for name in bytes.split(|&byte| byte == b',') {
            let mut found = None;
            for (index, &known) in NAMES.iter().enumerate() {
                if name == known {
                    found = Some(1 << index);
                    break;
                }
            }
            match found {
                Some(bit) => bits |= bit,
                None => return None,
            }
        }
        Some(bits)
    }

    /// True when every set bit is a known capability.
    pub fn valid(bits: u32) -> bool {
        bits & !ALL == 0
    }
}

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
        assert_eq!(PERMISSIONS_FILE, "permissions");
        assert_eq!(PERMISSIONS_MAX, 4096);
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

    #[test]
    fn perm_parse_reads_names_and_rejects_bad_input() {
        use super::perm;
        assert_eq!(perm::parse(b""), Some(0));
        assert_eq!(perm::parse(b"files"), Some(perm::FILES));
        assert_eq!(
            perm::parse(b"files,clipboard"),
            Some(perm::FILES | perm::CLIPBOARD)
        );
        assert_eq!(
            perm::parse(b"share,sound,network"),
            Some(perm::SHARE | perm::SOUND | perm::NETWORK)
        );
        assert_eq!(perm::parse(b"files,files"), Some(perm::FILES));
        assert_eq!(
            perm::parse(b"files,share,clipboard,network,sound,install"),
            Some(perm::ALL)
        );
        assert_eq!(perm::parse(b"install"), Some(perm::INSTALL));
        assert_eq!(perm::ALL, 0x3f);
        assert_eq!(perm::parse(b"bogus"), None);
        assert_eq!(perm::parse(b"files,bogus"), None);
        assert_eq!(perm::parse(b"files,"), None);
        assert_eq!(perm::parse(b",files"), None);
        assert_eq!(perm::parse(b"files, clipboard"), None);
        assert_eq!(perm::parse(b"Files"), None);
        assert!(perm::valid(perm::ALL));
        assert!(!perm::valid(1 << 31));
    }
}
