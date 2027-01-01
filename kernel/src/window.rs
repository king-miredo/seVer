//! Kernel side of the UI service channel.
//!
//! The host UI service owns windows, surfaces, input, chrome and the task bar.
//! The kernel keeps a small table of open windows per owner and forwards
//! validated window requests to the host through the fixed request ring in
//! kernel RAM. Host events arrive through the fixed event ring and go to the
//! owning window's queue, so the app-facing event format does not change.

use core::cell::UnsafeCell;

use sver_abi::clip;
use sver_abi::draw::{self, HEADER_WORDS};
use sver_abi::file::FILE_PATH_MAX;
use sver_abi::info;
use sver_abi::settings::{THEME_WORDS, valid_color_word};
use sver_abi::syscall::{
    DIALOG_ALERT, DIALOG_BUTTON_CANCEL, DIALOG_BUTTON_NO, DIALOG_BUTTON_YES, DIALOG_CONFIRM,
    DIALOG_GRAY_PICKER, DIALOG_RGB_PICKER,
    ERR_BAD_BUFFER, ERR_BAD_COMMAND, ERR_BAD_WINDOW, ERR_IO, ERR_TOO_SMALL, FILE_DIALOG_OPEN,
    FILE_DIALOG_SAVE, WINDOW_EVENT_BYTES, WINDOW_TITLE_MAX, is_error,
};
use sver_abi::ui::{
    CONTROL_ID_MAX, CONTROL_SET_ANCHORS_WORD, CONTROL_SET_PADDING_WORD, CONTROL_SET_PARENT_WORD,
    CONTROL_SET_PAGE_WORD, CONTROL_SET_SPACING_WORD, CONTROL_TEXT_MAX, DIALOG_MESSAGE_MAX,
    DIALOG_TITLE_MAX, EVENT_SLOTS,
    FILE_DIALOG_TITLE_MAX, MENUBAR_BYTES_MAX, PAGE_MAX, PAGE_TITLE_MAX, TERMINAL_LINE_MAX,
    TERMINAL_TEXT_MAX, TEXT_AREA_TEXT_MAX,
    EVENT_WORDS, REQUEST_APP_WORD, REQUEST_HEADER_WORDS, REQUEST_SLOTS, REQUEST_TITLE_MAX,
    REQUEST_WORDS,
    SET_THEME_ID_WORD,
    RING_HEADER_WORDS, RING_READ, RING_REPLY_TOKEN, RING_REPLY_VALUE, RING_WRITE, UI_DOORBELL,
    UI_EVENT_RING, UI_REQUEST_RING, control_flag, control_kind, request, system_event,
    terminal_mode, text_mode, window_resize,
};

/// Number of open windows, one per process slot.
const MAX_WINDOWS: usize = 32;
const TITLE_MAX: usize = 31;
/// Maximum draw list length accepted through `DRAW_SUBMIT` for now. The same
/// static buffer stages terminal writes and other window requests.
const STAGE_BYTES: usize = 32768;
/// Words in one window event record.
const EVENT_WORDS_APP: usize = 4;
/// Events queued per window. New events are dropped when the queue is full.
const EVENT_QUEUE_LEN: usize = 32;
/// App launch requests waiting for the kernel to start them.
const LAUNCH_QUEUE_LEN: usize = 32;

#[derive(Clone, Copy)]
struct EventQueue {
    events: [[u32; EVENT_WORDS_APP]; EVENT_QUEUE_LEN],
    head: u32,
    len: u32,
}

impl EventQueue {
    const fn new() -> Self {
        Self {
            events: [[0; EVENT_WORDS_APP]; EVENT_QUEUE_LEN],
            head: 0,
            len: 0,
        }
    }

    fn push(&mut self, event: [u32; EVENT_WORDS_APP]) {
        if (self.len as usize) < EVENT_QUEUE_LEN {
            let index = ((self.head + self.len) as usize) % EVENT_QUEUE_LEN;
            self.events[index] = event;
            self.len += 1;
        }
    }

    fn pop(&mut self) -> Option<[u32; EVENT_WORDS_APP]> {
        if self.len == 0 {
            return None;
        }
        let event = self.events[self.head as usize];
        self.head = (self.head + 1) % EVENT_QUEUE_LEN as u32;
        self.len -= 1;
        Some(event)
    }
}

#[derive(Clone, Copy)]
struct Window {
    open: bool,
    owner: usize,
    handle: u32,
    queue: EventQueue,
}

impl Window {
    const fn empty() -> Self {
        Self {
            open: false,
            owner: 0,
            handle: 0,
            queue: EventQueue::new(),
        }
    }
}

struct Table {
    windows: [Window; MAX_WINDOWS],
    next_token: u32,
    launches: [u32; LAUNCH_QUEUE_LEN],
    launch_head: u32,
    launch_len: u32,
}

impl Table {
    const fn new() -> Self {
        Self {
            windows: [Window::empty(); MAX_WINDOWS],
            next_token: 1,
            launches: [0; LAUNCH_QUEUE_LEN],
            launch_head: 0,
            launch_len: 0,
        }
    }

    fn push_launch(&mut self, index: u32) {
        if (self.launch_len as usize) < LAUNCH_QUEUE_LEN {
            let slot = ((self.launch_head + self.launch_len) as usize) % LAUNCH_QUEUE_LEN;
            self.launches[slot] = index;
            self.launch_len += 1;
        }
    }
}

struct TableCell(UnsafeCell<Table>);

// SAFETY: the kernel has one core. The table is used before interrupts are
// enabled and in syscall/timer handlers with supervisor interrupts disabled.
unsafe impl Sync for TableCell {}

static TABLE: TableCell = TableCell(UnsafeCell::new(Table::new()));

fn table() -> *mut Table {
    TABLE.0.get()
}

/// Fixed-size request ring in kernel RAM: header plus slots.
#[repr(C, align(16))]
struct RequestRing {
    header: UnsafeCell<[u32; RING_HEADER_WORDS]>,
    slots: UnsafeCell<[[u32; REQUEST_WORDS]; REQUEST_SLOTS]>,
}

// SAFETY: the kernel core writes the ring while the VM runs. The host reads it
// only between VM chunks, when the CPU is not running.
unsafe impl Sync for RequestRing {}

static REQUEST_RING: RequestRing = RequestRing {
    header: UnsafeCell::new([0; RING_HEADER_WORDS]),
    slots: UnsafeCell::new([[0; REQUEST_WORDS]; REQUEST_SLOTS]),
};

/// Fixed-size event ring in kernel RAM: header plus slots.
#[repr(C, align(16))]
struct EventRing {
    header: UnsafeCell<[u32; RING_HEADER_WORDS]>,
    slots: UnsafeCell<[[u32; EVENT_WORDS]; EVENT_SLOTS]>,
}

