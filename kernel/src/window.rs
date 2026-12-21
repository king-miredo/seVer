//! Kernel window server.
//!
//! The server owns up to `MAX_WINDOWS` windows, one engine surface per window.
//! A window handle is the engine surface handle returned when the window is
//! created. The server handles mouse focus, title-bar dragging, task bar
//! buttons and the close box. It composites the desktop, windows and task bar
//! onto screen handle 0 with the draw engine. The task bar shows open-window
//! buttons and the local clock.

use core::cell::UnsafeCell;

use sver_abi::console;
use sver_abi::display::Frame;
use sver_abi::draw::{self, HEADER_WORDS, LIST_MAGIC, LIST_VERSION, NO_SURFACE, SCREEN_SURFACE, op};
use sver_abi::input::{mouse_button, mouse_state, read_key_event};
use sver_abi::syscall::{
    ERR_BAD_BUFFER, ERR_BAD_COMMAND, ERR_BAD_WINDOW, WINDOW_EVENT_BYTES, WINDOW_EVENT_CLOSE,
    WINDOW_EVENT_KEY, WINDOW_EVENT_MOUSE, WINDOW_TITLE_MAX,
};
use sver_abi::{
    WALL_CLOCK_OFFSET_MIN, WALL_CLOCK_SECONDS_HI, WALL_CLOCK_SECONDS_LO, halt,
};

const MAX_WINDOWS: usize = 8;
const TITLE_MAX: usize = 31;
const TITLE_BAR_H: u32 = 16;
const BORDER: u32 = 1;
const TASKBAR_H: u32 = 16;
const TASKBAR_PAD: i32 = 4;
const TASKBAR_GAP: i32 = 2;
const TASKBAR_BUTTON_MAX: i32 = 96;
const CLOCK_WIDTH: i32 = 40;
/// Maximum draw list length accepted through `DRAW_SUBMIT` for now.
const STAGE_BYTES: usize = 16384;
/// Screen compositor list buffer: 1024 words for the list and 4 KiB for data.
const LIST_WORDS: usize = 2048;
const DATA_BASE: usize = 1024 * 4;
/// Words in one window event record.
const EVENT_WORDS: usize = 4;
/// Events queued per window. New events are dropped when the queue is full.
const EVENT_QUEUE_LEN: usize = 32;

#[derive(Clone, Copy)]
struct EventQueue {
    events: [[u32; EVENT_WORDS]; EVENT_QUEUE_LEN],
    head: u32,
    len: u32,
}

impl EventQueue {
    const fn new() -> Self {
        Self {
            events: [[0; EVENT_WORDS]; EVENT_QUEUE_LEN],
            head: 0,
            len: 0,
        }
    }

    fn push(&mut self, event: [u32; EVENT_WORDS]) {
        if (self.len as usize) < EVENT_QUEUE_LEN {
            let index = ((self.head + self.len) as usize) % EVENT_QUEUE_LEN;
            self.events[index] = event;
            self.len += 1;
        }
    }

