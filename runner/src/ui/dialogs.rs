use super::*;

impl UiService {
    pub(super) fn  dialog_index_for_window(&self, handle: u32) -> Option<usize> {
        self.dialogs
            .iter()
            .position(|dialog| dialog.window == handle)
    }

    pub(super) fn  file_dialog_index_for_window(&self, handle: u32) -> Option<usize> {
        self.file_dialogs
            .iter()
            .position(|dialog| dialog.window == handle)
    }

    /// True when the window has an open message dialog or file dialog.
    pub(super) fn  has_open_dialog(&self, handle: u32) -> bool {
        self.dialog_index_for_window(handle).is_some()
            || self.file_dialog_index_for_window(handle).is_some()
    }

    pub(super) fn  file_dialog_layout(&self, dialog: &FileDialog) -> FileDialogLayout {
        let theme = self.theme;
        let left = theme.left();
        let right = theme.right();
        let top = theme.top();
        let bottom = theme.bottom();
        let width = FILE_DIALOG_W
            .min((self.screen_width - 8).max(64) as u32)
            .max(left + right + 1);
        let inner_w = width.saturating_sub(left + right).max(1);
        let list_w = inner_w.saturating_sub(2 * FILE_DIALOG_PAD);
        let list_h = FILE_DIALOG_ROWS as u32 * FILE_DIALOG_ROW_H + 2;
        let body_h = FILE_DIALOG_PAD
            + LIST_ROW_H
            + 4
            + list_h
            + 8
            + FILE_DIALOG_FIELD_H
            + 8
            + DIALOG_BUTTON_H
            + FILE_DIALOG_PAD;
        let height = top + body_h + bottom;
        let usable_h = (self.screen_height - theme.taskbar_h as i32).max(0);
        let x = (self.screen_width - width as i32) / 2;
        let y = ((usable_h - height as i32) / 2).max(0);
        let content_x = x + left as i32;
        let content_y = y + top as i32;
        let dir_y = content_y + FILE_DIALOG_PAD as i32;
        let list_x = content_x + FILE_DIALOG_PAD as i32;
        let list_y = dir_y + LIST_ROW_H as i32 + 4;
        let field_x = list_x;
        let field_y = list_y + list_h as i32 + 8;
        let button_y = field_y + FILE_DIALOG_FIELD_H as i32 + 8;
        let first_w =
            text_cells(file_dialog_button_label(dialog, 0)) as u32 * 8 + 2 * DIALOG_BUTTON_PAD;
        let second_w =
            text_cells(file_dialog_button_label(dialog, 1)) as u32 * 8 + 2 * DIALOG_BUTTON_PAD;
        let total = first_w + second_w + DIALOG_BUTTON_GAP as u32;
        let first_x = content_x + inner_w as i32 - FILE_DIALOG_PAD as i32 - total as i32;
        let second_x = first_x + first_w as i32 + DIALOG_BUTTON_GAP;
        let (buttons, button_count) = if dialog.overwrite {
            (
                [(0, first_x, first_w), (1, second_x, second_w), (0, 0, 0)],
                2,
            )
        } else {
            let new_w = text_cells(b"New folder") as u32 * 8 + 2 * DIALOG_BUTTON_PAD;
            let new_x = content_x + FILE_DIALOG_PAD as i32;
            (
                [
                    (0, first_x, first_w),
                    (1, second_x, second_w),
                    (2, new_x, new_w),
                ],
                3,
            )
        };
        FileDialogLayout {
            x,
            y,
            w: width,
            h: height,
            content_x,
            content_y,
            content_w: inner_w,
            content_h: body_h,
            dir_y,
            list_x,
            list_y,
            list_w,
            list_h,
            field_x,
            field_y,
            field_w: list_w,
            field_h: FILE_DIALOG_FIELD_H,
            button_y,
            buttons,
            button_count,
        }
    }