// SAFETY: see `RequestRing`.
unsafe impl Sync for EventRing {}

static EVENT_RING: EventRing = EventRing {
    header: UnsafeCell::new([0; RING_HEADER_WORDS]),
    slots: UnsafeCell::new([[0; EVENT_WORDS]; EVENT_SLOTS]),
};

#[repr(align(16))]
struct StageBuffer(UnsafeCell<[u8; STAGE_BYTES]>);

// SAFETY: only the single kernel core uses the staging buffer, while
// interrupts are disabled.
unsafe impl Sync for StageBuffer {}

static STAGE: StageBuffer = StageBuffer(UnsafeCell::new([0; STAGE_BYTES]));

fn request_ring_addr() -> u32 {
    &REQUEST_RING as *const RequestRing as u32
}

fn event_ring_addr() -> u32 {
    &EVENT_RING as *const EventRing as u32
}

/// Physical address of the kernel staging buffer, shared with the host for
/// one synchronous control request at a time.
fn stage_addr() -> u32 {
    STAGE.0.get() as *const u8 as u32
}

fn stage_ptr() -> *mut u8 {
    STAGE.0.get() as *mut u8
}

/// True when the staged bytes at `offset` with `len` are valid UTF-8.
fn stage_text_valid(offset: usize, len: usize) -> bool {
    if len == 0 {
        return true;
    }
    // SAFETY: the caller copied these bytes into the shared staging buffer.
    let text = unsafe { core::slice::from_raw_parts(stage_ptr().add(offset), len) };
    core::str::from_utf8(text).is_ok()
}

/// Reset window state and tell the host where the rings are.
pub fn init() {
    let table = unsafe { &mut *table() };
    for window in table.windows.iter_mut() {
        window.open = false;
        window.owner = 0;
        window.handle = 0;
        window.queue.head = 0;
        window.queue.len = 0;
    }
    table.next_token = 1;
    table.launches = [0; LAUNCH_QUEUE_LEN];
    table.launch_head = 0;
    table.launch_len = 0;
    unsafe {
        let request_header = REQUEST_RING.header.get() as *mut u32;
        for word in 0..RING_HEADER_WORDS {
            core::ptr::write_volatile(request_header.add(word), 0);
        }
        let event_header = EVENT_RING.header.get() as *mut u32;
        for word in 0..RING_HEADER_WORDS {
            core::ptr::write_volatile(event_header.add(word), 0);
        }
    }
    crate::write32(UI_REQUEST_RING, request_ring_addr());
    crate::write32(UI_EVENT_RING, event_ring_addr());
}

fn doorbell() {
    crate::write32(UI_DOORBELL, 1);
}

fn read_header(ring: &UnsafeCell<[u32; RING_HEADER_WORDS]>, index: usize) -> u32 {
    unsafe { core::ptr::read_volatile((ring.get() as *const u32).add(index)) }
}

fn write_header(ring: &UnsafeCell<[u32; RING_HEADER_WORDS]>, index: usize, value: u32) {
    unsafe {
        core::ptr::write_volatile((ring.get() as *mut u32).add(index), value);
    }
}

fn write_request_slot(slot: u32, words: &[u32; REQUEST_WORDS]) {
    let slots = REQUEST_RING.slots.get() as *mut u32;
    let base = (slot as usize % REQUEST_SLOTS) * REQUEST_WORDS;
    unsafe {
        for (index, &word) in words.iter().enumerate() {
            core::ptr::write_volatile(slots.add(base + index), word);
        }
    }
}

fn read_event_slot(slot: u32) -> [u32; EVENT_WORDS] {
    let slots = EVENT_RING.slots.get() as *const u32;
    let base = (slot as usize % EVENT_SLOTS) * EVENT_WORDS;
    let mut words = [0u32; EVENT_WORDS];
    unsafe {
        for (index, word) in words.iter_mut().enumerate() {
            *word = core::ptr::read_volatile(slots.add(base + index));
        }
    }
    words
}

/// Queue one request for the host. Waits while the ring is full, waking the
/// host so it can drain the ring.
fn post_request(words: &[u32; REQUEST_WORDS]) {
    let header = &REQUEST_RING.header;
    loop {
        let write = read_header(header, RING_WRITE);
        let read = read_header(header, RING_READ);
        if write.wrapping_sub(read) < REQUEST_SLOTS as u32 {
            write_request_slot(write, words);
            write_header(header, RING_WRITE, write.wrapping_add(1));
            doorbell();
            return;
        }
        doorbell();
    }
}

/// Post a create request and wait for the host reply. Returns the window
/// handle, or `None` if the host rejected the window.
fn post_create_and_wait(words: &[u32; REQUEST_WORDS], token: u32) -> Option<u32> {
    post_request(words);
    let header = &REQUEST_RING.header;
    loop {
        if read_header(header, RING_REPLY_TOKEN) == token {
            let handle = read_header(header, RING_REPLY_VALUE);
            return if handle == 0 { None } else { Some(handle) };
        }
    }
}

/// Post one request and wait until the host has read it. Returns the reply
/// value the host wrote. The kernel waits so a staging buffer shared with the
/// host stays valid until the request is handled.
fn post_and_wait(words: &[u32; REQUEST_WORDS]) -> u32 {
    let header = &REQUEST_RING.header;
    let write = loop {
        let write = read_header(header, RING_WRITE);
        let read = read_header(header, RING_READ);
        if write.wrapping_sub(read) < REQUEST_SLOTS as u32 {
            break write;
        }
        doorbell();
    };
    write_request_slot(write, words);
    write_header(header, RING_WRITE, write.wrapping_add(1));
    doorbell();
    loop {
        let read = read_header(header, RING_READ);
        if read.wrapping_sub(write) != 0 {
            return read_header(header, RING_REPLY_VALUE);
        }
        doorbell();
    }
}

fn find_free(table: &Table) -> Option<usize> {
    (0..MAX_WINDOWS).find(|&index| !table.windows[index].open)
}

fn lookup_owned(table: &Table, owner: usize, handle: u32) -> Option<usize> {
    (0..MAX_WINDOWS).find(|&index| {
        let window = &table.windows[index];
        window.open && window.owner == owner && window.handle == handle
    })
}

fn find_window(table: &Table, handle: u32) -> Option<usize> {
    (0..MAX_WINDOWS).find(|&index| {
        let window = &table.windows[index];
        window.open && window.handle == handle
    })
}

