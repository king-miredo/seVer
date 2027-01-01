use super::*;

impl UiService {
    /// Read the kernel app table when its address first appears or changes.
    /// The manifest and icon file of each app are read from the volume.
    pub(super) fn  refresh_app_table(&mut self, bus: &mut Bus) {
        let addr = match bus.read32(UI_APP_TABLE) {
            Ok(addr) if addr != 0 => addr,
            _ => return,
        };
        if self.apps_loaded && addr == self.app_table_addr {
            return;
        }
        self.app_table_addr = addr;
        self.apps_loaded = true;
        let count = ram_read(bus, addr).min(APP_TABLE_MAX as u32) as usize;
        let mut apps = Vec::with_capacity(count);
        for index in 0..count {
            let base = addr + app_table_entry_offset(index as u32);
            let id_len = (ram_read(bus, base) as usize).min(APP_ENTRY_ID_MAX);
            let name_len = (ram_read(bus, base + 4) as usize).min(APP_ENTRY_NAME_MAX);
            let mut id = vec![0u8; id_len];
            ram_read_bytes(bus, base + APP_ENTRY_ID_OFFSET, &mut id);
            let mut name = vec![0u8; name_len];
            ram_read_bytes(bus, base + APP_ENTRY_NAME_OFFSET, &mut name);
            let (category, icon, perm_bits) = self.read_app_meta(bus, &id);
            apps.push(AppEntry {
                id,
                name,
                category,
                icon,
                perm: perm_bits,
            });
        }
        self.apps = apps;
        self.recent
            .retain(|id| self.apps.iter().any(|app| &app.id == id));
        self.dirty = true;
        self.present_requested = true;
    }

    /// Read the `category`, `icon` and `perm` keys of an app manifest, and the
    /// icon file when it is valid. A missing or bad manifest or icon gives
    /// `other`, no icon and no requested capabilities.
    pub(super) fn  read_app_meta(&self, bus: &mut Bus, id: &[u8]) -> (u8, Option<Vec<u8>>, u32) {
        let Ok(id_text) = std::str::from_utf8(id) else {
            return (CATEGORY_OTHER, None, 0);
        };
        let mut category = CATEGORY_OTHER;
        let mut icon_name: Option<String> = None;
        let mut perm_bits = 0u32;
        let manifest_path = format!("apps/{id_text}/manifest");
        if let Ok(bytes) = bus.ui_read(&manifest_path, sver_vm::app::MANIFEST_MAX) {
            if let Ok(text) = std::str::from_utf8(&bytes) {
                for raw in text.split('\n') {
                    let line = raw.trim_matches(|c| c == ' ' || c == '\t' || c == '\r');
                    if line.is_empty() || line.starts_with('#') {
                        continue;
                    }
                    let Some((key, value)) = line.split_once('=') else {
                        continue;
                    };
                    let key = key.trim_matches(|c| c == ' ' || c == '\t');
                    let value = value.trim_matches(|c| c == ' ' || c == '\t');
                    if key == "category" {
                        category = category_from_name(value.as_bytes());
                    } else if key == "icon" && valid_icon_name(value) {
                        icon_name = Some(value.to_string());
                    } else if key == "perm" {
                        perm_bits = perm::parse(value.as_bytes()).unwrap_or(0);
                    }
                }
            }
        }
        let icon = icon_name.and_then(|name| {
            let path = format!("apps/{id_text}/{name}");
            bus.ui_read(&path, sver_vm::app::ICON_BYTES)
                .ok()
                .filter(|data| sver_vm::app::valid_icon(data))
                .map(|mut data| {
                    data.drain(..8);
                    data
                })
        });
        (category, icon, perm_bits)
    }

    /// Find an app by exact id, then by id or display name without case.
    pub(super) fn  find_app_index(&self, query: &str) -> Option<usize> {
        let bytes = query.as_bytes();
        if let Some(index) = self.apps.iter().position(|app| app.id == bytes) {
            return Some(index);
        }
        if let Some(index) = self
            .apps
            .iter()
            .position(|app| app.id.eq_ignore_ascii_case(bytes))
        {
            return Some(index);
        }
        self.apps
            .iter()
            .position(|app| app.name.eq_ignore_ascii_case(bytes))
    }

    pub(super) fn  launch_pending_runs(&mut self, bus: &mut Bus, event_addr: u32) {
        if self.pending_runs.is_empty() || !self.apps_loaded {
            return;
        }
        let pending = std::mem::take(&mut self.pending_runs);
        for query in pending {
            match self.find_app_index(&query) {
                Some(index) => {
                    self.launch_app(index, bus, event_addr);
                }
                None => eprintln!("sver: app not found: {query}"),
            }
        }
    }

