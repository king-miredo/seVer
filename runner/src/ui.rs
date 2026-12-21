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
    ERR_BAD_COMMAND, WINDOW_EVENT_CLOSE, WINDOW_EVENT_KEY, WINDOW_EVENT_MOUSE, WINDOW_EVENT_PRESS,
};
use sver_vm::ui::{
    CONTROL_ID_MAX, CONTROL_MAX, CONTROL_TEXT_MAX, EVENT_SLOTS, EVENT_WORDS, REQUEST_HEADER_WORDS,
    REQUEST_SLOTS, REQUEST_TITLE_MAX, REQUEST_WORDS, RING_READ, RING_REPLY_TOKEN, RING_REPLY_VALUE,
    RING_WRITE, UI_EVENT_RING, UI_REQUEST_RING, control_kind, event_slot_offset, request,
    request_slot_offset,
};
use sver_vm::input::{
    event_character, event_code, event_flags, key_code, key_flag, mouse_button,
};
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

#[derive(Clone, Copy)]
struct Control {
    used: bool,
    kind: u32,
    id: u32,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    text: [u8; CONTROL_TEXT_MAX],
    text_len: usize,
}

impl Control {
    const fn empty() -> Self {
        Self {
            used: false,
            kind: 0,
            id: 0,
            x: 0,
            y: 0,
            w: 0,
            h: 0,
            text: [0; CONTROL_TEXT_MAX],
            text_len: 0,
        }
    }
}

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
    controls: [Control; CONTROL_MAX],
    focus_control: u32,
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
            controls: [Control::empty(); CONTROL_MAX],
            focus_control: 0,
        }
    }
}

/// Result of writing a request reply into the request ring header.
struct Reply {
    token: u32,
    value: u32,
}

impl Reply {
    fn none() -> Self {
        Self { token: 0, value: 0 }
    }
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
            let reply = self.handle_request(bus, event_addr, &words);
            let header = request_addr;
            ram_write(bus, header + (RING_REPLY_VALUE as u32) * 4, reply.value);
            if reply.token != 0 {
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
    ) -> Reply {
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
                Reply {
                    token,
                    value: created,
                }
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
                Reply::none()
            }
            request::WINDOW_CLOSE => {
                if let Some(index) = self.find_window(handle) {
                    self.close_window(bus, index);
                }
                let _ = event_addr;
                Reply::none()
            }
            request::WINDOW_PRESENT => {
                if self.find_window(handle).is_some() {
                    self.dirty = true;
                }
                Reply::none()
            }
            request::CONTROL_SET => {
                let arg0 = words[3];
                let kind = arg0 & 0xffff;
                let text_len = ((arg0 >> 16) as usize).min(CONTROL_TEXT_MAX);
                let id = words[4];
                let xy = words[5];
                let wh = words[6];
                let x = (xy & 0xffff) as i32;
                let y = (xy >> 16) as i32;
                let w = wh & 0xffff;
                let h = wh >> 16;
                let stage_pa = words[REQUEST_HEADER_WORDS];
                let mut value = 0u32;
                if let Some(index) = self.find_window(handle) {
                    let window = &mut self.windows[index];
                    let valid_kind = kind == control_kind::LABEL || kind == control_kind::BUTTON;
                    let fits = w > 0
                        && h > 0
                        && x as u32 + w <= window.client_w
                        && y as u32 + h <= window.client_h;
                    if valid_kind && id != 0 && id <= CONTROL_ID_MAX && fits {
                        let slot = find_control(window, id).or_else(|| free_control(window));
                        if let Some(slot) = slot {
                            let mut text = [0u8; CONTROL_TEXT_MAX];
                            if text_len > 0 {
                                ram_read_bytes(bus, stage_pa, &mut text[..text_len]);
                            }
                            let control = &mut window.controls[slot];
                            control.used = true;
                            control.kind = kind;
                            control.id = id;
                            control.x = x;
                            control.y = y;
                            control.w = w;
                            control.h = h;
                            control.text = text;
                            control.text_len = text_len;
                            if window.focus_control == id && kind != control_kind::BUTTON {
                                window.focus_control = 0;
                            }
                            self.dirty = true;
                            value = 1;
                        }
                    }
                }
                Reply {
                    token: 0,
                    value,
                }
            }
            request::CONTROL_REMOVE => {
                let id = words[3];
                let mut value = 0u32;
                if let Some(index) = self.find_window(handle) {
                    let window = &mut self.windows[index];
                    if let Some(slot) = find_control(window, id) {
                        window.controls[slot].used = false;
                        if window.focus_control == id {
                            window.focus_control = 0;
                        }
                        self.dirty = true;
                        value = 1;
                    }
                }
                Reply {
                    token: 0,
                    value,
                }
            }
            request::CONTROL_GET_TEXT => {
                let id = words[3];
                let cap = (words[4] as usize).min(CONTROL_TEXT_MAX);
                let stage_pa = words[5];
                let mut value = ERR_BAD_COMMAND;
                if let Some(index) = self.find_window(handle) {
                    let window = &self.windows[index];
                    if let Some(slot) = find_control(window, id) {
                        let control = &window.controls[slot];
                        let count = control.text_len.min(cap);
                        if count > 0 {
                            ram_write_bytes(bus, stage_pa, &control.text[..count]);
                        }
                        value = control.text_len as u32;
                    }
                }
                Reply {
                    token: 0,
                    value,
                }
            }
            request::CONTROL_SET_TEXT => {
                let id = words[3];
                let len = (words[4] as usize).min(CONTROL_TEXT_MAX);
                let stage_pa = words[5];
                let mut value = 0u32;
                if let Some(index) = self.find_window(handle) {
                    let window = &mut self.windows[index];
                    if let Some(slot) = find_control(window, id) {
                        let mut text = [0u8; CONTROL_TEXT_MAX];
                        if len > 0 {
                            ram_read_bytes(bus, stage_pa, &mut text[..len]);
                        }
                        let control = &mut window.controls[slot];
                        control.text = text;
                        control.text_len = len;
                        self.dirty = true;
                        value = 1;
                    }
                }
                Reply {
                    token: 0,
                    value,
                }
            }
            _ => Reply::none(),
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