/// Fill the fixed request header words.
fn request_header(
    opcode: u32,
    owner: usize,
    handle: u32,
    arg0: u32,
    arg1: u32,
    arg2: u32,
    arg3: u32,
) -> [u32; REQUEST_WORDS] {
    let mut words = [0u32; REQUEST_WORDS];
    words[0] = opcode;
    words[1] = owner as u32;
    words[2] = handle;
    words[3] = arg0;
    words[4] = arg1;
    words[5] = arg2;
    words[6] = arg3;
    // Header word 7 carries the app table index of the calling app.
    words[REQUEST_APP_WORD] = crate::apps::app_index_for_process(owner);
    words
}

fn put_data_bytes(words: &mut [u32; REQUEST_WORDS], bytes: &[u8]) {
    let base = REQUEST_HEADER_WORDS;
    for (index, &byte) in bytes.iter().enumerate() {
        let word = base + index / 4;
        let shift = (index % 4) * 8;
        words[word] |= (byte as u32) << shift;
    }
}

/// Create a window and its private client surface in the host UI service.
/// Returns the surface handle used as the window handle. `resize` is the
/// packed `ui::window_resize` word.
pub fn create(
    owner: usize,
    root_pa: u32,
    packed_dims: u32,
    title_ptr: u32,
    title_len: u32,
    resize: u32,
) -> u32 {
    let width = packed_dims & 0xffff;
    let height = (packed_dims >> 16) & 0xffff;
    if width == 0
        || height == 0
        || title_len > WINDOW_TITLE_MAX
        || title_len as usize > REQUEST_TITLE_MAX
    {
        return ERR_BAD_COMMAND;
    }
    if window_resize::is_resizable(resize) {
        let min_w = window_resize::min_w(resize);
        let min_h = window_resize::min_h(resize);
        if min_w == 0 || min_h == 0 || min_w > width || min_h > height {
            return ERR_BAD_COMMAND;
        }
    } else if resize != 0 {
        return ERR_BAD_COMMAND;
    }
    let mut title = [0u8; TITLE_MAX];
    if !crate::copy_user_bytes(root_pa, title_ptr, title_len, title.as_mut_ptr()) {
        return ERR_BAD_BUFFER;
    }
    if core::str::from_utf8(&title[..title_len as usize]).is_err() {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &mut *table() };
    let slot = match find_free(table) {
        Some(slot) => slot,
        None => return ERR_BAD_COMMAND,
    };
    let token = table.next_token;
    table.next_token = token.wrapping_add(1);
    if table.next_token == 0 {
        table.next_token = 1;
    }
    let mut words = request_header(
        request::WINDOW_CREATE,
        owner,
        0,
        packed_dims,
        title_len,
        token,
        resize,
    );
    put_data_bytes(&mut words, &title[..title_len as usize]);
    let handle = match post_create_and_wait(&words, token) {
        Some(handle) => handle,
        None => return ERR_BAD_COMMAND,
    };
    let mut window = Window::empty();
    window.open = true;
    window.owner = owner;
    window.handle = handle;
    table.windows[slot] = window;
    handle
}

/// Read the client size of window `handle` owned by `owner` as
/// `(height << 16) | width`, or an error.
pub fn get_size(owner: usize, handle: u32) -> u32 {
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    let words = request_header(request::WINDOW_GET_SIZE, owner, handle, 0, 0, 0, 0);
    post_and_wait(&words)
}

/// Set the title of a window owned by `owner`.
pub fn set_title(owner: usize, root_pa: u32, handle: u32, title_ptr: u32, title_len: u32) -> u32 {
    if title_len > WINDOW_TITLE_MAX || title_len as usize > REQUEST_TITLE_MAX {
        return ERR_BAD_COMMAND;
    }
    let mut title = [0u8; TITLE_MAX];
    if !crate::copy_user_bytes(root_pa, title_ptr, title_len, title.as_mut_ptr()) {
        return ERR_BAD_BUFFER;
    }
    if core::str::from_utf8(&title[..title_len as usize]).is_err() {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    let mut words = request_header(request::WINDOW_SET_TITLE, owner, handle, title_len, 0, 0, 0);
    put_data_bytes(&mut words, &title[..title_len as usize]);
    post_request(&words);
    0
}

/// Ask the host UI service to composite and present the screen.
pub fn present(owner: usize, handle: u32) -> u32 {
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    let words = request_header(request::WINDOW_PRESENT, owner, handle, 0, 0, 0, 0);
    post_request(&words);
    0
}

/// Pop the next event for a window owned by `owner` into the user buffer at
/// `ptr`. Returns 1 when an event was written, 0 when none is ready.
pub fn get_event(owner: usize, root_pa: u32, handle: u32, ptr: u32, len: u32) -> u32 {
    poll_events();
    let table = unsafe { &mut *table() };
    let index = match lookup_owned(table, owner, handle) {
        Some(index) => index,
        None => return ERR_BAD_WINDOW,
    };
    if len < WINDOW_EVENT_BYTES || !crate::user_range_writable(root_pa, ptr, WINDOW_EVENT_BYTES) {
        return ERR_BAD_BUFFER;
    }
    let event = match table.windows[index].queue.pop() {
        Some(event) => event,
        None => return 0,
    };
    let bytes = unsafe {
        core::slice::from_raw_parts(event.as_ptr() as *const u8, WINDOW_EVENT_BYTES as usize)
    };
    if !crate::copy_bytes_to_user(root_pa, bytes.as_ptr(), ptr, WINDOW_EVENT_BYTES) {
        return ERR_BAD_BUFFER;
    }
    1
}

/// Check whether window `handle` owned by `owner` can be waited on. Returns 0
/// when it already has an event, 1 when the caller must sleep, or an error.
pub fn wait_event(owner: usize, handle: u32) -> u32 {
    poll_events();
    let table = unsafe { &*table() };
    match lookup_owned(table, owner, handle) {
        Some(index) => {
            if table.windows[index].queue.len == 0 {
                1
            } else {
                0
            }
        }
        None => ERR_BAD_WINDOW,
    }
}

/// True when window `handle` owned by `owner` has a queued event.
pub fn has_event(owner: usize, handle: u32) -> bool {
    let table = unsafe { &*table() };
    match lookup_owned(table, owner, handle) {
        Some(index) => table.windows[index].queue.len != 0,
        None => false,
    }
}

/// Drain host events from the event ring into per-window queues. Handle 0 is
/// a system event; app launch requests wait for `next_launch`. Called from
/// the timer interrupt and from `get_event`.
pub fn poll_events() {
    let header = &EVENT_RING.header;
    let table = unsafe { &mut *table() };
    loop {
        let read = read_header(header, RING_READ);
        let write = read_header(header, RING_WRITE);
        if read == write {
            return;
        }
        let slot = read_event_slot(read);
        if slot[0] == 0 {
            if slot[1] == system_event::APP_LAUNCH {
                table.push_launch(slot[2]);
            }
        } else if let Some(index) = find_window(table, slot[0]) {
            table.windows[index]
                .queue
                .push([slot[1], slot[2], slot[3], slot[4]]);
        }
        write_header(header, RING_READ, read.wrapping_add(1));
    }
}

/// Queue an app table index for launch on the next timer tick.
pub fn queue_launch(index: u32) {
    let table = unsafe { &mut *table() };
    table.push_launch(index);
}

/// Pop the next app launch request from the host UI service.
pub fn next_launch() -> Option<u32> {
    let table = unsafe { &mut *table() };
    if table.launch_len == 0 {
        return None;
    }
    let index = table.launches[table.launch_head as usize];
    table.launch_head = (table.launch_head + 1) % LAUNCH_QUEUE_LEN as u32;
    table.launch_len -= 1;
    Some(index)
}

/// Copy a user draw list into the kernel staging buffer, check that its target
/// surface belongs to `owner`, then run it on the draw engine.
pub fn submit_draw(owner: usize, root_pa: u32, ptr: u32, len: u32) -> u32 {
    if len == 0 || len % 4 != 0 || len as usize > STAGE_BYTES {
        return draw::status::BAD_BUFFER;
    }
    let stage = STAGE.0.get() as *mut u8;
    if !crate::copy_user_bytes(root_pa, ptr, len, stage) {
        return ERR_BAD_BUFFER;
    }
    if len < (HEADER_WORDS * 4) as u32 {
        return draw::status::BAD_BUFFER;
    }
    let target = unsafe { core::ptr::read_volatile(stage.add(8) as *const u32) };
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, target).is_none() {
        return draw::status::BAD_SURFACE;
    }
    let words = (len / 4) as usize;
    let list = unsafe { core::slice::from_raw_parts(stage as *const u32, words) };
    if list[0] == draw::LIST_MAGIC
        && list[1] == draw::LIST_VERSION
        && !copy_sources_owned(table, owner, list)
    {
        return draw::status::BAD_SURFACE;
    }
    draw::submit(list)
}

