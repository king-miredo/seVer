//! Host UI service: windows, chrome, task bar, input and compositing.
//!
//! The service runs in the runner between VM chunks. It drains the guest's
//! request ring, owns the window table and client surfaces, draws the desktop,
//! windows and task bar through the VM draw engine, and writes input and
//! window events into the guest's event ring. The guest kernel keeps only the
//! app-facing syscalls and ownership checks.

use sver_vm::draw::{
    self, LIST_MAGIC, LIST_VERSION, NO_SURFACE, SCREEN_SURFACE, op,
};
use sver_vm::syscall::{
    WINDOW_EVENT_CLOSE, WINDOW_EVENT_KEY, WINDOW_EVENT_MOUSE,
};
use sver_vm::ui::{
    EVENT_SLOTS, EVENT_WORDS, REQUEST_HEADER_WORDS, REQUEST_SLOTS, REQUEST_TITLE_MAX,
    REQUEST_WORDS, RING_READ, RING_REPLY_TOKEN, RING_REPLY_VALUE, RING_WRITE, UI_EVENT_RING,
    UI_REQUEST_RING, event_slot_offset, request, request_slot_offset,
};
use sver_vm::input::mouse_button;
use sver_vm::Bus;

const MAX_WINDOWS: usize = 8;
const TITLE_MAX: usize = 31;
const TITLE_BAR_H: u32 = 16;
const BORDER: u32 = 1;
const TASKBAR_H: u32 = 16;
const TASKBAR_PAD: i32 = 4;
const TASKBAR_GAP: i32 = 2;
const TASKBAR_BUTTON_MAX: i32 = 96;
const CLOCK_WIDTH: i32 = 40;
/// Byte offset of draw-list text data in the compositor list buffer.
const DATA_BASE: usize = 1024 * 4;

#[derive(Clone, Copy)]
struct Window {
    open: bool,
    owner: u32,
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
        }
    }
}

/// Result of writing a request reply into the request ring header.
struct Reply {
    token: u32,
    value: u32,
}

pub struct UiService {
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
    dirty: bool,
    clock_minute: u32,
    created: u32,
    screen_width: i32,
    screen_height: i32,
    /// Input belongs to the host UI once the guest creates its first window.
    active: bool,
}