    /// Topmost control under the client point `(client_x, client_y)`.
    fn control_at(&self, index: usize, client_x: i32, client_y: i32) -> Option<usize> {
        let window = &self.windows[index];
        (0..CONTROL_MAX).rev().find(|&slot| {
            let control = &window.controls[slot];
            control.used
                && client_x >= control.x
                && client_x < control.x + control.w as i32
                && client_y >= control.y
                && client_y < control.y + control.h as i32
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
                    let client_x = mx - (window.x + BORDER as i32);
                    let client_y = my - (window.y + TITLE_BAR_H as i32);
                    if let Some(slot) = self.control_at(index, client_x, client_y) {
                        let control = self.windows[index].controls[slot];
                        if control.kind == control_kind::BUTTON {
                            self.windows[index].focus_control = control.id;
                            self.dirty = true;
                            push_event(
                                bus,
                                event_addr,
                                window.handle,
                                [WINDOW_EVENT_PRESS, control.id, 1, 0],
                            );
                        }
                    }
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
                let focus_id = self.windows[index].focus_control;
                let mut activated = 0u32;
                if focus_id != 0 && event_flags(event) & key_flag::RELEASED == 0 {
                    if let Some(slot) = find_control(&self.windows[index], focus_id) {
                        let control = self.windows[index].controls[slot];
                        if control.kind == control_kind::BUTTON {
                            let code = event_code(event);
                            let character = event_character(event);
                            if code == key_code::ENTER || character == b' ' as u32 {
                                activated = focus_id;
                            }
                        }
                    }
                }
                if activated != 0 {
                    push_event(
                        bus,
                        event_addr,
                        handle,
                        [WINDOW_EVENT_PRESS, activated, 1, 0],
                    );
                } else {
                    push_event(bus, event_addr, handle, [WINDOW_EVENT_KEY, event, 0, 0]);
                }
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

fn find_control(window: &Window, id: u32) -> Option<usize> {
    (0..CONTROL_MAX).find(|&slot| {
        let control = &window.controls[slot];
        control.used && control.id == id
    })
}

fn free_control(window: &Window) -> Option<usize> {
    (0..CONTROL_MAX).find(|&slot| !window.controls[slot].used)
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

/// Copy bytes out of guest RAM starting at the word-aligned address `addr`.
fn ram_read_bytes(bus: &Bus, addr: u32, out: &mut [u8]) {
    for (index, slot) in out.iter_mut().enumerate() {
        let word_addr = addr + ((index as u32) & !3);
        let shift = ((index % 4) * 8) as u32;
        *slot = ((ram_read(bus, word_addr) >> shift) & 0xff) as u8;
    }
}

/// Copy bytes into guest RAM starting at the word-aligned address `addr`.
fn ram_write_bytes(bus: &mut Bus, addr: u32, bytes: &[u8]) {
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
    /// Word index of each TEXT op offset field and its data-relative offset.
    fixups: Vec<(usize, u32)>,
}

impl List {
    fn new() -> Self {
        Self {
            ops: Vec::new(),
            data: Vec::new(),
            fixups: Vec::new(),
        }
    }

    fn push_word(&mut self, word: u32) {
        self.ops.push(word);
    }

    fn begin(&mut self, target: u32) {
        self.ops.clear();
        self.data.clear();
        self.fixups.clear();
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
        let offset = self.data.len() as u32;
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
        // Fields are x, y, color, data offset, byte length, scale.
        let offset_word = self.ops.len() + 5;
        self.push_op(
            op::TEXT,
            &[x as u32, y as u32, color, offset, bytes.len() as u32, 1],
        );
        self.fixups.push((offset_word, offset));
    }

    /// Place the text data right after the ops and patch the data offsets.
    fn finish(mut self) -> Vec<u32> {
        self.push_op(op::END, &[]);
        let data_base_words = (self.ops.len() + 3) & !3;
        let data_base_bytes = (data_base_words * 4) as u32;
        for &(word, offset) in &self.fixups {
            self.ops[word] = data_base_bytes + offset;
        }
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

    let client_x = window.x + BORDER as i32;
    let client_y = window.y + TITLE_BAR_H as i32;
    list.copy(
        client_x,
        client_y,
        window.client_w,
        window.client_h,
        window.handle,
        0,
        0,
    );
    for control in &window.controls {
        if control.used {
            draw_control(list, window, control, focused);
        }
    }
}

fn draw_control(list: &mut List, window: &Window, control: &Control, window_focused: bool) {
    let x = window.x + BORDER as i32 + control.x;
    let y = window.y + TITLE_BAR_H as i32 + control.y;
    let text_y = y + (control.h.saturating_sub(16) / 2) as i32;
    match control.kind {
        control_kind::LABEL => {
            let max_chars = (control.w / 8) as usize;
            let len = control.text_len.min(max_chars);
            if len > 0 {
                list.text(x, text_y, draw::gray(0), &control.text[..len]);
            }
        }
        control_kind::BUTTON => {
            let focused = window_focused && window.focus_control == control.id;
            let border = draw::gray(if focused { 0 } else { 8 });
            let fill = draw::gray(if focused { 14 } else { 12 });
            list.fill(x, y, control.w, control.h, border);
            if control.w > 2 && control.h > 2 {
                list.fill(x + 1, y + 1, control.w - 2, control.h - 2, fill);
            }
            let padding = 4u32;
            let max_chars = (control.w.saturating_sub(padding + 4) / 8) as usize;
            let len = control.text_len.min(max_chars);
            if len > 0 {
                list.text(
                    x + padding as i32,
                    text_y,
                    draw::gray(0),
                    &control.text[..len],
                );
            }
        }
        _ => {}
    }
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
        // Header (4 words) + TEXT op (8 words) + END op (2 words) = 14 words,
        // padded to 16 words (64 bytes) before the text data.
        assert_eq!(words[4 + 5] as usize, 64);
        assert_eq!(words[16], u32::from_le_bytes(*b"hi\0\0"));
    }

    fn write_request(
        machine: &mut sver_vm::Machine,
        request_addr: u32,
        index: u32,
        words: &[u32; REQUEST_WORDS],
    ) {
        for (word_index, &word) in words.iter().enumerate() {
            machine
                .bus
                .write_ram32(
                    request_addr + request_slot_offset(index) + word_index as u32 * 4,
                    word,
                )
                .unwrap();
        }
        machine
            .bus
            .write_ram32(request_addr + (RING_WRITE as u32) * 4, index + 1)
            .unwrap();
    }

    fn write_stage_text(machine: &mut sver_vm::Machine, stage_addr: u32, text: &[u8]) {
        let mut words = [0u32; 64];
        for (index, &byte) in text.iter().enumerate() {
            words[index / 4] |= (byte as u32) << ((index % 4) * 8);
        }
        for (index, &word) in words.iter().enumerate() {
            machine
                .bus
                .write_ram32(stage_addr + index as u32 * 4, word)
                .unwrap();
        }
    }

    #[test]
    fn service_controls_text_and_button_press() {
        use sver_vm::Machine;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        assert!(ui.service(&mut machine.bus, 0));
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();
        assert_ne!(handle, 0);

        // Add a label and a button. Both requests use the stage buffer.
        write_stage_text(&mut machine, stage_addr, b"Hi");
        let mut set_label = [0u32; REQUEST_WORDS];
        set_label[0] = request::CONTROL_SET;
        set_label[1] = 1;
        set_label[2] = handle;
        set_label[3] = (2 << 16) | control_kind::LABEL;
        set_label[4] = 1;
        set_label[5] = (8 << 16) | 8;
        set_label[6] = (16 << 16) | 80;
        set_label[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_label);
        assert!(ui.service(&mut machine.bus, 0));
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );

        write_stage_text(&mut machine, stage_addr, b"Go");
        let mut set_button = [0u32; REQUEST_WORDS];
        set_button[0] = request::CONTROL_SET;
        set_button[1] = 1;
        set_button[2] = handle;
        set_button[3] = (2 << 16) | control_kind::BUTTON;
        set_button[4] = 2;
        set_button[5] = (32 << 16) | 8;
        set_button[6] = (20 << 16) | 80;
        set_button[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 2, &set_button);
        assert!(ui.service(&mut machine.bus, 0));
        // Window is at (40, 40); the button starts at client (8, 32).
        assert_eq!(machine.bus.display().gray_pixel(49, 88), Some(8));
        assert_eq!(machine.bus.display().gray_pixel(50, 89), Some(12));

        // A left click on the button sends a press event for control 2.
        machine.bus.set_mouse(54, 93, mouse_button::LEFT);
        assert!(ui.service(&mut machine.bus, 0));
        let slot = event_addr + event_slot_offset(0);
        assert_eq!(machine.bus.read_ram32(slot).unwrap(), handle);
        assert_eq!(machine.bus.read_ram32(slot + 4).unwrap(), WINDOW_EVENT_PRESS);
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), 2);
        assert_eq!(machine.bus.read_ram32(slot + 12).unwrap(), 1);
        machine.bus.set_mouse(54, 93, 0);
        let _ = ui.service(&mut machine.bus, 0);

        // Read the label text back through the stage buffer.
        let mut get_text = [0u32; REQUEST_WORDS];
        get_text[0] = request::CONTROL_GET_TEXT;
        get_text[1] = 1;
        get_text[2] = handle;
        get_text[3] = 1;
        get_text[4] = 16;
        get_text[5] = stage_addr;
        write_request(&mut machine, request_addr, 3, &get_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            2
        );
        assert_eq!(machine.bus.read_ram32(stage_addr).unwrap(), u32::from_le_bytes(*b"Hi\0\0"));

        // Change the label text and read it back.
        write_stage_text(&mut machine, stage_addr, b"Hello");
        let mut set_text = [0u32; REQUEST_WORDS];
        set_text[0] = request::CONTROL_SET_TEXT;
        set_text[1] = 1;
        set_text[2] = handle;
        set_text[3] = 1;
        set_text[4] = 5;
        set_text[5] = stage_addr;
        write_request(&mut machine, request_addr, 4, &set_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );
        write_request(&mut machine, request_addr, 5, &get_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            5
        );
        assert_eq!(machine.bus.read_ram32(stage_addr).unwrap(), u32::from_le_bytes(*b"Hell"));
        assert_eq!(machine.bus.read_ram32(stage_addr + 4).unwrap() & 0xff, b'o' as u32);

        // Remove the label; a read now reports a bad command.
        let mut remove = [0u32; REQUEST_WORDS];
        remove[0] = request::CONTROL_REMOVE;
        remove[1] = 1;
        remove[2] = handle;
        remove[3] = 1;
        write_request(&mut machine, request_addr, 6, &remove);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );
        write_request(&mut machine, request_addr, 7, &get_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            ERR_BAD_COMMAND
        );
    }
}
