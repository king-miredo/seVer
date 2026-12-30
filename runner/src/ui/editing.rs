use super::*;

impl UiService {
    /// Apply one keyboard event to the focused text field. Returns true when
    /// the field used the event. Sends a change event on edits and a press
    /// event on Enter. Ctrl+A, Ctrl+C, Ctrl+X and Ctrl+V use the selection
    /// and the host clipboard; other Ctrl keys go to the app.
    pub(super) fn  handle_text_key(
        &mut self,
        index: usize,
        slot: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) -> bool {
        let flags = event_flags(event);
        if flags & key_flag::ALT != 0 {
            return false;
        }
        let character = event_character(event);
        let code = event_code(event);
        if flags & key_flag::CTRL != 0 {
            if code == key_code::TAB {
                let handle = self.windows[index].handle;
                let id = self.windows[index].controls[slot].id;
                let control = &mut self.windows[index].controls[slot];
                let (sel_start, sel_end) = text_selection(
                    &control.value[..control.value_len],
                    control.anchor,
                    control.caret,
                );
                if control.value_len - (sel_end - sel_start) + 1 > CONTROL_TEXT_MAX {
                    return true;
                }
                if sel_end > sel_start {
                    control
                        .value
                        .copy_within(sel_end..control.value_len, sel_start);
                    control.value_len -= sel_end - sel_start;
                    control.caret = sel_start;
                }
                let caret = control.caret.min(control.value_len);
                control
                    .value
                    .copy_within(caret..control.value_len, caret + 1);
                control.value[caret] = b'\t';
                control.value_len += 1;
                control.caret = caret + 1;
                control.anchor = control.caret;
                let len = control.value_len as u32;
                self.dirty = true;
                push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
                return true;
            }
            let key = if (b'A' as u32..=b'Z' as u32).contains(&character) {
                character + 32
            } else {
                character
            };
            if key == b'a' as u32 {
                let control = &mut self.windows[index].controls[slot];
                let len = control.value_len;
                control.anchor = 0;
                control.caret = len;
                self.dirty = true;
                return true;
            }
            if key == b'c' as u32 {
                self.text_field_copy(index, slot, event);
                return true;
            }
            if key == b'x' as u32 {
                self.text_field_cut(index, slot, event, bus, event_addr);
                return true;
            }
            if key == b'v' as u32 {
                self.text_field_paste(index, slot, event, bus, event_addr);
                return true;
            }
            return false;
        }
        let shift = flags & key_flag::SHIFT != 0;
        let handle = self.windows[index].handle;
        let id = self.windows[index].controls[slot].id;
        if character != 0 {
            if character < 0x20 || character == 0x7f || char::from_u32(character).is_none() {
                return false;
            }
            let mut bytes = [0u8; 4];
            let count = encode_utf8(character, &mut bytes);
            let control = &mut self.windows[index].controls[slot];
            let (sel_start, sel_end) = text_selection(
                &control.value[..control.value_len],
                control.anchor,
                control.caret,
            );
            if control.value_len - (sel_end - sel_start) + count > CONTROL_TEXT_MAX {
                return true;
            }
            if sel_end > sel_start {
                control
                    .value
                    .copy_within(sel_end..control.value_len, sel_start);
                control.value_len -= sel_end - sel_start;
                control.caret = sel_start;
            }
            let caret = control.caret.min(control.value_len);
            control
                .value
                .copy_within(caret..control.value_len, caret + count);
            control.value[caret..caret + count].copy_from_slice(&bytes[..count]);
            control.value_len += count;
            control.caret = caret + count;
            control.anchor = control.caret;
            let len = control.value_len as u32;
            self.dirty = true;
            push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
            return true;
        }
        match code {
            key_code::BACKSPACE => {
                let control = &mut self.windows[index].controls[slot];
                let (sel_start, sel_end) = text_selection(
                    &control.value[..control.value_len],
                    control.anchor,
                    control.caret,
                );
                if sel_end > sel_start {
                    control
                        .value
                        .copy_within(sel_end..control.value_len, sel_start);
                    control.value_len -= sel_end - sel_start;
                    control.caret = sel_start;
                } else {
                    let caret = control.caret.min(control.value_len);
                    if caret == 0 {
                        return true;
                    }
                    let start = prev_char_boundary(&control.value[..control.value_len], caret);
                    control.value.copy_within(caret..control.value_len, start);
                    control.value_len -= caret - start;
                    control.caret = start;
                }
                control.anchor = control.caret;
                let len = control.value_len as u32;
                self.dirty = true;
                push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
            }
            key_code::DELETE => {
                let control = &mut self.windows[index].controls[slot];
                let (sel_start, sel_end) = text_selection(
                    &control.value[..control.value_len],
                    control.anchor,
                    control.caret,
                );
                if sel_end > sel_start {
                    control
                        .value
                        .copy_within(sel_end..control.value_len, sel_start);
                    control.value_len -= sel_end - sel_start;
                    control.caret = sel_start;
                } else {
                    let caret = control.caret.min(control.value_len);
                    if caret >= control.value_len {
                        return true;
                    }
                    let end = next_char_boundary(&control.value[..control.value_len], caret);
                    control.value.copy_within(end..control.value_len, caret);
                    control.value_len -= end - caret;
                }
                control.anchor = control.caret;
                let len = control.value_len as u32;
                self.dirty = true;
                push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
            }
            key_code::LEFT => {
                let control = &mut self.windows[index].controls[slot];
                let (sel_start, sel_end) = text_selection(
                    &control.value[..control.value_len],
                    control.anchor,
                    control.caret,
                );
                if !shift && sel_end > sel_start {
                    control.caret = sel_start;
                    control.anchor = sel_start;
                } else {
                    if shift && control.anchor > control.value_len {
                        control.anchor = control.value_len;
                    }
                    let caret = control.caret.min(control.value_len);
                    control.caret = prev_char_boundary(&control.value[..control.value_len], caret);
                    if !shift {
                        control.anchor = control.caret;
                    }
                }
                self.dirty = true;
            }
            key_code::RIGHT => {
                let control = &mut self.windows[index].controls[slot];
                let (sel_start, sel_end) = text_selection(
                    &control.value[..control.value_len],
                    control.anchor,
                    control.caret,
                );
                if !shift && sel_end > sel_start {
                    control.caret = sel_end;
                    control.anchor = sel_end;
                } else {
                    if shift && control.anchor > control.value_len {
                        control.anchor = control.value_len;
                    }
                    let caret = control.caret.min(control.value_len);
                    control.caret = next_char_boundary(&control.value[..control.value_len], caret);
                    if !shift {
                        control.anchor = control.caret;
                    }
                }
                self.dirty = true;
            }
            key_code::HOME => {
                let control = &mut self.windows[index].controls[slot];
                if shift && control.anchor > control.value_len {
                    control.anchor = control.value_len;
                }
                control.caret = 0;
                if !shift {
                    control.anchor = 0;
                }
                self.dirty = true;
            }
            key_code::END => {
                let control = &mut self.windows[index].controls[slot];
                let len = control.value_len;
                if shift && control.anchor > len {
                    control.anchor = len;
                }
                control.caret = len;
                if !shift {
                    control.anchor = len;
                }
                self.dirty = true;
            }
            key_code::ENTER => {
                push_event(bus, event_addr, handle, [WINDOW_EVENT_PRESS, id, 1, 0]);
            }
            _ => return false,
        }
        true
    }