    /// Fill the entry list of file dialog `index` from its current folder.
    pub(super) fn  file_dialog_load(&mut self, bus: &mut Bus, index: usize) {
        if index >= self.file_dialogs.len() {
            return;
        }
        let dir = self.file_dialogs[index].dir.clone();
        let window = self.file_dialogs[index].window;
        let app_index = match self.find_window(window) {
            Some(pos) => self.windows[pos].app_index,
            None => NO_APP,
        };
        let show_host = self.app_allows(app_index, perm::SHARE);
        let show_host_apps = self.app_allows(app_index, perm::INSTALL);
        let mut entries = Vec::new();
        if !dir.is_empty() {
            entries.push(FileDialogEntry {
                name: "..".to_string(),
                kind: FileKind::Dir,
            });
        }
        let start = entries.len();
        if let Ok(list) = bus.ui_list(&dir) {
            for entry in list {
                if dir.is_empty() && entry.name == "host" && !show_host {
                    continue;
                }
                if dir == "host" && entry.name == "apps" && !show_host_apps {
                    continue;
                }
                entries.push(FileDialogEntry {
                    name: entry.name,
                    kind: entry.kind,
                });
            }
        }
        entries[start..].sort_by(|a, b| {
            let a_dir = a.kind == FileKind::Dir;
            let b_dir = b.kind == FileKind::Dir;
            b_dir
                .cmp(&a_dir)
                .then_with(|| a.name.as_bytes().cmp(b.name.as_bytes()))
        });
        let dialog = &mut self.file_dialogs[index];
        dialog.entries = entries;
        dialog.selected = None;
        dialog.top = 0;
        dialog.name.clear();
        dialog.caret = 0;
        dialog.anchor = 0;
    }

    /// The current folder and name field joined into a volume path, or `None`
    /// when the name is not a valid file name.
    pub(super) fn  file_dialog_target(&self, index: usize) -> Option<String> {
        let dialog = self.file_dialogs.get(index)?;
        let name = String::from_utf8(dialog.name.clone()).ok()?;
        if name.is_empty()
            || name == "."
            || name == ".."
            || name.contains('/')
            || name.contains('\0')
        {
            return None;
        }
        let target = if dialog.dir.is_empty() {
            name
        } else {
            format!("{}/{name}", dialog.dir)
        };
        if target.len() > FILE_PATH_MAX {
            return None;
        }
        Some(target)
    }

    /// Apply the Enter/Open/Save action of file dialog `index`.
    pub(super) fn  submit_file_dialog(&mut self, bus: &mut Bus, event_addr: u32, index: usize) {
        if index >= self.file_dialogs.len() || self.file_dialogs[index].overwrite {
            return;
        }
        let name = match String::from_utf8(self.file_dialogs[index].name.clone()) {
            Ok(name) => name,
            Err(_) => return,
        };
        if name.is_empty() {
            return;
        }
        let dir = self.file_dialogs[index].dir.clone();
        if name == ".." {
            if dir.is_empty() {
                return;
            }
            let parent = match dir.rfind('/') {
                Some(position) => dir[..position].to_string(),
                None => String::new(),
            };
            self.file_dialogs[index].dir = parent;
            self.file_dialog_load(bus, index);
            self.dirty = true;
            return;
        }
        let target = match self.file_dialog_target(index) {
            Some(target) => target,
            None => return,
        };
        let kind = self.file_dialogs[index].kind;
        match bus.ui_stat(&target) {
            Ok(stat) if stat.kind == FileKind::Dir => {
                self.file_dialogs[index].dir = target;
                self.file_dialog_load(bus, index);
                self.dirty = true;
            }
            Ok(_) => {
                if kind == FILE_DIALOG_OPEN {
                    self.answer_file_dialog(bus, event_addr, index, Some(target.into_bytes()));
                } else {
                    self.file_dialogs[index].overwrite = true;
                    self.file_dialogs[index].confirm_focus = 1;
                    self.dirty = true;
                }
            }
            Err(_) => {
                if kind == FILE_DIALOG_SAVE {
                    self.answer_file_dialog(bus, event_addr, index, Some(target.into_bytes()));
                }
            }
        }
    }

    /// Create a folder in the current folder of file dialog `index`. The folder
    /// name comes from the name field, or is `new folder` when it is empty.
    pub(super) fn  create_folder_in_dialog(&mut self, bus: &mut Bus, index: usize) {
        if index >= self.file_dialogs.len() || self.file_dialogs[index].overwrite {
            return;
        }
        let dialog = &self.file_dialogs[index];
        let mut name = match String::from_utf8(dialog.name.clone()) {
            Ok(name) => name,
            Err(_) => return,
        };
        if name.is_empty() {
            name = "new folder".to_string();
        }
        if name == "." || name == ".." || name.contains('/') || name.contains('\0') {
            return;
        }
        let dir = dialog.dir.clone();
        let target = if dir.is_empty() {
            name.clone()
        } else {
            format!("{dir}/{name}")
        };
        if target.len() > FILE_PATH_MAX || bus.ui_stat(&target).is_ok() {
            return;
        }
        if !self.window_allows_write(dialog.window, &target) {
            return;
        }
        if bus.ui_mkdir(&target).is_err() {
            return;
        }
        self.file_dialog_load(bus, index);
        let dialog = &mut self.file_dialogs[index];
        if let Some(position) = dialog.entries.iter().position(|entry| entry.name == name) {
            dialog.selected = Some(position);
            if position >= FILE_DIALOG_ROWS {
                dialog.top = position + 1 - FILE_DIALOG_ROWS;
            }
        }
        dialog.name = name.into_bytes();
        dialog.caret = dialog.name.len();
        dialog.anchor = dialog.caret;
        self.dirty = true;
    }