    pub(super) fn  drain_requests(&mut self, bus: &mut Bus, request_addr: u32, event_addr: u32) {
        let mut read = ram_read(bus, request_addr + (RING_READ as u32) * 4);
        let write = ram_read(bus, request_addr + (RING_WRITE as u32) * 4);
        while read != write {
            if self.perm_prompt_open() {
                return;
            }
            let slot = read % REQUEST_SLOTS as u32;
            let slot_addr = request_addr + request_slot_offset(slot);
            let mut words = [0u32; REQUEST_WORDS];
            for (index, word) in words.iter_mut().enumerate() {
                *word = ram_read(bus, slot_addr + (index as u32) * 4);
            }
            // A protected clipboard call from an app with no answer asks the
            // user first. The request stays in the ring and retries after the
            // answer.
            if matches!(words[0], request::CLIP_SET | request::CLIP_GET)
                && !self.app_allows(words[REQUEST_APP_WORD], perm::CLIPBOARD)
                && self.prompt_for_app(words[REQUEST_APP_WORD], perm::CLIPBOARD, 0)
            {
                return;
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

    pub(super) fn  handle_request(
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
                let resize = words[6];
                let app_index = words[7];
                let mut title = [0u8; TITLE_MAX];
                title[..title_len].copy_from_slice(&slot_data(words)[..title_len]);
                let created = self.create_window(
                    bus,
                    owner,
                    app_index,
                    width,
                    height,
                    resize,
                    &title[..title_len],
                );
                Reply {
                    token,
                    value: created,
                }
            }
            request::WINDOW_GET_SIZE => {
                let value = match self.find_window(handle) {
                    Some(index) => {
                        let window = &self.windows[index];
                        ((window.client_h & 0xffff) << 16) | (window.client_w & 0xffff)
                    }
                    None => ERR_BAD_WINDOW,
                };
                Reply::value(value)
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
                    self.present_requested = true;
                }
                let _ = event_addr;
                Reply::none()
            }
            request::WINDOW_PRESENT => {
                if self.find_window(handle).is_some() {
                    if bus.display().content_revision() != self.content_revision {
                        self.dirty = true;
                    }
                    self.present_requested = true;
                }
                Reply::none()
            }
            request::SET_THEME => {
                let base = REQUEST_HEADER_WORDS;
                let id_len = words[3] as usize;
                let mut words16 = [0u32; 16];
                words16.copy_from_slice(&words[base..base + 16]);
                let mut value = 0u32;
                if id_len <= sver_vm::settings::THEME_NAME_MAX {
                    let mut theme_id = vec![0u8; id_len];
                    for (index, byte) in theme_id.iter_mut().enumerate() {
                        let word = words[SET_THEME_ID_WORD + index / 4];
                        *byte = (word >> ((index % 4) * 8)) as u8;
                    }
                    let id_valid = id_len == 0 || sver_vm::settings::valid_theme_name(&theme_id);
                    if id_valid {
                        if let Some(theme) = AbiTheme::from_words(&words16) {
                            self.theme.apply_abi(&theme);
                            if words[4] != 0 || theme_id != self.theme_art.id {
                                self.load_theme_art(bus, &theme_id);
                            }
                            let theme = self.theme;
                            for window in self.windows.iter_mut() {
                                if window.open {
                                    window.sync_outer(&theme);
                                }
                            }
                            self.clamp_windows(self.screen_width, self.screen_height);
                            self.dirty = true;
                            self.present_requested = true;
                            value = 1;
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::SET_FULLSCREEN => {
                let value = match words[3] {
                    0 => {
                        self.request_fullscreen(false);
                        1
                    }
                    1 => {
                        self.request_fullscreen(true);
                        1
                    }
                    _ => 0,
                };
                Reply { token: 0, value }
            }
            request::MENUBAR_SET => {
                let len = words[3] as usize;
                let stage_pa = words[REQUEST_HEADER_WORDS];
                let mut value = 0u32;
                if len <= MENUBAR_BYTES_MAX {
                    if let Some(index) = self.find_window(handle) {
                        let mut data = vec![0u8; len];
                        if len > 0 {
                            ram_read_bytes(bus, stage_pa, &mut data);
                        }
                        if let Some(bar) = parse_menubar(&data) {
                            let theme = self.theme;
                            let usable_h =
                                bus.display().height().saturating_sub(theme.taskbar_h) as i32;
                            let bar_h = if bar.is_empty() { 0 } else { MENUBAR_H };
                            let new_h =
                                self.windows[index].client_h + theme.top() + theme.bottom() + bar_h;
                            if new_h as i32 <= usable_h {
                                let window = &mut self.windows[index];
                                window.y = window.y.min((usable_h - new_h as i32).max(0));
                                window.menubar = bar;
                                window.sync_outer(&theme);
                                if matches!(
                                    self.menu.as_ref().map(|menu| menu.source),
                                    Some(MenuSource::Window { window, .. }) if window == handle
                                ) {
                                    self.menu = None;
                                }
                                self.dirty = true;
                                value = 1;
                            }
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_SET => {
                let arg0 = words[3];
                let kind = arg0 & 0xffff;
                let text_len = ((arg0 >> 16) & 0xff) as usize;
                let flags = arg0 & !0x00ff_ffff;
                let id = words[4];
                let xy = words[5];
                let wh = words[6];
                let x = (xy & 0xffff) as i32;
                let y = (xy >> 16) as i32;
                let w = wh & 0xffff;
                let h = wh >> 16;
                let stage_pa = words[REQUEST_HEADER_WORDS];
                let parent = words[CONTROL_SET_PARENT_WORD];
                let padding = words[CONTROL_SET_PADDING_WORD];
                let spacing = words[CONTROL_SET_SPACING_WORD];
                let anchors = words[CONTROL_SET_ANCHORS_WORD];
                let page = words[CONTROL_SET_PAGE_WORD];
                let mut value = 0u32;
                if let Some(index) = self.find_window(handle) {
                    let window = &mut self.windows[index];
                    let valid_kind = kind == control_kind::LABEL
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
                        || kind == control_kind::TAB;
                    let valid_flags = flags & !control_flag::MASK == 0
                        && (flags & control_flag::READ_ONLY == 0
                            || kind == control_kind::TEXT_AREA);
                    let fits = if parent == 0 {
                        w > 0
                            && h > 0
                            && x as u32 + w <= window.client_w
                            && y as u32 + h <= window.client_h
                    } else {
                        w > 0 && h > 0
                    };
                    let layout_valid = padding <= 0xffff
                        && spacing <= 0xffff
                        && anchors & !anchor::MASK == 0
                        && parent_allowed(window, id, kind, parent);
                    // Page 0 is shared. A free control takes its own page id;
                    // a child takes the page of its container, and its page
                    // word must be 0 or the same page.
                    let effective_page = if page as usize > PAGE_MAX {
                        None
                    } else if parent == 0 {
                        if page == 0 || window.page_exists(page) {
                            Some(page)
                        } else {
                            None
                        }
                    } else {
                        find_control(window, parent).and_then(|parent_slot| {
                            let parent_page = window.controls[parent_slot].page;
                            if page == 0 || page == parent_page {
                                Some(parent_page)
                            } else {
                                None
                            }
                        })
                    };
                    if valid_kind
                        && valid_flags
                        && id != 0
                        && id <= CONTROL_ID_MAX
                        && fits
                        && layout_valid
                        && effective_page.is_some()
                    {
                        let existing = find_control(window, id);
                        let order = match existing {
                            Some(existing_slot) => window.controls[existing_slot].order,
                            None => {
                                let order = window.next_control_order;
                                window.next_control_order = order.wrapping_add(1);
                                order
                            }
                        };
                        let slot = existing.or_else(|| free_control(window));
                        if let Some(slot) = slot {
                            let mut text = [0u8; CONTROL_TEXT_MAX];
                            if text_len > 0 {
                                ram_read_bytes(bus, stage_pa, &mut text[..text_len]);
                            }
                            let control = &mut window.controls[slot];
                            // Updating an existing control keeps its value. A new
                            // control, or a kind change, starts with an empty value.
                            let keep_value = existing.is_some()
                                && control.kind == kind
                                && kind == control_kind::TEXT_FIELD;
                            let keep_items = existing.is_some()
                                && control.kind == kind
                                && kind == control_kind::LIST;
                            let keep_scroll = existing.is_some()
                                && control.kind == kind
                                && kind == control_kind::SCROLL_AREA;
                            let keep_text_area = existing.is_some()
                                && control.kind == kind
                                && kind == control_kind::TEXT_AREA;
                            let keep_terminal = existing.is_some()
                                && control.kind == kind
                                && kind == control_kind::TERMINAL;
                            let keep_checked = existing.is_some()
                                && control.kind == kind
                                && (kind == control_kind::CHECKBOX || kind == control_kind::RADIO);
                            let keep_group = existing.is_some()
                                && control.kind == kind
                                && kind == control_kind::RADIO;
                            let keep_slider = existing.is_some()
                                && control.kind == kind
                                && kind == control_kind::SLIDER;
                            control.used = true;
                            control.kind = kind;
                            control.flags = flags;
                            control.id = id;
                            control.x = x;
                            control.y = y;
                            control.w = w;
                            control.h = h;
                            control.parent = parent;
                            control.padding = padding;
                            control.spacing = spacing;
                            control.anchors = anchors;
                            control.order = order;
                            control.page = effective_page.unwrap_or(0);
                            control.text = text;
                            control.text_len = text_len;
                            if !keep_checked {
                                control.checked = false;
                            }
                            if !keep_group {
                                control.group = 0;
                            }
                            if !keep_slider {
                                control.slider_min = 0;
                                control.slider_max = 100;
                                control.slider_value = 0;
                            }
                            if !keep_value {
                                control.value = [0; CONTROL_TEXT_MAX];
                                control.value_len = 0;
                                control.caret = 0;
                                control.anchor = 0;
                            }
                            if !keep_items {
                                self.lists
                                    .retain(|list| !(list.window == handle && list.control == id));
                            }
                            if !keep_scroll {
                                self.scrolls.retain(|state| {
                                    !(state.window == handle && state.control == id)
                                });
                            }
                            if !keep_text_area {
                                self.text_areas
                                    .retain(|area| !(area.window == handle && area.control == id));
                            }
                            if !keep_terminal {
                                self.terminals.retain(|terminal| {
                                    !(terminal.window == handle && terminal.control == id)
                                });
                            }
                            let focusable = control_focusable(kind, flags)
                                && (control.page == 0 || control.page == window.active_page);
                            if window.focus_control == id && !focusable {
                                window.focus_control = 0;
                            }
                            if kind == control_kind::SCROLL_AREA {
                                let view = scroll_view_h(h);
                                if let Some(state) = self
                                    .scrolls
                                    .iter_mut()
                                    .find(|state| state.window == handle && state.control == id)
                                {
                                    let max_top = state.content_h.saturating_sub(view);
                                    if state.top > max_top {
                                        state.top = max_top;
                                    }
                                }
                            }
                            relayout_window(window);
                            self.dirty = true;
                            value = 1;
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::PAGE_CREATE => {
                let page = words[3];
                let title_len = words[4] as usize;
                let mut value = 0u32;
                if page >= 1
                    && page as usize <= PAGE_MAX
                    && (1..=PAGE_TITLE_MAX).contains(&title_len)
                    && std::str::from_utf8(&slot_data(words)[..title_len]).is_ok()
                {
                    if let Some(index) = self.find_window(handle) {
                        let window = &mut self.windows[index];
                        if window.page_count < PAGE_MAX && !window.page_exists(page) {
                            let mut entry = Page::empty();
                            entry.id = page;
                            entry.title[..title_len]
                                .copy_from_slice(&slot_data(words)[..title_len]);
                            entry.title_len = title_len;
                            window.pages[window.page_count] = entry;
                            window.page_count += 1;
                            if window.page_count == 1 {
                                window.active_page = page;
                            }
                            self.dirty = true;
                            value = 1;
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::PAGE_SET_TITLE => {
                let page = words[3];
                let title_len = words[4] as usize;
                let mut value = 0u32;
                if (1..=PAGE_TITLE_MAX).contains(&title_len)
                    && std::str::from_utf8(&slot_data(words)[..title_len]).is_ok()
                {
                    if let Some(index) = self.find_window(handle) {
                        let window = &mut self.windows[index];
                        if let Some(page_index) = window.page_index(page) {
                            let entry = &mut window.pages[page_index];
                            entry.title = [0; PAGE_TITLE_MAX];
                            entry.title[..title_len]
                                .copy_from_slice(&slot_data(words)[..title_len]);
                            entry.title_len = title_len;
                            self.dirty = true;
                            value = 1;
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::PAGE_REMOVE => {
                let page = words[3];
                let mut value = 0u32;
                if page >= 1 && page as usize <= PAGE_MAX {
                    if let Some(index) = self.find_window(handle) {
                        if let Some(page_index) = self.windows[index].page_index(page) {
                            let mut roots = Vec::new();
                            for slot in 0..CONTROL_MAX {
                                let control = &self.windows[index].controls[slot];
                                if control.used && control.parent == 0 && control.page == page {
                                    roots.push(control.id);
                                }
                            }
                            for id in roots {
                                self.remove_control_tree(handle, id);
                            }
                            let window = &mut self.windows[index];
                            for shift in page_index..window.page_count - 1 {
                                window.pages[shift] = window.pages[shift + 1];
                            }
                            window.page_count -= 1;
                            window.pages[window.page_count] = Page::empty();
                            if window.active_page == page {
                                window.active_page = if page_index < window.page_count {
                                    window.pages[page_index].id
                                } else if page_index > 0 {
                                    window.pages[page_index - 1].id
                                } else {
                                    0
                                };
                            }
                            self.dirty = true;
                            value = 1;
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::PAGE_SET => {
                let page = words[3];
                let mut value = 0u32;
                if page as usize <= PAGE_MAX {
                    if let Some(index) = self.find_window(handle) {
                        if page == 0 || self.windows[index].page_exists(page) {
                            self.set_active_page(index, page);
                            value = 1;
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_REMOVE => {
                let id = words[3];
                let value = if self.remove_control_tree(handle, id) {
                    1
                } else {
                    0
                };
                Reply { token: 0, value }
            }
            request::CONTROL_GET_TEXT => {
                let id = words[3];
                let cap = (words[4] as usize).min(TEXT_AREA_TEXT_MAX);
                let stage_pa = words[5];
                let mut value = ERR_BAD_COMMAND;
                if let Some(index) = self.find_window(handle) {
                    let window = &self.windows[index];
                    if let Some(slot) = find_control(window, id) {
                        let control = &window.controls[slot];
                        if control.kind == control_kind::TAB {
                            return Reply {
                                token: 0,
                                value: ERR_BAD_COMMAND,
                            };
                        }
                        let (text, text_len): (&[u8], usize) = match control.kind {
                            control_kind::TEXT_FIELD => {
                                (&control.value[..control.value_len], control.value_len)
                            }
                            control_kind::LIST => match self
                                .lists
                                .iter()
                                .find(|list| list.window == handle && list.control == id)
                                .and_then(|list| list.items.get(list.selected))
                            {
                                Some(item) => (&item[..], item.len()),
                                None => (&[], 0),
                            },
                            control_kind::TEXT_AREA => {
                                match find_text_area(&self.text_areas, handle, id) {
                                    Some(area) => (&area.text[..], area.text.len()),
                                    None => (&[], 0),
                                }
                            }
                            control_kind::TERMINAL => {
                                match find_terminal(&self.terminals, handle, id) {
                                    Some(terminal) => (&terminal.input[..], terminal.input.len()),
                                    None => (&[], 0),
                                }
                            }
                            _ => (&control.text[..control.text_len], control.text_len),
                        };
                        let count = text_len.min(cap);
                        if count > 0 {
                            ram_write_bytes(bus, stage_pa, &text[..count]);
                        }
                        value = text_len as u32;
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_SET_TEXT => {
                let id = words[3];
                let len = words[4] as usize;
                let stage_pa = words[5];
                let mode = words[6];
                let append = mode & text_mode::APPEND != 0;
                let keep_caret = mode & text_mode::KEEP_CARET != 0;
                let keep_scroll = mode & text_mode::KEEP_SCROLL != 0;
                let mut value = 0u32;
                if mode & !text_mode::MASK == 0 && len <= TEXT_AREA_TEXT_MAX {
                    if let Some(index) = self.find_window(handle) {
                        let window = &mut self.windows[index];
                        if let Some(slot) = find_control(window, id) {
                            let kind = window.controls[slot].kind;
                            let limit = if kind == control_kind::TEXT_AREA {
                                TEXT_AREA_TEXT_MAX
                            } else {
                                CONTROL_TEXT_MAX
                            };
                            let is_text_area = kind == control_kind::TEXT_AREA;
                            let is_text_field = kind == control_kind::TEXT_FIELD;
                            let old_len = if is_text_area {
                                self.text_areas
                                    .iter()
                                    .find(|area| area.window == handle && area.control == id)
                                    .map(|area| area.text.len())
                                    .unwrap_or(0)
                            } else if is_text_field {
                                window.controls[slot].value_len
                            } else {
                                window.controls[slot].text_len
                            };
                            let new_len = if append { old_len + len } else { len };
                            if len <= limit
                                && new_len <= limit
                                && kind != control_kind::LIST
                                && kind != control_kind::SCROLL_AREA
                                && kind != control_kind::TERMINAL
                                && kind != control_kind::TAB
                            {
                                let mut text = vec![0u8; len];
                                if len > 0 {
                                    ram_read_bytes(bus, stage_pa, &mut text[..len]);
                                }
                                if is_text_area {
                                    let rows = text_area_rows(window.controls[slot].h);
                                    let cols = text_area_cols(window.controls[slot].w);
                                    let pos = match self.text_areas.iter().position(|area| {
                                        area.window == handle && area.control == id
                                    }) {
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
                                    let old_caret = area.caret.min(area.text.len());
                                    let old_top = area.top_line;
                                    if append {
                                        area.text.extend_from_slice(&text);
                                    } else {
                                        area.text = text;
                                    }
                                    area.caret = if keep_caret {
                                        old_caret.min(area.text.len())
                                    } else if append {
                                        area.text.len()
                                    } else {
                                        0
                                    };
                                    // A programmatic text change clears the selection.
                                    area.anchor = area.caret;
                                    if keep_scroll {
                                        area.top_line = old_top;
                                        let max_top = text_area_line_count(&area.text, cols)
                                            .saturating_sub(rows);
                                        if area.top_line > max_top {
                                            area.top_line = max_top;
                                        }
                                    } else {
                                        adjust_text_area_scroll(area, rows, cols);
                                    }
                                } else if is_text_field {
                                    let field = &mut window.controls[slot];
                                    let old_caret = field.caret.min(field.value_len);
                                    if append {
                                        field.value[field.value_len..field.value_len + len]
                                            .copy_from_slice(&text[..len]);
                                        field.value_len += len;
                                    } else {
                                        field.value[..len].copy_from_slice(&text[..len]);
                                        field.value_len = len;
                                    }
                                    field.caret = if keep_caret {
                                        old_caret.min(field.value_len)
                                    } else {
                                        field.value_len
                                    };
                                    field.anchor = field.caret;
                                } else {
                                    let control = &mut window.controls[slot];
                                    if append {
                                        let start = control.text_len;
                                        control.text[start..start + len]
                                            .copy_from_slice(&text[..len]);
                                        control.text_len = start + len;
                                    } else {
                                        control.text[..len].copy_from_slice(&text[..len]);
                                        control.text_len = len;
                                    }
                                }
                                self.dirty = true;
                                value = 1;
                            }
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_LIST_CLEAR => {
                let id = words[3];
                let mut value = 0u32;
                if let Some(index) = self.find_window(handle) {
                    let window = &self.windows[index];
                    if let Some(slot) = find_control(window, id) {
                        if window.controls[slot].kind == control_kind::LIST {
                            if let Some(list) = self
                                .lists
                                .iter_mut()
                                .find(|list| list.window == handle && list.control == id)
                            {
                                list.items.clear();
                                list.selected = 0;
                                list.top = 0;
                            }
                            self.dirty = true;
                            value = 1;
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_LIST_ADD => {
                let id = words[3];
                let len = (words[4] as usize).min(CONTROL_TEXT_MAX);
                let stage_pa = words[5];
                let mut value = 0u32;
                if let Some(index) = self.find_window(handle) {
                    let window = &self.windows[index];
                    if let Some(slot) = find_control(window, id) {
                        if window.controls[slot].kind == control_kind::LIST {
                            let list_pos = self
                                .lists
                                .iter()
                                .position(|list| list.window == handle && list.control == id);
                            let has_room = match list_pos {
                                Some(pos) => self.lists[pos].items.len() < LIST_ITEMS_MAX,
                                None => true,
                            };
                            if !has_room {
                                value = ERR_NO_SPACE;
                            } else {
                                let mut text = vec![0u8; len];
                                if len > 0 {
                                    ram_read_bytes(bus, stage_pa, &mut text[..len]);
                                }
                                let list_pos = match list_pos {
                                    Some(pos) => pos,
                                    None => {
                                        self.lists.push(ListItems {
                                            window: handle,
                                            control: id,
                                            items: Vec::new(),
                                            selected: 0,
                                            top: 0,
                                        });
                                        self.lists.len() - 1
                                    }
                                };
                                let list = &mut self.lists[list_pos];
                                list.items.push(text);
                                if list.items.len() == 1 {
                                    list.selected = 0;
                                    list.top = 0;
                                }
                                self.dirty = true;
                                value = 1;
                            }
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_SCROLL_SET => {
                let id = words[3];
                let content_h = words[4];
                let mut value = 0u32;
                if let Some(index) = self.find_window(handle) {
                    let window = &self.windows[index];
                    if let Some(slot) = find_control(window, id) {
                        if window.controls[slot].kind == control_kind::SCROLL_AREA {
                            let view = scroll_view_h(window.controls[slot].h);
                            let max_top = content_h.saturating_sub(view);
                            match self
                                .scrolls
                                .iter_mut()
                                .find(|state| state.window == handle && state.control == id)
                            {
                                Some(state) => {
                                    state.content_h = content_h;
                                    if state.top > max_top {
                                        state.top = max_top;
                                    }
                                }
                                None => self.scrolls.push(ScrollAreaState {
                                    window: handle,
                                    control: id,
                                    content_h,
                                    top: 0,
                                }),
                            }
                            self.dirty = true;
                            value = 1;
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_SCROLL_GET => {
                let id = words[3];
                let mut value = ERR_BAD_COMMAND;
                if let Some(index) = self.find_window(handle) {
                    let window = &self.windows[index];
                    if let Some(slot) = find_control(window, id) {
                        if window.controls[slot].kind == control_kind::SCROLL_AREA {
                            value = self
                                .scrolls
                                .iter()
                                .find(|state| state.window == handle && state.control == id)
                                .map(|state| state.top)
                                .unwrap_or(0);
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_SET_CHECKED => {
                let id = words[3];
                let on = words[4];
                let mut value = 0u32;
                if on <= 1 {
                    if let Some(index) = self.find_window(handle) {
                        let window = &mut self.windows[index];
                        if let Some(slot) = find_control(window, id) {
                            let kind = window.controls[slot].kind;
                            if kind == control_kind::CHECKBOX || kind == control_kind::RADIO {
                                if on == 1 && kind == control_kind::RADIO {
                                    let group = window.controls[slot].group;
                                    clear_radio_group(window, group, id);
                                }
                                window.controls[slot].checked = on == 1;
                                self.dirty = true;
                                value = 1;
                            }
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_GET_CHECKED => {
                let id = words[3];
                let mut value = ERR_BAD_COMMAND;
                if let Some(index) = self.find_window(handle) {
                    let window = &self.windows[index];
                    if let Some(slot) = find_control(window, id) {
                        let control = &window.controls[slot];
                        if control.kind == control_kind::CHECKBOX
                            || control.kind == control_kind::RADIO
                        {
                            value = if control.checked { 1 } else { 0 };
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_SET_GROUP => {
                let id = words[3];
                let group = words[4];
                let mut value = 0u32;
                if let Some(index) = self.find_window(handle) {
                    let window = &mut self.windows[index];
                    if let Some(slot) = find_control(window, id) {
                        if window.controls[slot].kind == control_kind::RADIO {
                            if window.controls[slot].checked {
                                clear_radio_group(window, group, id);
                            }
                            window.controls[slot].group = group;
                            value = 1;
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_SET_SLIDER => {
                let id = words[3];
                let min = words[4];
                let max = words[5];
                let mut value = 0u32;
                if min < max && max <= 0xffff {
                    if let Some(index) = self.find_window(handle) {
                        let window = &mut self.windows[index];
                        if let Some(slot) = find_control(window, id) {
                            let control = &mut window.controls[slot];
                            if control.kind == control_kind::SLIDER {
                                control.slider_min = min;
                                control.slider_max = max;
                                control.slider_value = control.slider_value.clamp(min, max);
                                self.dirty = true;
                                value = 1;
                            }
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_GET_SLIDER => {
                let id = words[3];
                let mut value = ERR_BAD_COMMAND;
                if let Some(index) = self.find_window(handle) {
                    let window = &self.windows[index];
                    if let Some(slot) = find_control(window, id) {
                        let control = &window.controls[slot];
                        if control.kind == control_kind::SLIDER {
                            value = control.slider_value;
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_SET_SLIDER_VALUE => {
                let id = words[3];
                let requested = words[4];
                let mut value = 0u32;
                if let Some(index) = self.find_window(handle) {
                    let window = &mut self.windows[index];
                    if let Some(slot) = find_control(window, id) {
                        let control = &mut window.controls[slot];
                        if control.kind == control_kind::SLIDER {
                            control.slider_value =
                                requested.clamp(control.slider_min, control.slider_max);
                            self.dirty = true;
                            value = 1;
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_FOCUS => {
                let id = words[3];
                let mut value = 0u32;
                if let Some(index) = self.find_window(handle) {
                    let focusable = find_control(&self.windows[index], id)
                        .map(|slot| {
                            let window = &self.windows[index];
                            let control = &window.controls[slot];
                            control_focusable(control.kind, control.flags)
                                && control_visible(window, control)
                        })
                        .unwrap_or(false);
                    if focusable {
                        if let Some(slot) = find_control(&self.windows[index], id) {
                            self.focus_control_slot(index, slot);
                            value = 1;
                        }
                    }
                } else {
                    value = ERR_BAD_WINDOW;
                }
                Reply { token: 0, value }
            }
            request::TERMINAL_WRITE => {
                let id = words[3];
                let len = words[4] as usize;
                let mode = words[5];
                let stage_pa = words[6];
                let mut value = 0u32;
                if len <= TERMINAL_TEXT_MAX && mode & !terminal_mode::MASK == 0 {
                    if let Some(index) = self.find_window(handle) {
                        let slot = find_control(&self.windows[index], id).filter(|&slot| {
                            self.windows[index].controls[slot].kind == control_kind::TERMINAL
                        });
                        if let Some(slot) = slot {
                            let mut text = vec![0u8; len];
                            if len > 0 {
                                ram_read_bytes(bus, stage_pa, &mut text[..len]);
                            }
                            if terminal_text_valid(&text) {
                                let control = &self.windows[index].controls[slot];
                                let rows = text_area_rows(control.h);
                                let cols = text_area_cols(control.w);
                                let pos = ensure_terminal(&mut self.terminals, handle, id);
                                terminal_apply_write(
                                    &mut self.terminals[pos],
                                    &text,
                                    mode,
                                    rows,
                                    cols,
                                );
                                self.dirty = true;
                                value = 1;
                            }
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::TERMINAL_READ => {
                let id = words[3];
                let capacity = (words[4] as usize).min(TERMINAL_LINE_MAX);
                let stage_pa = words[5];
                let mut value = ERR_BAD_COMMAND;
                if let Some(index) = self.find_window(handle) {
                    let kind = find_control(&self.windows[index], id)
                        .map(|slot| self.windows[index].controls[slot].kind);
                    if kind == Some(control_kind::TERMINAL) {
                        let pending = find_terminal(&self.terminals, handle, id)
                            .and_then(|terminal| terminal.pending.clone());
                        match pending {
                            None => value = ERR_NOT_FOUND,
                            Some(line) if line.len() > capacity => value = ERR_TOO_SMALL,
                            Some(line) => {
                                if !line.is_empty() {
                                    ram_write_bytes(bus, stage_pa, &line);
                                }
                                if let Some(pos) = self
                                    .terminals
                                    .iter()
                                    .position(|term| term.window == handle && term.control == id)
                                {
                                    self.terminals[pos].pending = None;
                                }
                                value = line.len() as u32;
                            }
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::INFO_TEXT => {
                let name_len = words[3] as usize;
                let capacity = words[4] as usize;
                let stage_pa = words[5];
                let mut answer = [0u8; info::TEXT_MAX];
                let text: &[u8] = if name_len <= info::NAME_MAX {
                    let mut query = [0u8; info::NAME_MAX];
                    if name_len > 0 {
                        ram_read_bytes(bus, stage_pa, &mut query[..name_len]);
                    }
                    match &query[..name_len] {
                        info::name::HOST_WIDTH => {
                            let width = bus.read32(HOST_DISPLAY_WIDTH).unwrap_or(0);
                            let len = format_decimal(u64::from(width), &mut answer);
                            &answer[..len]
                        }
                        info::name::HOST_HEIGHT => {
                            let height = bus.read32(HOST_DISPLAY_HEIGHT).unwrap_or(0);
                            let len = format_decimal(u64::from(height), &mut answer);
                            &answer[..len]
                        }
                        info::name::HOST_FULLSCREEN => {
                            let fullscreen = u64::from(bus.host_fullscreen());
                            let len = format_decimal(fullscreen, &mut answer);
                            &answer[..len]
                        }
                        info::name::SVER_VERSION => env!("CARGO_PKG_VERSION").as_bytes(),
                        _ => info::NO_INFO,
                    }
                } else {
                    info::NO_INFO
                };
                let value = if text.len() > capacity {
                    ERR_TOO_SMALL
                } else {
                    ram_write_bytes(bus, stage_pa, text);
                    text.len() as u32
                };
                Reply { token: 0, value }
            }
            request::CLIP_SET => {
                if !self.app_allows(words[REQUEST_APP_WORD], perm::CLIPBOARD) {
                    return Reply {
                        token: 0,
                        value: ERR_DENIED,
                    };
                }
                let len = words[3] as usize;
                let stage_pa = words[REQUEST_HEADER_WORDS];
                let value = if len <= clip::TEXT_MAX {
                    let mut bytes = vec![0u8; len];
                    if len > 0 {
                        ram_read_bytes(bus, stage_pa, &mut bytes);
                    }
                    match std::str::from_utf8(&bytes) {
                        Ok(text) if !text.contains('\0') => {
                            if self.clipboard_set(text) {
                                1
                            } else {
                                0
                            }
                        }
                        _ => 0,
                    }
                } else {
                    0
                };
                Reply { token: 0, value }
            }
            request::CLIP_GET => {
                if !self.app_allows(words[REQUEST_APP_WORD], perm::CLIPBOARD) {
                    return Reply {
                        token: 0,
                        value: ERR_DENIED,
                    };
                }
                let capacity = words[3] as usize;
                let stage_pa = words[REQUEST_HEADER_WORDS];
                let value = if capacity <= clip::TEXT_MAX {
                    match self.clipboard_get() {
                        Ok(text) => {
                            let bytes = text.as_bytes();
                            if bytes.contains(&0) {
                                ERR_IO
                            } else if bytes.len() > capacity {
                                ERR_TOO_SMALL
                            } else {
                                ram_write_bytes(bus, stage_pa, bytes);
                                bytes.len() as u32
                            }
                        }
                        Err(()) => ERR_IO,
                    }
                } else {
                    ERR_BAD_COMMAND
                };
                Reply { token: 0, value }
            }
            request::FRAME_MS => {
                let value = self.frames.ms_to_window(Instant::now());
                Reply { token: 0, value }
            }
            request::DIALOG_REQUEST => {
                let kind = words[3];
                let buttons = words[4];
                let title_len = words[5] as usize;
                let message_len = words[6] as usize;
                let stage_pa = words[REQUEST_HEADER_WORDS];
                let initial_color = words[REQUEST_HEADER_WORDS + 1];
                let picker = kind == DIALOG_GRAY_PICKER || kind == DIALOG_RGB_PICKER;
                let mut value = 0u32;
                let valid_buttons = match kind {
                    DIALOG_ALERT | DIALOG_GRAY_PICKER | DIALOG_RGB_PICKER => buttons == 0,
                    DIALOG_CONFIRM => {
                        buttons != 0
                            && buttons
                                & !(DIALOG_BUTTON_YES | DIALOG_BUTTON_NO | DIALOG_BUTTON_CANCEL)
                                == 0
                    }
                    _ => false,
                };
                if valid_buttons
                    && (!picker || sver_vm::settings::valid_color_word(initial_color))
                    && title_len <= DIALOG_TITLE_MAX
                    && message_len <= DIALOG_MESSAGE_MAX
                    && !self.has_open_dialog(handle)
                {
                    if let Some(index) = self.find_window(handle) {
                        let ramp = *bus.display().ramp();
                        let mut title = [0u8; DIALOG_TITLE_MAX];
                        let mut message = [0u8; DIALOG_MESSAGE_MAX];
                        if title_len > 0 {
                            ram_read_bytes(bus, stage_pa, &mut title[..title_len]);
                        }
                        if message_len > 0 {
                            ram_read_bytes(
                                bus,
                                stage_pa.wrapping_add(title_len as u32),
                                &mut message[..message_len],
                            );
                        }
                        let color = match kind {
                            DIALOG_GRAY_PICKER => picker_gray_level(initial_color, &ramp),
                            DIALOG_RGB_PICKER => picker_rgb(initial_color, &ramp),
                            _ => 0,
                        };
                        self.dialogs.push(Dialog {
                            window: handle,
                            kind,
                            buttons,
                            title,
                            title_len,
                            message,
                            message_len,
                            focus: 0,
                            color,
                            channel: 0,
                        });
                        self.focus_window(index);
                        self.present_requested = true;
                        value = 1;
                    }
                }
                Reply { token: 0, value }
            }
            request::FILE_DIALOG => {
                let kind = words[3];
                let title_len = words[4] as usize;
                let app_id_len = words[5] as usize;
                let start_len = words[6] as usize;
                let stage_pa = words[REQUEST_HEADER_WORDS];
                let mut value = 0u32;
                if (kind == FILE_DIALOG_OPEN || kind == FILE_DIALOG_SAVE)
                    && title_len <= FILE_DIALOG_TITLE_MAX
                    && app_id_len <= sver_vm::ui::APP_ENTRY_ID_MAX
                    && start_len <= FILE_PATH_MAX
                    && !self.has_open_dialog(handle)
                {
                    if let Some(index) = self.find_window(handle) {
                        let mut title = [0u8; DIALOG_TITLE_MAX];
                        if title_len > 0 {
                            ram_read_bytes(bus, stage_pa, &mut title[..title_len]);
                        }
                        let mut app_id = vec![0u8; app_id_len];
                        if app_id_len > 0 {
                            ram_read_bytes(
                                bus,
                                stage_pa.wrapping_add(title_len as u32),
                                &mut app_id,
                            );
                        }
                        let mut start = vec![0u8; start_len];
                        if start_len > 0 {
                            ram_read_bytes(
                                bus,
                                stage_pa.wrapping_add((title_len + app_id_len) as u32),
                                &mut start,
                            );
                        }
                        let app_id = String::from_utf8_lossy(&app_id).into_owned();
                        let start = String::from_utf8_lossy(&start).into_owned();
                        let start_valid = !start.is_empty()
                            && !start.starts_with('/')
                            && start.split('/').all(|part| {
                                !part.is_empty()
                                    && part != "."
                                    && part != ".."
                                    && !part.contains('\0')
                            });
                        let app_candidate = if app_id.is_empty() {
                            String::new()
                        } else {
                            format!("apps/{app_id}")
                        };
                        let dir = if start_valid
                            && bus
                                .ui_stat(&start)
                                .map(|stat| stat.kind == FileKind::Dir)
                                .unwrap_or(false)
                        {
                            start
                        } else if !app_candidate.is_empty()
                            && bus
                                .ui_stat(&app_candidate)
                                .map(|stat| stat.kind == FileKind::Dir)
                                .unwrap_or(false)
                        {
                            app_candidate
                        } else {
                            String::new()
                        };
                        self.file_dialog_paths
                            .retain(|(window, _)| *window != handle);
                        self.file_dialogs.push(FileDialog {
                            window: handle,
                            kind,
                            title,
                            title_len,
                            dir,
                            entries: Vec::new(),
                            selected: None,
                            top: 0,
                            name: Vec::new(),
                            caret: 0,
                            anchor: 0,
                            overwrite: false,
                            confirm_focus: 1,
                            focus: 0,
                        });
                        let file_index = self.file_dialogs.len() - 1;
                        self.file_dialog_load(bus, file_index);
                        self.focus_window(index);
                        self.present_requested = true;
                        value = 1;
                    }
                }
                Reply { token: 0, value }
            }
            request::FILE_DIALOG_PATH => {
                let capacity = words[3] as usize;
                let stage_pa = words[REQUEST_HEADER_WORDS];
                let value = match self
                    .file_dialog_paths
                    .iter()
                    .find(|(window, _)| *window == handle)
                {
                    None => ERR_BAD_COMMAND,
                    Some((_, path)) if path.len() > capacity => ERR_TOO_SMALL,
                    Some((_, path)) => {
                        if !path.is_empty() {
                            ram_write_bytes(bus, stage_pa, path);
                        }
                        path.len() as u32
                    }
                };
                Reply { token: 0, value }
            }
            _ => Reply::none(),
        }
    }

    /// Keep open windows inside the screen after the screen shrinks.
    /// Pick the next cascade position for a window of `window_w` by
    /// `window_h`. A window that does not fit at the next step restarts the
    /// cascade at the top left with a small horizontal shift.
    pub(super) fn  next_cascade_position(
        &mut self,
        window_w: i32,
        window_h: i32,
        screen_w: i32,
        usable_h: i32,
    ) -> (i32, i32) {
        let max_x = (screen_w - window_w).max(0);
        let max_y = (usable_h - window_h).max(0);
        if self.cascade_x > max_x || self.cascade_y > max_y {
            self.cascade_start_x += CASCADE_RESTART_X;
            if self.cascade_start_x > max_x {
                self.cascade_start_x = CASCADE_X.min(max_x);
            }
            self.cascade_x = self.cascade_start_x;
            self.cascade_y = CASCADE_Y.min(max_y);
        }
        let x = self.cascade_x;
        let y = self.cascade_y;
        self.cascade_x = x + CASCADE_STEP_X;
        self.cascade_y = y + CASCADE_STEP_Y;
        (x, y)
    }

    pub(super) fn  clamp_windows(&mut self, screen_width: i32, screen_height: i32) {
        let usable_h = (screen_height - self.theme.taskbar_h as i32).max(0);
        for window in self.windows.iter_mut() {
            if !window.open {
                continue;
            }
            let (x, y) = clamp_window_position(
                window.x,
                window.y,
                window.w,
                window.h,
                screen_width,
                usable_h,
            );
            window.x = x;
            window.y = y;
        }
    }

    pub(super) fn  create_window(
        &mut self,
        bus: &mut Bus,
        owner: u32,
        app_index: u32,
        width: u32,
        height: u32,
        resize: u32,
        title: &[u8],
    ) -> u32 {
        if width == 0 || height == 0 {
            return 0;
        }
        let resizable = window_resize::is_resizable(resize);
        let min_w = window_resize::min_w(resize);
        let min_h = window_resize::min_h(resize);
        if resizable {
            if min_w == 0 || min_h == 0 || min_w > width || min_h > height {
                return 0;
            }
        } else if resize != 0 {
            return 0;
        }
        let theme = self.theme;
        let screen_w = bus.display().width() as i32;
        let usable_h = bus.display().height().saturating_sub(theme.taskbar_h) as i32;
        let outer_w = width + theme.left() + theme.right();
        let outer_h = height + theme.top() + theme.bottom();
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
        let (x, y) = self.next_cascade_position(outer_w as i32, outer_h as i32, screen_w, usable_h);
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
        window.resizable = resizable;
        window.min_w = min_w;
        window.min_h = min_h;
        window.app_index = app_index;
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

    pub(super) fn  close_window(&mut self, bus: &mut Bus, index: usize) {
        let handle = self.windows[index].handle;
        let _ = bus.ui_destroy_surface(handle);
        self.windows[index] = Window::empty();
        self.lists.retain(|list| list.window != handle);
        self.scrolls.retain(|state| state.window != handle);
        self.text_areas.retain(|area| area.window != handle);
        self.terminals.retain(|terminal| terminal.window != handle);
        self.dialogs.retain(|dialog| dialog.window != handle);
        self.file_dialogs.retain(|dialog| dialog.window != handle);
        self.file_dialog_paths
            .retain(|(window, _)| *window != handle);
        if self.focused == handle {
            self.focused = 0;
        }
        if self.drag_handle == handle {
            self.drag_handle = 0;
        }
        if self.resize_handle == handle {
            self.resize_handle = 0;
        }
        if self.mouse_capture == handle {
            self.mouse_capture = 0;
        }
        if self.scroll_drag == handle {
            self.scroll_drag = 0;
        }
        if matches!(
            self.menu.as_ref().map(|menu| menu.source),
            Some(MenuSource::Window { window, .. }) if window == handle
        ) {
            self.menu = None;
        }
        self.dirty = true;
    }

    #[cfg(test)]
    pub(super) fn  open_count(&self) -> usize {
        self.windows.iter().filter(|window| window.open).count()
    }

    pub(super) fn  find_window(&self, handle: u32) -> Option<usize> {
        (0..MAX_WINDOWS).find(|&index| {
            let window = &self.windows[index];
            window.open && window.handle == handle
        })
    }
}
