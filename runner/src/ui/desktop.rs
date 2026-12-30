use super::*;

impl UiService {
    /// Notice dialog box position and size.
    pub(super) fn  notice_rect(&self) -> (i32, i32, u32, u32) {
        let w = NOTICE_W.min(self.screen_width.max(0) as u32);
        let h = NOTICE_H;
        let x = ((self.screen_width - w as i32) / 2).max(0);
        let usable_h = self.screen_height - self.theme.taskbar_h as i32;
        let y = ((usable_h - h as i32) / 2).max(0);
        (x, y, w, h)
    }

    /// Button rectangles of the open notice, in button order.
    pub(super) fn  notice_button_rects(&self) -> Vec<(i32, i32, u32, u32)> {
        let Some(notice) = &self.notice else {
            return Vec::new();
        };
        let (x, y, w, h) = self.notice_rect();
        let labels: &[&[u8]] = match notice.kind {
            NoticeKind::About => &[b"OK"],
            NoticeKind::QuitConfirm | NoticeKind::Permission => &[b"Allow", b"Deny"],
        };
        let count = labels.len() as u32;
        let gap = 8u32;
        let total = count * NOTICE_BUTTON_W + (count - 1) * gap;
        let start_x = x + w as i32 - NOTICE_PAD as i32 - total as i32;
        let button_y = y + h as i32 - NOTICE_PAD as i32 - NOTICE_BUTTON_H as i32;
        (0..count)
            .map(|index| {
                (
                    start_x + (index * (NOTICE_BUTTON_W + gap)) as i32,
                    button_y,
                    NOTICE_BUTTON_W,
                    NOTICE_BUTTON_H,
                )
            })
            .collect()
    }

    pub(super) fn  notice_button_at(&self, mx: i32, my: i32) -> Option<usize> {
        self.notice_button_rects()
            .iter()
            .position(|&(x, y, w, h)| mx >= x && mx < x + w as i32 && my >= y && my < y + h as i32)
    }

    pub(super) fn  handle_notice_click(&mut self, mx: i32, my: i32, bus: &mut Bus, event_addr: u32) {
        let Some(notice) = self.notice else {
            return;
        };
        match notice.kind {
            NoticeKind::About => {
                self.notice = None;
                self.dirty = true;
            }
            NoticeKind::QuitConfirm => {
                let hit = self.notice_button_at(mx, my);
                match hit {
                    Some(0) => {
                        self.notice = None;
                        self.dirty = true;
                        self.start_quit(bus, event_addr);
                    }
                    Some(1) => {
                        self.notice = None;
                        self.dirty = true;
                    }
                    _ => {}
                }
            }
            NoticeKind::Permission => match self.notice_button_at(mx, my) {
                Some(0) => self.resolve_perm_prompt(bus, true),
                Some(1) => self.resolve_perm_prompt(bus, false),
                _ => {}
            },
        }
    }

    pub(super) fn  notice_activate_focus(&mut self, bus: &mut Bus, event_addr: u32) {
        let Some(notice) = self.notice else {
            return;
        };
        match notice.kind {
            NoticeKind::About => {
                self.notice = None;
                self.dirty = true;
            }
            NoticeKind::QuitConfirm => {
                if notice.focus == 0 {
                    self.notice = None;
                    self.dirty = true;
                    self.start_quit(bus, event_addr);
                } else {
                    self.notice = None;
                    self.dirty = true;
                }
            }
            NoticeKind::Permission => self.resolve_perm_prompt(bus, notice.focus == 0),
        }
    }

    /// Apply one key to the open About or Quit dialog. Returns true (modal).
    pub(super) fn  handle_notice_key(&mut self, event: u32, bus: &mut Bus, event_addr: u32) -> bool {
        let Some(notice) = self.notice else {
            return false;
        };
        if event_flags(event) & key_flag::RELEASED != 0 {
            return true;
        }
        let code = event_code(event);
        let character = event_character(event);
        if code == key_code::ESCAPE {
            if notice.kind == NoticeKind::Permission {
                self.resolve_perm_prompt(bus, false);
            } else {
                self.notice = None;
                self.dirty = true;
            }
            return true;
        }
        if matches!(
            notice.kind,
            NoticeKind::QuitConfirm | NoticeKind::Permission
        ) && (code == key_code::LEFT || code == key_code::RIGHT || code == key_code::TAB)
        {
            if let Some(notice) = self.notice.as_mut() {
                notice.focus = 1 - notice.focus.min(1);
            }
            self.dirty = true;
            return true;
        }
        if code == key_code::ENTER || character == b' ' as u32 {
            self.notice_activate_focus(bus, event_addr);
        }
        true
    }