    /// Choose the current target path for overwrite after the Yes answer.
    pub(super) fn  confirm_file_overwrite(&mut self, bus: &mut Bus, event_addr: u32, index: usize) {
        if let Some(target) = self.file_dialog_target(index) {
            self.answer_file_dialog(bus, event_addr, index, Some(target.into_bytes()));
        }
    }

    /// Close file dialog `index`. A path sends the chosen event and is kept for
    /// `file_dialog_path`; `None` sends the cancel event.
    pub(super) fn  answer_file_dialog(
        &mut self,
        bus: &mut Bus,
        event_addr: u32,
        index: usize,
        path: Option<Vec<u8>>,
    ) {
        if index >= self.file_dialogs.len() {
            return;
        }
        let dialog = self.file_dialogs.remove(index);
        let handle = dialog.window;
        self.file_dialog_paths
            .retain(|(window, _)| *window != handle);
        if let Some(path) = path {
            self.file_dialog_paths.push((handle, path));
            push_event(bus, event_addr, handle, [WINDOW_EVENT_FILE_DIALOG, 1, 0, 0]);
        } else {
            push_event(bus, event_addr, handle, [WINDOW_EVENT_FILE_DIALOG, 0, 0, 0]);
        }
        self.dirty = true;
    }

    /// Handle one key event for file dialog `index`. Every key is consumed
    /// while the dialog is open.
    pub(super) fn  handle_file_dialog_key(
        &mut self,
        index: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) -> bool {
        if event_flags(event) & key_flag::RELEASED != 0 || index >= self.file_dialogs.len() {
            return true;
        }
        let flags = event_flags(event);
        let code = event_code(event);
        let character = event_character(event);
        if self.file_dialogs[index].overwrite {
            if flags & (key_flag::CTRL | key_flag::ALT) != 0 {
                return true;
            }
            if code == key_code::ESCAPE {
                self.file_dialogs[index].overwrite = false;
                self.dirty = true;
            } else if code == key_code::ENTER || character == b' ' as u32 {
                if self.file_dialogs[index].confirm_focus == 0 {
                    self.confirm_file_overwrite(bus, event_addr, index);
                } else {
                    self.file_dialogs[index].overwrite = false;
                    self.dirty = true;
                }
            } else if code == key_code::LEFT
                || code == key_code::RIGHT
                || code == key_code::UP
                || code == key_code::DOWN
                || code == key_code::TAB
            {
                self.file_dialogs[index].confirm_focus =
                    1 - self.file_dialogs[index].confirm_focus.min(1);
                self.dirty = true;
            }
            return true;
        }
        if flags & key_flag::ALT != 0 {
            return true;
        }
        if flags & key_flag::CTRL != 0 {
            let key = if (b'A' as u32..=b'Z' as u32).contains(&character) {
                character + 32
            } else {
                character
            };
            if key == b'a' as u32 {
                let dialog = &mut self.file_dialogs[index];
                dialog.anchor = 0;
                dialog.caret = dialog.name.len();
                self.dirty = true;
            } else if key == b'c' as u32 {
                if !self.clipboard_allowed_for(self.file_dialogs[index].window, event) {
                    return true;
                }
                let text = {
                    let dialog = &self.file_dialogs[index];
                    let (start, end) = text_selection(&dialog.name, dialog.anchor, dialog.caret);
                    if end > start {
                        Some(String::from_utf8_lossy(&dialog.name[start..end]).into_owned())
                    } else {
                        None
                    }
                };
                if let Some(text) = text {
                    self.clipboard_set(&text);
                }
            } else if key == b'x' as u32 {
                if !self.clipboard_allowed_for(self.file_dialogs[index].window, event) {
                    return true;
                }
                let text = {
                    let dialog = &self.file_dialogs[index];
                    let (start, end) = text_selection(&dialog.name, dialog.anchor, dialog.caret);
                    if end > start {
                        Some(String::from_utf8_lossy(&dialog.name[start..end]).into_owned())
                    } else {
                        None
                    }
                };
                if let Some(text) = text {
                    if self.clipboard_set(&text) {
                        let dialog = &mut self.file_dialogs[index];
                        let (start, end) =
                            text_selection(&dialog.name, dialog.anchor, dialog.caret);
                        dialog.name.drain(start..end);
                        dialog.caret = start;
                        dialog.anchor = start;
                        self.dirty = true;
                    }
                }
            } else if key == b'v' as u32 {
                if !self.clipboard_allowed_for(self.file_dialogs[index].window, event) {
                    return true;
                }
                if let Some(raw) = self.clipboard_get().ok() {
                    let bytes = clean_single_line_paste(&raw);
                    if !bytes.is_empty() {
                        let dialog = &mut self.file_dialogs[index];
                        let (start, end) =
                            text_selection(&dialog.name, dialog.anchor, dialog.caret);
                        if dialog.name.len() - (end - start) + bytes.len() <= FILE_PATH_MAX {
                            dialog.name.drain(start..end);
                            dialog.name.splice(start..start, bytes.iter().copied());
                            dialog.caret = start + bytes.len();
                            dialog.anchor = dialog.caret;
                            self.dirty = true;
                        }
                    }
                }
            }
            return true;
        }
        let shift = flags & key_flag::SHIFT != 0;
        if code == key_code::ESCAPE {
            self.answer_file_dialog(bus, event_addr, index, None);
            return true;
        }
        if code == key_code::ENTER {
            self.submit_file_dialog(bus, event_addr, index);
            return true;
        }
        if code == key_code::UP || code == key_code::DOWN {
            let count = self.file_dialogs[index].entries.len();
            if count == 0 {
                return true;
            }
            let current = self.file_dialogs[index].selected;
            let next = if code == key_code::UP {
                match current {
                    Some(value) => value.saturating_sub(1),
                    None => 0,
                }
            } else {
                match current {
                    Some(value) => (value + 1).min(count - 1),
                    None => 0,
                }
            };
            let name = self.file_dialogs[index].entries[next]
                .name
                .as_bytes()
                .to_vec();
            let dialog = &mut self.file_dialogs[index];
            dialog.selected = Some(next);
            dialog.name = name;
            dialog.caret = dialog.name.len();
            dialog.anchor = dialog.caret;
            if next < dialog.top {
                dialog.top = next;
            } else if next >= dialog.top + FILE_DIALOG_ROWS {
                dialog.top = next + 1 - FILE_DIALOG_ROWS;
            }
            self.dirty = true;
            return true;
        }
        if code == key_code::BACKSPACE || code == key_code::DELETE {
            let dialog = &mut self.file_dialogs[index];
            let (start, end) = text_selection(&dialog.name, dialog.anchor, dialog.caret);
            if end > start {
                dialog.name.drain(start..end);
                dialog.caret = start;
                dialog.anchor = start;
                self.dirty = true;
            } else if code == key_code::BACKSPACE {
                let caret = dialog.caret.min(dialog.name.len());
                if caret > 0 {
                    let start = prev_char_boundary(&dialog.name, caret);
                    dialog.name.drain(start..caret);
                    dialog.caret = start;
                    dialog.anchor = start;
                    self.dirty = true;
                }
            } else {
                let caret = dialog.caret.min(dialog.name.len());
                if caret < dialog.name.len() {
                    let end = next_char_boundary(&dialog.name, caret);
                    dialog.name.drain(caret..end);
                    dialog.anchor = caret;
                    self.dirty = true;
                }
            }
            return true;
        }
        if code == key_code::LEFT {
            let dialog = &mut self.file_dialogs[index];
            let (start, end) = text_selection(&dialog.name, dialog.anchor, dialog.caret);
            if !shift && end > start {
                dialog.caret = start;
                dialog.anchor = start;
            } else {
                if shift && dialog.anchor > dialog.name.len() {
                    dialog.anchor = dialog.name.len();
                }
                let caret = dialog.caret.min(dialog.name.len());
                dialog.caret = prev_char_boundary(&dialog.name, caret);
                if !shift {
                    dialog.anchor = dialog.caret;
                }
            }
            self.dirty = true;
            return true;
        }
        if code == key_code::RIGHT {
            let dialog = &mut self.file_dialogs[index];
            let (start, end) = text_selection(&dialog.name, dialog.anchor, dialog.caret);
            if !shift && end > start {
                dialog.caret = end;
                dialog.anchor = end;
            } else {
                if shift && dialog.anchor > dialog.name.len() {
                    dialog.anchor = dialog.name.len();
                }
                let caret = dialog.caret.min(dialog.name.len());
                dialog.caret = next_char_boundary(&dialog.name, caret);
                if !shift {
                    dialog.anchor = dialog.caret;
                }
            }
            self.dirty = true;
            return true;
        }
        if code == key_code::HOME {
            let dialog = &mut self.file_dialogs[index];
            if shift && dialog.anchor > dialog.name.len() {
                dialog.anchor = dialog.name.len();
            }
            dialog.caret = 0;
            if !shift {
                dialog.anchor = 0;
            }
            self.dirty = true;
            return true;
        }
        if code == key_code::END {
            let dialog = &mut self.file_dialogs[index];
            let len = dialog.name.len();
            if shift && dialog.anchor > len {
                dialog.anchor = len;
            }
            dialog.caret = len;
            if !shift {
                dialog.anchor = len;
            }
            self.dirty = true;
            return true;
        }
        if code == 0 {
            if let Some(character) = char::from_u32(character) {
                if !character.is_control() {
                    let mut buffer = [0u8; 4];
                    let bytes = character.encode_utf8(&mut buffer).as_bytes();
                    let dialog = &mut self.file_dialogs[index];
                    let (start, end) = text_selection(&dialog.name, dialog.anchor, dialog.caret);
                    if dialog.name.len() - (end - start) + bytes.len() <= FILE_PATH_MAX {
                        dialog.name.drain(start..end);
                        dialog.name.splice(start..start, bytes.iter().copied());
                        dialog.caret = start + bytes.len();
                        dialog.anchor = dialog.caret;
                        self.dirty = true;
                    }
                }
            }
        }
        true
    }

