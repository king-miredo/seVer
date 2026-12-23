//! Boot settings and display syscalls.
//!
//! The kernel reads the volume file `settings` at boot and sets the screen
//! mode and color ramp before apps start. Apps change the same state through
//! the display syscalls. A ramp preview is temporary: the timer interrupt
//! restores the saved ramp after `settings::PREVIEW_SECONDS` seconds.

use core::cell::UnsafeCell;

use sver_abi::settings::{self as abi_settings, SETTINGS_MAX};
use sver_abi::syscall::{ERR_BAD_BUFFER, ERR_BAD_COMMAND, is_error};
use sver_abi::{
    DISPLAY_MODE, DISPLAY_MODE_COLOR, DISPLAY_MODE_GRAY, DISPLAY_RAMP, DISPLAY_RAMP_ENTRIES,
    WALL_CLOCK_SECONDS_HI, WALL_CLOCK_SECONDS_LO,
};

use crate::{STATE, State, copy_user_bytes, read32, write32};

struct Buf(UnsafeCell<[u8; SETTINGS_MAX]>);

// SAFETY: the kernel has one core. Boot reads run before interrupts are
// enabled, and syscalls run with supervisor interrupts disabled.
unsafe impl Sync for Buf {}

static SETTINGS_BUF: Buf = Buf(UnsafeCell::new([0; SETTINGS_MAX]));

/// An active ramp preview waiting to be reverted.
#[derive(Clone, Copy)]
pub(crate) struct Preview {
    pub(crate) saved: [u32; DISPLAY_RAMP_ENTRIES],
    pub(crate) until: u64,
}

fn wall_seconds() -> u64 {
    u64::from(read32(WALL_CLOCK_SECONDS_LO)) | (u64::from(read32(WALL_CLOCK_SECONDS_HI)) << 32)
}

fn read_ramp() -> [u32; DISPLAY_RAMP_ENTRIES] {
    let mut ramp = [0u32; DISPLAY_RAMP_ENTRIES];
    for (index, entry) in ramp.iter_mut().enumerate() {
        *entry = read32(DISPLAY_RAMP + index as u32 * 4) & 0x00ff_ffff;
    }
    ramp
}

fn write_ramp(ramp: &[u32; DISPLAY_RAMP_ENTRIES]) {
    for (index, &rgb) in ramp.iter().enumerate() {
        write32(DISPLAY_RAMP + index as u32 * 4, rgb & 0x00ff_ffff);
    }
}

fn apply(settings: &abi_settings::Settings) {
    write32(DISPLAY_MODE, settings.mode);
    write_ramp(&settings.ramp());
}

/// Read `settings` from the volume and apply it. A missing or bad file leaves
/// the defaults in place: gray mode and the black-to-white ramp.
pub(crate) fn load_at_boot() {
    if !crate::files::available() {
        return;
    }
    let mut kind = 0u32;
    let mut size = 0u32;
    if crate::files::kernel_stat(abi_settings::SETTINGS_PATH, &mut kind, &mut size) != 0 {
        return;
    }
    if kind != sver_abi::file::kind::FILE || size as usize > SETTINGS_MAX {
        return;
    }
    let handle = crate::files::kernel_open(abi_settings::SETTINGS_PATH);
    if is_error(handle) {
        return;
    }
    let buf = unsafe { core::slice::from_raw_parts_mut(SETTINGS_BUF.0.get().cast::<u8>(), SETTINGS_MAX) };
    let mut total = 0usize;
    while total < size as usize {
        let count = crate::files::kernel_read(handle, &mut buf[total..size as usize]);
        if is_error(count) || count == 0 {
            let _ = crate::files::kernel_close(handle);
            return;
        }
        total += count as usize;
    }
    let _ = crate::files::kernel_close(handle);
    if let Some(settings) = abi_settings::parse(&buf[..total]) {
        apply(&settings);
    }
}

fn copy_ramp(root_pa: u32, ptr: u32) -> Option<[u32; DISPLAY_RAMP_ENTRIES]> {
    let mut bytes = [0u8; DISPLAY_RAMP_ENTRIES * 4];
    if !copy_user_bytes(root_pa, ptr, bytes.len() as u32, bytes.as_mut_ptr()) {
        return None;
    }
    let mut ramp = [0u32; DISPLAY_RAMP_ENTRIES];
    for (index, entry) in ramp.iter_mut().enumerate() {
        let offset = index * 4;
        *entry = u32::from_le_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ]) & 0x00ff_ffff;
    }
    Some(ramp)
}

/// `display_get_mode` syscall.
pub(crate) fn get_mode() -> u32 {
    read32(DISPLAY_MODE)
}

/// `display_set_mode` syscall.
pub(crate) fn set_mode(mode: u32) -> u32 {
    if mode != DISPLAY_MODE_GRAY && mode != DISPLAY_MODE_COLOR {
        return ERR_BAD_COMMAND;
    }
    write32(DISPLAY_MODE, mode);
    0
}

/// `display_set_ramp` syscall. This also cancels an active preview.
pub(crate) fn set_ramp(root_pa: u32, ptr: u32) -> u32 {
    let ramp = match copy_ramp(root_pa, ptr) {
        Some(ramp) => ramp,
        None => return ERR_BAD_BUFFER,
    };
    let state = unsafe { &mut *STATE.0.get() };
    state.preview = None;
    write_ramp(&ramp);
    0
}

/// `display_preview_ramp` syscall. The first preview saves the current ramp;
/// later previews keep that saved ramp and move the deadline.
pub(crate) fn preview_ramp(root_pa: u32, ptr: u32) -> u32 {
    let ramp = match copy_ramp(root_pa, ptr) {
        Some(ramp) => ramp,
        None => return ERR_BAD_BUFFER,
    };
    let state = unsafe { &mut *STATE.0.get() };
    let saved = match state.preview {
        Some(preview) => preview.saved,
        None => read_ramp(),
    };
    write_ramp(&ramp);
    state.preview = Some(Preview {
        saved,
        until: wall_seconds() + abi_settings::PREVIEW_SECONDS,
    });
    0
}

/// Revert a ramp preview whose time is up. Called on each timer interrupt.
pub(crate) fn check_preview(state: &mut State) {
    if let Some(preview) = state.preview {
        if wall_seconds() >= preview.until {
            write_ramp(&preview.saved);
            state.preview = None;
        }
    }
}

/// Revert an active preview at once, when its app exits.
pub(crate) fn cancel_preview(state: &mut State) {
    if let Some(preview) = state.preview.take() {
        write_ramp(&preview.saved);
    }
}