    fn pop(&mut self) -> Option<[u32; EVENT_WORDS]> {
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
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    client_w: u32,
    client_h: u32,
    title: [u8; TITLE_MAX],
    title_len: usize,
    z: u32,
    order: u32,
    queue: EventQueue,
}

impl Window {
    const fn empty() -> Self {
        Self {
            open: false,
            owner: 0,
            handle: 0,
            x: 0,
            y: 0,
            w: 0,
            h: 0,
            client_w: 0,
            client_h: 0,
            title: [0; TITLE_MAX],
            title_len: 0,
            z: 0,
            order: 0,
            queue: EventQueue::new(),
        }
    }
}

struct Server {
    windows: [Window; MAX_WINDOWS],
    next_z: u32,
    focused: u32,
    drag_handle: u32,
    drag_dx: i32,
    drag_dy: i32,
    prev_left: bool,
    prev_x: i32,
    prev_y: i32,
    prev_buttons: u32,
    mouse_capture: u32,
    screen_w: u32,
    screen_h: u32,
    dirty: bool,
    clock_minute: u32,
    created: u32,
    presents: u32,
}

impl Server {
    const fn new() -> Self {
        Self {
            windows: [Window::empty(); MAX_WINDOWS],
            next_z: 0,
            focused: 0,
            drag_handle: 0,
            drag_dx: 0,
            drag_dy: 0,
            prev_left: false,
            prev_x: 0,
            prev_y: 0,
            prev_buttons: 0,
            mouse_capture: 0,
            screen_w: 0,
            screen_h: 0,
            dirty: false,
            clock_minute: u32::MAX,
            created: 0,
            presents: 0,
        }
    }
}

struct ServerCell(UnsafeCell<Server>);

// SAFETY: the kernel has one core. The server is used before interrupts are
// enabled and in syscall/timer handlers with supervisor interrupts disabled.
unsafe impl Sync for ServerCell {}

static SERVER: ServerCell = ServerCell(UnsafeCell::new(Server::new()));

struct ScreenBuffer(UnsafeCell<[u32; LIST_WORDS]>);

// SAFETY: only the single kernel core writes the compositor buffer, while
// interrupts are disabled.
unsafe impl Sync for ScreenBuffer {}

static SCREEN_BUFFER: ScreenBuffer = ScreenBuffer(UnsafeCell::new([0; LIST_WORDS]));

struct StageBuffer(UnsafeCell<[u8; STAGE_BYTES]>);

// SAFETY: only the single kernel core uses the staging buffer, while
// interrupts are disabled.
unsafe impl Sync for StageBuffer {}

static STAGE: StageBuffer = StageBuffer(UnsafeCell::new([0; STAGE_BYTES]));

fn server() -> *mut Server {
    SERVER.0.get()
}

/// Reset the server state and read the current display size.
pub fn init() {
    let frame = Frame::new();
    let server = unsafe { &mut *server() };
    *server = Server::new();
    server.screen_w = frame.width() as u32;
    server.screen_h = frame.height() as u32;
}

pub fn poll_input() {
    let server = unsafe { &mut *server() };
    poll_mouse(server);
    poll_keys(server);
}

fn poll_mouse(server: &mut Server) {
    let (mouse_x, mouse_y, buttons) = mouse_state();
    let mx = mouse_x as i32;
    let my = mouse_y as i32;
    let buttons = buttons & 0x7;
    let left = buttons & mouse_button::LEFT != 0;
    let changed = mx != server.prev_x || my != server.prev_y || buttons != server.prev_buttons;

    if left && !server.prev_left {
        server.mouse_capture = 0;
        let bar_y = server.screen_h as i32 - TASKBAR_H as i32;
        if my >= bar_y {
            if let Some(index) = taskbar_button_at(server, mx, my) {
                focus_window(server, index);
            }
        } else if let Some(index) = top_window_at(server, mx, my) {
            let window = server.windows[index];
            let close_x = window.x + window.w as i32 - TITLE_BAR_H as i32;
            let in_close = mx >= close_x
                && mx < close_x + TITLE_BAR_H as i32
                && my >= window.y
                && my < window.y + TITLE_BAR_H as i32;
            if in_close {
                focus_window(server, index);
                server.windows[index]
                    .queue
                    .push([WINDOW_EVENT_CLOSE, 0, 0, 0]);
            } else if my < window.y + TITLE_BAR_H as i32 {
                focus_window(server, index);
                server.drag_handle = window.handle;
                server.drag_dx = mx - window.x;
                server.drag_dy = my - window.y;
            } else {
                focus_window(server, index);
                server.mouse_capture = window.handle;
            }
        } else if server.focused != 0 {
            server.focused = 0;
            server.dirty = true;
        }
    }

    if left {
        let handle = server.drag_handle;
        if handle != 0 {
            if let Some(index) = find_window(server, handle) {
                let dx = server.drag_dx;
                let dy = server.drag_dy;
                let screen_w = server.screen_w as i32;
                let screen_h = server.screen_h as i32;
                let window = &mut server.windows[index];
                let max_x = (screen_w - window.w as i32).max(0);
                let max_y = (screen_h - TASKBAR_H as i32 - window.h as i32).max(0);
                let old_x = window.x;
                let old_y = window.y;
                window.x = (mx - dx).clamp(0, max_x);
                window.y = (my - dy).clamp(0, max_y);
                if window.x != old_x || window.y != old_y {
                    server.dirty = true;
                }
            } else {
                server.drag_handle = 0;
            }
        }
    } else {
        server.drag_handle = 0;
    }

    // A release without capture followed a press on chrome or the desktop.
    let new_press = buttons & !server.prev_buttons != 0;
    let stray_release = server.mouse_capture == 0 && buttons != server.prev_buttons && !new_press;
    if changed && !stray_release {
        if let Some(index) = mouse_target(server, mx, my) {
            let window = &mut server.windows[index];
            let client_x = mx - (window.x + BORDER as i32);
            let client_y = my - (window.y + TITLE_BAR_H as i32);
            window.queue.push([
                WINDOW_EVENT_MOUSE,
                client_x as u32,
                client_y as u32,
                buttons,
            ]);
        }
    }
    if server.mouse_capture != 0 && buttons == 0 {
        server.mouse_capture = 0;
    }
    server.prev_x = mx;
    server.prev_y = my;
    server.prev_buttons = buttons;
    server.prev_left = left;
}

/// The window that gets a mouse event at screen point `(mx, my)`, if any.
fn mouse_target(server: &Server, mx: i32, my: i32) -> Option<usize> {
    if server.drag_handle != 0 {
        return None;
    }
    if server.mouse_capture != 0 {
        return find_window(server, server.mouse_capture);
    }
    let index = top_window_at(server, mx, my)?;
    let window = &server.windows[index];
    if window.handle != server.focused {
        return None;
    }
    let client_x = window.x + BORDER as i32;
    let client_y = window.y + TITLE_BAR_H as i32;
    if mx < client_x
        || mx >= client_x + window.client_w as i32
        || my < client_y
        || my >= client_y + window.client_h as i32
    {
        return None;
    }
    Some(index)
}

fn poll_keys(server: &mut Server) {
    loop {
        let event = read_key_event();
        if event == 0 {
            break;
        }
        if let Some(index) = find_window(server, server.focused) {
            server.windows[index]
                .queue
                .push([WINDOW_EVENT_KEY, event, 0, 0]);
        }
    }
}

fn focus_window(server: &mut Server, index: usize) {
    let handle = server.windows[index].handle;
    let z = server.next_z;
    server.next_z = z.wrapping_add(1);
    server.windows[index].z = z;
    server.focused = handle;
    server.dirty = true;
}

fn top_window_at(server: &Server, x: i32, y: i32) -> Option<usize> {
    let mut best: Option<usize> = None;
    for index in 0..MAX_WINDOWS {
        let window = &server.windows[index];
        if !window.open {
            continue;
        }
        let inside = x >= window.x
            && x < window.x + window.w as i32
            && y >= window.y
            && y < window.y + window.h as i32;
        if !inside {
            continue;
        }
        let replace = match best {
            None => true,
            Some(other) => window.z >= server.windows[other].z,
        };
        if replace {
            best = Some(index);
        }
    }
    best
}

fn find_window(server: &Server, handle: u32) -> Option<usize> {
    (0..MAX_WINDOWS).find(|&index| {
        let window = &server.windows[index];
        window.open && window.handle == handle
    })
}

fn lookup_owned(server: &Server, owner: usize, handle: u32) -> Option<usize> {
    (0..MAX_WINDOWS).find(|&index| {
        let window = &server.windows[index];
        window.open && window.owner == owner && window.handle == handle
    })
}

fn open_count(server: &Server) -> usize {
    (0..MAX_WINDOWS)
        .filter(|&index| server.windows[index].open)
        .count()
}

/// Create a window and its private client surface. Returns the surface handle
/// used as the window handle.
pub fn create(owner: usize, root_pa: u32, packed_dims: u32, title_ptr: u32, title_len: u32) -> u32 {
    let width = packed_dims & 0xffff;
    let height = (packed_dims >> 16) & 0xffff;
    if width == 0 || height == 0 || title_len > WINDOW_TITLE_MAX {
        return ERR_BAD_COMMAND;
    }
    let mut title = [0u8; TITLE_MAX];
    if !crate::copy_user_bytes(root_pa, title_ptr, title_len, title.as_mut_ptr()) {
        return ERR_BAD_BUFFER;
    }

    poll_input();
    let server = unsafe { &mut *server() };
    let outer_w = width + 2 * BORDER;
    let outer_h = height + TITLE_BAR_H + BORDER;
    let usable_h = server.screen_h.saturating_sub(TASKBAR_H);
    if outer_w > server.screen_w || outer_h > usable_h {
        return ERR_BAD_COMMAND;
    }
    let slot = match (0..MAX_WINDOWS).find(|&index| !server.windows[index].open) {
        Some(slot) => slot,
        None => return ERR_BAD_COMMAND,
    };
    let handle = draw::create_surface(width, height);
    if handle == NO_SURFACE {
        return ERR_BAD_COMMAND;
    }

    let count = open_count(server);
    let x = (40 + count as i32 * 190).min((server.screen_w as i32 - outer_w as i32).max(0));
    let y = (40 + count as i32 * 64).min((usable_h as i32 - outer_h as i32).max(0));
    let z = server.next_z;
    server.next_z = z.wrapping_add(1);

    let mut window = Window::empty();
    window.open = true;
    window.owner = owner;
    window.handle = handle;
    window.x = x;
    window.y = y;
    window.w = outer_w;
    window.h = outer_h;
    window.client_w = width;
    window.client_h = height;
    window.title = title;
    window.title_len = title_len as usize;
    window.z = z;
    window.order = server.created;
    server.windows[slot] = window;
    server.focused = handle;
    server.created = server.created.wrapping_add(1);
    server.dirty = true;
    handle
}

/// Set the title of a window owned by `owner`.
pub fn set_title(owner: usize, root_pa: u32, handle: u32, title_ptr: u32, title_len: u32) -> u32 {
    if title_len > WINDOW_TITLE_MAX {
        return ERR_BAD_COMMAND;
    }
    let mut title = [0u8; TITLE_MAX];
    if !crate::copy_user_bytes(root_pa, title_ptr, title_len, title.as_mut_ptr()) {
        return ERR_BAD_BUFFER;
    }
    let server = unsafe { &mut *server() };
    let index = match lookup_owned(server, owner, handle) {
        Some(index) => index,
        None => return ERR_BAD_WINDOW,
    };
    server.windows[index].title = title;
    server.windows[index].title_len = title_len as usize;
    server.dirty = true;
    0
}

/// Composite and present the screen for a window owned by `owner`.
pub fn present(owner: usize, handle: u32) -> u32 {
    poll_input();
    let server = unsafe { &mut *server() };
    if lookup_owned(server, owner, handle).is_none() {
        return ERR_BAD_WINDOW;
    }
    composite(server);
    Frame::new().present();
    server.presents = server.presents.wrapping_add(1);
    0
}

/// Redraw the desktop and present it when chrome is dirty or the clock minute
/// changed. Called from the timer interrupt.
pub fn tick() {
    let server = unsafe { &mut *server() };
    let minute = current_minute();
    if server.dirty || server.clock_minute != minute {
        composite(server);
        Frame::new().present();
    }
}

/// Pop the next event for a window owned by `owner` into the user buffer at
/// `ptr`. Returns 1 when an event was written, 0 when none is ready.
pub fn get_event(owner: usize, root_pa: u32, handle: u32, ptr: u32, len: u32) -> u32 {
    poll_input();
    let server = unsafe { &mut *server() };
    let index = match lookup_owned(server, owner, handle) {
        Some(index) => index,
        None => return ERR_BAD_WINDOW,
    };
    if len < WINDOW_EVENT_BYTES || !crate::user_range_writable(root_pa, ptr, WINDOW_EVENT_BYTES) {
        return ERR_BAD_BUFFER;
    }
    let event = match server.windows[index].queue.pop() {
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
    let server = unsafe { &mut *server() };
    if lookup_owned(server, owner, target).is_none() {
        return draw::status::BAD_SURFACE;
    }
    let words = (len / 4) as usize;
    let list = unsafe { core::slice::from_raw_parts(stage as *const u32, words) };
    draw::submit(list)
}

/// Remove all windows and surfaces owned by an exiting process.
pub fn close_owned_by(owner: usize) {
    let server = unsafe { &mut *server() };
    let mut closed = false;
    for index in 0..MAX_WINDOWS {
        if server.windows[index].open && server.windows[index].owner == owner {
            let handle = server.windows[index].handle;
            let _ = draw::destroy_surface(handle);
            server.windows[index].open = false;
            closed = true;
            if server.focused == handle {
                server.focused = 0;
            }
            if server.drag_handle == handle {
                server.drag_handle = 0;
            }
        }
    }
    if closed {
        server.dirty = true;
    }
}

/// Minute of the local day (0 to 1439) from the wall-clock device.
fn current_minute() -> u32 {
    let low = crate::read32(WALL_CLOCK_SECONDS_LO);
    let high = crate::read32(WALL_CLOCK_SECONDS_HI);
    let offset = crate::read32(WALL_CLOCK_OFFSET_MIN) as i32;
    const DAY_SECONDS: u32 = 86_400;
    // 2^32 mod 86400 = 23296. High * 23296 + low fits in u32 before the
    // final remainder.
    let seconds = ((low % DAY_SECONDS) + (high % DAY_SECONDS) * 23_296) % DAY_SECONDS;
    let local = (seconds as i32 + offset.saturating_mul(60))
        .rem_euclid(DAY_SECONDS as i32) as u32;
    local / 60
}

fn format_clock(minute_of_day: u32) -> [u8; 5] {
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

/// Open window indices in creation order.
fn ordered_windows(server: &Server) -> ([usize; MAX_WINDOWS], usize) {
    let mut list = [0usize; MAX_WINDOWS];
    let mut count = 0;
    for index in 0..MAX_WINDOWS {
        if server.windows[index].open {
            list[count] = index;
            count += 1;
        }
    }
    for index in 1..count {
        let mut cursor = index;
        while cursor > 0
            && server.windows[list[cursor - 1]].order > server.windows[list[cursor]].order
        {
            list.swap(cursor - 1, cursor);
            cursor -= 1;
        }
    }
    (list, count)
}

fn taskbar_start_and_width(server: &Server, count: usize) -> (i32, i32) {
    let clock_x = server.screen_w as i32 - TASKBAR_PAD - CLOCK_WIDTH;
    let available = (clock_x - 2 * TASKBAR_PAD).max(0);
    let gaps = TASKBAR_GAP * count.saturating_sub(1) as i32;
    let width = if count == 0 {
        0
    } else {
        ((available - gaps).max(0) / count as i32).clamp(1, TASKBAR_BUTTON_MAX)
    };
    (TASKBAR_PAD, width)
}

fn taskbar_button_at(server: &Server, mx: i32, my: i32) -> Option<usize> {
    let bar_y = server.screen_h as i32 - TASKBAR_H as i32;
    if my < bar_y || my >= server.screen_h as i32 {
        return None;
    }
    let (windows, count) = ordered_windows(server);
    if count == 0 {
        return None;
    }
    let (start, width) = taskbar_start_and_width(server, count);
    for index in 0..count {
        let x = start + index as i32 * (width + TASKBAR_GAP);
        if mx >= x && mx < x + width {
            return Some(windows[index]);
        }
    }
    None
}

fn draw_taskbar(list: &mut List, server: &Server, clock_minute: u32) {
    let width = server.screen_w as i32;
    let bar_y = server.screen_h as i32 - TASKBAR_H as i32;
    list.fill(0, bar_y, width as u32, TASKBAR_H, draw::gray(11));

    let (windows, count) = ordered_windows(server);
    let (start, button_w) = taskbar_start_and_width(server, count);
    for index in 0..count {
        let window = &server.windows[windows[index]];
        let x = start + index as i32 * (button_w + TASKBAR_GAP);
        let focused = window.handle == server.focused;
        let background = draw::gray(if focused { 15 } else { 7 });
        let foreground = draw::gray(if focused { 0 } else { 14 });
        list.fill(x, bar_y, button_w as u32, TASKBAR_H, background);
        let max_chars = if button_w > 8 {
            ((button_w - 8) / 8) as usize
        } else {
            0
        };
        let title_len = window.title_len.min(max_chars);
        if title_len > 0 {
            list.text(x + 4, bar_y, foreground, &window.title[..title_len]);
        }
    }

    let clock = format_clock(clock_minute);
    list.text(width - TASKBAR_PAD - CLOCK_WIDTH, bar_y, draw::gray(0), &clock);
}

struct List {
    base: *mut u8,
    words: usize,
    data: usize,
}

impl List {
    fn new() -> Self {
        Self {
            base: SCREEN_BUFFER.0.get() as *mut u8,
            words: 0,
            data: 0,
        }
    }

    fn push_word(&mut self, word: u32) {
        unsafe {
            core::ptr::write_volatile(self.base.add(self.words * 4) as *mut u32, word);
        }
        self.words += 1;
    }

    fn begin(&mut self, target: u32) {
        self.words = 0;
        self.data = 0;
        self.push_word(LIST_MAGIC);
        self.push_word(LIST_VERSION);
        self.push_word(target);
        self.push_word(0);
    }

    fn push_op(&mut self, opcode: u32, fields: &[u32]) {
        self.push_word(opcode);
        self.push_word(fields.len() as u32 + 2);
        for &field in fields {
            self.push_word(field);
        }
    }

    fn push_data(&mut self, bytes: &[u8]) -> u32 {
        self.data = (self.data + 3) & !3;
        let offset = DATA_BASE + self.data;
        for (index, &byte) in bytes.iter().enumerate() {
            unsafe {
                core::ptr::write_volatile(self.base.add(offset + index), byte);
            }
        }
        self.data += bytes.len();
        offset as u32
    }

    fn fill(&mut self, x: i32, y: i32, w: u32, h: u32, color: u32) {
        self.push_op(op::FILL, &[x as u32, y as u32, w, h, color]);
    }

    fn copy(&mut self, x: i32, y: i32, w: u32, h: u32, source: u32, source_x: i32, source_y: i32) {
        self.push_op(
            op::COPY,
            &[x as u32, y as u32, w, h, source, source_x as u32, source_y as u32],
        );
    }

    fn text(&mut self, x: i32, y: i32, color: u32, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let offset = self.push_data(bytes);
        self.push_op(
            op::TEXT,
            &[x as u32, y as u32, color, offset, bytes.len() as u32, 1],
        );
    }

    fn submit(mut self) -> u32 {
        self.push_op(op::END, &[]);
        let list = unsafe { core::slice::from_raw_parts(self.base as *const u32, LIST_WORDS) };
        draw::submit(list)
    }
}

fn draw_window(list: &mut List, window: &Window, focused: bool) {
    if !window.open {
        return;
    }
    let border = draw::gray(if focused { 15 } else { 8 });
    let title = draw::gray(if focused { 13 } else { 7 });
    list.fill(window.x, window.y, window.w, window.h, border);
    list.fill(window.x, window.y, window.w, TITLE_BAR_H, title);

    let max_chars = if window.w > 24 {
        ((window.w - 24) / 8) as usize
    } else {
        0
    };
    let title_len = core::cmp::min(window.title_len, max_chars);
    list.text(
        window.x + 4,
        window.y,
        draw::gray(0),
        &window.title[..title_len],
    );

    let close_x = window.x + window.w as i32 - TITLE_BAR_H as i32;
    list.fill(close_x, window.y, TITLE_BAR_H, TITLE_BAR_H, draw::gray(12));
    list.text(close_x + 4, window.y, draw::gray(0), b"x");

    list.copy(
        window.x + BORDER as i32,
        window.y + TITLE_BAR_H as i32,
        window.client_w,
        window.client_h,
        window.handle,
        0,
        0,
    );
}

fn composite(server: &mut Server) {
    let width = server.screen_w as i32;
    let height = server.screen_h as i32;
    let mut list = List::new();
    list.begin(SCREEN_SURFACE);
    list.fill(0, 0, width as u32, height as u32, draw::gray(2));

    let mut order = [0usize; MAX_WINDOWS];
    let mut count = 0;
    for index in 0..MAX_WINDOWS {
        if server.windows[index].open {
            order[count] = index;
            count += 1;
        }
    }
    for index in 1..count {
        let mut cursor = index;
        while cursor > 0 && server.windows[order[cursor - 1]].z > server.windows[order[cursor]].z {
            order.swap(cursor - 1, cursor);
            cursor -= 1;
        }
    }
    for &index in &order[..count] {
        let window = &server.windows[index];
        draw_window(&mut list, window, server.focused == window.handle);
    }

    let clock_minute = current_minute();
    draw_taskbar(&mut list, server, clock_minute);

    let status = list.submit();
    if status != draw::status::OK {
        console::write_str("kernel: composite failed\n");
        halt(1);
    }
    server.clock_minute = clock_minute;
    server.dirty = false;
}