    /// Find the topmost file dialog under a screen point. Returns its index
    /// and the entry or button under the point, if any.
    pub(super) fn  file_dialog_hit(&self, mx: i32, my: i32) -> Option<(usize, Option<FileDialogClick>)> {
        for index in (0..self.file_dialogs.len()).rev() {
            let dialog = &self.file_dialogs[index];
            let layout = self.file_dialog_layout(dialog);
            if mx < layout.x
                || mx >= layout.x + layout.w as i32
                || my < layout.y
                || my >= layout.y + layout.h as i32
            {
                continue;
            }
            let mut hit = None;
            for &(button, button_x, button_w) in &layout.buttons[..layout.button_count] {
                if mx >= button_x
                    && mx < button_x + button_w as i32
                    && my >= layout.button_y
                    && my < layout.button_y + DIALOG_BUTTON_H as i32
                {
                    hit = Some(FileDialogClick::Button(button));
                    break;
                }
            }
            if hit.is_none()
                && !dialog.overwrite
                && mx >= layout.field_x
                && mx < layout.field_x + layout.field_w as i32
                && my >= layout.field_y
                && my < layout.field_y + layout.field_h as i32
            {
                hit = Some(FileDialogClick::Field(mx));
            }
            if hit.is_none()
                && !dialog.overwrite
                && mx >= layout.list_x
                && mx < layout.list_x + layout.list_w as i32
                && my >= layout.list_y
                && my < layout.list_y + layout.list_h as i32
            {
                let rel = my - layout.list_y - 1;
                if rel >= 0 {
                    let row = (rel as u32 / FILE_DIALOG_ROW_H) as usize;
                    if row < FILE_DIALOG_ROWS {
                        let entry = dialog.top + row;
                        if entry < dialog.entries.len() {
                            hit = Some(FileDialogClick::Row(entry));
                        }
                    }
                }
            }
            return Some((index, hit));
        }
        None
    }

