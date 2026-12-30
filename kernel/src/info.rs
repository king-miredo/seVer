//! Text info API: one query call, a name in and text out.
//!
//! The kernel answers guest facts from its own state and the display
//! registers. Host facts go to the runner through the UI request ring
//! (`window::host_info_text`). An unknown name gives `NO INFO`.

use sver_abi::DISPLAY_MODE_COLOR;
use sver_abi::info::{self, name};
use sver_abi::syscall::{ERR_BAD_BUFFER, ERR_TOO_SMALL, is_error};

use crate::{copy_bytes_to_user, copy_user_bytes, mem, settings, window};

/// `info_text` syscall. Copies the name into kernel memory, answers it, and
/// writes the text to the user buffer. Returns the byte count or an error.
pub(crate) fn info_text(
    root_pa: u32,
    name_ptr: u32,
    name_len: u32,
    out_ptr: u32,
    out_len: u32,
    process_count: u32,
) -> u32 {
    let mut name_buf = [0u8; info::NAME_MAX];
    let query: &[u8] = if (name_len as usize) <= info::NAME_MAX {
        if name_len > 0
            && !copy_user_bytes(root_pa, name_ptr, name_len, name_buf.as_mut_ptr())
        {
            return ERR_BAD_BUFFER;
        }
        &name_buf[..name_len as usize]
    } else {
        // Names longer than the limit count as unknown.
        &[]
    };

    let mut text = [0u8; info::TEXT_MAX];
    let length = match query {
        name::SCREEN_WIDTH => format_u32(settings::get_size() & 0xffff, &mut text),
        name::SCREEN_HEIGHT => format_u32(settings::get_size() >> 16, &mut text),
        name::SCREEN_SCALE => format_u32(settings::get_scale(), &mut text),
        name::SCREEN_MODE => {
            let mode: &[u8] = if settings::get_mode() == DISPLAY_MODE_COLOR {
                b"color"
            } else {
                b"gray"
            };
            text[..mode.len()].copy_from_slice(mode);
            mode.len()
        }
        name::CLOCK_MILLIS => format_u64(settings::now_millis(), &mut text),
        name::RAM_TOTAL => format_u32(mem::ram_size() as u32, &mut text),
        name::RAM_FREE => format_u32(mem::free_bytes() as u32, &mut text),
        name::PROCESS_COUNT => format_u32(process_count, &mut text),
        name::PROCESS_MAX => format_u32(crate::MAX_PROCS as u32, &mut text),
        name::CPU_BUSY_MS => format_u64(crate::cpu::busy_ms(), &mut text),
        name::HOST_WIDTH | name::HOST_HEIGHT | name::HOST_FULLSCREEN | name::SVER_VERSION => {
            let mut host_text = [0u8; info::TEXT_MAX];
            let host_len = window::host_info_text(query, &mut host_text);
            if is_error(host_len) {
                return host_len;
            }
            let host_len = host_len as usize;
            return copy_out(root_pa, &host_text[..host_len], out_ptr, out_len);
        }
        _ => return copy_out(root_pa, info::NO_INFO, out_ptr, out_len),
    };
    copy_out(root_pa, &text[..length], out_ptr, out_len)
}

/// Check the user buffer length, then copy the text into it.
fn copy_out(root_pa: u32, text: &[u8], out_ptr: u32, out_len: u32) -> u32 {
    if text.len() > out_len as usize {
        return ERR_TOO_SMALL;
    }
    if !text.is_empty()
        && !copy_bytes_to_user(root_pa, text.as_ptr(), out_ptr, text.len() as u32)
    {
        return ERR_BAD_BUFFER;
    }
    text.len() as u32
}

/// Write a decimal number to `out` and return the byte count.
fn format_u64(mut value: u64, out: &mut [u8]) -> usize {
    let mut digits = [0u8; 20];
    let mut count = 0usize;
    loop {
        digits[count] = b'0' + (value % 10) as u8;
        count += 1;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    for (index, byte) in out.iter_mut().take(count).enumerate() {
        *byte = digits[count - 1 - index];
    }
    count
}

fn format_u32(value: u32, out: &mut [u8]) -> usize {
    format_u64(u64::from(value), out)
}
