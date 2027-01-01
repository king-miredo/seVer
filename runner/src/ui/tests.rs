    use super::*;

    fn write_request(
        machine: &mut sver_vm::Machine,
        request_addr: u32,
        index: u32,
        words: &[u32; REQUEST_WORDS],
    ) {
        let slot = index % REQUEST_SLOTS as u32;
        for (word_index, &word) in words.iter().enumerate() {
            machine
                .bus
                .write_ram32(
                    request_addr + request_slot_offset(slot) + word_index as u32 * 4,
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
        let word_count = text.len().div_ceil(4).max(1);
        let mut words = vec![0u32; word_count];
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

    fn push_key(machine: &mut sver_vm::Machine, ui: &mut UiService, event: u32) {
        machine.bus.push_key_event(event);
        let _ = ui.service(&mut machine.bus, 0);
    }

    fn stage_bytes(machine: &sver_vm::Machine, stage_addr: u32, len: usize) -> Vec<u8> {
        (0..len)
            .map(|index| {
                let word = machine
                    .bus
                    .read_ram32(stage_addr + ((index as u32) & !3))
                    .unwrap();
                ((word >> ((index % 4) * 8)) & 0xff) as u8
            })
            .collect()
    }

    /// Return the newest event slot of `kind`: handle, type, word 1, word 2,
    /// word 3, or zeros when none is queued.
    fn last_event_of(machine: &sver_vm::Machine, event_addr: u32, kind: u32) -> [u32; 5] {
        let write = machine
            .bus
            .read_ram32(event_addr + (RING_WRITE as u32) * 4)
            .unwrap();
        let read = machine
            .bus
            .read_ram32(event_addr + (RING_READ as u32) * 4)
            .unwrap();
        let count = write.wrapping_sub(read).min(EVENT_SLOTS as u32);
        for step in 0..count {
            let slot = (write - 1 - step) % EVENT_SLOTS as u32;
            let addr = event_addr + event_slot_offset(slot);
            if machine.bus.read_ram32(addr + 4).unwrap() == kind {
                let mut words = [0u32; 5];
                for (index, word) in words.iter_mut().enumerate() {
                    *word = machine.bus.read_ram32(addr + index as u32 * 4).unwrap();
                }
                return words;
            }
        }
        [0; 5]
    }

    /// Return the newest event slot: handle, type, word 1, word 2, word 3.
    fn last_event(machine: &sver_vm::Machine, event_addr: u32) -> [u32; 5] {
        let write = machine
            .bus
            .read_ram32(event_addr + (RING_WRITE as u32) * 4)
            .unwrap();
        let slot = (write - 1) % EVENT_SLOTS as u32;
        let addr = event_addr + event_slot_offset(slot);
        let mut words = [0u32; 5];
        for (index, word) in words.iter_mut().enumerate() {
            *word = machine.bus.read_ram32(addr + index as u32 * 4).unwrap();
        }
        words
    }

    /// Count queued events of `kind` in the event ring.
    fn event_count(machine: &sver_vm::Machine, event_addr: u32, kind: u32) -> u32 {
        let write = machine.bus.read_ram32(event_addr).unwrap();
        let read = machine.bus.read_ram32(event_addr + 4).unwrap();
        let count = write.wrapping_sub(read).min(EVENT_SLOTS as u32);
        let mut total = 0;
        for step in 0..count {
            let slot = (write - 1 - step) % EVENT_SLOTS as u32;
            let addr = event_addr + event_slot_offset(slot);
            if machine.bus.read_ram32(addr + 4).unwrap() == kind {
                total += 1;
            }
        }
        total
    }

    struct MockFiles {
        dirs: Vec<String>,
        files: Vec<(String, Vec<u8>)>,
        /// Open read handles: file index and byte offset.
        handles: Vec<(usize, usize)>,
    }

    impl sver_vm::HostFiles for MockFiles {
        fn open(&mut self, path: &str, write: bool) -> Result<u32, sver_vm::FileError> {
            if write {
                return Err(sver_vm::FileError::Io);
            }
            match self.files.iter().position(|(name, _)| name == path) {
                Some(index) => {
                    self.handles.push((index, 0));
                    Ok(self.handles.len() as u32)
                }
                None => Err(sver_vm::FileError::NotFound),
            }
        }

        fn read(&mut self, handle: u32, buf: &mut [u8]) -> Result<usize, sver_vm::FileError> {
            let slot = (handle as usize)
                .checked_sub(1)
                .and_then(|index| self.handles.get_mut(index))
                .ok_or(sver_vm::FileError::Io)?;
            let data = &self.files[slot.0].1;
            let remaining = &data[slot.1.min(data.len())..];
            let count = remaining.len().min(buf.len());
            buf[..count].copy_from_slice(&remaining[..count]);
            slot.1 += count;
            Ok(count)
        }

        fn write(&mut self, _handle: u32, _data: &[u8]) -> Result<usize, sver_vm::FileError> {
            Err(sver_vm::FileError::Io)
        }

        fn close(&mut self, handle: u32) -> Result<(), sver_vm::FileError> {
            let Some(slot) = (handle as usize)
                .checked_sub(1)
                .and_then(|index| self.handles.get_mut(index))
            else {
                return Err(sver_vm::FileError::Io);
            };
            slot.0 = usize::MAX;
            Ok(())
        }

        fn create(&mut self, _path: &str) -> Result<(), sver_vm::FileError> {
            Err(sver_vm::FileError::Io)
        }

        fn delete(&mut self, _path: &str) -> Result<(), sver_vm::FileError> {
            Err(sver_vm::FileError::Io)
        }

        fn stat(&mut self, path: &str) -> Result<sver_vm::FileStat, sver_vm::FileError> {
            if self.dirs.iter().any(|dir| dir == path) {
                return Ok(sver_vm::FileStat {
                    kind: FileKind::Dir,
                    size: 0,
                });
            }
            if let Some((_, data)) = self.files.iter().find(|(name, _)| name == path) {
                return Ok(sver_vm::FileStat {
                    kind: FileKind::File,
                    size: data.len() as u32,
                });
            }
            Err(sver_vm::FileError::NotFound)
        }

        fn mkdir(&mut self, path: &str) -> Result<(), sver_vm::FileError> {
            if path.is_empty()
                || self.dirs.iter().any(|dir| dir == path)
                || self.files.iter().any(|(name, _)| name == path)
            {
                return Err(sver_vm::FileError::Io);
            }
            let parent = match path.rfind('/') {
                Some(position) => &path[..position],
                None => "",
            };
            if !parent.is_empty() && !self.dirs.iter().any(|dir| dir == parent) {
                return Err(sver_vm::FileError::NotFound);
            }
            self.dirs.push(path.to_string());
            Ok(())
        }

        fn list(&mut self, path: &str) -> Result<Vec<sver_vm::DirEntry>, sver_vm::FileError> {
            let prefix = if path.is_empty() {
                String::new()
            } else {
                format!("{path}/")
            };
            let mut entries = Vec::new();
            for dir in &self.dirs {
                if let Some(rest) = dir.strip_prefix(&prefix) {
                    if !rest.is_empty() && !rest.contains('/') {
                        entries.push(sver_vm::DirEntry {
                            name: rest.to_string(),
                            kind: FileKind::Dir,
                            size: 0,
                        });
                    }
                }
            }
            for (name, data) in &self.files {
                if let Some(rest) = name.strip_prefix(&prefix) {
                    if !rest.is_empty() && !rest.contains('/') {
                        entries.push(sver_vm::DirEntry {
                            name: rest.to_string(),
                            kind: FileKind::File,
                            size: data.len() as u32,
                        });
                    }
                }
            }
            entries.sort_by(|a, b| a.name.cmp(&b.name));
            Ok(entries)
        }
    }

    fn write_app_table(bus: &mut sver_vm::Bus, table_addr: u32, apps: &[(&[u8], &[u8])]) {
        ram_write(bus, table_addr, apps.len() as u32);
        for (index, (id, name)) in apps.iter().enumerate() {
            let base = table_addr + app_table_entry_offset(index as u32);
            ram_write(bus, base, id.len() as u32);
            ram_write(bus, base + 4, name.len() as u32);
            ram_write_bytes(bus, base + APP_ENTRY_ID_OFFSET, id);
            ram_write_bytes(bus, base + APP_ENTRY_NAME_OFFSET, name);
        }
    }

    fn sample_icon() -> Vec<u8> {
        let mut icon = vec![0u8; sver_vm::app::ICON_BYTES];
        icon[..8].copy_from_slice(&sver_vm::app::ICON_HEADER);
        icon[8] = 0x21;
        icon
    }

    #[test]
    fn category_names_map_to_menu_order() {
        assert_eq!(category_from_name(b"game"), 0);
        assert_eq!(category_from_name(b"tool"), 1);
        assert_eq!(category_from_name(b"system"), 2);
        assert_eq!(category_from_name(b"media"), 3);
        assert_eq!(category_from_name(b"network"), 4);
        assert_eq!(category_from_name(b"other"), CATEGORY_OTHER);
        assert_eq!(category_from_name(b"bogus"), CATEGORY_OTHER);
        assert_eq!(CATEGORY_NAMES[4], b"Network");
    }

    fn app_test_machine() -> (sver_vm::Machine, u32, u32, u32) {
        let mut machine =
            sver_vm::Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let table_addr = 0x8001_6000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        machine.bus.write32(UI_APP_TABLE, table_addr).unwrap();
        (machine, request_addr, event_addr, table_addr)
    }

    fn app_test_files() -> MockFiles {
        MockFiles {
            dirs: vec!["apps".to_string()],
            files: vec![
                (
                    "apps/editor/manifest".to_string(),
                    b"name=Editor\nentry=editor.elf\ncategory=tool\nicon=icon.svi\n".to_vec(),
                ),
                ("apps/editor/icon.svi".to_string(), sample_icon()),
                (
                    "apps/balls/manifest".to_string(),
                    b"name=Balls\nentry=balls.elf\ncategory=game\n".to_vec(),
                ),
                (
                    "apps/settings/manifest".to_string(),
                    b"name=Settings\nentry=settings.elf\ncategory=system\n".to_vec(),
                ),
                (
                    "apps/weird/manifest".to_string(),
                    b"name=Weird\nentry=weird.elf\ncategory=bogus\nicon=missing.svi\n".to_vec(),
                ),
            ],
            handles: Vec::new(),
        }
    }

    struct FakeClipboard(std::rc::Rc<std::cell::RefCell<String>>);

    impl HostClipboard for FakeClipboard {
        fn get_text(&mut self) -> Result<String, ()> {
            Ok(self.0.borrow().clone())
        }

        fn set_text(&mut self, text: &str) -> Result<(), ()> {
            *self.0.borrow_mut() = text.to_string();
            Ok(())
        }
    }

    fn demo_capability_machine(manifest: &[u8]) -> (sver_vm::Machine, u32, u32, u32, u32) {
        let mut machine =
            sver_vm::Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        machine.bus.set_host_files(Box::new(MockFiles {
            dirs: vec![
                "apps".to_string(),
                "host".to_string(),
                "host/apps".to_string(),
            ],
            files: vec![("apps/demo/manifest".to_string(), manifest.to_vec())],
            handles: Vec::new(),
        }));
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        let table_addr = 0x8002_0000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        machine.bus.write32(UI_APP_TABLE, table_addr).unwrap();
        write_app_table(
            &mut machine.bus,
            table_addr,
            &[(&b"demo"[..], &b"Demo"[..])],
        );
        (machine, request_addr, event_addr, stage_addr, table_addr)
    }

    fn click_notice_button(
        machine: &mut sver_vm::Machine,
        ui: &mut UiService,
        event_addr: u32,
        button: usize,
    ) {
        let (x, y, w, h) = ui.notice_button_rects()[button];
        ui.handle_notice_click(
            x + (w / 2) as i32,
            y + (h / 2) as i32,
            &mut machine.bus,
            event_addr,
        );
    }

    fn info_query(
        machine: &mut sver_vm::Machine,
        ui: &mut UiService,
        request_addr: u32,
        stage_addr: u32,
        index: u32,
        name: &[u8],
        capacity: u32,
    ) -> u32 {
        write_stage_text(machine, stage_addr, name);
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::INFO_TEXT;
        words[3] = name.len() as u32;
        words[4] = capacity;
        words[5] = stage_addr;
        write_request(machine, request_addr, index, &words);
        let _ = ui.service(&mut machine.bus, 0);
        reply_value(machine, request_addr)
    }

    fn reply_value(machine: &sver_vm::Machine, request_addr: u32) -> u32 {
        machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap()
    }

    fn send_request(
        machine: &mut sver_vm::Machine,
        ui: &mut UiService,
        request_addr: u32,
        index: &mut u32,
        words: [u32; REQUEST_WORDS],
    ) -> u32 {
        write_request(machine, request_addr, *index, &words);
        *index += 1;
        let _ = ui.service(&mut machine.bus, 0);
        reply_value(machine, request_addr)
    }

    fn terminal_write_request(
        machine: &mut sver_vm::Machine,
        ui: &mut UiService,
        request_addr: u32,
        index: &mut u32,
        stage_addr: u32,
        handle: u32,
        id: u32,
        text: &[u8],
        mode: u32,
    ) -> u32 {
        write_stage_text(machine, stage_addr, text);
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::TERMINAL_WRITE;
        words[1] = 1;
        words[2] = handle;
        words[3] = id;
        words[4] = text.len() as u32;
        words[5] = mode;
        words[6] = stage_addr;
        send_request(machine, ui, request_addr, index, words)
    }

    fn terminal_read_request(
        machine: &mut sver_vm::Machine,
        ui: &mut UiService,
        request_addr: u32,
        index: &mut u32,
        stage_addr: u32,
        handle: u32,
        id: u32,
        capacity: u32,
    ) -> u32 {
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::TERMINAL_READ;
        words[1] = 1;
        words[2] = handle;
        words[3] = id;
        words[4] = capacity;
        words[5] = stage_addr;
        send_request(machine, ui, request_addr, index, words)
    }

    fn drag_mouse(
        machine: &mut sver_vm::Machine,
        ui: &mut UiService,
        from: (u32, u32),
        to: (u32, u32),
    ) {
        use sver_vm::input::mouse_button;
        machine.bus.set_mouse(from.0, from.1, mouse_button::LEFT);
        machine
            .bus
            .push_mouse_sample(from.0, from.1, mouse_button::LEFT);
        let _ = ui.service(&mut machine.bus, 0);
        machine.bus.set_mouse(to.0, to.1, mouse_button::LEFT);
        machine
            .bus
            .push_mouse_sample(to.0, to.1, mouse_button::LEFT);
        let _ = ui.service(&mut machine.bus, 0);
        machine.bus.set_mouse(to.0, to.1, 0);
        machine.bus.push_mouse_sample(to.0, to.1, 0);
        let _ = ui.service(&mut machine.bus, 0);
    }

    fn test_machine() -> (sver_vm::Machine, u32, u32, UiService) {
        let mut machine =
            sver_vm::Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        (machine, request_addr, event_addr, ui)
    }

    fn create_window_request(
        machine: &mut sver_vm::Machine,
        ui: &mut UiService,
        request_addr: u32,
        index: u32,
        width: u16,
        height: u16,
        resize: u32,
    ) -> u32 {
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::WINDOW_CREATE;
        words[1] = 1;
        words[3] = ((height as u32) << 16) | width as u32;
        words[4] = 4;
        words[5] = index as u32 + 1;
        words[6] = resize;
        words[REQUEST_HEADER_WORDS] = u32::from_le_bytes(*b"Test");
        write_request(machine, request_addr, index, &words);
        let _ = ui.service(&mut machine.bus, 0);
        machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap()
    }

    #[allow(clippy::too_many_arguments)]
    fn control_request(
        machine: &mut sver_vm::Machine,
        request_addr: u32,
        index: u32,
        handle: u32,
        kind: u32,
        id: u32,
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        parent: u32,
        padding: u32,
        spacing: u32,
        anchors: u32,
    ) {
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::CONTROL_SET;
        words[1] = 1;
        words[2] = handle;
        words[3] = kind;
        words[4] = id;
        words[5] = ((y as u32) << 16) | x as u32;
        words[6] = ((h as u32) << 16) | w as u32;
        words[REQUEST_HEADER_WORDS] = 0x8001_4000;
        words[CONTROL_SET_PARENT_WORD] = parent;
        words[CONTROL_SET_PADDING_WORD] = padding;
        words[CONTROL_SET_SPACING_WORD] = spacing;
        words[CONTROL_SET_ANCHORS_WORD] = anchors;
        write_request(machine, request_addr, index, &words);
    }

    fn gray_svi(width: u32, height: u32, pixel: impl Fn(u32, u32) -> u8) -> Vec<u8> {
        let stride = (width as usize).div_ceil(2);
        let mut bytes = vec![0u8; 8 + stride * height as usize];
        bytes[..4].copy_from_slice(b"SVI1");
        bytes[4] = 1;
        bytes[5] = 0;
        bytes[6] = width as u8;
        bytes[7] = height as u8;
        for y in 0..height {
            for x in 0..width {
                let level = pixel(x, y) & 0x0f;
                let index = 8 + y as usize * stride + (x as usize) / 2;
                if x % 2 == 0 {
                    bytes[index] |= level << 4;
                } else {
                    bytes[index] |= level;
                }
            }
        }
        bytes
    }

    fn test_theme_files() -> MockFiles {
        let focus = gray_svi(8, 22, |x, y| {
            if y < 16 && (2..6).contains(&x) {
                (9 + (x - 2)) as u8
            } else {
                5
            }
        });
        let unfocused = gray_svi(8, 22, |_, _| 6);
        let close_focus = gray_svi(36, 12, |x, _| match x / 12 {
            0 => 3,
            1 => 4,
            _ => 5,
        });
        let close_unfocused = gray_svi(36, 12, |x, _| match x / 12 {
            0 => 7,
            1 => 8,
            _ => 9,
        });
        MockFiles {
            dirs: vec![
                "themes".to_string(),
                "themes/test".to_string(),
                "themes/test2".to_string(),
            ],
            files: vec![
                ("settings".to_string(), b"theme=test\n".to_vec()),
                (
                    "themes/test/manifest".to_string(),
                    b"frame_focus=focus.svi 2,16,4,4\nframe_unfocused=unfocused.svi 2,16,4,4\nclose_focus=cf.svi\nclose_unfocused=cu.svi\n".to_vec(),
                ),
                ("themes/test/focus.svi".to_string(), focus),
                ("themes/test/unfocused.svi".to_string(), unfocused),
                ("themes/test/cf.svi".to_string(), close_focus),
                ("themes/test/cu.svi".to_string(), close_unfocused),
            ],
            handles: Vec::new(),
        }
    }

    /// Fill a `SET_THEME` request with a descriptor and theme id bytes.
    fn set_theme_request(words: &mut [u32; REQUEST_WORDS], theme: &AbiTheme, id: &[u8]) {
        for word in words.iter_mut() {
            *word = 0;
        }
        words[0] = request::SET_THEME;
        words[3] = id.len() as u32;
        for (index, &word) in theme.to_words().iter().enumerate() {
            words[REQUEST_HEADER_WORDS + index] = word;
        }
        for (index, &byte) in id.iter().enumerate() {
            words[SET_THEME_ID_WORD + index / 4] |= u32::from(byte) << ((index % 4) * 8);
        }
    }

mod basics;
mod widgets;
mod controls;
mod apps;
mod clipboard;
mod input_layout;
mod theme_dialogs;
mod pages;
mod wheel;
