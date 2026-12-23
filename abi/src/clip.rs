//! Clipboard text rules shared by apps, the kernel and the runner.
//!
//! The host clipboard is the only clipboard. Apps reach it with `clip_get`
//! and `clip_set`; the host UI uses the same clipboard for text controls.
//! Clipboard text is UTF-8 with no NUL byte and at most `TEXT_MAX` bytes.

/// Largest clipboard text length in bytes.
pub const TEXT_MAX: usize = 8192;
