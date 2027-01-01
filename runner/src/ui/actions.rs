use super::*;

impl UiService {
    /// Snapshot the open windows, their controls and their open dialogs.
    pub fn snapshot(&self) -> Vec<SnapshotWindow> {
        let (order, count) = self.ordered_windows();
        let mut windows = Vec::with_capacity(count);
        for &index in &order[..count] {
            let window = &self.windows[index];
            let handle = window.handle;
            let mut controls = Vec::new();
            for slot in 0..CONTROL_MAX {
                let control = &window.controls[slot];
                if !control.used {
                    continue;
                }
                let role = match control.kind {
                    control_kind::LABEL => "label",
                    control_kind::BUTTON => "button",
                    control_kind::TEXT_FIELD => "text_field",
                    control_kind::LIST => "list",
                    control_kind::SCROLL_AREA => "scroll_area",
                    control_kind::TEXT_AREA => "text_area",
                    control_kind::CHECKBOX => "checkbox",
                    control_kind::RADIO => "radio",
                    control_kind::SLIDER => "slider",
                    control_kind::ROW => "row",
                    control_kind::COLUMN => "column",
                    control_kind::TERMINAL => "terminal",
                    control_kind::TAB => "tab",
                    _ => "unknown",
                };
                if !control_visible(window, control) {
                    continue;
                }
                let name = String::from_utf8_lossy(&control.text[..control.text_len]).into_owned();
                let mut value = String::new();
                let mut list = None;
                let mut scroll = None;
                let mut text_scroll = None;
                match control.kind {
                    control_kind::TEXT_FIELD => {
                        value = String::from_utf8_lossy(&control.value[..control.value_len])
                            .into_owned();
                    }
                    control_kind::TEXT_AREA => {
                        if let Some(area) = find_text_area(&self.text_areas, handle, control.id) {
                            let cols = text_area_cols(control.w);
                            let lines = text_area_line_count(&area.text, cols) as u32;
                            let rows = text_area_rows(control.h) as u32;
                            let top = (area.top_line as u32).min(lines.saturating_sub(rows));
                            value = String::from_utf8_lossy(&area.text).into_owned();
                            text_scroll = Some((lines, top));
                        } else {
                            text_scroll = Some((1, 0));
                        }
                    }
                    control_kind::TERMINAL => {
                        if let Some(terminal) = find_terminal(&self.terminals, handle, control.id) {
                            let cols = text_area_cols(control.w);
                            let combined = terminal.combined();
                            let lines = text_area_line_count(&combined, cols) as u32;
                            let rows = text_area_rows(control.h) as u32;
                            let top = (terminal.top_line as u32).min(lines.saturating_sub(rows));
                            value = String::from_utf8_lossy(&terminal.input).into_owned();
                            text_scroll = Some((lines, top));
                        } else {
                            text_scroll = Some((1, 0));
                        }
                    }
                    control_kind::LIST => {
                        let (selected, items) = match find_list(&self.lists, handle, control.id) {
                            Some(state) => (
                                state.selected,
                                state
                                    .items
                                    .iter()
                                    .map(|item| String::from_utf8_lossy(item).into_owned())
                                    .collect::<Vec<_>>(),
                            ),
                            None => (0, Vec::new()),
                        };
                        if let Some(item) = items.get(selected) {
                            value = item.clone();
                        }
                        list = Some(SnapshotList { selected, items });
                    }
                    control_kind::SCROLL_AREA => {
                        let (content_h, top) = match find_scroll(&self.scrolls, handle, control.id)
                        {
                            Some(state) => (state.content_h, state.top),
                            None => (0, 0),
                        };
                        scroll = Some((content_h, top));
                    }
                    control_kind::CHECKBOX | control_kind::RADIO => {
                        value = if control.checked {
                            "1".to_string()
                        } else {
                            "0".to_string()
                        };
                    }
                    control_kind::SLIDER => {
                        value = control.slider_value.to_string();
                    }
                    _ => {}
                }
                controls.push(SnapshotControl {
                    id: control.id,
                    role,
                    name,
                    value,
                    x: window.client_left(&self.theme) + control.x,
                    y: window.client_top(&self.theme) + control.y,
                    w: control.w,
                    h: control.h,
                    focus: window.focus_control == control.id,
                    list,
                    scroll,
                    text_scroll,
                });
            }
            let dialog = if let Some(file_index) = self.file_dialog_index_for_window(handle) {
                let file_dialog = &self.file_dialogs[file_index];
                let layout = self.file_dialog_layout(file_dialog);
                let buttons: Vec<String> = (0..2u32)
                    .map(|button| {
                        String::from_utf8_lossy(file_dialog_button_label(file_dialog, button))
                            .into_owned()
                    })
                    .collect();
                let focus_index = if file_dialog.overwrite {
                    file_dialog.confirm_focus
                } else {
                    file_dialog.focus
                };
                let focus = buttons.get(focus_index).cloned().unwrap_or_default();
                let name = String::from_utf8_lossy(&file_dialog.name).into_owned();
                let dir = if file_dialog.dir.is_empty() {
                    "/"
                } else {
                    &file_dialog.dir
                };
                let message = if file_dialog.overwrite {
                    format!("Overwrite {name}?")
                } else {
                    format!("dir={dir} name={name}")
                };
                Some(SnapshotDialog {
                    title: String::from_utf8_lossy(&file_dialog.title[..file_dialog.title_len])
                        .into_owned(),
                    message,
                    buttons,
                    focus,
                    x: layout.x,
                    y: layout.y,
                    w: layout.w,
                    h: layout.h,
                })
            } else {
                self.dialog_index_for_window(handle).map(|dialog_index| {
                    let dialog = &self.dialogs[dialog_index];
                    let (values, count) = dialog_buttons(dialog);
                    let buttons: Vec<String> = values[..count]
                        .iter()
                        .map(|&button| {
                            String::from_utf8_lossy(dialog_button_label(button)).into_owned()
                        })
                        .collect();
                    let focus = if count == 0 {
                        String::new()
                    } else {
                        buttons
                            .get(dialog.focus.min(count - 1))
                            .cloned()
                            .unwrap_or_default()
                    };
                    let layout = self.dialog_layout(dialog);
                    SnapshotDialog {
                        title: String::from_utf8_lossy(&dialog.title[..dialog.title_len])
                            .into_owned(),
                        message: String::from_utf8_lossy(&dialog.message[..dialog.message_len])
                            .into_owned(),
                        buttons,
                        focus,
                        x: layout.x,
                        y: layout.y,
                        w: layout.w,
                        h: layout.h,
                    }
                })
            };
            windows.push(SnapshotWindow {
                handle,
                title: String::from_utf8_lossy(&window.title[..window.title_len]).into_owned(),
                x: window.x,
                y: window.y,
                w: window.w,
                h: window.h,
                focus: self.focused == handle,
                controls,
                dialog,
            });
        }
        windows
    }