    pub(super) fn  handle_file_dialog_click(
        &mut self,
        bus: &mut Bus,
        event_addr: u32,
        index: usize,
        hit: Option<FileDialogClick>,
    ) {
        if index >= self.file_dialogs.len() {
            return;
        }
        let overwrite = self.file_dialogs[index].overwrite;
        match hit {
            Some(FileDialogClick::Row(row)) => {
                if overwrite || row >= self.file_dialogs[index].entries.len() {
                    return;
                }
                let name = self.file_dialogs[index].entries[row]
                    .name
                    .as_bytes()
                    .to_vec();
                let dialog = &mut self.file_dialogs[index];
                dialog.selected = Some(row);
                dialog.name = name;
                if row < dialog.top {
                    dialog.top = row;
                } else if row >= dialog.top + FILE_DIALOG_ROWS {
                    dialog.top = row + 1 - FILE_DIALOG_ROWS;
                }
                self.dirty = true;
            }
            Some(FileDialogClick::Button(button)) => {
                if overwrite {
                    match button {
                        0 => self.confirm_file_overwrite(bus, event_addr, index),
                        1 => {
                            self.file_dialogs[index].overwrite = false;
                            self.dirty = true;
                        }
                        _ => {}
                    }
                } else {
                    match button {
                        0 => self.submit_file_dialog(bus, event_addr, index),
                        1 => self.answer_file_dialog(bus, event_addr, index, None),
                        2 => self.create_folder_in_dialog(bus, index),
                        _ => {}
                    }
                }
            }
            Some(FileDialogClick::Field(mx)) => {
                if overwrite {
                    return;
                }
                let layout = self.file_dialog_layout(&self.file_dialogs[index]);
                let cols = text_field_cols(layout.field_w);
                let dialog = &mut self.file_dialogs[index];
                let (_, start_cell) = field_view(&dialog.name, dialog.caret, cols);
                let clicked = ((mx - (layout.field_x + 4)) / 8).max(0) as usize;
                dialog.caret = caret_at_cells_tab(&dialog.name, start_cell.saturating_add(clicked));
                dialog.anchor = dialog.caret;
                self.dirty = true;
            }
            None => {}
        }
    }