    pub(super) fn  text_field_copy(&mut self, index: usize, slot: usize, event: u32) {
        if !self.clipboard_allowed_for(self.windows[index].handle, event) {
            return;
        }
        let text = {
            let control = &self.windows[index].controls[slot];
            let value = &control.value[..control.value_len];
            let (start, end) = text_selection(value, control.anchor, control.caret);
            if end > start {
                Some(String::from_utf8_lossy(&value[start..end]).into_owned())
            } else {
                None
            }
        };
        if let Some(text) = text {
            self.clipboard_set(&text);
        }
    }

    pub(super) fn  text_field_cut(
        &mut self,
        index: usize,
        slot: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) {
        let handle = self.windows[index].handle;
        if !self.clipboard_allowed_for(handle, event) {
            return;
        }
        let id = self.windows[index].controls[slot].id;
        let text = {
            let control = &self.windows[index].controls[slot];
            let value = &control.value[..control.value_len];
            let (start, end) = text_selection(value, control.anchor, control.caret);
            if end > start {
                Some(String::from_utf8_lossy(&value[start..end]).into_owned())
            } else {
                None
            }
        };
        let Some(text) = text else { return };
        if !self.clipboard_set(&text) {
            return;
        }
        let control = &mut self.windows[index].controls[slot];
        let (start, end) = text_selection(
            &control.value[..control.value_len],
            control.anchor,
            control.caret,
        );
        control.value.copy_within(end..control.value_len, start);
        control.value_len -= end - start;
        control.caret = start;
        control.anchor = start;
        let len = control.value_len as u32;
        self.dirty = true;
        push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
    }