    /// Rows of the open launcher: recent apps first, then one section per
    /// category. A filter shows matching apps only, without section headers.
    pub(super) fn  launcher_rows(&self) -> Vec<LauncherRow> {
        let Some(launcher) = &self.launcher else {
            return Vec::new();
        };
        let query = launcher.query.as_slice();
        let recent_indices: Vec<usize> = self
            .recent
            .iter()
            .filter_map(|id| self.apps.iter().position(|app| &app.id == id))
            .collect();
        let matches = |app: &AppEntry| -> bool {
            contains_ignore_ascii_case(&app.name, query)
                || contains_ignore_ascii_case(&app.id, query)
        };
        if !query.is_empty() {
            let mut rows = Vec::new();
            for &index in &recent_indices {
                if matches(&self.apps[index]) {
                    rows.push(LauncherRow::App(index));
                }
            }
            for (index, app) in self.apps.iter().enumerate() {
                if matches(app) && !recent_indices.contains(&index) {
                    rows.push(LauncherRow::App(index));
                }
            }
            if rows.is_empty() {
                rows.push(LauncherRow::Empty);
            }
            return rows;
        }
        let mut rows = Vec::new();
        if !recent_indices.is_empty() {
            rows.push(LauncherRow::Header(b"Recent"));
            for index in recent_indices {
                rows.push(LauncherRow::App(index));
            }
        }
        for category in 0..CATEGORY_COUNT as u8 {
            let mut header = false;
            for (index, app) in self.apps.iter().enumerate() {
                if app.category == category {
                    if !header {
                        rows.push(LauncherRow::Header(CATEGORY_NAMES[category as usize]));
                        header = true;
                    }
                    rows.push(LauncherRow::App(index));
                }
            }
        }
        if rows.is_empty() {
            rows.push(LauncherRow::Empty);
        }
        rows
    }

    pub(super) fn  launcher_row_height(row: &LauncherRow) -> u32 {
        match row {
            LauncherRow::Header(_) => LAUNCHER_HEADER_H,
            _ => LAUNCHER_APP_ROW_H,
        }
    }

    /// Launcher box geometry: `(x, y, w, h, field_x, field_y, field_w, row_y, row_w, list_h)`.
    pub(super) fn  launcher_geom(
        &self,
        rows: &[LauncherRow],
    ) -> (i32, i32, u32, u32, i32, i32, u32, i32, u32, u32) {
        let w = LAUNCHER_W.min(self.screen_width.max(0));
        let x = ((self.screen_width - w) / 2).max(0);
        let total_h: u32 = rows.iter().map(Self::launcher_row_height).sum();
        let list_h = total_h.min(LAUNCHER_VISIBLE_H);
        let h = LAUNCHER_PAD + LAUNCHER_FIELD_H + LAUNCHER_PAD + list_h + LAUNCHER_PAD;
        let bar_y = self.screen_height - self.theme.taskbar_h as i32;
        let mut y = LAUNCHER_TOP;
        if y + h as i32 > bar_y {
            y = (bar_y - h as i32).max(0);
        }
        let inner_w = (w as u32).saturating_sub(2 * LAUNCHER_PAD);
        let field_x = x + LAUNCHER_PAD as i32;
        let field_y = y + LAUNCHER_PAD as i32;
        let row_y = field_y + LAUNCHER_FIELD_H as i32 + LAUNCHER_PAD as i32;
        (
            x, y, w as u32, h, field_x, field_y, inner_w, row_y, inner_w, list_h,
        )
    }

    /// Largest valid first visible row for a launcher list of `rows`.
    pub(super) fn  launcher_max_scroll(&self, rows: &[LauncherRow]) -> usize {
        let list_h = rows
            .iter()
            .map(Self::launcher_row_height)
            .sum::<u32>()
            .min(LAUNCHER_VISIBLE_H);
        let mut used = 0u32;
        let mut start = rows.len();
        while start > 0 {
            let row_h = Self::launcher_row_height(&rows[start - 1]);
            if used + row_h > list_h {
                break;
            }
            used += row_h;
            start -= 1;
        }
        start
    }

