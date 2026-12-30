//! Text info API: query names and limits for `INFO_TEXT`.
//!
//! An app asks for a fact by name and gets UTF-8 text back. The kernel
//! answers guest facts and forwards host facts to the runner. An unknown
//! name gives [`NO_INFO`].

/// Largest name length in bytes. Longer names count as unknown.
pub const NAME_MAX: usize = 31;
/// Largest reply text length in bytes.
pub const TEXT_MAX: usize = 255;
/// Text returned for an unknown name.
pub const NO_INFO: &[u8] = b"NO INFO";

/// Query names. Each is UTF-8 bytes without a NUL terminator.
pub mod name {
    /// Framebuffer width in pixels. Format: decimal.
    pub const SCREEN_WIDTH: &[u8] = b"screen.width";
    /// Framebuffer height in pixels. Format: decimal.
    pub const SCREEN_HEIGHT: &[u8] = b"screen.height";
    /// Host pixel scale in use. Format: decimal.
    pub const SCREEN_SCALE: &[u8] = b"screen.scale";
    /// Screen mode. Format: `gray` or `color`.
    pub const SCREEN_MODE: &[u8] = b"screen.mode";
    /// Monotonic host millisecond count. Format: decimal.
    pub const CLOCK_MILLIS: &[u8] = b"clock.millis";
    /// Configured RAM size in bytes. Format: decimal.
    pub const RAM_TOTAL: &[u8] = b"ram.total";
    /// Free user-page bytes in the kernel page allocator. Format: decimal.
    pub const RAM_FREE: &[u8] = b"ram.free";
    /// Live processes, 0 to the process slot count. Format: decimal.
    pub const PROCESS_COUNT: &[u8] = b"process.count";
    /// Process slot count (the most live processes). Format: decimal.
    pub const PROCESS_MAX: &[u8] = b"process.max";
    /// Host milliseconds the guest CPU was not idle since boot. Format:
    /// decimal.
    pub const CPU_BUSY_MS: &[u8] = b"cpu.busy_ms";
    /// Host screen width (the whole host display) in physical pixels, 0 when
    /// unknown. Answered by the runner. Format: decimal.
    pub const HOST_WIDTH: &[u8] = b"host.width";
    /// Host screen height (the whole host display) in physical pixels, 0 when
    /// unknown. Answered by the runner. Format: decimal.
    pub const HOST_HEIGHT: &[u8] = b"host.height";
    /// Host window fullscreen state: `1` when fullscreen and `0` when
    /// windowed. Answered by the runner. Format: decimal.
    pub const HOST_FULLSCREEN: &[u8] = b"host.fullscreen";
    /// seVer version string (the runner package version, for example
    /// `0.1.0`). Answered by the runner.
    pub const SVER_VERSION: &[u8] = b"sver.version";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_fit_the_limit_and_are_distinct() {
        let names: [&[u8]; 14] = [
            name::SCREEN_WIDTH,
            name::SCREEN_HEIGHT,
            name::SCREEN_SCALE,
            name::SCREEN_MODE,
            name::CLOCK_MILLIS,
            name::RAM_TOTAL,
            name::RAM_FREE,
            name::PROCESS_COUNT,
            name::PROCESS_MAX,
            name::CPU_BUSY_MS,
            name::HOST_WIDTH,
            name::HOST_HEIGHT,
            name::HOST_FULLSCREEN,
            name::SVER_VERSION,
        ];
        for (index, &entry) in names.iter().enumerate() {
            assert!(!entry.is_empty());
            assert!(entry.len() <= NAME_MAX);
            for &other in &names[index + 1..] {
                assert_ne!(entry, other);
            }
        }
        assert_eq!(NO_INFO, b"NO INFO");
        assert!(NO_INFO.len() <= TEXT_MAX);
        assert!(NO_INFO.len() <= NAME_MAX);
    }
}