    pub(super) fn  dialog_layout(&self, dialog: &Dialog) -> DialogLayout {
        let theme = self.theme;
        let left = theme.left();
        let right = theme.right();
        let top = theme.top();
        let bottom = theme.bottom();
        let width = DIALOG_W
            .min((self.screen_width - 8).max(64) as u32)
            .max(left + right + 1);
        let inner_w = width.saturating_sub(left + right).max(1);
        let text_cols = ((inner_w.saturating_sub(2 * DIALOG_PAD)) / 8).max(1) as usize;
        let lines = wrap_dialog_message(&dialog.message[..dialog.message_len], text_cols);
        let line_count = lines.len().max(1) as u32;
        let gray = dialog.kind == DIALOG_GRAY_PICKER;
        let rgb = dialog.kind == DIALOG_RGB_PICKER;
        let picker_h: u32 = if gray {
            20
        } else if rgb {
            56
        } else {
            0
        };
        let extra_gap = if picker_h > 0 { DIALOG_PAD } else { 0 };
        let body_h = DIALOG_PAD
            + line_count * LIST_ROW_H
            + DIALOG_PAD
            + picker_h
            + extra_gap
            + DIALOG_BUTTON_H
            + DIALOG_PAD;
        let height = top + body_h + bottom;
        let usable_h = (self.screen_height - theme.taskbar_h as i32).max(0);
        let x = (self.screen_width - width as i32) / 2;
        let y = ((usable_h - height as i32) / 2).max(0);
        let content_x = x + left as i32;
        let content_y = y + top as i32;
        let text_x = content_x + DIALOG_PAD as i32;
        let text_y = content_y + DIALOG_PAD as i32;
        let picker_y = text_y + line_count as i32 * LIST_ROW_H as i32 + DIALOG_PAD as i32;
        let button_y = picker_y + picker_h as i32 + extra_gap as i32;
        let (values, count) = dialog_buttons(dialog);
        let mut widths = [0u32; 3];
        let mut total = 0u32;
        for index in 0..count {
            let label = dialog_button_label(values[index]);
            widths[index] = text_cells(label) as u32 * 8 + 2 * DIALOG_BUTTON_PAD;
            total += widths[index];
        }
        if count > 1 {
            total += DIALOG_BUTTON_GAP as u32 * (count as u32 - 1);
        }
        let mut button_x = content_x + inner_w as i32 - DIALOG_PAD as i32 - total as i32;
        let mut buttons = [(0u32, 0i32, 0u32); 3];
        for index in 0..count {
            buttons[index] = (values[index], button_x, widths[index]);
            button_x += widths[index] as i32 + DIALOG_BUTTON_GAP;
        }
        let mut swatches = [(0i32, 0i32, 0u32, 0u32); 16];
        if gray {
            let swatch_w = 12u32;
            let gap = 2u32;
            let total = 16 * swatch_w + 15 * gap;
            let start_x = content_x + ((inner_w.saturating_sub(total)) / 2) as i32;
            for (index, slot) in swatches.iter_mut().enumerate() {
                *slot = (
                    start_x + index as i32 * (swatch_w as i32 + gap as i32),
                    picker_y,
                    swatch_w,
                    20,
                );
            }
        }
        let mut sliders = [(0i32, 0i32, 0u32, 0u32); 3];
        let mut preview = None;
        if rgb {
            let slider_x = content_x + 20;
            let slider_w = inner_w.saturating_sub(20 + 12 + 8 + 40);
            for (index, slot) in sliders.iter_mut().enumerate() {
                *slot = (slider_x, picker_y + index as i32 * 20, slider_w, 16);
            }
            let px = content_x + inner_w as i32 - 40;
            preview = Some((px, picker_y + 12, 32, 32));
        }
        DialogLayout {
            x,
            y,
            w: width,
            h: height,
            content_x,
            content_y,
            content_w: inner_w,
            content_h: body_h,
            text_x,
            text_y,
            lines,
            button_y,
            buttons,
            button_count: count,
            swatches,
            sliders,
            preview,
        }
    }

