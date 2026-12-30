use super::*;

/// Bytes found in the request slot data area.
pub(super) fn slot_data(words: &[u32; REQUEST_WORDS]) -> Vec<u8> {
    let count = (REQUEST_WORDS - REQUEST_HEADER_WORDS) * 4;
    let mut bytes = Vec::with_capacity(count);
    for word in &words[REQUEST_HEADER_WORDS..] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes
}

pub(super) fn ram_read(bus: &Bus, addr: u32) -> u32 {
    bus.read_ram32(addr).unwrap_or(0)
}

pub(super) fn ram_write(bus: &mut Bus, addr: u32, value: u32) {
    let _ = bus.write_ram32(addr, value);
}

/// Copy bytes out of guest RAM starting at the word-aligned address `addr`.
pub(super) fn ram_read_bytes(bus: &Bus, addr: u32, out: &mut [u8]) {
    for (index, slot) in out.iter_mut().enumerate() {
        let word_addr = addr + ((index as u32) & !3);
        let shift = ((index % 4) * 8) as u32;
        *slot = ((ram_read(bus, word_addr) >> shift) & 0xff) as u8;
    }
}

/// Copy bytes into guest RAM starting at the word-aligned address `addr`.
pub(super) fn ram_write_bytes(bus: &mut Bus, addr: u32, bytes: &[u8]) {
    for (index, &byte) in bytes.iter().enumerate() {
        let word_addr = addr + ((index as u32) & !3);
        let shift = ((index % 4) * 8) as u32;
        let word = ram_read(bus, word_addr);
        let updated = (word & !(0xff << shift)) | ((byte as u32) << shift);
        ram_write(bus, word_addr, updated);
    }
}

/// Push one window event into the guest event ring. Drops the event when the
/// ring is full.
pub(super) fn push_event(bus: &mut Bus, event_addr: u32, handle: u32, event: [u32; 4]) {
    let write = ram_read(bus, event_addr + (RING_WRITE as u32) * 4);
    let read = ram_read(bus, event_addr + (RING_READ as u32) * 4);
    if write.wrapping_sub(read) >= EVENT_SLOTS as u32 {
        return;
    }
    let slot = write % EVENT_SLOTS as u32;
    let slot_addr = event_addr + event_slot_offset(slot);
    let words = [handle, event[0], event[1], event[2], event[3], 0, 0, 0];
    for (index, &word) in words.iter().enumerate().take(EVENT_WORDS) {
        ram_write(bus, slot_addr + (index as u32) * 4, word);
    }
    ram_write(
        bus,
        event_addr + (RING_WRITE as u32) * 4,
        write.wrapping_add(1),
    );
}

/// True when the host UI service has written guest events that the kernel
/// has not read yet.
pub fn guest_events_pending(bus: &Bus) -> bool {
    let addr = match bus.read32(UI_EVENT_RING) {
        Ok(addr) if addr != 0 => addr,
        _ => return false,
    };
    let read = ram_read(bus, addr + (RING_READ as u32) * 4);
    let write = ram_read(bus, addr + (RING_WRITE as u32) * 4);
    read != write
}

/// Minute of the local day (0 to 1439) from Unix seconds and a local offset.
pub fn local_minute(seconds: u64, offset_minutes: i32) -> u32 {
    let day_minutes = (seconds / 60) % 1440;
    (day_minutes as i64 + offset_minutes as i64).rem_euclid(1440) as u32
}

/// Write a decimal number to `out` and return the byte count.
pub(super) fn format_decimal(mut value: u64, out: &mut [u8]) -> usize {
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

pub fn format_clock(minute_of_day: u32) -> [u8; 5] {
    let hour = (minute_of_day / 60) % 24;
    let minute = minute_of_day % 60;
    [
        b'0' + (hour / 10) as u8,
        b'0' + (hour % 10) as u8,
        b':',
        b'0' + (minute / 10) as u8,
        b'0' + (minute % 10) as u8,
    ]
}
