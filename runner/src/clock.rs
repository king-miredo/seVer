//! Host wall clock and monotonic millisecond count for the VM clock device.

use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

static START: OnceLock<Instant> = OnceLock::new();

/// Monotonic host milliseconds since the first call (the runner start).
pub fn monotonic_millis() -> u64 {
    let start = START.get_or_init(Instant::now);
    start.elapsed().as_millis() as u64
}

/// Seconds since 1970 and the local UTC offset in minutes.
pub fn now() -> (u64, i32) {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    (seconds, local_offset_minutes(seconds))
}

#[cfg(unix)]
fn local_offset_minutes(seconds: u64) -> i32 {
    use std::mem::MaybeUninit;

    let time = seconds.min(libc::time_t::MAX as u64) as libc::time_t;
    let mut tm = MaybeUninit::<libc::tm>::zeroed();
    // SAFETY: `time` is a valid time value and `tm` points to enough aligned
    // memory for `struct tm`. `localtime_r` fills it and returns a null pointer
    // on failure, which is checked below.
    let result = unsafe { libc::localtime_r(&time, tm.as_mut_ptr()) };
    if result.is_null() {
        return 0;
    }
    // SAFETY: `localtime_r` returned a non-null pointer into `tm`, so all
    // fields are initialized.
    let tm = unsafe { tm.assume_init() };
    (tm.tm_gmtoff / 60).clamp(-1439, 1439) as i32
}

#[cfg(not(unix))]
fn local_offset_minutes(_seconds: u64) -> i32 {
    0
}