    pub(super) fn  text_field_paste(
        &mut self,
        index: usize,
        slot: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) {
        if !self.clipboard_allowed_for(self.windows[index].handle, event) {
            return;
        }
        let Some(raw) = self.clipboard_get().ok() else {
            return;
        };
        let bytes = clean_single_line_paste(&raw);
        if bytes.is_empty() {
            return;
        }
        let handle = self.windows[index].handle;
        let id = self.windows[index].controls[slot].id;
        let control = &mut self.windows[index].controls[slot];
        let (start, end) = text_selection(
            &control.value[..control.value_len],
            control.anchor,
            control.caret,
        );
        if control.value_len - (end - start) + bytes.len() > CONTROL_TEXT_MAX {
            return;
        }
        control.value.copy_within(end..control.value_len, start);
        control.value[start..start + bytes.len()].copy_from_slice(&bytes);
        control.value_len = control.value_len - (end - start) + bytes.len();
        control.caret = start + bytes.len();
        control.anchor = control.caret;
        let len = control.value_len as u32;
        self.dirty = true;
        push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
    }

    /// Apply one keyboard event to the focused text area. Returns true when
    /// the area used the event. Edits send a change event with the new text
    /// length; other Ctrl and Alt keys go to the app. Ctrl+A, Ctrl+C, Ctrl+X
    /// and Ctrl+V use the selection and the host clipboard. A read-only area
    /// ignores edits and cut or paste, with no change event.
    pub(super) fn  handle_text_area_key(
        &mut self,
        index: usize,
        slot: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) -> bool {
        let key_flags = event_flags(event);
        if key_flags & key_flag::ALT != 0 {
            return false;
        }
        let character = event_character(event);
        let code = event_code(event);
        let handle = self.windows[index].handle;
        let id = self.windows[index].controls[slot].id;
        let read_only = self.windows[index].controls[slot].flags & control_flag::READ_ONLY != 0;
        let rows = text_area_rows(self.windows[index].controls[slot].h);
        let cols = text_area_cols(self.windows[index].controls[slot].w);
        if key_flags & key_flag::CTRL != 0 {
            if code == key_code::TAB {
                if read_only {
                    return true;
                }
                let pos = self.ensure_text_area(handle, id);
                let area = &mut self.text_areas[pos];
                if text_area_replace_with(area, b"\t", rows, cols) {
                    let len = area.text.len() as u32;
                    self.dirty = true;
                    push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
                }
                return true;
            }
            let key = if (b'A' as u32..=b'Z' as u32).contains(&character) {
                character + 32
            } else {
                character
            };
            if key == b'a' as u32 {
                let pos = self.ensure_text_area(handle, id);
                let area = &mut self.text_areas[pos];
                area.anchor = 0;
                area.caret = area.text.len();
                self.dirty = true;
                return true;
            }
            if key == b'c' as u32 {
                self.text_area_copy(index, slot, event);
                return true;
            }
            if key == b'x' as u32 {
                if !read_only {
                    self.text_area_cut(index, slot, event, bus, event_addr);
                }
                return true;
            }
            if key == b'v' as u32 {
                if !read_only {
                    self.text_area_paste(index, slot, event, bus, event_addr);
                }
                return true;
            }
            return false;
        }
        let pos = self.ensure_text_area(handle, id);
        let shift = key_flags & key_flag::SHIFT != 0;
        let area = &mut self.text_areas[pos];
        if character != 0 {
            if character < 0x20 || character == 0x7f || char::from_u32(character).is_none() {
                return false;
            }
            if read_only {
                return true;
            }
            let mut bytes = [0u8; 4];
            let count = encode_utf8(character, &mut bytes);
            if !text_area_replace_with(area, &bytes[..count], rows, cols) {
                return true;
            }
            let len = area.text.len() as u32;
            self.dirty = true;
            push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
            return true;
        }
        match code {
            key_code::ENTER => {
                if read_only {
                    return true;
                }
                if !text_area_replace_with(area, b"\n", rows, cols) {
                    return true;
                }
                let len = area.text.len() as u32;
                self.dirty = true;
                push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
            }
            key_code::BACKSPACE => {
                if read_only {
                    return true;
                }
                if text_area_delete_selection(area, rows, cols) {
                    let len = area.text.len() as u32;
                    self.dirty = true;
                    push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
                    return true;
                }
                let caret = area.caret.min(area.text.len());
                if caret == 0 {
                    return true;
                }
                let start = prev_char_boundary(&area.text, caret);
                area.text.drain(start..caret);
                area.caret = start;
                area.anchor = start;
                adjust_text_area_scroll(area, rows, cols);
                let len = area.text.len() as u32;
                self.dirty = true;
                push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
            }
            key_code::DELETE => {
                if read_only {
                    return true;
                }
                if text_area_delete_selection(area, rows, cols) {
                    let len = area.text.len() as u32;
                    self.dirty = true;
                    push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
                    return true;
                }
                let caret = area.caret.min(area.text.len());
                if caret >= area.text.len() {
                    return true;
                }
                let end = next_char_boundary(&area.text, caret);
                area.text.drain(caret..end);
                area.anchor = caret;
                adjust_text_area_scroll(area, rows, cols);
                let len = area.text.len() as u32;
                self.dirty = true;
                push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
            }
            key_code::LEFT => {
                let (sel_start, sel_end) = text_selection(&area.text, area.anchor, area.caret);
                if !shift && sel_end > sel_start {
                    area.caret = sel_start;
                    area.anchor = sel_start;
                } else {
                    if shift && area.anchor > area.text.len() {
                        area.anchor = area.text.len();
                    }
                    let caret = area.caret.min(area.text.len());
                    area.caret = prev_char_boundary(&area.text, caret);
                    if !shift {
                        area.anchor = area.caret;
                    }
                }
                adjust_text_area_scroll(area, rows, cols);
                self.dirty = true;
            }
            key_code::RIGHT => {
                let (sel_start, sel_end) = text_selection(&area.text, area.anchor, area.caret);
                if !shift && sel_end > sel_start {
                    area.caret = sel_end;
                    area.anchor = sel_end;
                } else {
                    if shift && area.anchor > area.text.len() {
                        area.anchor = area.text.len();
                    }
                    let caret = area.caret.min(area.text.len());
                    area.caret = next_char_boundary(&area.text, caret);
                    if !shift {
                        area.anchor = area.caret;
                    }
                }
                adjust_text_area_scroll(area, rows, cols);
                self.dirty = true;
            }
            key_code::HOME => {
                if shift && area.anchor > area.text.len() {
                    area.anchor = area.text.len();
                }
                let caret = area.caret.min(area.text.len());
                area.caret = text_area_line_start(&area.text, caret);
                if !shift {
                    area.anchor = area.caret;
                }
                adjust_text_area_scroll(area, rows, cols);
                self.dirty = true;
            }
            key_code::END => {
                if shift && area.anchor > area.text.len() {
                    area.anchor = area.text.len();
                }
                let caret = area.caret.min(area.text.len());
                area.caret = text_area_line_end(&area.text, caret);
                if !shift {
                    area.anchor = area.caret;
                }
                adjust_text_area_scroll(area, rows, cols);
                self.dirty = true;
            }
            key_code::UP => {
                if shift && area.anchor > area.text.len() {
                    area.anchor = area.text.len();
                }
                text_area_move_vertical(area, false, cols);
                if !shift {
                    area.anchor = area.caret;
                }
                adjust_text_area_scroll(area, rows, cols);
                self.dirty = true;
            }
            key_code::DOWN => {
                if shift && area.anchor > area.text.len() {
                    area.anchor = area.text.len();
                }
                text_area_move_vertical(area, true, cols);
                if !shift {
                    area.anchor = area.caret;
                }
                adjust_text_area_scroll(area, rows, cols);
                self.dirty = true;
            }
            key_code::PAGE_UP => {
                if shift && area.anchor > area.text.len() {
                    area.anchor = area.text.len();
                }
                for _ in 0..rows {
                    text_area_move_vertical(area, false, cols);
                }
                if !shift {
                    area.anchor = area.caret;
                }
                adjust_text_area_scroll(area, rows, cols);
                self.dirty = true;
            }
            key_code::PAGE_DOWN => {
                if shift && area.anchor > area.text.len() {
                    area.anchor = area.text.len();
                }
                for _ in 0..rows {
                    text_area_move_vertical(area, true, cols);
                }
                if !shift {
                    area.anchor = area.caret;
                }
                adjust_text_area_scroll(area, rows, cols);
                self.dirty = true;
            }
            _ => return false,
        }
        true
    }