impl UiService {
    pub fn new() -> Self {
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
            dirty: false,
            clock_minute: u32::MAX,
            created: 0,
            screen_width: 0,
            screen_height: 0,
            active: false,
        }
    }

    /// Handle guest requests, poll input when active, and redraw the screen if
    /// it changed. Returns true when the screen was redrawn and the runner
    /// should show the frame.
    pub fn service(&mut self, bus: &mut Bus, clock_minute: u32) -> bool {
        self.screen_width = bus.display().width() as i32;
        self.screen_height = bus.display().height() as i32;
        let request_addr = match bus.read32(UI_REQUEST_RING) {
            Ok(addr) if addr != 0 => addr,
            _ => return false,
        };
        let event_addr = match bus.read32(UI_EVENT_RING) {
            Ok(addr) if addr != 0 => addr,
            _ => return false,
        };
        self.drain_requests(bus, request_addr, event_addr);
        if self.active {
            self.poll_input(bus, event_addr);
        }
        if self.clock_minute != clock_minute {
            self.clock_minute = clock_minute;
            if self.active {
                self.dirty = true;
            }
        }
        if self.dirty {
            self.composite(bus, clock_minute);
            self.dirty = false;
            true
        } else {
            false
        }
    }

    fn drain_requests(&mut self, bus: &mut Bus, request_addr: u32, event_addr: u32) {
        let mut read = ram_read(bus, request_addr + (RING_READ as u32) * 4);
        let write = ram_read(bus, request_addr + (RING_WRITE as u32) * 4);
        while read != write {
            let slot = read % REQUEST_SLOTS as u32;
            let slot_addr = request_addr + request_slot_offset(slot);
            let mut words = [0u32; REQUEST_WORDS];
            for (index, word) in words.iter_mut().enumerate() {
                *word = ram_read(bus, slot_addr + (index as u32) * 4);
            }
            if let Some(reply) = self.handle_request(bus, event_addr, &words) {
                let header = request_addr;
                ram_write(bus, header + (RING_REPLY_VALUE as u32) * 4, reply.value);
                ram_write(bus, header + (RING_REPLY_TOKEN as u32) * 4, reply.token);
            }
            read = read.wrapping_add(1);
            ram_write(bus, request_addr + (RING_READ as u32) * 4, read);
        }
    }

    fn handle_request(
        &mut self,
        bus: &mut Bus,
        event_addr: u32,
        words: &[u32; REQUEST_WORDS],
    ) -> Option<Reply> {
        let opcode = words[0];
        let owner = words[1];
        let handle = words[2];
        match opcode {
            request::WINDOW_CREATE => {
                let packed = words[3];
                let width = packed & 0xffff;
                let height = (packed >> 16) & 0xffff;
                let title_len = (words[4] as usize).min(TITLE_MAX).min(REQUEST_TITLE_MAX);
                let token = words[5];
                let mut title = [0u8; TITLE_MAX];
                title[..title_len].copy_from_slice(&slot_data(words)[..title_len]);
                let created = self.create_window(bus, owner, width, height, &title[..title_len]);
                Some(Reply {
                    token,
                    value: created,
                })
            }
            request::WINDOW_SET_TITLE => {
                let title_len = (words[3] as usize).min(TITLE_MAX).min(REQUEST_TITLE_MAX);
                if let Some(index) = self.find_window(handle) {
                    self.windows[index].title = [0; TITLE_MAX];
                    self.windows[index].title[..title_len]
                        .copy_from_slice(&slot_data(words)[..title_len]);
                    self.windows[index].title_len = title_len;
                    self.dirty = true;
                }
                None
            }
            request::WINDOW_CLOSE => {
                if let Some(index) = self.find_window(handle) {
                    self.close_window(bus, index);
                }
                let _ = event_addr;
                None
            }
            request::WINDOW_PRESENT => {
                if self.find_window(handle).is_some() {
                    self.dirty = true;
                }
                None
            }
            _ => None,
        }
    }

    fn create_window(
        &mut self,
        bus: &mut Bus,
        owner: u32,
        width: u32,
        height: u32,
        title: &[u8],
    ) -> u32 {
        if width == 0 || height == 0 {
            return 0;
        }
        let screen_w = bus.display().width() as i32;
        let usable_h = bus.display().height().saturating_sub(TASKBAR_H) as i32;
        let outer_w = width + 2 * BORDER;
        let outer_h = height + TITLE_BAR_H + BORDER;
        if outer_w as i32 > screen_w || outer_h as i32 > usable_h {
            return 0;
        }
        let slot = match (0..MAX_WINDOWS).find(|&index| !self.windows[index].open) {
            Some(slot) => slot,
            None => return 0,
        };
        let handle = bus.ui_create_surface(width, height);
        if handle == NO_SURFACE {
            return 0;
        }
        let count = self.open_count();
        let x = (40 + count as i32 * 190).min((screen_w - outer_w as i32).max(0));
        let y = (40 + count as i32 * 64).min((usable_h - outer_h as i32).max(0));
        let z = self.next_z;
        self.next_z = z.wrapping_add(1);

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
        window.title[..title.len()].copy_from_slice(title);
        window.title_len = title.len();
        window.z = z;
        window.order = self.created;
        self.windows[slot] = window;
        self.focused = handle;
        self.created = self.created.wrapping_add(1);
        self.dirty = true;
        self.active = true;
        handle
    }

    fn close_window(&mut self, bus: &mut Bus, index: usize) {
        let handle = self.windows[index].handle;
        let _ = bus.ui_destroy_surface(handle);
        self.windows[index] = Window::empty();
        if self.focused == handle {
            self.focused = 0;
        }
        if self.drag_handle == handle {
            self.drag_handle = 0;
        }
        if self.mouse_capture == handle {
            self.mouse_capture = 0;
        }
        self.dirty = true;
    }

    fn open_count(&self) -> usize {
        self.windows.iter().filter(|window| window.open).count()
    }

    fn find_window(&self, handle: u32) -> Option<usize> {
        (0..MAX_WINDOWS).find(|&index| {
            let window = &self.windows[index];
            window.open && window.handle == handle
        })
    }

    fn focus_window(&mut self, index: usize) {
        let handle = self.windows[index].handle;
        let z = self.next_z;
        self.next_z = z.wrapping_add(1);
        self.windows[index].z = z;
        self.focused = handle;
        self.dirty = true;
    }

    fn top_window_at(&self, x: i32, y: i32) -> Option<usize> {
        let mut best: Option<usize> = None;
        for index in 0..MAX_WINDOWS {
            let window = &self.windows[index];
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
                Some(other) => window.z >= self.windows[other].z,
            };
            if replace {
                best = Some(index);
            }
        }
        best
    }

    fn mouse_target(&self, mx: i32, my: i32) -> Option<usize> {
        if self.drag_handle != 0 {
            return None;
        }
        if self.mouse_capture != 0 {
            return self.find_window(self.mouse_capture);
        }
        let index = self.top_window_at(mx, my)?;
        let window = &self.windows[index];
        if window.handle != self.focused {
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

    fn poll_input(&mut self, bus: &mut Bus, event_addr: u32) {
        let (mouse_x, mouse_y, raw_buttons) = bus.ui_mouse();
        let mx = mouse_x as i32;
        let my = mouse_y as i32;
        let buttons = raw_buttons & 0x7;
        let left = buttons & mouse_button::LEFT != 0;
        let changed =
            mx != self.prev_x || my != self.prev_y || buttons != self.prev_buttons;
        let screen_h = bus.display().height() as i32;

        if left && !self.prev_left {
            self.mouse_capture = 0;
            let bar_y = screen_h - TASKBAR_H as i32;
            if my >= bar_y {
                if let Some(index) = self.taskbar_button_at(mx, my) {
                    self.focus_window(index);
                }
            } else if let Some(index) = self.top_window_at(mx, my) {
                let window = self.windows[index];
                let close_x = window.x + window.w as i32 - TITLE_BAR_H as i32;
                let in_close = mx >= close_x
                    && mx < close_x + TITLE_BAR_H as i32
                    && my >= window.y
                    && my < window.y + TITLE_BAR_H as i32;
                if in_close {
                    self.focus_window(index);
                    let handle = self.windows[index].handle;
                    push_event(
                        bus,
                        event_addr,
                        handle,
                        [WINDOW_EVENT_CLOSE, 0, 0, 0],
                    );
                } else if my < window.y + TITLE_BAR_H as i32 {
                    self.focus_window(index);
                    self.drag_handle = window.handle;
                    self.drag_dx = mx - window.x;
                    self.drag_dy = my - window.y;
                } else {
                    self.focus_window(index);
                    self.mouse_capture = window.handle;
                }
            } else if self.focused != 0 {
                self.focused = 0;
                self.dirty = true;
            }
        }

        if left {
            let handle = self.drag_handle;
            if handle != 0 {
                if let Some(index) = self.find_window(handle) {
                    let dx = self.drag_dx;
                    let dy = self.drag_dy;
                    let screen_w = bus.display().width() as i32;
                    let window = &mut self.windows[index];
                    let max_x = (screen_w - window.w as i32).max(0);
                    let max_y = (screen_h - TASKBAR_H as i32 - window.h as i32).max(0);
                    let old_x = window.x;
                    let old_y = window.y;
                    window.x = (mx - dx).clamp(0, max_x);
                    window.y = (my - dy).clamp(0, max_y);
                    if window.x != old_x || window.y != old_y {
                        self.dirty = true;
                    }
                } else {
                    self.drag_handle = 0;
                }
            }
        } else {
            self.drag_handle = 0;
        }

        let new_press = buttons & !self.prev_buttons != 0;
        let stray_release =
            self.mouse_capture == 0 && buttons != self.prev_buttons && !new_press;
        if changed && !stray_release {
            if let Some(index) = self.mouse_target(mx, my) {
                let window = &mut self.windows[index];
                let handle = window.handle;
                let client_x = mx - (window.x + BORDER as i32);
                let client_y = my - (window.y + TITLE_BAR_H as i32);
                push_event(
                    bus,
                    event_addr,
                    handle,
                    [
                        WINDOW_EVENT_MOUSE,
                        client_x as u32,
                        client_y as u32,
                        buttons,
                    ],
                );
            }
        }
        if self.mouse_capture != 0 && buttons == 0 {
            self.mouse_capture = 0;
        }
        self.prev_x = mx;
        self.prev_y = my;
        self.prev_buttons = buttons;
        self.prev_left = left;

        loop {
            let event = bus.ui_take_key_event();
            if event == 0 {
                break;
            }
            if let Some(index) = self.find_window(self.focused) {
                let handle = self.windows[index].handle;
                push_event(bus, event_addr, handle, [WINDOW_EVENT_KEY, event, 0, 0]);
            }
        }
    }

    fn taskbar_button_at(&self, mx: i32, my: i32) -> Option<usize> {
        let bar_y = self.screen_height - TASKBAR_H as i32;
        if my < bar_y || my >= bar_y + TASKBAR_H as i32 {
            return None;
        }
        let (windows, count) = self.ordered_windows();
        if count == 0 {
            return None;
        }
        let (start, width) = self.taskbar_start_and_width(count);
        for index in 0..count {
            let x = start + index as i32 * (width + TASKBAR_GAP);
            if mx >= x && mx < x + width {
                return Some(windows[index]);
            }
        }
        None
    }

    fn ordered_windows(&self) -> ([usize; MAX_WINDOWS], usize) {
        let mut list = [0usize; MAX_WINDOWS];
        let mut count = 0;
        for index in 0..MAX_WINDOWS {
            if self.windows[index].open {
                list[count] = index;
                count += 1;
            }
        }
        for index in 1..count {
            let mut cursor = index;
            while cursor > 0
                && self.windows[list[cursor - 1]].order > self.windows[list[cursor]].order
            {
                list.swap(cursor - 1, cursor);
                cursor -= 1;
            }
        }
        (list, count)
    }

    fn taskbar_start_and_width(&self, count: usize) -> (i32, i32) {
        let clock_x = self.screen_width - TASKBAR_PAD - CLOCK_WIDTH;
        let available = (clock_x - 2 * TASKBAR_PAD).max(0);
        let gaps = TASKBAR_GAP * count.saturating_sub(1) as i32;
        let width = if count == 0 {
            0
        } else {
            ((available - gaps).max(0) / count as i32).clamp(1, TASKBAR_BUTTON_MAX)
        };
        (TASKBAR_PAD, width)
    }

    fn composite(&mut self, bus: &mut Bus, clock_minute: u32) {
        let mut list = List::new();
        list.begin(SCREEN_SURFACE);
        list.fill(
            0,
            0,
            self.screen_width as u32,
            self.screen_height as u32,
            draw::gray(2),
        );

        let mut order = [0usize; MAX_WINDOWS];
        let mut count = 0;
        for index in 0..MAX_WINDOWS {
            if self.windows[index].open {
                order[count] = index;
                count += 1;
            }
        }
        for index in 1..count {
            let mut cursor = index;
            while cursor > 0
                && self.windows[order[cursor - 1]].z > self.windows[order[cursor]].z
            {
                order.swap(cursor - 1, cursor);
                cursor -= 1;
            }
        }
        for &index in &order[..count] {
            let window = &self.windows[index];
            draw_window(&mut list, window, self.focused == window.handle);
        }
        self.draw_taskbar(&mut list, clock_minute);

        let words = list.finish();
        let status = bus.ui_submit_draw_list(&words);
        if status != draw::status::OK {
            eprintln!("ui: composite failed ({status})");
        }
    }

    fn draw_taskbar(&self, list: &mut List, clock_minute: u32) {
        let width = self.screen_width;
        let bar_y = self.screen_height - TASKBAR_H as i32;
        list.fill(0, bar_y, width as u32, TASKBAR_H, draw::gray(11));

        let (windows, count) = self.ordered_windows();
        let (start, button_w) = self.taskbar_start_and_width(count);
        for index in 0..count {
            let window = &self.windows[windows[index]];
            let x = start + index as i32 * (button_w + TASKBAR_GAP);
            let focused = window.handle == self.focused;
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
        list.text(
            width - TASKBAR_PAD - CLOCK_WIDTH,
            bar_y,
            draw::gray(0),
            &clock,
        );
    }
}

/// Bytes found in the request slot data area.
fn slot_data(words: &[u32; REQUEST_WORDS]) -> Vec<u8> {
    let count = (REQUEST_WORDS - REQUEST_HEADER_WORDS) * 4;
    let mut bytes = Vec::with_capacity(count);
    for word in &words[REQUEST_HEADER_WORDS..] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes
}

fn ram_read(bus: &Bus, addr: u32) -> u32 {
    bus.read_ram32(addr).unwrap_or(0)
}

fn ram_write(bus: &mut Bus, addr: u32, value: u32) {
    let _ = bus.write_ram32(addr, value);
}

/// Push one window event into the guest event ring. Drops the event when the
/// ring is full.
fn push_event(bus: &mut Bus, event_addr: u32, handle: u32, event: [u32; 4]) {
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
    ram_write(bus, event_addr + (RING_WRITE as u32) * 4, write.wrapping_add(1));
}

/// Minute of the local day (0 to 1439) from Unix seconds and a local offset.
pub fn local_minute(seconds: u64, offset_minutes: i32) -> u32 {
    let day_minutes = (seconds / 60) % 1440;
    (day_minutes as i64 + offset_minutes as i64).rem_euclid(1440) as u32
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

struct List {
    ops: Vec<u32>,
    data: Vec<u8>,
}

impl List {
    fn new() -> Self {
        Self {
            ops: Vec::new(),
            data: Vec::new(),
        }
    }

    fn push_word(&mut self, word: u32) {
        self.ops.push(word);
    }

    fn begin(&mut self, target: u32) {
        self.ops.clear();
        self.data.clear();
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
        while self.data.len() % 4 != 0 {
            self.data.push(0);
        }
        let offset = (DATA_BASE + self.data.len()) as u32;
        self.data.extend_from_slice(bytes);
        offset
    }

    fn fill(&mut self, x: i32, y: i32, w: u32, h: u32, color: u32) {
        self.push_op(op::FILL, &[x as u32, y as u32, w, h, color]);
    }

    fn copy(
        &mut self,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        source: u32,
        source_x: i32,
        source_y: i32,
    ) {
        self.push_op(
            op::COPY,
            &[
                x as u32,
                y as u32,
                w,
                h,
                source,
                source_x as u32,
                source_y as u32,
            ],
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

    fn finish(mut self) -> Vec<u32> {
        self.push_op(op::END, &[]);
        let data_base_words = DATA_BASE / 4;
        while self.ops.len() < data_base_words {
            self.ops.push(0);
        }
        while self.data.len() % 4 != 0 {
            self.data.push(0);
        }
        for chunk in self.data.chunks_exact(4) {
            self.ops
                .push(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        self.ops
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_uses_local_minute_of_day() {
        assert_eq!(local_minute(0, 0), 0);
        // 1970-01-01 00:00 UTC at UTC-5 is 19:00 on the previous day.
        assert_eq!(local_minute(0, -300), 19 * 60);
        assert_eq!(format_clock(9 * 60 + 5), *b"09:05");
        assert_eq!(format_clock(23 * 60 + 59), *b"23:59");
    }

    #[test]
    fn service_creates_window_and_routes_key_event() {
        use sver_vm::Machine;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();

        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::WINDOW_CREATE;
        words[1] = 1;
        words[3] = (100u32 << 16) | 200;
        words[4] = 4;
        words[5] = 42;
        words[REQUEST_HEADER_WORDS] = u32::from_le_bytes(*b"Test");
        for (index, &word) in words.iter().enumerate() {
            machine
                .bus
                .write_ram32(request_addr + request_slot_offset(0) + index as u32 * 4, word)
                .unwrap();
        }
        machine
            .bus
            .write_ram32(request_addr + (RING_WRITE as u32) * 4, 1)
            .unwrap();

        assert!(ui.service(&mut machine.bus, 0));
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();
        assert_ne!(handle, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_TOKEN as u32) * 4)
                .unwrap(),
            42
        );
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_READ as u32) * 4)
                .unwrap(),
            1
        );
        // The desktop is drawn and the window is composited on the screen.
        assert_eq!(machine.bus.display().gray_pixel(1, 1), Some(2));
        assert_eq!(machine.bus.display().gray_pixel(45, 45), Some(13));

        let key = sver_vm::input::key_event('a' as u32, 0, 0);
        machine.bus.push_key_event(key);
        let _ = ui.service(&mut machine.bus, 0);
        let slot = event_addr + event_slot_offset(0);
        assert_eq!(machine.bus.read_ram32(slot).unwrap(), handle);
        assert_eq!(machine.bus.read_ram32(slot + 4).unwrap(), WINDOW_EVENT_KEY);
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), key);

        let mut close = [0u32; REQUEST_WORDS];
        close[0] = request::WINDOW_CLOSE;
        close[2] = handle;
        for (index, &word) in close.iter().enumerate() {
            machine
                .bus
                .write_ram32(
                    request_addr + request_slot_offset(1) + index as u32 * 4,
                    word,
                )
                .unwrap();
        }
        machine
            .bus
            .write_ram32(request_addr + (RING_WRITE as u32) * 4, 2)
            .unwrap();
        assert!(ui.service(&mut machine.bus, 0));
        assert_eq!(machine.bus.display().gray_pixel(45, 45), Some(2));
    }

    #[test]
    fn draw_list_places_text_data_after_the_ops() {
        let mut list = List::new();
        list.begin(SCREEN_SURFACE);
        list.text(0, 0, draw::gray(15), b"hi");
        let words = list.finish();
        assert_eq!(words[0], LIST_MAGIC);
        assert_eq!(words[1], LIST_VERSION);
        assert_eq!(words[2], SCREEN_SURFACE);
        // Header (4 words) + TEXT op (8 words) + END op (2 words).
        let offset = words[4 + 7 - 2] as usize;
        assert_eq!(offset, DATA_BASE);
        assert_eq!(words[DATA_BASE / 4], u32::from_le_bytes(*b"hi\0\0"));
    }
}
