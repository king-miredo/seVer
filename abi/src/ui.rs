//! UI service channel between the guest kernel and the host UI service.
//!
//! The channel has two fixed-size rings in guest kernel RAM: a request ring
//! (guest to host) and an event ring (host to guest). The kernel writes the
//! physical address of each ring to a 32-bit device register at boot. The host
//! reads and writes the rings directly from guest RAM between VM chunks.
//!
//! Each ring starts with a 4-word header, then fixed-size slots:
//!
//! - Header: `[write, read, reply token, reply value]`. The producer owns
//!   `write` and the consumer owns `read`. Both count total slots written or
//!   read and wrap as `u32`; the ring is full when `write - read` equals the
//!   slot count. The host writes the reply value and then the reply token for
//!   a synchronous request.
//! - Request slot: 8 header words, then data bytes. Header words:
//!   `[opcode, owner, handle, arg0, arg1, arg2, arg3, 0]`.
//! - Event slot: `[handle, event type, word 1, word 2, word 3, 0, 0, 0]`,
//!   where the event type and words match a `WINDOW_EVENT_*` record.

/// UI channel registers start here. All are 32-bit words.
pub const UI_BASE: u32 = 0x1000_0700;
/// Read/write: guest physical address of the request ring (supervisor only).
pub const UI_REQUEST_RING: u32 = UI_BASE;
/// Read/write: guest physical address of the event ring (supervisor only).
pub const UI_EVENT_RING: u32 = UI_BASE + 4;
/// Write-only: write 1 to wake the host UI service. A read returns 0.
pub const UI_DOORBELL: u32 = UI_BASE + 8;
/// End of the UI channel register block.
pub const UI_REGS_END: u32 = UI_BASE + 12;

/// Words in a ring header.
pub const RING_HEADER_WORDS: usize = 4;
/// Ring header index of the producer's write count.
pub const RING_WRITE: usize = 0;
/// Ring header index of the consumer's read count.
pub const RING_READ: usize = 1;
/// Ring header index of the reply token (host writes).
pub const RING_REPLY_TOKEN: usize = 2;
/// Ring header index of the reply value (host writes).
pub const RING_REPLY_VALUE: usize = 3;

/// Request slots in the request ring.
pub const REQUEST_SLOTS: usize = 16;
/// 32-bit words in one request slot.
pub const REQUEST_WORDS: usize = 64;
/// Header words at the start of a request slot. Data bytes follow them.
pub const REQUEST_HEADER_WORDS: usize = 8;
/// Largest title that fits in a request slot.
pub const REQUEST_TITLE_MAX: usize = 31;

/// Event slots in the event ring.
pub const EVENT_SLOTS: usize = 64;
/// 32-bit words in one event slot.
pub const EVENT_WORDS: usize = 8;
/// Largest window title in bytes.
pub const TITLE_MAX: usize = 31;

/// Request opcodes. The first 8 words of a request slot are the header; the
/// rest is op-specific data.
pub mod request {
    /// Create a window. `arg0` packs `(height << 16) | width`, `arg1` is the
    /// title byte length, `arg2` is the reply token, and the title bytes start
    /// at word `REQUEST_HEADER_WORDS`. The host replies with the window handle,
    /// or 0 on failure.
    pub const WINDOW_CREATE: u32 = 1;
    /// Set the title of `handle`. `arg0` is the title byte length; title bytes
    /// start at word `REQUEST_HEADER_WORDS`.
    pub const WINDOW_SET_TITLE: u32 = 2;
    /// Close `handle` and destroy its surface.
    pub const WINDOW_CLOSE: u32 = 3;
    /// Composite the screen and present `handle`.
    pub const WINDOW_PRESENT: u32 = 4;
}

/// Byte offset of the slots after the ring header.
pub const RING_SLOTS_OFFSET: u32 = (RING_HEADER_WORDS * 4) as u32;

/// Byte offset of one request slot from the start of the request ring.
pub const fn request_slot_offset(slot: u32) -> u32 {
    RING_SLOTS_OFFSET + slot * (REQUEST_WORDS as u32) * 4
}

/// Byte offset of one event slot from the start of the event ring.
pub const fn event_slot_offset(slot: u32) -> u32 {
    RING_SLOTS_OFFSET + slot * (EVENT_WORDS as u32) * 4
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn register_block_is_word_aligned_and_ordered() {
        assert_eq!(UI_REQUEST_RING, UI_BASE);
        assert_eq!(UI_EVENT_RING, UI_BASE + 4);
        assert_eq!(UI_DOORBELL, UI_BASE + 8);
        assert_eq!(UI_REGS_END, UI_BASE + 12);
    }

    #[test]
    fn slots_are_word_aligned_after_the_header() {
        assert_eq!(RING_SLOTS_OFFSET, 16);
        assert_eq!(request_slot_offset(1), 16 + 256);
        assert_eq!(event_slot_offset(1), 16 + 32);
        assert!(REQUEST_TITLE_MAX < (REQUEST_WORDS - REQUEST_HEADER_WORDS) * 4 - 1);
    }
}