    /// Apply one keyboard event to the focused terminal. Returns true when
    /// the terminal used the event. Keys edit only the input line; other
    /// keys go to the app.
    pub(super) fn  handle_terminal_key(
        &mut self,
        index: usize,
        slot: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) -> bool {
        let key_flags = event_flags(event);
        if key_flags & key_flag::ALT != 0 {
            return false;
        }
        let character = event_character(event);
        let code = event_code(event);
        let handle = self.windows[index].handle;
        let id = self.windows[index].controls[slot].id;
        let rows = text_area_rows(self.windows[index].controls[slot].h);
        let cols = text_area_cols(self.windows[index].controls[slot].w);
        let pos = ensure_terminal(&mut self.terminals, handle, id);
        if key_flags & key_flag::CTRL != 0 {
            let key = if (b'A' as u32..=b'Z' as u32).contains(&character) {
                character + 32
            } else {
                character
            };
            if code == key_code::TAB {
                let terminal = &mut self.terminals[pos];
                terminal.clear_selection();
                terminal_insert(terminal, b"\t");
                terminal.follow = true;
                adjust_terminal_scroll(terminal, rows, cols);
                self.dirty = true;
                return true;
            }
            if key == b'a' as u32 {
                let terminal = &mut self.terminals[pos];
                terminal.anchor = 0;
                terminal.sel_caret = terminal.output.len() + terminal.input.len();
                self.dirty = true;
                return true;
            }
            if key == b'c' as u32 {
                if !self.clipboard_allowed_for(handle, event) {
                    return true;
                }
                let text = {
                    let terminal = &self.terminals[pos];
                    let (start, end) = terminal.selection();
                    if end > start {
                        let combined = terminal.combined();
                        Some(String::from_utf8_lossy(&combined[start..end]).into_owned())
                    } else {
                        None
                    }
                };
                if let Some(text) = text {
                    self.clipboard_set(&text);
                }
                return true;
            }
            if key == b'x' as u32 {
                if !self.clipboard_allowed_for(handle, event) {
                    return true;
                }
                let out_len = self.terminals[pos].output.len();
                let selection = {
                    let terminal = &self.terminals[pos];
                    let (start, end) = terminal.selection();
                    if start >= out_len && end > start {
                        let combined = terminal.combined();
                        Some((
                            start,
                            end,
                            String::from_utf8_lossy(&combined[start..end]).into_owned(),
                        ))
                    } else {
                        None
                    }
                };
                if let Some((start, end, text)) = selection {
                    if self.clipboard_set(&text) {
                        let terminal = &mut self.terminals[pos];
                        terminal.input.drain(start - out_len..end - out_len);
                        terminal.caret = start - out_len;
                        terminal.clear_selection();
                        terminal.follow = true;
                        adjust_terminal_scroll(terminal, rows, cols);
                        self.dirty = true;
                    }
                }
                return true;
            }
            if key == b'v' as u32 {
                if !self.clipboard_allowed_for(handle, event) {
                    return true;
                }
                let Some(raw) = self.clipboard_get().ok() else {
                    return true;
                };
                let bytes = clean_single_line_paste(&raw);
                let terminal = &mut self.terminals[pos];
                terminal.clear_selection();
                if !bytes.is_empty() && terminal_insert(terminal, &bytes) {
                    terminal.follow = true;
                    adjust_terminal_scroll(terminal, rows, cols);
                    self.dirty = true;
                }
                return true;
            }
            return false;
        }
        let terminal = &mut self.terminals[pos];
        if character != 0 {
            if character < 0x20 || character == 0x7f || char::from_u32(character).is_none() {
                return false;
            }
            let mut bytes = [0u8; 4];
            let count = encode_utf8(character, &mut bytes);
            terminal.clear_selection();
            if terminal_insert(terminal, &bytes[..count]) {
                terminal.follow = true;
                adjust_terminal_scroll(terminal, rows, cols);
                self.dirty = true;
            }
            return true;
        }
        match code {
            key_code::ENTER => {
                if terminal_commit(terminal, rows, cols) {
                    self.dirty = true;
                    push_event(bus, event_addr, handle, [WINDOW_EVENT_INPUT, id, 0, 0]);
                }
            }
            key_code::BACKSPACE => {
                if !terminal_take_input_selection(terminal) {
                    let caret = terminal.caret.min(terminal.input.len());
                    if caret > 0 {
                        let start = prev_char_boundary(&terminal.input, caret);
                        terminal.input.drain(start..caret);
                        terminal.caret = start;
                        terminal.clear_selection();
                    }
                }
                terminal.follow = true;
                adjust_terminal_scroll(terminal, rows, cols);
                self.dirty = true;
            }
            key_code::DELETE => {
                if !terminal_take_input_selection(terminal) {
                    let caret = terminal.caret.min(terminal.input.len());
                    if caret < terminal.input.len() {
                        let end = next_char_boundary(&terminal.input, caret);
                        terminal.input.drain(caret..end);
                        terminal.clear_selection();
                    }
                }
                terminal.follow = true;
                adjust_terminal_scroll(terminal, rows, cols);
                self.dirty = true;
            }
            key_code::LEFT => {
                let caret = terminal.caret.min(terminal.input.len());
                terminal.caret = prev_char_boundary(&terminal.input, caret);
                terminal.clear_selection();
                terminal.follow = true;
                adjust_terminal_scroll(terminal, rows, cols);
                self.dirty = true;
            }
            key_code::RIGHT => {
                let caret = terminal.caret.min(terminal.input.len());
                terminal.caret = next_char_boundary(&terminal.input, caret);
                terminal.clear_selection();
                terminal.follow = true;
                adjust_terminal_scroll(terminal, rows, cols);
                self.dirty = true;
            }
            key_code::HOME => {
                terminal.caret = 0;
                terminal.clear_selection();
                terminal.follow = true;
                adjust_terminal_scroll(terminal, rows, cols);
                self.dirty = true;
            }
            key_code::END => {
                terminal.caret = terminal.input.len();
                terminal.clear_selection();
                terminal.follow = true;
                adjust_terminal_scroll(terminal, rows, cols);
                self.dirty = true;
            }
            key_code::UP => {
                terminal_history_up(terminal);
                terminal.follow = true;
                adjust_terminal_scroll(terminal, rows, cols);
                self.dirty = true;
            }
            key_code::DOWN => {
                terminal_history_down(terminal);
                terminal.follow = true;
                adjust_terminal_scroll(terminal, rows, cols);
                self.dirty = true;
            }
            key_code::PAGE_UP | key_code::PAGE_DOWN => {
                let combined = terminal.combined();
                let total = text_area_line_count(&combined, cols);
                let max_top = total.saturating_sub(rows);
                let page = rows.max(1);
                let top = if code == key_code::PAGE_UP {
                    terminal.top_line.saturating_sub(page)
                } else {
                    (terminal.top_line + page).min(max_top)
                };
                terminal.top_line = top;
                terminal.follow = top >= max_top;
                self.dirty = true;
            }
            _ => return false,
        }
        true
    }

