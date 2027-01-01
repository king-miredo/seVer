use super::*;

impl UiService {
    /// Topmost visible control under the client point `(client_x, client_y)`.
    pub(super) fn  control_at(&self, index: usize, client_x: i32, client_y: i32) -> Option<usize> {
        let window = &self.windows[index];
        (0..CONTROL_MAX).rev().find(|&slot| {
            let control = &window.controls[slot];
            control.used
                && control_visible(window, control)
                && client_x >= control.x
                && client_x < control.x + control.w as i32
                && client_y >= control.y
                && client_y < control.y + control.h as i32
        })
    }

    /// Start a resize drag for window `index` with the pointer at `(mx, my)`
    /// on `edges`.
    pub(super) fn  begin_resize(&mut self, index: usize, edges: u32, mx: i32, my: i32) {
        self.focus_window(index);
        let window = self.windows[index];
        self.resize_handle = window.handle;
        self.resize_edges = edges;
        self.resize_start_mx = mx;
        self.resize_start_my = my;
        self.resize_start_x = window.x;
        self.resize_start_y = window.y;
        self.resize_start_cw = window.client_w;
        self.resize_start_ch = window.client_h;
        self.drag_handle = 0;
        self.mouse_capture = 0;
    }

    /// Apply the active resize drag at pointer `(mx, my)`.
    pub(super) fn  update_resize(&mut self, bus: &mut Bus, event_addr: u32, mx: i32, my: i32) {
        let handle = self.resize_handle;
        if handle == 0 {
            return;
        }
        let Some(index) = self.find_window(handle) else {
            self.resize_handle = 0;
            return;
        };
        let theme = self.theme;
        let screen_w = bus.display().width() as i32;
        let usable_h = bus.display().height().saturating_sub(theme.taskbar_h) as i32;
        let window = self.windows[index];
        let edges = self.resize_edges;
        let dx = mx - self.resize_start_mx;
        let dy = my - self.resize_start_my;
        let min_w = window.min_w.max(1) as i32;
        let min_h = window.min_h.max(1) as i32;
        let start_cw = self.resize_start_cw as i32;
        let start_ch = self.resize_start_ch as i32;
        let chrome_w = (theme.left() + theme.right()) as i32;
        let chrome_h = (theme.top() + theme.bottom()) as i32
            + if window.has_menubar() {
                MENUBAR_H as i32
            } else {
                0
            };
        let mut cw = start_cw;
        let mut ch = start_ch;
        let mut x = self.resize_start_x;
        let mut y = self.resize_start_y;
        if edges & anchor::RIGHT != 0 {
            let max_cw = (screen_w - self.resize_start_x - chrome_w).max(min_w);
            cw = (start_cw + dx).clamp(min_w, max_cw);
        } else if edges & anchor::LEFT != 0 {
            let max_cw = (self.resize_start_x + start_cw).max(min_w);
            cw = (start_cw - dx).clamp(min_w, max_cw);
            x = self.resize_start_x + (start_cw - cw);
        }
        if edges & anchor::BOTTOM != 0 {
            let max_ch = (usable_h - self.resize_start_y - chrome_h).max(min_h);
            ch = (start_ch + dy).clamp(min_h, max_ch);
        } else if edges & anchor::TOP != 0 {
            let max_ch = (self.resize_start_y + start_ch).max(min_h);
            ch = (start_ch - dy).clamp(min_h, max_ch);
            y = self.resize_start_y + (start_ch - ch);
        }
        let cw = cw as u32;
        let ch = ch as u32;
        if cw == window.client_w && ch == window.client_h && x == window.x && y == window.y {
            return;
        }
        self.apply_client_size(bus, event_addr, index, x, y, cw, ch);
    }

    /// Set a window position and client size, resize its surface, apply
    /// anchors and container layout, and send `WINDOW_EVENT_RESIZE`.
    pub(super) fn  apply_client_size(
        &mut self,
        bus: &mut Bus,
        event_addr: u32,
        index: usize,
        x: i32,
        y: i32,
        cw: u32,
        ch: u32,
    ) {
        let theme = self.theme;
        let (old_cw, old_ch, handle) = {
            let window = &mut self.windows[index];
            let old_cw = window.client_w;
            let old_ch = window.client_h;
            window.x = x;
            window.y = y;
            window.client_w = cw;
            window.client_h = ch;
            window.sync_outer(&theme);
            if old_cw != cw || old_ch != ch {
                apply_anchors(window, old_cw, old_ch, cw, ch);
                relayout_window(window);
            }
            (old_cw, old_ch, window.handle)
        };
        if old_cw != cw || old_ch != ch {
            bus.ui_resize_surface(handle, cw, ch);
            self.adjust_scrolls_after_resize(handle);
            push_event(bus, event_addr, handle, [WINDOW_EVENT_RESIZE, cw, ch, 0]);
        }
        self.dirty = true;
    }

    /// Keep terminal, text area, list and scroll area views valid after a
    /// client resize changed their visible size.
    fn adjust_scrolls_after_resize(&mut self, handle: u32) {
        let Some(index) = self.find_window(handle) else {
            return;
        };
        let window = &self.windows[index];
        for terminal in self.terminals.iter_mut().filter(|t| t.window == handle) {
            if let Some(slot) = find_control(window, terminal.control) {
                let control = &window.controls[slot];
                adjust_terminal_scroll(
                    terminal,
                    text_area_rows(control.h),
                    text_area_cols(control.w),
                );
            }
        }
        for area in self.text_areas.iter_mut().filter(|a| a.window == handle) {
            if let Some(slot) = find_control(window, area.control) {
                let control = &window.controls[slot];
                adjust_text_area_scroll(
                    area,
                    text_area_rows(control.h),
                    text_area_cols(control.w),
                );
            }
        }
        for list in self.lists.iter_mut().filter(|l| l.window == handle) {
            if let Some(slot) = find_control(window, list.control) {
                let control = &window.controls[slot];
                adjust_list_scroll(list, list_visible_rows(control.h));
            }
        }
        for state in self.scrolls.iter_mut().filter(|s| s.window == handle) {
            if let Some(slot) = find_control(window, state.control) {
                let control = &window.controls[slot];
                let max_top = state.content_h.saturating_sub(scroll_view_h(control.h));
                state.top = state.top.min(max_top);
            }
        }
    }