    /// Find the topmost dialog under a screen point. Returns its index and the
    /// control under the point, if any.
    pub(super) fn  dialog_hit(&self, mx: i32, my: i32) -> Option<(usize, Option<DialogClick>)> {
        for index in (0..self.dialogs.len()).rev() {
            let dialog = &self.dialogs[index];
            let layout = self.dialog_layout(dialog);
            if mx >= layout.x
                && mx < layout.x + layout.w as i32
                && my >= layout.y
                && my < layout.y + layout.h as i32
            {
                let mut hit = None;
                for button_index in 0..layout.button_count {
                    let (value, button_x, button_w) = layout.buttons[button_index];
                    if mx >= button_x
                        && mx < button_x + button_w as i32
                        && my >= layout.button_y
                        && my < layout.button_y + DIALOG_BUTTON_H as i32
                    {
                        hit = Some(DialogClick::Button(value));
                        break;
                    }
                }
                if hit.is_none() && dialog.kind == DIALOG_GRAY_PICKER {
                    for (swatch_index, &(sx, sy, sw, sh)) in layout.swatches.iter().enumerate() {
                        if mx >= sx && mx < sx + sw as i32 && my >= sy && my < sy + sh as i32 {
                            hit = Some(DialogClick::Swatch(swatch_index));
                            break;
                        }
                    }
                }
                if hit.is_none() && dialog.kind == DIALOG_RGB_PICKER {
                    for (channel, &(sx, sy, sw, sh)) in layout.sliders.iter().enumerate() {
                        if mx >= sx && mx < sx + sw as i32 && my >= sy && my < sy + sh as i32 {
                            hit = Some(DialogClick::Slider(channel));
                            break;
                        }
                    }
                }
                return Some((index, hit));
            }
        }
        None
    }

    pub(super) fn  handle_dialog_click(
        &mut self,
        bus: &mut Bus,
        event_addr: u32,
        index: usize,
        hit: DialogClick,
        mx: i32,
    ) {
        if index >= self.dialogs.len() {
            return;
        }
        match hit {
            DialogClick::Button(button) => {
                self.answer_dialog(bus, event_addr, index, button);
            }
            DialogClick::Swatch(swatch) => {
                if self.dialogs[index].kind == DIALOG_GRAY_PICKER {
                    self.dialogs[index].color = swatch as u32;
                    self.dirty = true;
                }
            }
            DialogClick::Slider(channel) => {
                if self.dialogs[index].kind != DIALOG_RGB_PICKER || channel > 2 {
                    return;
                }
                let layout = self.dialog_layout(&self.dialogs[index]);
                let (sx, _sy, sw, _sh) = layout.sliders[channel];
                let value = slider_value_at(sx, sw, mx, 0, 255);
                let dialog = &mut self.dialogs[index];
                dialog.channel = channel;
                dialog.color = set_rgb_channel(dialog.color, channel, value);
                self.dialog_drag = dialog.window;
                self.dialog_drag_channel = channel;
                self.dirty = true;
            }
        }
    }