    pub(super) fn  ensure_text_area(&mut self, handle: u32, id: u32) -> usize {
        match self
            .text_areas
            .iter()
            .position(|area| area.window == handle && area.control == id)
        {
            Some(pos) => pos,
            None => {
                self.text_areas.push(TextAreaState {
                    window: handle,
                    control: id,
                    text: Vec::new(),
                    caret: 0,
                    anchor: 0,
                    top_line: 0,
                });
                self.text_areas.len() - 1
            }
        }
    }

    /// Move the caret to the pointer while a mouse drag selects text.
    pub(super) fn  update_text_drag(&mut self, mx: i32, my: i32) {
        let theme = self.theme;
        let handle = self.text_drag;
        let control_id = self.text_drag_control;
        let Some(index) = self.find_window(handle) else {
            self.text_drag = 0;
            return;
        };
        let window = self.windows[index];
        let Some(slot) = find_control(&window, control_id) else {
            return;
        };
        let control = window.controls[slot];
        let client_x = mx - window.client_left(&theme);
        let client_y = my - window.client_top(&theme);
        if control.kind == control_kind::TEXT_FIELD {
            let cols = text_field_cols(control.w);
            let caret = text_field_caret_at(&control, client_x, cols);
            let field = &mut self.windows[index].controls[slot];
            if field.caret != caret {
                field.caret = caret;
                self.dirty = true;
            }
        } else if control.kind == control_kind::TEXT_AREA {
            let rows = text_area_rows(control.h);
            let cols = text_area_cols(control.w);
            let Some(pos) = self
                .text_areas
                .iter()
                .position(|area| area.window == handle && area.control == control_id)
            else {
                return;
            };
            let caret = text_area_caret_at(&self.text_areas[pos], &control, client_x, client_y);
            if self.text_areas[pos].caret != caret {
                self.text_areas[pos].caret = caret;
                adjust_text_area_scroll(&mut self.text_areas[pos], rows, cols);
                self.dirty = true;
            }
        } else if control.kind == control_kind::TERMINAL {
            let Some(pos) = self
                .terminals
                .iter()
                .position(|terminal| terminal.window == handle && terminal.control == control_id)
            else {
                return;
            };
            let index_byte = terminal_caret_at(&self.terminals[pos], &control, client_x, client_y);
            if self.terminals[pos].sel_caret != index_byte {
                self.terminals[pos].sel_caret = index_byte;
                self.dirty = true;
            }
        }
    }