    /// Left/Right/Home/End on a focused tab control. Moves the active page
    /// by one page or to the first or last page, and queues
    /// `WINDOW_EVENT_PAGE` when the page changes. Returns true when the key
    /// changed the page.
    pub(super) fn  handle_tab_key(
        &mut self,
        index: usize,
        slot: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) -> bool {
        if event_flags(event) & (key_flag::CTRL | key_flag::ALT) != 0 {
            return false;
        }
        let code = event_code(event);
        let (handle, control_id, page) = {
            let window = &self.windows[index];
            if window.page_count == 0 {
                return false;
            }
            let control_id = window.controls[slot].id;
            let target = match window.page_index(window.active_page) {
                Some(current) => match code {
                    key_code::LEFT => current.checked_sub(1),
                    key_code::RIGHT => {
                        if current + 1 < window.page_count {
                            Some(current + 1)
                        } else {
                            None
                        }
                    }
                    key_code::HOME => Some(0),
                    key_code::END => Some(window.page_count - 1),
                    _ => return false,
                },
                None => match code {
                    key_code::LEFT | key_code::RIGHT | key_code::HOME => Some(0),
                    key_code::END => Some(window.page_count - 1),
                    _ => return false,
                },
            };
            let Some(target) = target else {
                return false;
            };
            (window.handle, control_id, window.pages[target].id)
        };
        if !self.set_active_page(index, page) {
            return false;
        }
        push_event(
            bus,
            event_addr,
            handle,
            [WINDOW_EVENT_PAGE, page, control_id, 0],
        );
        true
    }

    pub(super) fn  focus_window(&mut self, index: usize) {
        let handle = self.windows[index].handle;
        let z = self.next_z;
        self.next_z = z.wrapping_add(1);
        self.windows[index].z = z;
        self.focused = handle;
        self.dirty = true;
    }