    /// Scroll the open launcher when the pointer is over it.
    pub(super) fn  scroll_launcher_wheel(&mut self, delta: i32, mx: i32, my: i32) {
        let rows = self.launcher_rows();
        let (x, y, w, h, _field_x, _field_y, _field_w, _row_y, _row_w, _list_h) =
            self.launcher_geom(&rows);
        if mx < x || mx >= x + w as i32 || my < y || my >= y + h as i32 {
            return;
        }
        let max_scroll = self.launcher_max_scroll(&rows);
        let Some(launcher) = self.launcher.as_mut() else {
            return;
        };
        let step = delta.unsigned_abs() as usize * WHEEL_STEP;
        let scroll = if delta > 0 {
            launcher.scroll.saturating_sub(step)
        } else {
            (launcher.scroll + step).min(max_scroll)
        };
        if scroll != launcher.scroll {
            launcher.scroll = scroll;
            self.dirty = true;
        }
    }

    /// Keep the selected app row inside the visible launcher list.
    pub(super) fn  ensure_launcher_visible(&mut self) {
        let rows = self.launcher_rows();
        let Some(launcher) = self.launcher.as_mut() else {
            return;
        };
        let app_rows: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| matches!(row, LauncherRow::App(_)))
            .map(|(index, _)| index)
            .collect();
        if app_rows.is_empty() {
            launcher.selected = 0;
            launcher.scroll = 0;
            return;
        }
        launcher.selected = launcher.selected.min(app_rows.len() - 1);
        let target = app_rows[launcher.selected];
        let row_h = |row: &LauncherRow| Self::launcher_row_height(row);
        let list_h = rows.iter().map(row_h).sum::<u32>().min(LAUNCHER_VISIBLE_H);
        if target < launcher.scroll {
            launcher.scroll = target;
        }
        while launcher.scroll < target {
            let used: u32 = rows[launcher.scroll..=target].iter().map(row_h).sum();
            if used <= list_h {
                break;
            }
            launcher.scroll += 1;
        }
    }

    /// Apply one key to the open launcher. Returns true (modal).
    pub(super) fn  handle_launcher_key(&mut self, event: u32, bus: &mut Bus, event_addr: u32) {
        if self.launcher.is_none() {
            return;
        }
        if event_flags(event) & key_flag::RELEASED != 0 {
            return;
        }
        let code = event_code(event);
        let character = event_character(event);
        let flags = event_flags(event);
        if code == key_code::ESCAPE {
            self.launcher = None;
            self.dirty = true;
            return;
        }
        if flags & (key_flag::CTRL | key_flag::ALT) != 0 {
            return;
        }
        if code == key_code::BACKSPACE {
            if let Some(launcher) = self.launcher.as_mut() {
                let end = launcher.query.len();
                let index = prev_char_boundary(&launcher.query, end);
                launcher.query.truncate(index);
                launcher.selected = 0;
                launcher.scroll = 0;
            }
            self.ensure_launcher_visible();
            self.dirty = true;
            return;
        }
        if code == key_code::UP || code == key_code::DOWN {
            let count = self
                .launcher_rows()
                .iter()
                .filter(|row| matches!(row, LauncherRow::App(_)))
                .count();
            if count > 0 {
                if let Some(launcher) = self.launcher.as_mut() {
                    if code == key_code::UP {
                        launcher.selected = launcher.selected.saturating_sub(1);
                    } else {
                        launcher.selected = (launcher.selected + 1).min(count - 1);
                    }
                }
                self.ensure_launcher_visible();
                self.dirty = true;
            }
            return;
        }
        if code == key_code::ENTER {
            let rows = self.launcher_rows();
            let app_rows: Vec<usize> = rows
                .iter()
                .filter_map(|row| match row {
                    LauncherRow::App(index) => Some(*index),
                    _ => None,
                })
                .collect();
            let selected = self
                .launcher
                .as_ref()
                .map(|launcher| launcher.selected)
                .unwrap_or(0);
            if let Some(&index) = app_rows.get(selected) {
                self.launcher = None;
                self.dirty = true;
                self.launch_app(index, bus, event_addr);
            }
            return;
        }
        if character != 0 && character != b' ' as u32 {
            let mut encoded = [0u8; 4];
            let len = encode_utf8(character, &mut encoded);
            if let Some(launcher) = self.launcher.as_mut() {
                if launcher.query.len() + len <= LAUNCHER_QUERY_MAX {
                    launcher.query.extend_from_slice(&encoded[..len]);
                    launcher.selected = 0;
                    launcher.scroll = 0;
                }
            }
            self.ensure_launcher_visible();
            self.dirty = true;
        } else if character == b' ' as u32 {
            if let Some(launcher) = self.launcher.as_mut() {
                if launcher.query.len() < LAUNCHER_QUERY_MAX {
                    launcher.query.push(b' ');
                    launcher.selected = 0;
                    launcher.scroll = 0;
                }
            }
            self.ensure_launcher_visible();
            self.dirty = true;
        }
    }

    /// Apply one left click while the launcher is open.
    pub(super) fn  handle_launcher_click(&mut self, mx: i32, my: i32, bus: &mut Bus, event_addr: u32) {
        let rows = self.launcher_rows();
        let (x, y, w, h, _field_x, _field_y, _field_w, row_y, row_w, list_h) =
            self.launcher_geom(&rows);
        if mx < x || mx >= x + w as i32 || my < y || my >= y + h as i32 {
            self.launcher = None;
            self.dirty = true;
            return;
        }
        let Some(launcher) = self.launcher.as_ref() else {
            return;
        };
        let mut cursor_y = row_y;
        let mut row_index = launcher.scroll;
        while row_index < rows.len() {
            let rh = Self::launcher_row_height(&rows[row_index]) as i32;
            if cursor_y + rh > row_y + list_h as i32 {
                break;
            }
            if my >= cursor_y
                && my < cursor_y + rh
                && mx >= x + LAUNCHER_PAD as i32
                && mx < x + LAUNCHER_PAD as i32 + row_w as i32
            {
                if let LauncherRow::App(index) = rows[row_index] {
                    self.launcher = None;
                    self.dirty = true;
                    self.launch_app(index, bus, event_addr);
                }
                return;
            }
            cursor_y += rh;
            row_index += 1;
        }
    }

    pub(super) fn  taskbar_apps_at(&self, mx: i32, my: i32) -> bool {
        let bar_y = self.screen_height - self.theme.taskbar_h as i32;
        my >= bar_y
            && my < bar_y + self.theme.taskbar_h as i32
            && mx >= TASKBAR_PAD
            && mx < TASKBAR_PAD + TASKBAR_APPS_W
    }

    pub(super) fn  taskbar_button_at(&self, mx: i32, my: i32) -> Option<usize> {
        let bar_y = self.screen_height - self.theme.taskbar_h as i32;
        if my < bar_y || my >= bar_y + self.theme.taskbar_h as i32 {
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

    pub(super) fn  ordered_windows(&self) -> ([usize; MAX_WINDOWS], usize) {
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

    pub(super) fn  taskbar_start_and_width(&self, count: usize) -> (i32, i32) {
        let start = TASKBAR_PAD + TASKBAR_APPS_W + TASKBAR_GAP;
        let clock_x = self.screen_width - TASKBAR_PAD - CLOCK_WIDTH;
        let available = (clock_x - start - TASKBAR_PAD).max(0);
        let gaps = TASKBAR_GAP * count.saturating_sub(1) as i32;
        let width = if count == 0 {
            0
        } else {
            ((available - gaps).max(0) / count as i32).clamp(1, TASKBAR_BUTTON_MAX)
        };
        (start, width)
    }

    pub(super) fn  composite(&mut self, bus: &mut Bus, clock_minute: u32) {
        let mut list = List::new();
        list.begin(SCREEN_SURFACE);
        list.fill(
            0,
            0,
            self.screen_width as u32,
            self.screen_height as u32,
            self.theme.desktop,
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
            while cursor > 0 && self.windows[order[cursor - 1]].z > self.windows[order[cursor]].z {
                order.swap(cursor - 1, cursor);
                cursor -= 1;
            }
        }
        let open_menubar = self.menu.as_ref().and_then(|menu| match menu.source {
            MenuSource::Window { window, menu } => Some((window, menu)),
            MenuSource::Apps => None,
        });
        let pointer_top = self.top_window_at(self.prev_x, self.prev_y);
        let pointer_overlay =
            self.notice.is_some() || self.launcher.is_some() || self.menu.is_some();
        for &index in &order[..count] {
            let window = &self.windows[index];
            let focused = self.focused == window.handle;
            let close_state = if !pointer_overlay
                && pointer_top == Some(index)
                && !self.has_open_dialog(window.handle)
                && window.in_close_box(&self.theme, focused, self.prev_x, self.prev_y)
            {
                if self.prev_left {
                    CloseState::Press
                } else {
                    CloseState::Hover
                }
            } else {
                CloseState::Normal
            };
            draw_window(
                &mut list,
                window,
                focused,
                open_menubar,
                &self.lists,
                &self.scrolls,
                &self.text_areas,
                &self.terminals,
                &self.theme,
                &self.theme_art,
                close_state,
            );
        }
        for dialog in &self.dialogs {
            let layout = self.dialog_layout(dialog);
            draw_dialog(&mut list, dialog, &layout, &self.theme, &self.theme_art);
        }
        for dialog in &self.file_dialogs {
            let layout = self.file_dialog_layout(dialog);
            draw_file_dialog(&mut list, dialog, &layout, &self.theme, &self.theme_art);
        }
        self.draw_taskbar(&mut list, clock_minute);
        self.draw_menu(&mut list);
        self.draw_launcher(&mut list);
        self.draw_notice(&mut list);

        let words = list.finish();
        let status = bus.ui_submit_draw_list(&words);
        if status != draw::status::OK {
            eprintln!("ui: composite failed ({status})");
        } else {
            self.content_revision = bus.display().content_revision();
            self.unshown = true;
        }
    }

    pub(super) fn  draw_taskbar(&self, list: &mut List, clock_minute: u32) {
        let theme = self.theme;
        let bar_h = theme.taskbar_h;
        let width = self.screen_width;
        let bar_y = self.screen_height - bar_h as i32;
        list.fill(0, bar_y, width as u32, bar_h, theme.taskbar_bg);
        let apps_open = matches!(
            self.menu.as_ref().map(|menu| menu.source),
            Some(MenuSource::Apps)
        );
        let apps_background = if apps_open {
            theme.control_bg
        } else {
            theme.taskbar_button_bg
        };
        let apps_foreground = if apps_open {
            theme.control_fg
        } else {
            theme.taskbar_button_fg
        };
        list.fill(
            TASKBAR_PAD,
            bar_y,
            TASKBAR_APPS_W as u32,
            bar_h,
            apps_background,
        );
        list.text(TASKBAR_PAD + 4, bar_y, apps_foreground, b"seVer");

        let (windows, count) = self.ordered_windows();
        let (start, button_w) = self.taskbar_start_and_width(count);
        for index in 0..count {
            let window = &self.windows[windows[index]];
            let x = start + index as i32 * (button_w + TASKBAR_GAP);
            let focused = window.handle == self.focused;
            let background = if focused {
                theme.control_bg
            } else {
                theme.taskbar_button_bg
            };
            let foreground = if focused {
                theme.control_fg
            } else {
                theme.taskbar_button_fg
            };
            list.fill(x, bar_y, button_w as u32, bar_h, background);
            let text_x = if let Some(pixels) = self.window_app_icon(window) {
                if button_w >= 20 {
                    draw_icon(list, x + 2, bar_y, pixels);
                    x + 20
                } else {
                    x + 4
                }
            } else {
                x + 4
            };
            let max_cells = if x + button_w > text_x {
                ((x + button_w - text_x - 4) / 8) as usize
            } else {
                0
            };
            let title = truncate_utf8_cells(&window.title[..window.title_len], max_cells);
            if !title.is_empty() {
                list.text(text_x, bar_y, foreground, title);
            }
        }

        let clock = format_clock(clock_minute);
        list.text(
            width - TASKBAR_PAD - CLOCK_WIDTH,
            bar_y,
            theme.taskbar_fg,
            &clock,
        );
    }

    /// Icon pixels for a window task bar button, from its app index.
    pub(super) fn  window_app_icon(&self, window: &Window) -> Option<&[u8]> {
        let index = usize::try_from(window.app_index).ok()?;
        self.apps.get(index).and_then(|app| app.icon.as_deref())
    }

    pub(super) fn  draw_menu(&self, list: &mut List) {
        let Some(menu) = &self.menu else {
            return;
        };
        self.draw_menu_box(list, menu);
    }

    pub(super) fn  draw_menu_box(&self, list: &mut List, menu: &Menu) {
        if menu.w < 2 || menu.h < 2 {
            return;
        }
        list.fill(menu.x, menu.y, menu.w, menu.h, draw::gray(0));
        list.fill(
            menu.x + 1,
            menu.y + 1,
            menu.w - 2,
            menu.h - 2,
            draw::gray(15),
        );
        for (index, item) in menu.items.iter().enumerate() {
            let y = menu.y + 1 + index as i32 * MENU_ROW_H as i32;
            let hovered = menu.hover == Some(index);
            if hovered {
                list.fill(menu.x + 1, y, menu.w - 2, MENU_ROW_H, draw::gray(7));
            }
            let disabled = item.action.is_none() && item.submenu.is_empty();
            let foreground = if disabled {
                draw::gray(8)
            } else if hovered {
                draw::gray(14)
            } else {
                draw::gray(0)
            };
            let icon = self.menu_item_icon(item.action);
            let mut text_x = menu.x + 1 + MENU_PAD_X as i32;
            let mut reserved = 0u32;
            if let Some(pixels) = icon {
                draw_icon(list, text_x, y, pixels);
                text_x += MENU_ICON_W as i32;
                reserved += MENU_ICON_W;
            }
            let arrow = !item.submenu.is_empty();
            if arrow {
                reserved += MENU_ARROW_W;
            }
            let inner = menu.w.saturating_sub(2 + 2 * MENU_PAD_X + reserved);
            let max_cells = (inner / 8) as usize;
            let label = truncate_utf8_cells(&item.label, max_cells);
            if !label.is_empty() {
                list.text(text_x, y, foreground, label);
            }
            if arrow {
                let arrow_x = menu.x + menu.w as i32 - 1 - MENU_PAD_X as i32 - 8;
                list.text(arrow_x, y, foreground, b">");
            }
        }
        if let Some(submenu) = &menu.submenu {
            self.draw_menu_box(list, submenu);
        }
    }

    pub(super) fn  draw_launcher(&self, list: &mut List) {
        let Some(launcher) = &self.launcher else {
            return;
        };
        let rows = self.launcher_rows();
        let (x, y, w, h, field_x, field_y, field_w, row_y, row_w, list_h) =
            self.launcher_geom(&rows);
        list.fill(x, y, w, h, draw::gray(0));
        list.fill(x + 1, y + 1, w - 2, h - 2, draw::gray(15));
        list.fill(field_x, field_y, field_w, LAUNCHER_FIELD_H, draw::gray(15));
        list.fill(field_x, field_y, field_w, 1, draw::gray(8));
        list.fill(
            field_x,
            field_y + LAUNCHER_FIELD_H as i32 - 1,
            field_w,
            1,
            draw::gray(8),
        );
        list.fill(field_x, field_y, 1, LAUNCHER_FIELD_H, draw::gray(8));
        list.fill(
            field_x + field_w as i32 - 1,
            field_y,
            1,
            LAUNCHER_FIELD_H,
            draw::gray(8),
        );
        let field_cells = (field_w.saturating_sub(8) / 8) as usize;
        if launcher.query.is_empty() {
            list.text(field_x + 4, field_y + 2, draw::gray(8), b"Type to filter");
        } else {
            let shown = truncate_utf8_cells(&launcher.query, field_cells);
            list.text(field_x + 4, field_y + 2, draw::gray(0), shown);
        }
        let app_rows: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| matches!(row, LauncherRow::App(_)))
            .map(|(index, _)| index)
            .collect();
        let selected_row = if app_rows.is_empty() {
            None
        } else {
            app_rows
                .get(launcher.selected.min(app_rows.len() - 1))
                .copied()
        };
        let mut cursor_y = row_y;
        for (index, row) in rows.iter().enumerate().skip(launcher.scroll) {
            let rh = Self::launcher_row_height(row) as i32;
            if cursor_y + rh > row_y + list_h as i32 {
                break;
            }
            match row {
                LauncherRow::Header(label) => {
                    let cells = (row_w.saturating_sub(8) / 8) as usize;
                    let shown = truncate_utf8_cells(label, cells);
                    list.text(x + LAUNCHER_PAD as i32 + 4, cursor_y, draw::gray(8), shown);
                }
                LauncherRow::App(app_index) => {
                    let selected = selected_row == Some(index);
                    if selected {
                        list.fill(
                            x + LAUNCHER_PAD as i32,
                            cursor_y,
                            row_w,
                            rh as u32,
                            draw::gray(7),
                        );
                    }
                    let foreground = if selected {
                        draw::gray(14)
                    } else {
                        draw::gray(0)
                    };
                    let mut text_x = x + LAUNCHER_PAD as i32 + 4;
                    let mut reserved = 0u32;
                    if let Some(pixels) = self.apps[*app_index].icon.as_deref() {
                        draw_icon(list, text_x, cursor_y + 2, pixels);
                        text_x += 16;
                        reserved += 16;
                    }
                    let label = self.app_label(*app_index);
                    let cells = (row_w.saturating_sub(8 + reserved) / 8) as usize;
                    let shown = truncate_utf8_cells(&label, cells);
                    list.text(text_x, cursor_y + 2, foreground, shown);
                }
                LauncherRow::Empty => {
                    let shown: &[u8] = if launcher.query.is_empty() {
                        b"No apps"
                    } else {
                        b"No matches"
                    };
                    list.text(
                        x + LAUNCHER_PAD as i32 + 4,
                        cursor_y + 2,
                        draw::gray(8),
                        shown,
                    );
                }
            }
            cursor_y += rh;
        }
    }

    /// Message text of the open permission prompt.
    pub(super) fn  perm_prompt_message(&self) -> Vec<u8> {
        let Some(pending) = &self.pending_perm else {
            return Vec::new();
        };
        format!(
            "{}
{} asks for:\n{}\nAllow or deny?",
            pending.app_name,
            String::from_utf8_lossy(&pending.app_id),
            crate::perm::names(pending.requested)
        )
        .into_bytes()
    }

    pub(super) fn  draw_notice(&self, list: &mut List) {
        let Some(notice) = &self.notice else {
            return;
        };
        let (x, y, w, h) = self.notice_rect();
        list.fill(x, y, w, h, draw::gray(0));
        list.fill(x + 1, y + 1, w - 2, h - 2, draw::gray(15));
        let (title, message): (&[u8], Vec<u8>) = match notice.kind {
            NoticeKind::About => (
                b"About seVer",
                concat!(
                    "seVer ",
                    env!("CARGO_PKG_VERSION"),
                    "\nA small RISC-V desktop."
                )
                .as_bytes()
                .to_vec(),
            ),
            NoticeKind::QuitConfirm => (
                b"Quit seVer",
                b"Quit seVer? Apps with unsaved work may ask to save.".to_vec(),
            ),
            NoticeKind::Permission => (b"Permission request", self.perm_prompt_message()),
        };
        list.text(x + NOTICE_PAD as i32, y + 8, draw::gray(0), title);
        let max_cells = (w.saturating_sub(2 * NOTICE_PAD) / 8) as usize;
        let mut line_y = y + 8 + 16;
        for paragraph in message.split(|&byte| byte == b'\n') {
            let lines = wrap_text(paragraph, max_cells);
            for line in lines {
                list.text(x + NOTICE_PAD as i32, line_y, draw::gray(0), &line);
                line_y += 16;
            }
        }
        let labels: &[&[u8]] = match notice.kind {
            NoticeKind::About => &[b"OK"],
            NoticeKind::QuitConfirm => &[b"Yes", b"No"],
            NoticeKind::Permission => &[b"Allow", b"Deny"],
        };
        for (index, (bx, by, bw, bh)) in self.notice_button_rects().into_iter().enumerate() {
            let focused = notice.focus == index;
            let background = if focused {
                draw::gray(0)
            } else {
                draw::gray(15)
            };
            let foreground = if focused {
                draw::gray(15)
            } else {
                draw::gray(0)
            };
            list.fill(bx, by, bw, bh, draw::gray(0));
            list.fill(bx + 1, by + 1, bw - 2, bh - 2, background);
            let label = labels.get(index).copied().unwrap_or(b"");
            let cells = text_cells(label);
            let text_x = bx + ((bw as usize).saturating_sub(cells * 8) / 2) as i32;
            list.text(text_x, by + 2, foreground, label);
        }
    }
}
