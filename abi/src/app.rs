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
    }
}