    pub(super) fn  answer_dialog(&mut self, bus: &mut Bus, event_addr: u32, index: usize, button: u32) {
        if index >= self.dialogs.len() {
            return;
        }
        let dialog = self.dialogs.remove(index);
        if self.dialog_drag == dialog.window {
            self.dialog_drag = 0;
        }
        let color = match dialog.kind {
            DIALOG_GRAY_PICKER | DIALOG_RGB_PICKER => {
                if button == DIALOG_BUTTON_OK {
                    dialog.color
                } else {
                    0
                }
            }
            _ => 0,
        };
        push_event(
            bus,
            event_addr,
            dialog.window,
            [WINDOW_EVENT_DIALOG, button, color, 0],
        );
        self.dirty = true;
    }

    /// Handle one key event for an open dialog. Every key is consumed while a
    /// dialog is open. For pickers, Left/Right change the selected level or
    /// active RGB channel, Up/Down change the RGB channel and Home/End go to
    /// the ends. Left, right, up, down, Tab and Shift+Tab move the button
    /// focus for other dialogs; Tab moves it for pickers. Enter and Space press
    /// the focused button; Escape chooses Cancel when present, or OK for an
    /// alert.
    pub(super) fn  handle_dialog_key(
        &mut self,
        index: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) -> bool {
        if event_flags(event) & key_flag::RELEASED != 0 || index >= self.dialogs.len() {
            return true;
        }
        let (values, count) = dialog_buttons(&self.dialogs[index]);
        if count == 0 {
            return true;
        }
        let focus = self.dialogs[index].focus.min(count - 1);
        let flags = event_flags(event);
        let code = event_code(event);
        let character = event_character(event);
        let kind = self.dialogs[index].kind;
        let gray = kind == DIALOG_GRAY_PICKER;
        let rgb = kind == DIALOG_RGB_PICKER;
        let picker = gray || rgb;
        if picker && flags & (key_flag::CTRL | key_flag::ALT) == 0 {
            let dialog = &mut self.dialogs[index];
            let mut changed = true;
            if gray {
                dialog.color = match code {
                    key_code::LEFT => dialog.color.saturating_sub(1),
                    key_code::RIGHT => (dialog.color + 1).min(15),
                    key_code::HOME => 0,
                    key_code::END => 15,
                    _ => {
                        changed = false;
                        dialog.color
                    }
                };
            } else {
                let channel = dialog.channel.min(2);
                let value = rgb_channel(dialog.color, channel);
                match code {
                    key_code::LEFT => {
                        dialog.color =
                            set_rgb_channel(dialog.color, channel, value.saturating_sub(1));
                    }
                    key_code::RIGHT => {
                        dialog.color = set_rgb_channel(dialog.color, channel, (value + 1).min(255));
                    }
                    key_code::HOME => {
                        dialog.color = set_rgb_channel(dialog.color, channel, 0);
                    }
                    key_code::END => {
                        dialog.color = set_rgb_channel(dialog.color, channel, 255);
                    }
                    key_code::UP => dialog.channel = (channel + 2) % 3,
                    key_code::DOWN => dialog.channel = (channel + 1) % 3,
                    _ => changed = false,
                }
            }
            if changed {
                self.dirty = true;
                return true;
            }
        }
        let activate = if flags & (key_flag::CTRL | key_flag::ALT) != 0 {
            None
        } else if character == b' ' as u32 || code == key_code::ENTER {
            Some(values[focus])
        } else if code == key_code::ESCAPE {
            let dialog = &self.dialogs[index];
            if dialog.kind == DIALOG_ALERT {
                Some(DIALOG_BUTTON_OK)
            } else if picker || dialog.buttons & DIALOG_BUTTON_CANCEL != 0 {
                Some(DIALOG_BUTTON_CANCEL)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(button) = activate {
            self.answer_dialog(bus, event_addr, index, button);
            return true;
        }
        if flags & (key_flag::CTRL | key_flag::ALT) == 0 {
            let next = if picker {
                if code == key_code::TAB {
                    if flags & key_flag::SHIFT != 0 {
                        Some((focus + count - 1) % count)
                    } else {
                        Some((focus + 1) % count)
                    }
                } else {
                    None
                }
            } else if code == key_code::LEFT
                || code == key_code::UP
                || (code == key_code::TAB && flags & key_flag::SHIFT != 0)
            {
                Some((focus + count - 1) % count)
            } else if code == key_code::RIGHT || code == key_code::DOWN || code == key_code::TAB {
                Some((focus + 1) % count)
            } else {
                None
            };
            if let Some(next) = next {
                self.dialogs[index].focus = next;
                self.dirty = true;
            }
        }
        true
    }
}