    /// Apply one agent action with the same state changes and app events as
    /// real input.
    pub fn action(&mut self, bus: &mut Bus, action: UiAction) -> Result<(), String> {
        let event_addr = match bus.read32(UI_EVENT_RING) {
            Ok(addr) if addr != 0 => addr,
            _ => return Err("UI channel is not ready".to_string()),
        };
        let result = match action {
            UiAction::Focus { window, control } => {
                let (index, slot) = self.find_action_control(window, control)?;
                let current = &self.windows[index].controls[slot];
                if !control_focusable(current.kind, current.flags) {
                    return Err("control cannot take focus".to_string());
                }
                self.focus_control_slot(index, slot);
                Ok(())
            }
            UiAction::Key { window, event } => {
                if event == 0 {
                    return Err("bad key".to_string());
                }
                let index = self
                    .find_window(window)
                    .ok_or_else(|| format!("no window with handle {window}"))?;
                self.focus_window(index);
                bus.push_key_event(event);
                Ok(())
            }
            UiAction::Press { window, control } => {
                let (index, slot) = self.find_action_control(window, control)?;
                let (handle, id, kind) = {
                    let window = &self.windows[index];
                    let control = &window.controls[slot];
                    (window.handle, control.id, control.kind)
                };
                match kind {
                    control_kind::BUTTON
                    | control_kind::TEXT_FIELD
                    | control_kind::LIST
                    | control_kind::TEXT_AREA => {}
                    control_kind::CHECKBOX | control_kind::RADIO => {}
                    _ => return Err("control cannot be pressed".to_string()),
                }
                self.focus_control_slot(index, slot);
                if kind == control_kind::CHECKBOX || kind == control_kind::RADIO {
                    self.press_check_control(index, slot, bus, event_addr);
                } else {
                    push_event(bus, event_addr, handle, [WINDOW_EVENT_PRESS, id, 1, 0]);
                }
                Ok(())
            }
            UiAction::SetText {
                window,
                control,
                text,
            } => {
                let (index, slot) = self.find_action_control(window, control)?;
                let kind = self.windows[index].controls[slot].kind;
                if kind != control_kind::TEXT_FIELD && kind != control_kind::TEXT_AREA {
                    return Err("control is not a text field".to_string());
                }
                let limit = if kind == control_kind::TEXT_AREA {
                    TEXT_AREA_TEXT_MAX
                } else {
                    CONTROL_TEXT_MAX
                };
                if text.len() > limit {
                    return Err(format!("text is too long (max {limit} bytes)"));
                }
                self.focus_control_slot(index, slot);
                let window = &mut self.windows[index];
                let handle = window.handle;
                let id = window.controls[slot].id;
                if kind == control_kind::TEXT_AREA {
                    let rows = text_area_rows(window.controls[slot].h);
                    let cols = text_area_cols(window.controls[slot].w);
                    let pos = match self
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
                    };
                    let area = &mut self.text_areas[pos];
                    area.text.clear();
                    area.text.extend_from_slice(text.as_bytes());
                    area.caret = text.len();
                    area.anchor = area.caret;
                    area.top_line = 0;
                    adjust_text_area_scroll(area, rows, cols);
                } else {
                    let field = &mut window.controls[slot];
                    field.value[..text.len()].copy_from_slice(text.as_bytes());
                    field.value_len = text.len();
                    field.caret = text.len();
                    field.anchor = field.caret;
                }
                self.dirty = true;
                push_event(
                    bus,
                    event_addr,
                    handle,
                    [WINDOW_EVENT_CHANGE, id, text.len() as u32, 0],
                );
                Ok(())
            }
            UiAction::Select {
                window,
                control,
                index: item_index,
            } => {
                let (index, slot) = self.find_action_control(window, control)?;
                let kind = self.windows[index].controls[slot].kind;
                if kind != control_kind::LIST {
                    return Err("control is not a list".to_string());
                }
                let handle = self.windows[index].handle;
                let control_id = self.windows[index].controls[slot].id;
                let visible = list_visible_rows(self.windows[index].controls[slot].h);
                let list_pos = self
                    .lists
                    .iter()
                    .position(|list| list.window == handle && list.control == control_id)
                    .ok_or_else(|| "list has no items".to_string())?;
                let count = self.lists[list_pos].items.len();
                if item_index >= count {
                    return Err(format!(
                        "item index out of range (0 to {})",
                        count.saturating_sub(1)
                    ));
                }
                self.focus_control_slot(index, slot);
                let changed = self.lists[list_pos].selected != item_index;
                self.lists[list_pos].selected = item_index;
                adjust_list_scroll(&mut self.lists[list_pos], visible);
                self.dirty = true;
                if changed {
                    push_event(
                        bus,
                        event_addr,
                        handle,
                        [WINDOW_EVENT_SELECT, control_id, item_index as u32, 0],
                    );
                }
                Ok(())
            }
            UiAction::Answer { window, button } => {
                let dialog_index = self
                    .dialog_index_for_window(window)
                    .ok_or_else(|| "window has no open dialog".to_string())?;
                let (values, count) = dialog_buttons(&self.dialogs[dialog_index]);
                if !values[..count].contains(&button) {
                    return Err("dialog has no such button".to_string());
                }
                if let Some(index) = self.find_window(window) {
                    self.focus_window(index);
                }
                self.answer_dialog(bus, event_addr, dialog_index, button);
                Ok(())
            }
        };
        if result.is_ok() {
            self.present_requested = true;
        }
        result
    }

    /// Find the open window `handle` and its control slot for `control`.
    pub(super) fn  find_action_control(&self, handle: u32, control: u32) -> Result<(usize, usize), String> {
        let index = self
            .find_window(handle)
            .ok_or_else(|| format!("no window with handle {handle}"))?;
        let slot = find_control(&self.windows[index], control)
            .ok_or_else(|| format!("no control with id {control}"))?;
        Ok((index, slot))
    }

    /// Toggle a check box or select a radio button. Turning a radio on turns
    /// off the other radios in the same group. Sends a change event with the
    /// new state (1 on, 0 off) when the state changes. Returns true when the
    /// state changed.
    pub(super) fn  press_check_control(
        &mut self,
        index: usize,
        slot: usize,
        bus: &mut Bus,
        event_addr: u32,
    ) -> bool {
        let window = &mut self.windows[index];
        let handle = window.handle;
        let id = window.controls[slot].id;
        let kind = window.controls[slot].kind;
        let group = window.controls[slot].group;
        let changed = if kind == control_kind::CHECKBOX {
            window.controls[slot].checked = !window.controls[slot].checked;
            true
        } else if kind == control_kind::RADIO {
            if window.controls[slot].checked {
                false
            } else {
                clear_radio_group(window, group, id);
                window.controls[slot].checked = true;
                true
            }
        } else {
            false
        };
        if changed {
            let state = if window.controls[slot].checked { 1 } else { 0 };
            self.dirty = true;
            push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, state, 0]);
        }
        changed
    }

    /// Remove control `id` and all its descendants. Returns true when the
    /// control existed.
    pub(super) fn  remove_control_tree(&mut self, handle: u32, id: u32) -> bool {
        let Some(index) = self.find_window(handle) else {
            return false;
        };
        if find_control(&self.windows[index], id).is_none() {
            return false;
        }
        let mut ids = Vec::new();
        collect_control_tree(&self.windows[index], id, &mut ids);
        let window = &mut self.windows[index];
        for &control_id in &ids {
            if let Some(slot) = find_control(window, control_id) {
                window.controls[slot].used = false;
            }
            if window.focus_control == control_id {
                window.focus_control = 0;
            }
            self.lists
                .retain(|list| !(list.window == handle && list.control == control_id));
            self.scrolls
                .retain(|state| !(state.window == handle && state.control == control_id));
            self.text_areas
                .retain(|area| !(area.window == handle && area.control == control_id));
            self.terminals
                .retain(|terminal| !(terminal.window == handle && terminal.control == control_id));
            if self.scroll_drag == handle && self.scroll_drag_control == control_id {
                self.scroll_drag = 0;
            }
            if self.text_drag == handle && self.text_drag_control == control_id {
                self.text_drag = 0;
            }
        }
        self.dirty = true;
        true
    }

    /// Move the focused control forward or back in creation order. Skips
    /// labels, containers and hidden controls, and wraps around.
    pub(super) fn  focus_step(&mut self, index: usize, backward: bool) {
        let window = &self.windows[index];
        let mut controls: Vec<(u32, u32)> = (0..CONTROL_MAX)
            .filter_map(|slot| {
                let control = &window.controls[slot];
                if control.used
                    && control_visible(window, control)
                    && control_focusable(control.kind, control.flags)
                {
                    Some((control.order, control.id))
                } else {
                    None
                }
            })
            .collect();
        if controls.is_empty() {
            return;
        }
        controls.sort_by_key(|&(order, _)| order);
        let current = window.focus_control;
        let next_id = match controls.iter().position(|&(_, id)| id == current) {
            Some(pos) if backward => controls[(pos + controls.len() - 1) % controls.len()].1,
            Some(pos) => controls[(pos + 1) % controls.len()].1,
            None if backward => controls[controls.len() - 1].1,
            None => controls[0].1,
        };
        if let Some(slot) = find_control(&self.windows[index], next_id) {
            self.focus_control_slot(index, slot);
        }
    }

    /// Make `page` the active page of window `index` when it is 0 or an
    /// existing page id. Clears focus when the focused control is hidden on
    /// the new page. Returns true when the active page changed.
    pub(super) fn  set_active_page(&mut self, index: usize, page: u32) -> bool {
        let window = &mut self.windows[index];
        if page != 0 && !window.page_exists(page) {
            return false;
        }
        if window.active_page == page {
            return false;
        }
        window.active_page = page;
        if window.focus_control != 0 {
            let hidden = find_control(window, window.focus_control)
                .map(|slot| !control_visible(window, &window.controls[slot]))
                .unwrap_or(false);
            if hidden {
                window.focus_control = 0;
            }
        }
        self.dirty = true;
        true
    }

    /// Focus a window and one of its controls. A text field caret moves to the
    /// end of the value.
    pub(super) fn  focus_control_slot(&mut self, index: usize, slot: usize) {
        self.focus_window(index);
        let window = &mut self.windows[index];
        let id = window.controls[slot].id;
        let handle = window.handle;
        let control = &mut window.controls[slot];
        if control.kind == control_kind::TEXT_FIELD {
            control.caret = control.value_len;
            control.anchor = control.caret;
        } else if control.kind == control_kind::TEXT_AREA {
            let rows = text_area_rows(control.h);
            let cols = text_area_cols(control.w);
            if let Some(area) = self
                .text_areas
                .iter_mut()
                .find(|area| area.window == handle && area.control == id)
            {
                area.caret = area.text.len();
                area.anchor = area.caret;
                adjust_text_area_scroll(area, rows, cols);
            }
        } else if control.kind == control_kind::TERMINAL {
            let rows = text_area_rows(control.h);
            let cols = text_area_cols(control.w);
            let pos = ensure_terminal(&mut self.terminals, handle, id);
            let terminal = &mut self.terminals[pos];
            let len = terminal.input.len();
            terminal.caret = len;
            terminal.clear_selection();
            terminal.follow = true;
            adjust_terminal_scroll(terminal, rows, cols);
        }
        window.focus_control = id;
        self.dirty = true;
    }
}