    pub(super) fn  text_area_copy(&mut self, index: usize, slot: usize, event: u32) {
        let handle = self.windows[index].handle;
        if !self.clipboard_allowed_for(handle, event) {
            return;
        }
        let id = self.windows[index].controls[slot].id;
        let text = self
            .text_areas
            .iter()
            .find(|area| area.window == handle && area.control == id)
            .and_then(|area| {
                let (start, end) = text_selection(&area.text, area.anchor, area.caret);
                if end > start {
                    Some(String::from_utf8_lossy(&area.text[start..end]).into_owned())
                } else {
                    None
                }
            });
        if let Some(text) = text {
            self.clipboard_set(&text);
        }
    }

    pub(super) fn  text_area_cut(
        &mut self,
        index: usize,
        slot: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) {
        let handle = self.windows[index].handle;
        if !self.clipboard_allowed_for(handle, event) {
            return;
        }
        let id = self.windows[index].controls[slot].id;
        let rows = text_area_rows(self.windows[index].controls[slot].h);
        let cols = text_area_cols(self.windows[index].controls[slot].w);
        let text = self
            .text_areas
            .iter()
            .find(|area| area.window == handle && area.control == id)
            .and_then(|area| {
                let (start, end) = text_selection(&area.text, area.anchor, area.caret);
                if end > start {
                    Some(String::from_utf8_lossy(&area.text[start..end]).into_owned())
                } else {
                    None
                }
            });
        let Some(text) = text else { return };
        if !self.clipboard_set(&text) {
            return;
        }
        let pos = self.ensure_text_area(handle, id);
        let area = &mut self.text_areas[pos];
        if !text_area_delete_selection(area, rows, cols) {
            return;
        }
        let len = area.text.len() as u32;
        self.dirty = true;
        push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
    }