/// True when every COPY source in a draw list is screen handle 0 or a window
/// owned by `owner`. A malformed list returns true, so the draw engine reports
/// the proper status.
fn copy_sources_owned(table: &Table, owner: usize, list: &[u32]) -> bool {
    let clip_count = list[3] as usize;
    if clip_count > draw::MAX_CLIPS {
        return true;
    }
    let Some(clips_words) = clip_count.checked_mul(draw::CLIP_WORDS) else {
        return true;
    };
    let Some(mut index) = HEADER_WORDS.checked_add(clips_words) else {
        return true;
    };
    while index + draw::OP_HEADER_WORDS <= list.len() {
        let opcode = list[index];
        let size = list[index + 1] as usize;
        if size < draw::OP_HEADER_WORDS {
            return true;
        }
        let Some(next) = index.checked_add(size) else {
            return true;
        };
        if next > list.len() {
            return true;
        }
        if opcode == draw::op::END {
            return true;
        }
        if opcode == draw::op::COPY {
            if size != draw::op::COPY_WORDS as usize {
                return true;
            }
            let source = list[index + 6];
            if source != draw::SCREEN_SURFACE && lookup_owned(table, owner, source).is_none() {
                return false;
            }
        }
        index = next;
    }
    true
}

/// Remove all windows owned by an exiting process and ask the host to close
/// them.
pub fn close_owned_by(owner: usize) {
    let table = unsafe { &mut *table() };
    for index in 0..MAX_WINDOWS {
        if table.windows[index].open && table.windows[index].owner == owner {
            let handle = table.windows[index].handle;
            let words = request_header(request::WINDOW_CLOSE, owner, handle, 0, 0, 0, 0);
            post_request(&words);
            table.windows[index] = Window::empty();
        }
    }
}

fn valid_control_kind(kind: u32) -> bool {
    kind == control_kind::LABEL
        || kind == control_kind::BUTTON
        || kind == control_kind::TEXT_FIELD
        || kind == control_kind::LIST
        || kind == control_kind::SCROLL_AREA
        || kind == control_kind::TEXT_AREA
        || kind == control_kind::CHECKBOX
        || kind == control_kind::RADIO
        || kind == control_kind::SLIDER
        || kind == control_kind::ROW
        || kind == control_kind::COLUMN
        || kind == control_kind::TERMINAL
        || kind == control_kind::TAB
}