    pub(super) fn  top_window_at(&self, x: i32, y: i32) -> Option<usize> {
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

    /// True when `(mx, my)` is over the close box of the topmost window.
    pub(super) fn  pointer_on_close_box(&self, mx: i32, my: i32) -> bool {
        if self.notice.is_some() || self.launcher.is_some() || self.menu.is_some() {
            return false;
        }
        let Some(index) = self.top_window_at(mx, my) else {
            return false;
        };
        let window = &self.windows[index];
        if self.has_open_dialog(window.handle) {
            return false;
        }
        let focused = self.focused == window.handle;
        window.in_close_box(&self.theme, focused, mx, my)
    }

    pub(super) fn  mouse_target(&self, mx: i32, my: i32) -> Option<usize> {
        if self.drag_handle != 0 || self.resize_handle != 0 {
            return None;
        }
        if self.focused != 0 && self.has_open_dialog(self.focused) {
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
        let client_x = window.client_left(&self.theme);
        let client_y = window.client_top(&self.theme);
        if mx < client_x
            || mx >= client_x + window.client_w as i32
            || my < client_y
            || my >= client_y + window.client_h as i32
        {
            return None;
        }
        Some(index)
    }

    pub(super) fn  poll_input(&mut self, bus: &mut Bus, event_addr: u32) {
        // Process each queued button change first, so a fast click keeps its
        // press and release even when both happened between host frames.
        while let Some((mouse_x, mouse_y, raw_buttons)) = bus.take_mouse_sample() {
            self.poll_mouse_sample(bus, event_addr, mouse_x, mouse_y, raw_buttons);
        }
        let (mouse_x, mouse_y, raw_buttons) = bus.ui_mouse();
        self.poll_mouse_sample(bus, event_addr, mouse_x, mouse_y, raw_buttons);
        self.poll_wheel(bus, event_addr);

        loop {
            let event = bus.ui_take_key_event();
            if event == 0 {
                break;
            }
            if self.notice.is_some() {
                self.handle_notice_key(event, bus, event_addr);
                continue;
            }
            if self.launcher.is_some() {
                self.handle_launcher_key(event, bus, event_addr);
                continue;
            }
            if self.menu.is_some() {
                self.handle_menu_key(event, bus, event_addr);
                continue;
            }
            if let Some(index) = self.find_window(self.focused) {
                let handle = self.windows[index].handle;
                if let Some(dialog_index) = self.dialog_index_for_window(handle) {
                    self.handle_dialog_key(dialog_index, event, bus, event_addr);
                    continue;
                }
                if let Some(file_index) = self.file_dialog_index_for_window(handle) {
                    self.handle_file_dialog_key(file_index, event, bus, event_addr);
                    continue;
                }
                let tab_flags = event_flags(event);
                if tab_flags & key_flag::RELEASED == 0
                    && event_code(event) == key_code::TAB
                    && tab_flags & (key_flag::CTRL | key_flag::ALT) == 0
                {
                    self.focus_step(index, tab_flags & key_flag::SHIFT != 0);
                    continue;
                }
                let focus_id = self.windows[index].focus_control;
                let mut consumed = false;
                if focus_id != 0 && event_flags(event) & key_flag::RELEASED == 0 {
                    if let Some(slot) = find_control(&self.windows[index], focus_id) {
                        let kind = self.windows[index].controls[slot].kind;
                        if kind == control_kind::TEXT_FIELD {
                            consumed = self.handle_text_key(index, slot, event, bus, event_addr);
                        } else if kind == control_kind::TEXT_AREA {
                            consumed =
                                self.handle_text_area_key(index, slot, event, bus, event_addr);
                        } else if kind == control_kind::TERMINAL {
                            consumed =
                                self.handle_terminal_key(index, slot, event, bus, event_addr);
                        } else if kind == control_kind::LIST {
                            consumed = self.handle_list_key(index, slot, event, bus, event_addr);
                        } else if kind == control_kind::SCROLL_AREA {
                            consumed =
                                self.handle_scroll_area_key(index, slot, event, bus, event_addr);
                        } else if kind == control_kind::BUTTON {
                            let code = event_code(event);
                            let character = event_character(event);
                            if code == key_code::ENTER || character == b' ' as u32 {
                                push_event(
                                    bus,
                                    event_addr,
                                    handle,
                                    [WINDOW_EVENT_PRESS, focus_id, 1, 0],
                                );
                                consumed = true;
                            }
                        } else if kind == control_kind::CHECKBOX || kind == control_kind::RADIO {
                            let code = event_code(event);
                            let character = event_character(event);
                            if code == key_code::ENTER || character == b' ' as u32 {
                                self.press_check_control(index, slot, bus, event_addr);
                                consumed = true;
                            }
                        } else if kind == control_kind::TAB {
                            consumed = self.handle_tab_key(index, slot, event, bus, event_addr);
                        } else if kind == control_kind::SLIDER {
                            let code = event_code(event);
                            let flags = event_flags(event);
                            if flags & (key_flag::CTRL | key_flag::ALT) == 0 {
                                let window = &mut self.windows[index];
                                let handle = window.handle;
                                let control = &mut window.controls[slot];
                                let old = control.slider_value;
                                let value = match code {
                                    key_code::LEFT => old.saturating_sub(1).max(control.slider_min),
                                    key_code::RIGHT => (old + 1).min(control.slider_max),
                                    key_code::HOME => control.slider_min,
                                    key_code::END => control.slider_max,
                                    _ => old,
                                };
                                if value != old {
                                    control.slider_value = value;
                                    self.dirty = true;
                                    push_event(
                                        bus,
                                        event_addr,
                                        handle,
                                        [WINDOW_EVENT_CHANGE, focus_id, value, 0],
                                    );
                                    consumed = true;
                                }
                            }
                        }
                    }
                }
                if !consumed {
                    push_event(bus, event_addr, handle, [WINDOW_EVENT_KEY, event, 0, 0]);
                }
            }
        }
    }

    /// Scroll the surface under the pointer by the queued mouse wheel steps.
    /// Lists, text areas, terminals, the file dialog list and the launcher
    /// scroll by `WHEEL_STEP` rows per notch; scroll areas scroll by
    /// `WHEEL_STEP` keyboard steps. Other native controls swallow the wheel.
    /// Over the client background the window gets a `WINDOW_EVENT_WHEEL`.
    pub(super) fn  poll_wheel(&mut self, bus: &mut Bus, event_addr: u32) {
        let delta = bus.take_wheel_delta();
        if delta == 0 {
            return;
        }
        if self.notice.is_some() || self.menu.is_some() {
            return;
        }
        let (mouse_x, mouse_y, _) = bus.ui_mouse();
        let (mx, my) = (mouse_x as i32, mouse_y as i32);
        if self.launcher.is_some() {
            self.scroll_launcher_wheel(delta, mx, my);
            return;
        }
        // A file dialog is modal for its window. The wheel scrolls its list
        // when the pointer is over the list.
        if !self.file_dialogs.is_empty() {
            for index in 0..self.file_dialogs.len() {
                let layout = self.file_dialog_layout(&self.file_dialogs[index]);
                let over_list = mx >= layout.list_x
                    && mx < layout.list_x + layout.list_w as i32
                    && my >= layout.list_y
                    && my < layout.list_y + layout.list_h as i32;
                if !over_list {
                    continue;
                }
                let dialog = &mut self.file_dialogs[index];
                let max_top = dialog.entries.len().saturating_sub(FILE_DIALOG_ROWS);
                let step = delta.unsigned_abs() as usize * WHEEL_STEP;
                let top = if delta > 0 {
                    dialog.top.saturating_sub(step)
                } else {
                    (dialog.top + step).min(max_top)
                };
                if top != dialog.top {
                    dialog.top = top;
                    self.dirty = true;
                }
                return;
            }
            return;
        }
        let Some(index) = self.top_window_at(mx, my) else {
            return;
        };
        let theme = self.theme;
        let window = self.windows[index];
        if self.has_open_dialog(window.handle) {
            return;
        }
        let client_x = mx - window.client_left(&theme);
        let client_y = my - window.client_top(&theme);
        if client_x < 0
            || client_y < 0
            || client_x >= window.client_w as i32
            || client_y >= window.client_h as i32
        {
            return;
        }
        let Some(slot) = self.control_at(index, client_x, client_y) else {
            push_event(
                bus,
                event_addr,
                window.handle,
                [
                    WINDOW_EVENT_WHEEL,
                    client_x as u32,
                    client_y as u32,
                    delta as u32,
                ],
            );
            return;
        };
        let control = window.controls[slot];
        let handle = window.handle;
        let step = delta.unsigned_abs() as usize * WHEEL_STEP;
        match control.kind {
            control_kind::TERMINAL => {
                let pos = ensure_terminal(&mut self.terminals, handle, control.id);
                let rows = text_area_rows(control.h);
                let cols = text_area_cols(control.w);
                let terminal = &mut self.terminals[pos];
                let combined = terminal.combined();
                let total = text_area_line_count(&combined, cols);
                let max_top = total.saturating_sub(rows);
                let top = if delta > 0 {
                    terminal.top_line.saturating_sub(step)
                } else {
                    (terminal.top_line + step).min(max_top)
                };
                if top != terminal.top_line {
                    terminal.top_line = top;
                    terminal.follow = top >= max_top;
                    self.dirty = true;
                }
            }
            control_kind::LIST => {
                if let Some(list) = self
                    .lists
                    .iter_mut()
                    .find(|list| list.window == handle && list.control == control.id)
                {
                    let visible = list_visible_rows(control.h);
                    let max_top = list.items.len().saturating_sub(visible);
                    let top = if delta > 0 {
                        list.top.saturating_sub(step)
                    } else {
                        (list.top + step).min(max_top)
                    };
                    if top != list.top {
                        list.top = top;
                        self.dirty = true;
                    }
                }
            }
            control_kind::SCROLL_AREA => {
                let page = scroll_view_h(control.h).max(1);
                let pixel_step = (step as u32).saturating_mul(SCROLL_STEP);
                if let Some(state) = self
                    .scrolls
                    .iter_mut()
                    .find(|state| state.window == handle && state.control == control.id)
                {
                    let max_top = state.content_h.saturating_sub(page);
                    let top = if delta > 0 {
                        state.top.saturating_sub(pixel_step)
                    } else {
                        (state.top + pixel_step).min(max_top)
                    };
                    if top != state.top {
                        state.top = top;
                        self.dirty = true;
                        push_event(
                            bus,
                            event_addr,
                            handle,
                            [WINDOW_EVENT_SCROLL, control.id, top, 0],
                        );
                    }
                }
            }
            control_kind::TEXT_AREA => {
                let rows = text_area_rows(control.h);
                let cols = text_area_cols(control.w);
                if let Some(area) = self
                    .text_areas
                    .iter_mut()
                    .find(|area| area.window == handle && area.control == control.id)
                {
                    let max_top = text_area_line_count(&area.text, cols).saturating_sub(rows);
                    let top = if delta > 0 {
                        area.top_line.saturating_sub(step)
                    } else {
                        (area.top_line + step).min(max_top)
                    };
                    if top != area.top_line {
                        area.top_line = top;
                        self.dirty = true;
                    }
                }
            }
            _ => {}
        }
    }

    /// Apply one mouse sample (position and button bits) to the windows,
    /// controls and input events.
    pub(super) fn  poll_mouse_sample(
        &mut self,
        bus: &mut Bus,
        event_addr: u32,
        mouse_x: u32,
        mouse_y: u32,
        raw_buttons: u32,
    ) {
        let mx = mouse_x as i32;
        let my = mouse_y as i32;
        let buttons = raw_buttons & 0x7;
        let left = buttons & mouse_button::LEFT != 0;
        let changed = mx != self.prev_x || my != self.prev_y || buttons != self.prev_buttons;
        if changed
            && (self.pointer_on_close_box(self.prev_x, self.prev_y)
                || self.pointer_on_close_box(mx, my))
        {
            self.dirty = true;
        }
        let screen_h = bus.display().height() as i32;
        if self.notice.is_some() {
            if left && !self.prev_left {
                self.handle_notice_click(mx, my, bus, event_addr);
            }
            self.prev_left = left;
            self.prev_x = mx;
            self.prev_y = my;
            self.prev_buttons = buttons;
            return;
        }
        if self.launcher.is_some() {
            if left && !self.prev_left {
                self.handle_launcher_click(mx, my, bus, event_addr);
            }
            self.prev_left = left;
            self.prev_x = mx;
            self.prev_y = my;
            self.prev_buttons = buttons;
            return;
        }
        // Keyboard selection stays when the mouse does not move.
        if self.menu.is_some() && changed {
            self.update_menu_hover(mx, my);
        }
        // Moving onto another title of the open window menu bar switches the
        // open menu, as on common desktops.
        if let Some(MenuSource::Window {
            window: open_window,
            menu: open_menu,
        }) = self.menu.as_ref().map(|menu| menu.source)
        {
            if let Some((index, menu_index)) = self.menubar_hit(mx, my) {
                if self.windows[index].handle == open_window && menu_index != open_menu {
                    self.open_window_menu(index, menu_index);
                }
            }
        }
        let title_click = if left && !self.prev_left {
            self.menubar_hit(mx, my)
        } else {
            None
        };

        let dialog_click = if left && !self.prev_left {
            self.dialog_hit(mx, my)
        } else {
            None
        };
        let file_dialog_click = if left && !self.prev_left && dialog_click.is_none() {
            self.file_dialog_hit(mx, my)
        } else {
            None
        };
        let mut menu_click_handled = false;
        if self.menu.is_some() && left && !self.prev_left {
            menu_click_handled = true;
            if let Some((window_index, menu_index)) = title_click {
                let same = matches!(
                    self.menu.as_ref().map(|menu| menu.source),
                    Some(MenuSource::Window { window, menu })
                        if window == self.windows[window_index].handle && menu == menu_index
                );
                if same {
                    self.menu = None;
                    self.dirty = true;
                } else {
                    self.open_window_menu(window_index, menu_index);
                }
            } else if let Some(sub_row) = self.submenu_item_at(mx, my) {
                let action = self
                    .menu
                    .as_ref()
                    .and_then(|menu| menu.submenu.as_ref())
                    .and_then(|sub| sub.items.get(sub_row))
                    .and_then(|item| item.action);
                if let Some(action) = action {
                    self.menu = None;
                    self.dirty = true;
                    self.invoke_menu_action(action, bus, event_addr);
                }
            } else {
                let row = self.menu_item_at(mx, my);
                let has_submenu = row
                    .map(|index| {
                        self.menu
                            .as_ref()
                            .map(|menu| !menu.items[index].submenu.is_empty())
                            .unwrap_or(false)
                    })
                    .unwrap_or(false);
                if has_submenu {
                    let index = row.unwrap_or(0);
                    self.open_submenu(index);
                } else {
                    let action = row.and_then(|index| {
                        self.menu
                            .as_ref()
                            .and_then(|menu| menu.items.get(index))
                            .and_then(|item| item.action)
                    });
                    self.menu = None;
                    self.dirty = true;
                    if let Some(action) = action {
                        self.invoke_menu_action(action, bus, event_addr);
                    }
                }
            }
        } else if let Some((dialog_index, hit)) = dialog_click {
            let owner = self.dialogs[dialog_index].window;
            if let Some(index) = self.find_window(owner) {
                self.focus_window(index);
            }
            if let Some(hit) = hit {
                self.handle_dialog_click(bus, event_addr, dialog_index, hit, mx);
            }
        } else if let Some((file_index, hit)) = file_dialog_click {
            let owner = self.file_dialogs[file_index].window;
            if let Some(index) = self.find_window(owner) {
                self.focus_window(index);
            }
            self.handle_file_dialog_click(bus, event_addr, file_index, hit);
        } else if left && !self.prev_left {
            self.mouse_capture = 0;
            let theme = self.theme;
            let bar_y = screen_h - theme.taskbar_h as i32;
            if my >= bar_y {
                if self.taskbar_apps_at(mx, my) {
                    self.open_sever_menu();
                } else if let Some(index) = self.taskbar_button_at(mx, my) {
                    self.focus_window(index);
                }
            } else if let Some(index) = self.top_window_at(mx, my) {
                let window = self.windows[index];
                let edges = if self.has_open_dialog(window.handle) {
                    0
                } else {
                    window.resize_edges_at(&theme, mx, my)
                };
                let focused = self.focused == window.handle;
                let in_close = window.in_close_box(&theme, focused, mx, my);
                if edges != 0 {
                    self.begin_resize(index, edges, mx, my);
                } else if let Some((window_index, menu_index)) = title_click {
                    self.open_window_menu(window_index, menu_index);
                } else if in_close {
                    self.focus_window(index);
                    let handle = self.windows[index].handle;
                    push_event(bus, event_addr, handle, [WINDOW_EVENT_CLOSE, 0, 0, 0]);
                } else if self.has_open_dialog(window.handle) {
                    self.focus_window(index);
                } else if my < window.menubar_top(&theme) {
                    self.focus_window(index);
                    self.drag_handle = window.handle;
                    self.drag_dx = mx - window.x;
                    self.drag_dy = my - window.y;
                } else {
                    self.focus_window(index);
                    self.mouse_capture = window.handle;
                    let client_x = mx - window.client_left(&theme);
                    let client_y = my - window.client_top(&theme);
                    if let Some(slot) = self.control_at(index, client_x, client_y) {
                        let control = self.windows[index].controls[slot];
                        let no_focus = control.flags & control_flag::NO_FOCUS != 0;
                        match control.kind {
                            control_kind::BUTTON | control_kind::TEXT_FIELD => {
                                let window = &mut self.windows[index];
                                let handle = window.handle;
                                if !no_focus {
                                    window.focus_control = control.id;
                                }
                                if control.kind == control_kind::TEXT_FIELD && !no_focus {
                                    let cols = text_field_cols(control.w);
                                    let caret = text_field_caret_at(&control, client_x, cols);
                                    let field = &mut window.controls[slot];
                                    field.caret = caret;
                                    field.anchor = caret;
                                    self.text_drag = handle;
                                    self.text_drag_control = control.id;
                                }
                                self.dirty = true;
                                // A click on a text field only focuses it. Enter
                                // in the field sends the press event.
                                if control.kind == control_kind::BUTTON {
                                    push_event(
                                        bus,
                                        event_addr,
                                        handle,
                                        [WINDOW_EVENT_PRESS, control.id, 1, 0],
                                    );
                                }
                            }
                            control_kind::TAB => {
                                let tab_window = &self.windows[index];
                                let tab_page =
                                    tab_at(tab_window, &tab_window.controls[slot], client_x, client_y);
                                if let Some(page) = tab_page {
                                    if page != tab_window.active_page
                                        && self.set_active_page(index, page)
                                    {
                                        let handle = self.windows[index].handle;
                                        if !no_focus {
                                            self.focus_control_slot(index, slot);
                                        }
                                        self.dirty = true;
                                        push_event(
                                            bus,
                                            event_addr,
                                            handle,
                                            [WINDOW_EVENT_PAGE, page, control.id, 0],
                                        );
                                    }
                                }
                            }
                            control_kind::CHECKBOX | control_kind::RADIO => {
                                if !no_focus {
                                    self.focus_control_slot(index, slot);
                                }
                                self.press_check_control(index, slot, bus, event_addr);
                            }
                            control_kind::SLIDER => {
                                let window = &mut self.windows[index];
                                let handle = window.handle;
                                if !no_focus {
                                    window.focus_control = control.id;
                                }
                                self.mouse_capture = handle;
                                self.slider_drag = handle;
                                self.slider_drag_control = control.id;
                                let value = slider_value_at(
                                    control.x,
                                    control.w,
                                    client_x,
                                    control.slider_min,
                                    control.slider_max,
                                );
                                let slot_value = &mut window.controls[slot];
                                if slot_value.slider_value != value {
                                    slot_value.slider_value = value;
                                    self.dirty = true;
                                    push_event(
                                        bus,
                                        event_addr,
                                        handle,
                                        [WINDOW_EVENT_CHANGE, control.id, value, 0],
                                    );
                                }
                            }
                            control_kind::TEXT_AREA => {
                                let window = &mut self.windows[index];
                                let handle = window.handle;
                                if !no_focus {
                                    window.focus_control = control.id;
                                }
                                let mut on_scrollbar = false;
                                if let Some(area_pos) = self.text_areas.iter().position(|area| {
                                    area.window == handle && area.control == control.id
                                }) {
                                    if let Some(sb) =
                                        text_area_scrollbar(&control, &self.text_areas[area_pos])
                                    {
                                        let sb_x =
                                            control.x + control.w as i32 - 1 - SCROLLBAR_W as i32;
                                        let sb_right = control.x + control.w as i32 - 1;
                                        if client_x >= sb_x && client_x < sb_right {
                                            on_scrollbar = true;
                                            let rel_y = client_y - control.y;
                                            let max_top = sb.max_top as usize;
                                            let area = &mut self.text_areas[area_pos];
                                            if rel_y >= sb.up_y
                                                && rel_y < sb.up_y + SCROLLBAR_BTN_H as i32
                                            {
                                                area.top_line = area.top_line.saturating_sub(1);
                                            } else if rel_y >= sb.down_y
                                                && rel_y < sb.down_y + SCROLLBAR_BTN_H as i32
                                            {
                                                area.top_line = (area.top_line + 1).min(max_top);
                                            } else if rel_y >= sb.thumb_y
                                                && rel_y < sb.thumb_y + sb.thumb_h as i32
                                            {
                                                self.scroll_drag = handle;
                                                self.scroll_drag_control = control.id;
                                                self.scroll_drag_offset = rel_y - sb.thumb_y;
                                            } else {
                                                let visible = sb.visible as usize;
                                                let top = area.top_line.min(max_top);
                                                area.top_line = if rel_y < sb.thumb_y {
                                                    top.saturating_sub(visible)
                                                } else {
                                                    (top + visible).min(max_top)
                                                };
                                            }
                                            self.dirty = true;
                                        }
                                    }
                                }
                                if !on_scrollbar && !no_focus {
                                    let rows = text_area_rows(self.windows[index].controls[slot].h);
                                    let cols = text_area_cols(self.windows[index].controls[slot].w);
                                    let pos = self.ensure_text_area(handle, control.id);
                                    let caret = text_area_caret_at(
                                        &self.text_areas[pos],
                                        &control,
                                        client_x,
                                        client_y,
                                    );
                                    let area = &mut self.text_areas[pos];
                                    area.caret = caret;
                                    area.anchor = caret;
                                    adjust_text_area_scroll(area, rows, cols);
                                    self.text_drag = handle;
                                    self.text_drag_control = control.id;
                                    self.dirty = true;
                                    push_event(
                                        bus,
                                        event_addr,
                                        handle,
                                        [WINDOW_EVENT_PRESS, control.id, 1, 0],
                                    );
                                }
                            }
                            control_kind::LIST => {
                                let window = &mut self.windows[index];
                                let handle = window.handle;
                                if !no_focus {
                                    window.focus_control = control.id;
                                }
                                if let Some(list_pos) = self.lists.iter().position(|list| {
                                    list.window == handle && list.control == control.id
                                }) {
                                    let mut on_scrollbar = false;
                                    if let Some(sb) =
                                        list_scrollbar(&control, &self.lists[list_pos])
                                    {
                                        let sb_x =
                                            control.x + control.w as i32 - 1 - SCROLLBAR_W as i32;
                                        let sb_right = control.x + control.w as i32 - 1;
                                        if client_x >= sb_x && client_x < sb_right {
                                            on_scrollbar = true;
                                            let rel_y = client_y - control.y;
                                            let max_top = sb.max_top as usize;
                                            if rel_y >= sb.up_y
                                                && rel_y < sb.up_y + SCROLLBAR_BTN_H as i32
                                            {
                                                let list = &mut self.lists[list_pos];
                                                let old = list.top;
                                                list.top = old.saturating_sub(1);
                                                if list.top != old {
                                                    self.dirty = true;
                                                }
                                            } else if rel_y >= sb.down_y
                                                && rel_y < sb.down_y + SCROLLBAR_BTN_H as i32
                                            {
                                                let list = &mut self.lists[list_pos];
                                                let old = list.top;
                                                list.top = (old + 1).min(max_top);
                                                if list.top != old {
                                                    self.dirty = true;
                                                }
                                            } else if rel_y >= sb.thumb_y
                                                && rel_y < sb.thumb_y + sb.thumb_h as i32
                                            {
                                                self.scroll_drag = handle;
                                                self.scroll_drag_control = control.id;
                                                self.scroll_drag_offset = rel_y - sb.thumb_y;
                                            } else {
                                                let list = &mut self.lists[list_pos];
                                                let old = list.top;
                                                let top = old.min(max_top);
                                                let visible = sb.visible as usize;
                                                list.top = if rel_y < sb.thumb_y {
                                                    top.saturating_sub(visible)
                                                } else {
                                                    (top + visible).min(max_top)
                                                };
                                                if list.top != old {
                                                    self.dirty = true;
                                                }
                                            }
                                        }
                                    }
                                    if !on_scrollbar {
                                        let list = &mut self.lists[list_pos];
                                        let rel = client_y - control.y - 1;
                                        if rel >= 0 && !list.items.is_empty() {
                                            let row = (rel as u32 / LIST_ROW_H) as usize;
                                            let item = list.top + row;
                                            if item < list.items.len() {
                                                let changed = item != list.selected;
                                                list.selected = item;
                                                adjust_list_scroll(
                                                    list,
                                                    list_visible_rows(control.h),
                                                );
                                                self.dirty = true;
                                                if changed {
                                                    push_event(
                                                        bus,
                                                        event_addr,
                                                        handle,
                                                        [
                                                            WINDOW_EVENT_SELECT,
                                                            control.id,
                                                            item as u32,
                                                            0,
                                                        ],
                                                    );
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            control_kind::SCROLL_AREA => {
                                let window = &mut self.windows[index];
                                let handle = window.handle;
                                if !no_focus {
                                    window.focus_control = control.id;
                                }
                                if let Some(state_pos) = self.scrolls.iter().position(|state| {
                                    state.window == handle && state.control == control.id
                                }) {
                                    let sb =
                                        scroll_area_scrollbar(&control, &self.scrolls[state_pos]);
                                    if let Some(sb) = sb {
                                        let sb_x =
                                            control.x + control.w as i32 - 1 - SCROLLBAR_W as i32;
                                        let sb_right = control.x + control.w as i32 - 1;
                                        if client_x >= sb_x && client_x < sb_right {
                                            let rel_y = client_y - control.y;
                                            let max_top = sb.max_top;
                                            let mut new_top: Option<u32> = None;
                                            if rel_y >= sb.up_y
                                                && rel_y < sb.up_y + SCROLLBAR_BTN_H as i32
                                            {
                                                let state = &self.scrolls[state_pos];
                                                let top = state.top.saturating_sub(SCROLL_STEP);
                                                if top != state.top {
                                                    new_top = Some(top);
                                                }
                                            } else if rel_y >= sb.down_y
                                                && rel_y < sb.down_y + SCROLLBAR_BTN_H as i32
                                            {
                                                let state = &self.scrolls[state_pos];
                                                let top = (state.top + SCROLL_STEP).min(max_top);
                                                if top != state.top {
                                                    new_top = Some(top);
                                                }
                                            } else if rel_y >= sb.thumb_y
                                                && rel_y < sb.thumb_y + sb.thumb_h as i32
                                            {
                                                self.scroll_drag = handle;
                                                self.scroll_drag_control = control.id;
                                                self.scroll_drag_offset = rel_y - sb.thumb_y;
                                            } else {
                                                let state = &self.scrolls[state_pos];
                                                let top = state.top.min(max_top);
                                                let top = if rel_y < sb.thumb_y {
                                                    top.saturating_sub(sb.visible)
                                                } else {
                                                    (top + sb.visible).min(max_top)
                                                };
                                                if top != state.top {
                                                    new_top = Some(top);
                                                }
                                            }
                                            if let Some(top) = new_top {
                                                self.scrolls[state_pos].top = top;
                                                self.dirty = true;
                                                push_event(
                                                    bus,
                                                    event_addr,
                                                    handle,
                                                    [WINDOW_EVENT_SCROLL, control.id, top, 0],
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                            control_kind::TERMINAL => {
                                let handle = self.windows[index].handle;
                                if !no_focus {
                                    self.windows[index].focus_control = control.id;
                                }
                                let mut on_scrollbar = false;
                                let pos = ensure_terminal(&mut self.terminals, handle, control.id);
                                if let Some(sb) = terminal_scrollbar(&control, &self.terminals[pos])
                                {
                                    let sb_x =
                                        control.x + control.w as i32 - 1 - SCROLLBAR_W as i32;
                                    let sb_right = control.x + control.w as i32 - 1;
                                    if client_x >= sb_x && client_x < sb_right {
                                        on_scrollbar = true;
                                        let rel_y = client_y - control.y;
                                        let max_top = sb.max_top as usize;
                                        let terminal = &mut self.terminals[pos];
                                        if rel_y >= sb.up_y
                                            && rel_y < sb.up_y + SCROLLBAR_BTN_H as i32
                                        {
                                            terminal.top_line = terminal.top_line.saturating_sub(1);
                                        } else if rel_y >= sb.down_y
                                            && rel_y < sb.down_y + SCROLLBAR_BTN_H as i32
                                        {
                                            terminal.top_line =
                                                (terminal.top_line + 1).min(max_top);
                                        } else if rel_y >= sb.thumb_y
                                            && rel_y < sb.thumb_y + sb.thumb_h as i32
                                        {
                                            self.scroll_drag = handle;
                                            self.scroll_drag_control = control.id;
                                            self.scroll_drag_offset = rel_y - sb.thumb_y;
                                        } else {
                                            let visible = sb.visible as usize;
                                            let top = terminal.top_line.min(max_top);
                                            terminal.top_line = if rel_y < sb.thumb_y {
                                                top.saturating_sub(visible)
                                            } else {
                                                (top + visible).min(max_top)
                                            };
                                        }
                                        let combined = terminal.combined();
                                        let cols = text_area_cols(control.w);
                                        let rows = text_area_rows(control.h);
                                        let max_top = text_area_line_count(&combined, cols)
                                            .saturating_sub(rows);
                                        let terminal = &mut self.terminals[pos];
                                        terminal.follow = terminal.top_line >= max_top;
                                        self.dirty = true;
                                    }
                                }
                                if !on_scrollbar && !no_focus {
                                    let index_byte = terminal_caret_at(
                                        &self.terminals[pos],
                                        &control,
                                        client_x,
                                        client_y,
                                    );
                                    let terminal = &mut self.terminals[pos];
                                    let out_len = terminal.output.len();
                                    if index_byte >= out_len {
                                        terminal.caret =
                                            (index_byte - out_len).min(terminal.input.len());
                                    }
                                    terminal.anchor = index_byte;
                                    terminal.sel_caret = index_byte;
                                    self.text_drag = handle;
                                    self.text_drag_control = control.id;
                                    self.dirty = true;
                                }
                            }
                            _ => {}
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
                    let taskbar_h = self.theme.taskbar_h as i32;
                    let window = &mut self.windows[index];
                    let old_x = window.x;
                    let old_y = window.y;
                    let (x, y) = clamp_window_position(
                        mx - dx,
                        my - dy,
                        window.w,
                        window.h,
                        screen_w,
                        screen_h - taskbar_h,
                    );
                    window.x = x;
                    window.y = y;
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

        if left && self.resize_handle != 0 {
            self.update_resize(bus, event_addr, mx, my);
        } else if !left {
            self.resize_handle = 0;
        }

        if left && self.scroll_drag != 0 {
            let handle = self.scroll_drag;
            let control_id = self.scroll_drag_control;
            let offset = self.scroll_drag_offset;
            if let Some(index) = self.find_window(handle) {
                let theme = self.theme;
                let window = self.windows[index];
                let client_y = my - window.client_top(&theme);
                if let Some(slot) = find_control(&window, control_id) {
                    let control = window.controls[slot];
                    if control.kind == control_kind::LIST {
                        let list_pos = self
                            .lists
                            .iter()
                            .position(|list| list.window == handle && list.control == control_id);
                        if let Some(list_pos) = list_pos {
                            let sb = list_scrollbar(&control, &self.lists[list_pos]);
                            if let Some(sb) = sb {
                                let track_range = sb.track_h.saturating_sub(sb.thumb_h);
                                if track_range > 0 {
                                    let rel_y = client_y - (control.y + sb.track_y) - offset;
                                    let clamped = rel_y.clamp(0, track_range as i32) as u64;
                                    let top = ((clamped * sb.max_top as u64
                                        + track_range as u64 / 2)
                                        / track_range as u64)
                                        .min(sb.max_top as u64)
                                        as usize;
                                    let list = &mut self.lists[list_pos];
                                    if list.top != top {
                                        list.top = top;
                                        self.dirty = true;
                                    }
                                }
                            }
                        }
                    } else if control.kind == control_kind::SCROLL_AREA {
                        let state_pos = self.scrolls.iter().position(|state| {
                            state.window == handle && state.control == control_id
                        });
                        if let Some(state_pos) = state_pos {
                            let sb = scroll_area_scrollbar(&control, &self.scrolls[state_pos]);
                            if let Some(sb) = sb {
                                let track_range = sb.track_h.saturating_sub(sb.thumb_h);
                                if track_range > 0 {
                                    let rel_y = client_y - (control.y + sb.track_y) - offset;
                                    let clamped = rel_y.clamp(0, track_range as i32) as u64;
                                    let new_top = ((clamped * sb.max_top as u64
                                        + track_range as u64 / 2)
                                        / track_range as u64)
                                        .min(sb.max_top as u64)
                                        as u32;
                                    let changed = self.scrolls[state_pos].top != new_top;
                                    if changed {
                                        self.scrolls[state_pos].top = new_top;
                                        self.dirty = true;
                                    }
                                    if changed {
                                        push_event(
                                            bus,
                                            event_addr,
                                            handle,
                                            [WINDOW_EVENT_SCROLL, control_id, new_top, 0],
                                        );
                                    }
                                }
                            }
                        }
                    } else if control.kind == control_kind::TEXT_AREA {
                        let area_pos = self
                            .text_areas
                            .iter()
                            .position(|area| area.window == handle && area.control == control_id);
                        if let Some(area_pos) = area_pos {
                            let sb = text_area_scrollbar(&control, &self.text_areas[area_pos]);
                            if let Some(sb) = sb {
                                let track_range = sb.track_h.saturating_sub(sb.thumb_h);
                                if track_range > 0 {
                                    let rel_y = client_y - (control.y + sb.track_y) - offset;
                                    let clamped = rel_y.clamp(0, track_range as i32) as u64;
                                    let top = ((clamped * sb.max_top as u64
                                        + track_range as u64 / 2)
                                        / track_range as u64)
                                        .min(sb.max_top as u64)
                                        as usize;
                                    if self.text_areas[area_pos].top_line != top {
                                        self.text_areas[area_pos].top_line = top;
                                        self.dirty = true;
                                    }
                                }
                            }
                        }
                    } else if control.kind == control_kind::TERMINAL {
                        let pos = self.terminals.iter().position(|terminal| {
                            terminal.window == handle && terminal.control == control_id
                        });
                        if let Some(pos) = pos {
                            if let Some(sb) = terminal_scrollbar(&control, &self.terminals[pos]) {
                                let track_range = sb.track_h.saturating_sub(sb.thumb_h);
                                if track_range > 0 {
                                    let rel_y = client_y - (control.y + sb.track_y) - offset;
                                    let clamped = rel_y.clamp(0, track_range as i32) as u64;
                                    let top = ((clamped * sb.max_top as u64
                                        + track_range as u64 / 2)
                                        / track_range as u64)
                                        .min(sb.max_top as u64)
                                        as usize;
                                    let terminal = &mut self.terminals[pos];
                                    if terminal.top_line != top {
                                        terminal.top_line = top;
                                        terminal.follow = top >= sb.max_top as usize;
                                        self.dirty = true;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } else if !left && self.scroll_drag != 0 {
            self.scroll_drag = 0;
        }

        if left && self.slider_drag != 0 {
            let handle = self.slider_drag;
            let control_id = self.slider_drag_control;
            if let Some(index) = self.find_window(handle) {
                let theme = self.theme;
                let window = &mut self.windows[index];
                let client_x = mx - window.client_left(&theme);
                if let Some(slot) = find_control(window, control_id) {
                    let control = &mut window.controls[slot];
                    if control.kind == control_kind::SLIDER {
                        let value = slider_value_at(
                            control.x,
                            control.w,
                            client_x,
                            control.slider_min,
                            control.slider_max,
                        );
                        if control.slider_value != value {
                            control.slider_value = value;
                            self.dirty = true;
                            push_event(
                                bus,
                                event_addr,
                                handle,
                                [WINDOW_EVENT_CHANGE, control_id, value, 0],
                            );
                        }
                    }
                }
            }
        } else if !left && self.slider_drag != 0 {
            self.slider_drag = 0;
        }

        if left && self.dialog_drag != 0 {
            let handle = self.dialog_drag;
            let channel = self.dialog_drag_channel;
            if let Some(dialog_index) = self.dialog_index_for_window(handle) {
                if self.dialogs[dialog_index].kind == DIALOG_RGB_PICKER {
                    let layout = self.dialog_layout(&self.dialogs[dialog_index]);
                    let (sx, _sy, sw, _sh) = layout.sliders[channel.min(2)];
                    let value = slider_value_at(sx, sw, mx, 0, 255);
                    let dialog = &mut self.dialogs[dialog_index];
                    let color = set_rgb_channel(dialog.color, channel.min(2), value);
                    if dialog.color != color {
                        dialog.color = color;
                        self.dirty = true;
                    }
                }
            }
        } else if !left && self.dialog_drag != 0 {
            self.dialog_drag = 0;
        }

        if left && self.text_drag != 0 {
            self.update_text_drag(mx, my);
        } else if !left {
            self.text_drag = 0;
        }

        let new_press = buttons & !self.prev_buttons != 0;
        let stray_release = self.mouse_capture == 0 && buttons != self.prev_buttons && !new_press;
        if changed && !stray_release && !menu_click_handled {
            if let Some(index) = self.mouse_target(mx, my) {
                let theme = self.theme;
                let window = &mut self.windows[index];
                let handle = window.handle;
                let client_x = mx - window.client_left(&theme);
                let client_y = my - window.client_top(&theme);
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
    }
}