    pub(super) fn  text_area_paste(
        &mut self,
        index: usize,
        slot: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) {
        if !self.clipboard_allowed_for(self.windows[index].handle, event) {
            return;
        }
        let Some(raw) = self.clipboard_get().ok() else {
            return;
        };
        let bytes = clean_multi_line_paste(&raw);
        if bytes.is_empty() {
            return;
        }
        let handle = self.windows[index].handle;
        let id = self.windows[index].controls[slot].id;
        let rows = text_area_rows(self.windows[index].controls[slot].h);
        let cols = text_area_cols(self.windows[index].controls[slot].w);
        let pos = self.ensure_text_area(handle, id);
        let area = &mut self.text_areas[pos];
        if !text_area_replace_with(area, &bytes, rows, cols) {
            return;
        }
        let len = area.text.len() as u32;
        self.dirty = true;
        push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
    }

    /// Apply one keyboard event to the focused list. Returns true when the
    /// list used the event. Selection moves send a select event; Enter sends
    /// a press event for the list.
    pub(super) fn  handle_list_key(
        &mut self,
        index: usize,
        slot: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) -> bool {
        let flags = event_flags(event);
        if flags & (key_flag::CTRL | key_flag::ALT) != 0 {
            return false;
        }
        if event_character(event) != 0 {
            return false;
        }
        let code = event_code(event);
        let handle = self.windows[index].handle;
        let control = self.windows[index].controls[slot];
        let id = control.id;
        let visible = list_visible_rows(control.h);
        let list_pos = match self
            .lists
            .iter()
            .position(|list| list.window == handle && list.control == id)
        {
            Some(pos) => pos,
            None => {
                return matches!(
                    code,
                    key_code::UP
                        | key_code::DOWN
                        | key_code::LEFT
                        | key_code::RIGHT
                        | key_code::HOME
                        | key_code::END
                        | key_code::PAGE_UP
                        | key_code::PAGE_DOWN
                        | key_code::ENTER
                );
            }
        };
        let list = &mut self.lists[list_pos];
        let count = list.items.len();
        if code == key_code::ENTER {
            push_event(bus, event_addr, handle, [WINDOW_EVENT_PRESS, id, 1, 0]);
            return true;
        }
        if count == 0 {
            return matches!(
                code,
                key_code::UP
                    | key_code::DOWN
                    | key_code::LEFT
                    | key_code::RIGHT
                    | key_code::HOME
                    | key_code::END
                    | key_code::PAGE_UP
                    | key_code::PAGE_DOWN
            );
        }
        let selected = list.selected.min(count - 1);
        let new_selected = match code {
            key_code::UP => selected.saturating_sub(1),
            key_code::DOWN => (selected + 1).min(count - 1),
            key_code::HOME => 0,
            key_code::END => count - 1,
            key_code::PAGE_UP => selected.saturating_sub(visible),
            key_code::PAGE_DOWN => (selected + visible).min(count - 1),
            _ => return false,
        };
        let changed = new_selected != selected;
        list.selected = new_selected;
        adjust_list_scroll(list, visible);
        if changed {
            self.dirty = true;
            push_event(
                bus,
                event_addr,
                handle,
                [WINDOW_EVENT_SELECT, id, new_selected as u32, 0],
            );
        }
        true
    }