/// Copy at most `CONTROL_TEXT_MAX` label bytes from user memory into the
/// staging buffer. Returns false when the range is bad.
pub fn control_set(
    owner: usize,
    root_pa: u32,
    handle: u32,
    desc_ptr: u32,
    label_ptr: u32,
    label_len: u32,
) -> u32 {
    if label_len as usize > CONTROL_TEXT_MAX {
        return ERR_BAD_COMMAND;
    }
    let mut desc = [0u32; 9];
    if !crate::copy_user_bytes(root_pa, desc_ptr, 36, desc.as_mut_ptr() as *mut u8) {
        return ERR_BAD_BUFFER;
    }
    let kind_word = desc[0];
    let kind = kind_word & 0xffff;
    let flags = kind_word & !0x00ff_ffff;
    let id = desc[1];
    let xy = desc[2];
    let wh = desc[3];
    if kind_word & 0x00ff_0000 != 0
        || !valid_control_kind(kind)
        || flags & !control_flag::MASK != 0
        || (flags & control_flag::READ_ONLY != 0 && kind != control_kind::TEXT_AREA)
        || id == 0
        || id > CONTROL_ID_MAX
        || wh & 0xffff == 0
        || wh >> 16 == 0
        || desc[8] as usize > PAGE_MAX
    {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    if label_len > 0 && !crate::copy_user_bytes(root_pa, label_ptr, label_len, stage_ptr()) {
        return ERR_BAD_BUFFER;
    }
    if !stage_text_valid(0, label_len as usize) {
        return ERR_BAD_COMMAND;
    }
    let mut words = request_header(
        request::CONTROL_SET,
        owner,
        handle,
        (label_len << 16) | kind_word,
        id,
        xy,
        wh,
    );
    words[REQUEST_HEADER_WORDS] = stage_addr();
    words[CONTROL_SET_PARENT_WORD] = desc[4];
    words[CONTROL_SET_PADDING_WORD] = desc[5];
    words[CONTROL_SET_SPACING_WORD] = desc[6];
    words[CONTROL_SET_ANCHORS_WORD] = desc[7];
    words[CONTROL_SET_PAGE_WORD] = desc[8];
    if post_and_wait(&words) == 1 {
        0
    } else {
        ERR_BAD_COMMAND
    }
}

/// Remove control `id` from the window owned by `owner`.
pub fn control_remove(owner: usize, handle: u32, id: u32) -> u32 {
    if id == 0 || id > CONTROL_ID_MAX {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    let words = request_header(request::CONTROL_REMOVE, owner, handle, id, 0, 0, 0);
    if post_and_wait(&words) == 1 {
        0
    } else {
        ERR_BAD_COMMAND
    }
}

/// Send a `PAGE_CREATE` or `PAGE_SET_TITLE` request for the window owned by
/// `owner`. The page id is 1 to `PAGE_MAX` and the title is 1 to
/// `PAGE_TITLE_MAX` valid UTF-8 bytes.
fn page_title_request(
    owner: usize,
    root_pa: u32,
    handle: u32,
    opcode: u32,
    page: u32,
    title_ptr: u32,
    title_len: u32,
) -> u32 {
    if page == 0
        || page as usize > PAGE_MAX
        || title_len == 0
        || title_len as usize > PAGE_TITLE_MAX
    {
        return ERR_BAD_COMMAND;
    }
    let mut title = [0u8; PAGE_TITLE_MAX];
    if !crate::copy_user_bytes(root_pa, title_ptr, title_len, title.as_mut_ptr()) {
        return ERR_BAD_BUFFER;
    }
    if core::str::from_utf8(&title[..title_len as usize]).is_err() {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    let mut words = request_header(opcode, owner, handle, page, title_len, 0, 0);
    put_data_bytes(&mut words, &title[..title_len as usize]);
    if post_and_wait(&words) == 1 {
        0
    } else {
        ERR_BAD_COMMAND
    }
}

/// Create page `page` of the window owned by `owner` with a title.
pub fn page_create(
    owner: usize,
    root_pa: u32,
    handle: u32,
    page: u32,
    title_ptr: u32,
    title_len: u32,
) -> u32 {
    page_title_request(
        owner,
        root_pa,
        handle,
        request::PAGE_CREATE,
        page,
        title_ptr,
        title_len,
    )
}

/// Set the title of page `page` of the window owned by `owner`.
pub fn page_set_title(
    owner: usize,
    root_pa: u32,
    handle: u32,
    page: u32,
    title_ptr: u32,
    title_len: u32,
) -> u32 {
    page_title_request(
        owner,
        root_pa,
        handle,
        request::PAGE_SET_TITLE,
        page,
        title_ptr,
        title_len,
    )
}

/// Remove page `page` from the window owned by `owner`.
pub fn page_remove(owner: usize, handle: u32, page: u32) -> u32 {
    if page == 0 || page as usize > PAGE_MAX {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    let words = request_header(request::PAGE_REMOVE, owner, handle, page, 0, 0, 0);
    if post_and_wait(&words) == 1 {
        0
    } else {
        ERR_BAD_COMMAND
    }
}

/// Set the active page of the window owned by `owner` to `page` (0 or an
/// existing page id).
pub fn page_set(owner: usize, handle: u32, page: u32) -> u32 {
    if page as usize > PAGE_MAX {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    let words = request_header(request::PAGE_SET, owner, handle, page, 0, 0, 0);
    if post_and_wait(&words) == 1 {
        0
    } else {
        ERR_BAD_COMMAND
    }
}

/// Ask the host for a text info value. The name goes into the shared
/// staging buffer; the host writes the text there and returns its length.
/// Returns the text length, or an error. `out` receives the text.
pub(crate) fn host_info_text(name: &[u8], out: &mut [u8]) -> u32 {
    if name.len() > info::NAME_MAX || out.len() > info::TEXT_MAX {
        return ERR_BAD_COMMAND;
    }
    let stage = stage_ptr();
    unsafe {
        for (index, &byte) in name.iter().enumerate() {
            core::ptr::write_volatile(stage.add(index), byte);
        }
    }
    let words = request_header(
        request::INFO_TEXT,
        0,
        0,
        name.len() as u32,
        out.len() as u32,
        stage_addr(),
        0,
    );
    let length = post_and_wait(&words);
    if is_error(length) {
        return length;
    }
    let length = length as usize;
    if length > out.len() {
        return ERR_TOO_SMALL;
    }
    unsafe {
        for (index, byte) in out.iter_mut().take(length).enumerate() {
            *byte = core::ptr::read_volatile(stage.add(index));
        }
    }
    length as u32
}

/// Write text from the user buffer at `ptr`, length `len`, to the host
/// clipboard. Checks the clipboard text rules first. Returns 0 or an error.
pub fn clip_set(owner: usize, root_pa: u32, ptr: u32, len: u32) -> u32 {
    if len as usize > clip::TEXT_MAX {
        return ERR_BAD_COMMAND;
    }
    if len > 0 && !crate::copy_user_bytes(root_pa, ptr, len, stage_ptr()) {
        return ERR_BAD_BUFFER;
    }
    // SAFETY: the staging buffer holds `len` bytes and only the kernel core
    // uses it, with interrupts disabled.
    let text = unsafe { core::slice::from_raw_parts(stage_ptr(), len as usize) };
    if text.contains(&0) || core::str::from_utf8(text).is_err() {
        return ERR_BAD_COMMAND;
    }
    let mut words = request_header(request::CLIP_SET, owner, 0, len, 0, 0, 0);
    words[REQUEST_HEADER_WORDS] = stage_addr();
    if post_and_wait(&words) == 1 {
        0
    } else {
        ERR_IO
    }
}

/// Ask the host for the time to the next frame draw window. Returns the
/// whole milliseconds until it opens, or an error.
pub fn frame_ms() -> u32 {
    let words = request_header(request::FRAME_MS, 0, 0, 0, 0, 0, 0);
    post_and_wait(&words)
}

/// Read text from the host clipboard into the user buffer at `ptr`, length
/// `len`. Returns the byte count or an error.
pub fn clip_get(owner: usize, root_pa: u32, ptr: u32, len: u32) -> u32 {
    let capacity = len.min(clip::TEXT_MAX as u32);
    let mut words = request_header(request::CLIP_GET, owner, 0, capacity, 0, 0, 0);
    words[REQUEST_HEADER_WORDS] = stage_addr();
    let reply = post_and_wait(&words);
    if is_error(reply) {
        return reply;
    }
    if reply > capacity {
        return ERR_TOO_SMALL;
    }
    if reply > 0 && !crate::copy_bytes_to_user(root_pa, stage_ptr(), ptr, reply) {
        return ERR_BAD_BUFFER;
    }
    reply
}

/// Copy the text of control `id` to the user buffer at `ptr`.
pub fn control_get_text(
    owner: usize,
    root_pa: u32,
    handle: u32,
    id: u32,
    ptr: u32,
    len: u32,
) -> u32 {
    if id == 0 || id > CONTROL_ID_MAX {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    let cap = len.min(TEXT_AREA_TEXT_MAX as u32);
    let words = request_header(
        request::CONTROL_GET_TEXT,
        owner,
        handle,
        id,
        cap,
        stage_addr(),
        0,
    );
    let length = post_and_wait(&words);
    if is_error(length) {
        return length;
    }
    if length > len {
        return ERR_TOO_SMALL;
    }
    if length > 0 && !crate::copy_bytes_to_user(root_pa, stage_ptr(), ptr, length) {
        return ERR_BAD_BUFFER;
    }
    length
}

/// Set the text of control `id` from the user bytes at `ptr`. `packed` holds
/// the byte length in bits 0–15 and the mode in bits 16–31.
pub fn control_set_text(
    owner: usize,
    root_pa: u32,
    handle: u32,
    id: u32,
    ptr: u32,
    packed: u32,
) -> u32 {
    let len = packed & 0xffff;
    let mode = packed >> 16;
    if id == 0
        || id > CONTROL_ID_MAX
        || len as usize > TEXT_AREA_TEXT_MAX
        || mode & !text_mode::MASK != 0
    {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    if len > 0 && !crate::copy_user_bytes(root_pa, ptr, len, stage_ptr()) {
        return ERR_BAD_BUFFER;
    }
    if !stage_text_valid(0, len as usize) {
        return ERR_BAD_COMMAND;
    }
    let words = request_header(
        request::CONTROL_SET_TEXT,
        owner,
        handle,
        id,
        len,
        stage_addr(),
        mode,
    );
    if post_and_wait(&words) == 1 {
        0
    } else {
        ERR_BAD_COMMAND
    }
}

/// Remove all items from list control `id` in the window owned by `owner`.
pub fn control_list_clear(owner: usize, handle: u32, id: u32) -> u32 {
    if id == 0 || id > CONTROL_ID_MAX {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    let words = request_header(request::CONTROL_LIST_CLEAR, owner, handle, id, 0, 0, 0);
    if post_and_wait(&words) == 1 {
        0
    } else {
        ERR_BAD_COMMAND
    }
}

/// Append the user text at `ptr`, length `len`, as an item to list control
/// `id` in the window owned by `owner`.
pub fn control_list_add(
    owner: usize,
    root_pa: u32,
    handle: u32,
    id: u32,
    ptr: u32,
    len: u32,
) -> u32 {
    if id == 0 || id > CONTROL_ID_MAX || len as usize > CONTROL_TEXT_MAX {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    if len > 0 && !crate::copy_user_bytes(root_pa, ptr, len, stage_ptr()) {
        return ERR_BAD_BUFFER;
    }
    if !stage_text_valid(0, len as usize) {
        return ERR_BAD_COMMAND;
    }
    let words = request_header(
        request::CONTROL_LIST_ADD,
        owner,
        handle,
        id,
        len,
        stage_addr(),
        0,
    );
    let reply = post_and_wait(&words);
    if is_error(reply) {
        return reply;
    }
    if reply == 1 {
        0
    } else {
        ERR_BAD_COMMAND
    }
}

/// Set the content height in pixels of scroll area `id` in the window owned by
/// `owner`.
pub fn control_scroll_set(owner: usize, handle: u32, id: u32, content_h: u32) -> u32 {
    if id == 0 || id > CONTROL_ID_MAX {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    let words = request_header(
        request::CONTROL_SCROLL_SET,
        owner,
        handle,
        id,
        content_h,
        0,
        0,
    );
    if post_and_wait(&words) == 1 {
        0
    } else {
        ERR_BAD_COMMAND
    }
}

/// Read the scroll position in pixels of scroll area `id` in the window owned
/// by `owner`.
pub fn control_scroll_get(owner: usize, handle: u32, id: u32) -> u32 {
    if id == 0 || id > CONTROL_ID_MAX {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    let words = request_header(
        request::CONTROL_SCROLL_GET,
        owner,
        handle,
        id,
        0,
        0,
        0,
    );
    post_and_wait(&words)
}

/// Set check box or radio `id` in the window owned by `owner` on (`on` = 1)
/// or off (`on` = 0). Returns 0 or an error.
pub fn control_set_checked(owner: usize, handle: u32, id: u32, on: u32) -> u32 {
    if id == 0 || id > CONTROL_ID_MAX || on > 1 {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    let words = request_header(
        request::CONTROL_SET_CHECKED,
        owner,
        handle,
        id,
        on,
        0,
        0,
    );
    if post_and_wait(&words) == 1 {
        0
    } else {
        ERR_BAD_COMMAND
    }
}

/// Read the state of check box or radio `id` in the window owned by `owner`.
/// Returns 1 when on, 0 when off, or an error.
pub fn control_get_checked(owner: usize, handle: u32, id: u32) -> u32 {
    if id == 0 || id > CONTROL_ID_MAX {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    let words = request_header(
        request::CONTROL_GET_CHECKED,
        owner,
        handle,
        id,
        0,
        0,
        0,
    );
    post_and_wait(&words)
}

/// Set the radio group of radio `id` in the window owned by `owner`. Returns 0
/// or an error.
pub fn control_set_group(owner: usize, handle: u32, id: u32, group: u32) -> u32 {
    if id == 0 || id > CONTROL_ID_MAX {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    let words = request_header(
        request::CONTROL_SET_GROUP,
        owner,
        handle,
        id,
        group,
        0,
        0,
    );
    if post_and_wait(&words) == 1 {
        0
    } else {
        ERR_BAD_COMMAND
    }
}

/// Set the range of slider `id` in the window owned by `owner`.
pub fn control_set_slider(
    owner: usize,
    handle: u32,
    id: u32,
    min: u32,
    max: u32,
) -> u32 {
    if id == 0 || id > CONTROL_ID_MAX || min >= max || max > 0xffff {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    let words = request_header(
        request::CONTROL_SET_SLIDER,
        owner,
        handle,
        id,
        min,
        max,
        0,
    );
    if post_and_wait(&words) == 1 {
        0
    } else {
        ERR_BAD_COMMAND
    }
}

/// Read the value of slider `id` in the window owned by `owner`.
pub fn control_get_slider(owner: usize, handle: u32, id: u32) -> u32 {
    if id == 0 || id > CONTROL_ID_MAX {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    let words = request_header(request::CONTROL_GET_SLIDER, owner, handle, id, 0, 0, 0);
    post_and_wait(&words)
}

/// Set the value of slider `id` in the window owned by `owner`. The host
/// clamps the value into the slider range.
pub fn control_set_slider_value(owner: usize, handle: u32, id: u32, value: u32) -> u32 {
    if id == 0 || id > CONTROL_ID_MAX {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    let words = request_header(
        request::CONTROL_SET_SLIDER_VALUE,
        owner,
        handle,
        id,
        value,
        0,
        0,
    );
    if post_and_wait(&words) == 1 {
        0
    } else {
        ERR_BAD_COMMAND
    }
}

/// True when the staged terminal text is valid UTF-8 with no NUL and no
/// control characters other than newline and tab.
fn stage_terminal_text_valid(offset: usize, len: usize) -> bool {
    if len == 0 {
        return true;
    }
    // SAFETY: the caller copied these bytes into the shared staging buffer.
    let text = unsafe { core::slice::from_raw_parts(stage_ptr().add(offset), len) };
    match core::str::from_utf8(text) {
        Ok(value) => value
            .chars()
            .all(|c| !c.is_control() || c == '\n' || c == '\t'),
        Err(_) => false,
    }
}

/// Set the keyboard focus control of the window owned by `owner`.
pub fn control_focus(owner: usize, handle: u32, id: u32) -> u32 {
    if id == 0 || id > CONTROL_ID_MAX {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    let words = request_header(request::CONTROL_FOCUS, owner, handle, id, 0, 0, 0);
    match post_and_wait(&words) {
        1 => 0,
        ERR_BAD_WINDOW => ERR_BAD_WINDOW,
        _ => ERR_BAD_COMMAND,
    }
}

/// Write terminal output from the user bytes at `ptr`. `packed` holds the
/// byte length in bits 0–15 and the mode in bits 16–31.
pub fn terminal_write(
    owner: usize,
    root_pa: u32,
    handle: u32,
    id: u32,
    ptr: u32,
    packed: u32,
) -> u32 {
    let len = packed & 0xffff;
    let mode = packed >> 16;
    if id == 0
        || id > CONTROL_ID_MAX
        || len as usize > TERMINAL_TEXT_MAX
        || mode & !terminal_mode::MASK != 0
    {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    if len > 0 && !crate::copy_user_bytes(root_pa, ptr, len, stage_ptr()) {
        return ERR_BAD_BUFFER;
    }
    if !stage_terminal_text_valid(0, len as usize) {
        return ERR_BAD_COMMAND;
    }
    let words = request_header(
        request::TERMINAL_WRITE,
        owner,
        handle,
        id,
        len,
        mode,
        stage_addr(),
    );
    if post_and_wait(&words) == 1 {
        0
    } else {
        ERR_BAD_COMMAND
    }
}

/// Read the pending terminal line into the user buffer at `ptr`, length
/// `len`. Returns the byte count or an error.
pub fn terminal_read(
    owner: usize,
    root_pa: u32,
    handle: u32,
    id: u32,
    ptr: u32,
    len: u32,
) -> u32 {
    if id == 0 || id > CONTROL_ID_MAX {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    let capacity = len.min(TERMINAL_LINE_MAX as u32);
    if capacity > 0 && !crate::user_range_writable(root_pa, ptr, capacity) {
        return ERR_BAD_BUFFER;
    }
    let words = request_header(
        request::TERMINAL_READ,
        owner,
        handle,
        id,
        capacity,
        stage_addr(),
        0,
    );
    let reply = post_and_wait(&words);
    if is_error(reply) {
        return reply;
    }
    if reply > len {
        return ERR_TOO_SMALL;
    }
    if reply > 0 && !crate::copy_bytes_to_user(root_pa, stage_ptr(), ptr, reply) {
        return ERR_BAD_BUFFER;
    }
    reply
}

/// Build a `SET_THEME` request from a validated 16-word theme descriptor and
/// theme folder id. The id length goes in header `arg0`, the reload flag in
/// `arg1` (1 to reload art even when the id matches), and the id bytes start
/// at data word `SET_THEME_ID_WORD`, little-endian inside each word.
fn theme_request(words: &[u32; THEME_WORDS], id: &[u8], reload: bool) -> [u32; REQUEST_WORDS] {
    let mut request = request_header(
        request::SET_THEME,
        0,
        0,
        id.len() as u32,
        reload as u32,
        0,
        0,
    );
    for (index, &word) in words.iter().enumerate() {
        request[REQUEST_HEADER_WORDS + index] = word;
    }
    for (index, &byte) in id.iter().enumerate() {
        request[SET_THEME_ID_WORD + index / 4] |= u32::from(byte) << ((index % 4) * 8);
    }
    request
}

/// Apply a validated 16-word theme descriptor and theme folder id on the
/// host. Returns 0 or an error.
pub fn set_theme(words: &[u32; THEME_WORDS], id: &[u8]) -> u32 {
    let request = theme_request(words, id, false);
    if post_and_wait(&request) == 1 {
        0
    } else {
        ERR_BAD_COMMAND
    }
}

/// Show a theme preview on the host. The reload flag makes the host reload
/// the theme folder art even when the id matches the loaded id, so edits to
/// one theme show at once. Returns 0 or an error.
pub fn preview_theme(words: &[u32; THEME_WORDS], id: &[u8]) -> u32 {
    let request = theme_request(words, id, true);
    if post_and_wait(&request) == 1 {
        0
    } else {
        ERR_BAD_COMMAND
    }
}

/// Send a validated theme descriptor and theme folder id to the host without
/// waiting for the reply. Used by the timer interrupt to restore an expired
/// preview.
pub fn set_theme_nowait(words: &[u32; THEME_WORDS], id: &[u8]) {
    post_request(&theme_request(words, id, false));
}

/// Build a `SET_FULLSCREEN` request. `arg0` is 1 for fullscreen or 0 for
/// windowed.
fn fullscreen_request(on: bool) -> [u32; REQUEST_WORDS] {
    request_header(request::SET_FULLSCREEN, 0, 0, on as u32, 0, 0, 0)
}

/// Ask the host to set the window fullscreen state. Returns 0 or an error.
pub fn set_fullscreen(on: bool) -> u32 {
    if post_and_wait(&fullscreen_request(on)) == 1 {
        0
    } else {
        ERR_BAD_COMMAND
    }
}

/// Ask the host to set the window fullscreen state without waiting. Used by
/// the timer interrupt to restore an expired preview.
pub fn set_fullscreen_nowait(on: bool) {
    post_request(&fullscreen_request(on));
}

/// Set the menu bar of the window owned by `owner` from the user bytes at
/// `ptr`, length `len`. A zero length clears the menu bar. Returns 0 or an
/// error.
pub fn menubar_set(
    owner: usize,
    root_pa: u32,
    handle: u32,
    ptr: u32,
    len: u32,
) -> u32 {
    if len as usize > MENUBAR_BYTES_MAX {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    if len > 0 && !crate::copy_user_bytes(root_pa, ptr, len, stage_ptr()) {
        return ERR_BAD_BUFFER;
    }
    let mut words = request_header(request::MENUBAR_SET, owner, handle, len, 0, 0, 0);
    words[REQUEST_HEADER_WORDS] = stage_addr();
    if post_and_wait(&words) == 1 {
        0
    } else {
        ERR_BAD_COMMAND
    }
}

/// Copy kernel bytes into the staging buffer at `offset`.
fn stage_write_bytes(offset: usize, bytes: &[u8]) {
    let stage = stage_ptr();
    for (index, &byte) in bytes.iter().enumerate() {
        // SAFETY: the caller keeps offset + bytes.len() within the stage.
        unsafe {
            core::ptr::write_volatile(stage.add(offset + index), byte);
        }
    }
}

/// Ask the host UI service to open a file dialog for the window owned by
/// `owner`. The title, app id and start folder go into the shared staging
/// buffer. Returns 0 or an error.
pub fn file_dialog(
    owner: usize,
    root_pa: u32,
    handle: u32,
    kind: u32,
    title_ptr: u32,
    title_len: u32,
    app_id: &[u8],
    start_ptr: u32,
    start_len: u32,
) -> u32 {
    if (kind != FILE_DIALOG_OPEN && kind != FILE_DIALOG_SAVE)
        || title_len as usize > FILE_DIALOG_TITLE_MAX
        || title_len as usize > REQUEST_TITLE_MAX
        || start_len as usize > FILE_PATH_MAX
        || app_id.len() > STAGE_BYTES
    {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    let title_len = title_len as usize;
    let start_len = start_len as usize;
    if title_len + app_id.len() + start_len > STAGE_BYTES {
        return ERR_BAD_COMMAND;
    }
    if title_len > 0 && !crate::copy_user_bytes(root_pa, title_ptr, title_len as u32, stage_ptr()) {
        return ERR_BAD_BUFFER;
    }
    if !stage_text_valid(0, title_len) {
        return ERR_BAD_COMMAND;
    }
    stage_write_bytes(title_len, app_id);
    let start_offset = title_len + app_id.len();
    if start_len > 0
        && !crate::copy_user_bytes(
            root_pa,
            start_ptr,
            start_len as u32,
            unsafe { stage_ptr().add(start_offset) },
        )
    {
        return ERR_BAD_BUFFER;
    }
    if !stage_text_valid(start_offset, start_len) {
        return ERR_BAD_COMMAND;
    }
    let mut words = request_header(
        request::FILE_DIALOG,
        owner,
        handle,
        kind,
        title_len as u32,
        app_id.len() as u32,
        start_len as u32,
    );
    words[REQUEST_HEADER_WORDS] = stage_addr();
    if post_and_wait(&words) == 1 {
        0
    } else {
        ERR_BAD_COMMAND
    }
}

/// Copy the chosen path from the last file dialog for the window owned by
/// `owner` into the user buffer at `ptr`, length `len`. Returns the byte count
/// or an error.
pub fn file_dialog_path(owner: usize, root_pa: u32, handle: u32, ptr: u32, len: u32) -> u32 {
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    let capacity = len.min(FILE_PATH_MAX as u32);
    if capacity > 0 && !crate::user_range_writable(root_pa, ptr, capacity) {
        return ERR_BAD_BUFFER;
    }
    let words = request_header(
        request::FILE_DIALOG_PATH,
        owner,
        handle,
        capacity,
        0,
        0,
        0,
    );
    let mut words = words;
    words[REQUEST_HEADER_WORDS] = stage_addr();
    let reply = post_and_wait(&words);
    if is_error(reply) {
        return reply;
    }
    if reply > len {
        return ERR_TOO_SMALL;
    }
    if reply > 0 && !crate::copy_bytes_to_user(root_pa, stage_ptr(), ptr, reply) {
        return ERR_BAD_BUFFER;
    }
    reply
}

/// Ask the host UI service to show a modal dialog for the window owned by
/// `owner`. `desc_ptr` points to `[title_ptr, title_len, message_ptr,
/// message_len, initial_color]`. Returns 0 or an error.
pub fn dialog_request(
    owner: usize,
    root_pa: u32,
    handle: u32,
    kind: u32,
    buttons: u32,
    desc_ptr: u32,
) -> u32 {
    let picker = kind == DIALOG_GRAY_PICKER || kind == DIALOG_RGB_PICKER;
    let valid_buttons = match kind {
        DIALOG_ALERT | DIALOG_GRAY_PICKER | DIALOG_RGB_PICKER => buttons == 0,
        DIALOG_CONFIRM => {
            buttons != 0
                && buttons & !(DIALOG_BUTTON_YES | DIALOG_BUTTON_NO | DIALOG_BUTTON_CANCEL) == 0
        }
        _ => false,
    };
    if !valid_buttons {
        return ERR_BAD_COMMAND;
    }
    let mut desc = [0u32; 5];
    if !crate::copy_user_bytes(root_pa, desc_ptr, 20, desc.as_mut_ptr() as *mut u8) {
        return ERR_BAD_BUFFER;
    }
    let title_ptr = desc[0];
    let title_len = desc[1];
    let message_ptr = desc[2];
    let message_len = desc[3];
    let initial_color = desc[4];
    if title_len as usize > DIALOG_TITLE_MAX || message_len as usize > DIALOG_MESSAGE_MAX {
        return ERR_BAD_COMMAND;
    }
    if picker && !valid_color_word(initial_color) {
        return ERR_BAD_COMMAND;
    }
    let table = unsafe { &*table() };
    if lookup_owned(table, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    if title_len > 0 && !crate::copy_user_bytes(root_pa, title_ptr, title_len, stage_ptr()) {
        return ERR_BAD_BUFFER;
    }
    if message_len > 0
        && !crate::copy_user_bytes(
            root_pa,
            message_ptr,
            message_len,
            stage_ptr().wrapping_add(title_len as usize),
        )
    {
        return ERR_BAD_BUFFER;
    }
    if !stage_text_valid(0, title_len as usize)
        || !stage_text_valid(title_len as usize, message_len as usize)
    {
        return ERR_BAD_COMMAND;
    }
    let mut words = request_header(
        request::DIALOG_REQUEST,
        owner,
        handle,
        kind,
        buttons,
        title_len,
        message_len,
    );
    words[REQUEST_HEADER_WORDS] = stage_addr();
    words[REQUEST_HEADER_WORDS + 1] = if picker { initial_color } else { 0 };
    if post_and_wait(&words) == 1 {
        0
    } else {
        ERR_BAD_COMMAND
    }
}