    /// Apply one keyboard event to the focused scroll area. Returns true when
    /// the scroll area used the event. Scroll changes send a scroll event.
    pub(super) fn  handle_scroll_area_key(
        &mut self,
        index: usize,
        slot: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) -> bool {
        let flags = event_flags(event);
        if flags & (key_flag::CTRL | key_flag::ALT) != 0 {
            return false;
        }
        if event_character(event) != 0 {
            return false;
        }
        let code = event_code(event);
        let handle = self.windows[index].handle;
        let control = self.windows[index].controls[slot];
        let id = control.id;
        let page = scroll_view_h(control.h).max(1);
        let step = match code {
            key_code::UP => Some(-(SCROLL_STEP as i32)),
            key_code::DOWN => Some(SCROLL_STEP as i32),
            key_code::PAGE_UP => Some(-(page as i32)),
            key_code::PAGE_DOWN => Some(page as i32),
            key_code::HOME => Some(i32::MIN),
            key_code::END => Some(i32::MAX),
            _ => None,
        };
        let step = match step {
            Some(step) => step,
            None => return false,
        };
        if let Some(state) = self
            .scrolls
            .iter_mut()
            .find(|state| state.window == handle && state.control == id)
        {
            let max_top = state.content_h.saturating_sub(page);
            let old = state.top;
            let new_top = if step == i32::MIN {
                0
            } else if step == i32::MAX {
                max_top
            } else if step < 0 {
                old.saturating_sub(step.unsigned_abs())
            } else {
                (old + step as u32).min(max_top)
            };
            if new_top != old {
                state.top = new_top;
                self.dirty = true;
                push_event(
                    bus,
                    event_addr,
                    handle,
                    [WINDOW_EVENT_SCROLL, id, new_top, 0],
                );
            }
        }
        true
    }
}
