    use super::*;

    #[test]
    fn wide_text_uses_cells_for_positions() {
        let text = "はじめてのアルバイト".as_bytes();
        assert_eq!(text.len(), 30);
        assert_eq!(text_cells(text), 20);
        assert_eq!(truncate_utf8_cells(text, 4), "はじ".as_bytes());
        assert_eq!(truncate_utf8_cells(text, 5), "はじ".as_bytes());
        assert_eq!(truncate_utf8_cells(text, 6), "はじめ".as_bytes());
        assert_eq!(caret_at_cells(text, 0), 0);
        assert_eq!(caret_at_cells(text, 1), 3);
        assert_eq!(caret_at_cells(text, 2), 3);
        assert_eq!(caret_at_cells(text, 3), 6);
        assert_eq!(caret_at_cells(text, 20), text.len());
        // With 8 visible cells and the caret at the end (cell 20), the view
        // starts at cell 14 (after 7 wide characters).
        assert_eq!(field_view(text, text.len(), 8), (21, 14));
        let mut control = Control::empty();
        control.value[..text.len()].copy_from_slice(text);
        control.value_len = text.len();
        control.x = 8;
        let cols = text_field_cols(120);
        let text_x = control.x + 4;
        assert_eq!(text_field_caret_at(&control, text_x, cols), 0);
        assert_eq!(text_field_caret_at(&control, text_x + 2 * 8, cols), 3);
        assert_eq!(text_field_caret_at(&control, text_x + 3 * 8, cols), 6);
        assert_eq!(
            text_field_caret_at(&control, text_x + 20 * 8, cols),
            text.len()
        );
        assert_eq!(text_area_caret_row_col("A\nはじ".as_bytes(), 5, 12), (1, 2));
        assert_eq!(text_area_caret_row_col("A\nはじ".as_bytes(), 8, 12), (1, 4));
        let wrap = b"abcdefghijklmnopqrstuvwxyz";
        assert_eq!(
            text_area_display_rows(wrap, 10),
            vec![(0, 10), (10, 20), (20, 26)]
        );
        assert_eq!(text_area_caret_row_col(wrap, 10, 10), (1, 0));
        assert_eq!(text_area_caret_row_col(wrap, 20, 10), (2, 0));
        assert_eq!(text_area_caret_row_col(wrap, 26, 10), (2, 6));
        assert_eq!(text_area_display_rows(b"ab\n", 10), vec![(0, 2), (3, 3)]);
    }

    #[test]
    fn clock_uses_local_minute_of_day() {
        assert_eq!(local_minute(0, 0), 0);
        // 1970-01-01 00:00 UTC at UTC-5 is 19:00 on the previous day.
        assert_eq!(local_minute(0, -300), 19 * 60);
        assert_eq!(format_clock(9 * 60 + 5), *b"09:05");
        assert_eq!(format_clock(23 * 60 + 59), *b"23:59");
    }

    #[test]
    fn menubar_parse_accepts_valid_blocks_and_rejects_bad_ones() {
        let mut def = Vec::new();
        def.extend_from_slice(&1u32.to_le_bytes());
        def.extend_from_slice(&4u32.to_le_bytes());
        def.extend_from_slice(b"File");
        def.extend_from_slice(&1u32.to_le_bytes());
        def.extend_from_slice(&7u32.to_le_bytes());
        def.extend_from_slice(&4u32.to_le_bytes());
        def.extend_from_slice(b"Open");
        let bar = parse_menubar(&def).unwrap();
        assert_eq!(bar.count, 1);
        assert_eq!(&bar.menus[0].title[..4], b"File");
        assert_eq!(bar.menus[0].items[0].id, 7);
        assert_eq!(&bar.menus[0].items[0].label[..4], b"Open");
        assert!(parse_menubar(&[]).unwrap().is_empty());
        // Zero menus, truncated data and trailing bytes are rejected.
        assert!(parse_menubar(&0u32.to_le_bytes()).is_none());
        assert!(parse_menubar(&def[..def.len() - 1]).is_none());
        def.push(0);
        assert!(parse_menubar(&def).is_none());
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
        ui.theme.border_w = 1;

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
                .write_ram32(
                    request_addr + request_slot_offset(0) + index as u32 * 4,
                    word,
                )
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
        ui.render_if_dirty(&mut machine.bus, 0);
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
        ui.render_if_dirty(&mut machine.bus, 0);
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

    #[test]
    fn service_clamps_windows_when_the_screen_shrinks() {
        use sver_vm::Machine;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        // Create a 200x100 window. The host places the first window at (40, 40).
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::WINDOW_CREATE;
        words[1] = 1;
        words[3] = (100u32 << 16) | 200;
        words[5] = 1;
        words[REQUEST_HEADER_WORDS] = u32::from_le_bytes(*b"Test");
        write_request(&mut machine, request_addr, 0, &words);
        assert!(ui.service(&mut machine.bus, 0));
        let before = ui.snapshot();
        assert_eq!((before[0].x, before[0].y), (40, 40));

        // Shrink the screen to 200x150. The window is 202x117, so it clamps
        // to the top-left corner below the title bar limit: x = 0 and
        // y = (150 - 16) - 117 = 17.
        machine
            .bus
            .write32(sver_vm::DISPLAY_SIZE_SET, (150 << 16) | 200)
            .unwrap();
        assert!(ui.service(&mut machine.bus, 0));
        let after = ui.snapshot();
        assert_eq!((after[0].x, after[0].y), (0, 17));
        assert_eq!(machine.bus.display().width(), 200);
        assert_eq!(machine.bus.display().height(), 150);
        // The desktop is redrawn at the new size: the task bar spans 200 px.
        ui.render_if_dirty(&mut machine.bus, 0);
        assert_eq!(machine.bus.display().gray_pixel(199, 149), Some(11));
    }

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

    #[test]
    fn checkbox_and_radio_controls_toggle_and_group() {
        use sver_vm::Machine;
        use sver_vm::input::{key_code, key_event, mouse_button};
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let event_write = |machine: &sver_vm::Machine| machine.bus.read_ram32(event_addr).unwrap();

        let mut req_index = 0u32;
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::WINDOW_CREATE;
        words[1] = 1;
        words[3] = (160u32 << 16) | 200;
        words[4] = 1;
        words[5] = 42;
        words[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, req_index, &words);
        req_index += 1;
        let _ = ui.service(&mut machine.bus, 0);
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();
        assert_ne!(handle, 0);

        let set_control = |machine: &mut Machine,
                           ui: &mut UiService,
                           req_index: &mut u32,
                           kind: u32,
                           id: u32,
                           x: u16,
                           y: u16,
                           w: u16,
                           h: u16,
                           label: &[u8]|
         -> u32 {
            write_stage_text(machine, stage_addr, label);
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::CONTROL_SET;
            words[1] = 1;
            words[2] = handle;
            words[3] = ((label.len() as u32) << 16) | kind;
            words[4] = id;
            words[5] = ((y as u32) << 16) | x as u32;
            words[6] = ((h as u32) << 16) | w as u32;
            words[REQUEST_HEADER_WORDS] = stage_addr;
            write_request(machine, request_addr, *req_index, &words);
            *req_index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap()
        };
        let send = |machine: &mut Machine,
                    ui: &mut UiService,
                    req_index: &mut u32,
                    opcode: u32,
                    arg0: u32,
                    arg1: u32|
         -> u32 {
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = opcode;
            words[1] = 1;
            words[2] = handle;
            words[3] = arg0;
            words[4] = arg1;
            write_request(machine, request_addr, *req_index, &words);
            *req_index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap()
        };

        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::LABEL,
                1,
                8,
                8,
                80,
                16,
                b"Label"
            ),
            1
        );
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::CHECKBOX,
                2,
                8,
                28,
                80,
                16,
                b"Check"
            ),
            1
        );
        for (id, y, label) in [
            (3u32, 48u16, b"One".as_slice()),
            (4, 68, b"Two".as_slice()),
            (5, 88, b"Alpha".as_slice()),
            (6, 108, b"Beta".as_slice()),
        ] {
            assert_eq!(
                set_control(
                    &mut machine,
                    &mut ui,
                    &mut req_index,
                    control_kind::RADIO,
                    id,
                    8,
                    y,
                    80,
                    16,
                    label
                ),
                1
            );
        }
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_GROUP,
                3,
                1
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_GROUP,
                4,
                1
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_GROUP,
                5,
                2
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_GROUP,
                6,
                2
            ),
            1
        );
        // A label has no radio group.
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_GROUP,
                1,
                1
            ),
            0
        );

        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                2,
                0
            ),
            0
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                1,
                0
            ),
            ERR_BAD_COMMAND
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_CHECKED,
                1,
                1
            ),
            0
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_CHECKED,
                2,
                2
            ),
            0
        );
        // An app set changes the state and sends no event.
        let before = event_write(&machine);
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_CHECKED,
                2,
                1
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                2,
                0
            ),
            1
        );
        assert_eq!(event_write(&machine), before);
        let windows = ui.snapshot();
        let controls = &windows[0].controls;
        assert_eq!(controls[1].role, "checkbox");
        assert_eq!(controls[1].value, "1");
        assert_eq!(controls[2].role, "radio");
        assert_eq!(controls[2].value, "0");

        // Click in the check box: screen rect (49, 84, 80, 16).
        let click = |machine: &mut Machine, ui: &mut UiService, x: u32, y: u32| {
            machine.bus.push_mouse_sample(x, y, mouse_button::LEFT);
            machine.bus.push_mouse_sample(x, y, 0);
            machine.bus.set_mouse(x, y, 0);
            let _ = ui.service(&mut machine.bus, 0);
        };
        click(&mut machine, &mut ui, 60, 90);
        assert_eq!(ui.snapshot()[0].controls[1].value, "0");
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_CHANGE),
            [handle, WINDOW_EVENT_CHANGE, 2, 0, 0]
        );
        click(&mut machine, &mut ui, 60, 90);
        assert_eq!(ui.snapshot()[0].controls[1].value, "1");
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_CHANGE),
            [handle, WINDOW_EVENT_CHANGE, 2, 1, 0]
        );

        // Space and Enter toggle the focused check box.
        push_key(&mut machine, &mut ui, key_event(b' ' as u32, 0, 0));
        assert_eq!(ui.snapshot()[0].controls[1].value, "0");
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_CHANGE),
            [handle, WINDOW_EVENT_CHANGE, 2, 0, 0]
        );
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert_eq!(ui.snapshot()[0].controls[1].value, "1");
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_CHANGE),
            [handle, WINDOW_EVENT_CHANGE, 2, 1, 0]
        );

        // Click radio 3, then radio 4: radio 4 turns on and radio 3 turns off.
        click(&mut machine, &mut ui, 60, 110);
        assert_eq!(ui.snapshot()[0].controls[2].value, "1");
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_CHANGE),
            [handle, WINDOW_EVENT_CHANGE, 3, 1, 0]
        );
        click(&mut machine, &mut ui, 60, 130);
        let windows = ui.snapshot();
        assert_eq!(windows[0].controls[2].value, "0");
        assert_eq!(windows[0].controls[3].value, "1");
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_CHANGE),
            [handle, WINDOW_EVENT_CHANGE, 4, 1, 0]
        );
        // Clicking an already-on radio does nothing and sends no change.
        let changes = event_count(&machine, event_addr, WINDOW_EVENT_CHANGE);
        click(&mut machine, &mut ui, 60, 130);
        assert_eq!(
            event_count(&machine, event_addr, WINDOW_EVENT_CHANGE),
            changes
        );
        assert_eq!(ui.snapshot()[0].controls[3].value, "1");

        // Group 2 is separate from group 1.
        click(&mut machine, &mut ui, 60, 150);
        let windows = ui.snapshot();
        assert_eq!(windows[0].controls[3].value, "1");
        assert_eq!(windows[0].controls[4].value, "1");
        click(&mut machine, &mut ui, 60, 170);
        let windows = ui.snapshot();
        assert_eq!(windows[0].controls[4].value, "0");
        assert_eq!(windows[0].controls[5].value, "1");
        assert_eq!(windows[0].controls[3].value, "1");

        // Agent press toggles a check box and selects a radio.
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Press {
                    window: handle,
                    control: 2
                }
            ),
            Ok(())
        );
        assert_eq!(ui.snapshot()[0].controls[1].value, "0");
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_CHANGE),
            [handle, WINDOW_EVENT_CHANGE, 2, 0, 0]
        );
        assert!(ui.snapshot()[0].controls[1].focus);
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Press {
                    window: handle,
                    control: 5
                }
            ),
            Ok(())
        );
        assert_eq!(ui.snapshot()[0].controls[4].value, "1");
        assert_eq!(ui.snapshot()[0].controls[5].value, "0");
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_CHANGE),
            [handle, WINDOW_EVENT_CHANGE, 5, 1, 0]
        );
        let changes = event_count(&machine, event_addr, WINDOW_EVENT_CHANGE);
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Press {
                    window: handle,
                    control: 5
                }
            ),
            Ok(())
        );
        assert_eq!(
            event_count(&machine, event_addr, WINDOW_EVENT_CHANGE),
            changes
        );

        // App set turns on radio 3 and clears radio 4 in group 1.
        let before = event_write(&machine);
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_CHECKED,
                3,
                1
            ),
            1
        );
        assert_eq!(event_write(&machine), before);
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                3,
                0
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                4,
                0
            ),
            0
        );

        // An update keeps the checked state and the group of a radio.
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::RADIO,
                3,
                8,
                48,
                80,
                16,
                b"One!"
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                3,
                0
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_CHECKED,
                4,
                1
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                3,
                0
            ),
            0
        );

        // A kind change resets the checked state and the group.
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::LABEL,
                3,
                8,
                48,
                80,
                16,
                b"Text"
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                3,
                0
            ),
            ERR_BAD_COMMAND
        );
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::RADIO,
                3,
                8,
                48,
                80,
                16,
                b"One"
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                3,
                0
            ),
            0
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_CHECKED,
                3,
                1
            ),
            1
        );
        // Radio 3 is in group 0 again, so radio 4 in group 1 stays on.
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                3,
                0
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                4,
                0
            ),
            1
        );

        // Moving a checked radio into a group clears the checked radio there.
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_GROUP,
                3,
                1
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                3,
                0
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                4,
                0
            ),
            0
        );
    }

    #[test]
    fn service_text_field_edits_and_keeps_value_on_update() {
        use sver_vm::Machine;
        use sver_vm::input::{key_code, key_event};
        use sver_vm::syscall::WINDOW_EVENT_CHANGE;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();

        write_stage_text(&mut machine, stage_addr, b"Name");
        let mut set_field = [0u32; REQUEST_WORDS];
        set_field[0] = request::CONTROL_SET;
        set_field[1] = 1;
        set_field[2] = handle;
        set_field[3] = (4 << 16) | control_kind::TEXT_FIELD;
        set_field[4] = 3;
        set_field[5] = (8 << 16) | 8;
        set_field[6] = (18 << 16) | 120;
        set_field[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_field);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );

        // Click in the field: window at (40, 40), client (20, 10) is (61, 66).
        // The click focuses the field and sends only the mouse event; Enter
        // sends the press event.
        machine.bus.set_mouse(61, 66, mouse_button::LEFT);
        assert!(ui.service(&mut machine.bus, 0));
        let slot = event_addr + event_slot_offset(0);
        assert_eq!(machine.bus.read_ram32(slot).unwrap(), handle);
        assert_eq!(
            machine.bus.read_ram32(slot + 4).unwrap(),
            WINDOW_EVENT_MOUSE
        );
        assert_eq!(ui.windows[0].focus_control, 3);
        machine.bus.set_mouse(61, 66, 0);
        let _ = ui.service(&mut machine.bus, 0);

        push_key(&mut machine, &mut ui, key_event(b'h' as u32, 0, 0));
        let event = last_event(&machine, event_addr);
        assert_eq!(event[1], WINDOW_EVENT_CHANGE);
        assert_eq!(event[2], 3);
        assert_eq!(event[3], 1);
        push_key(&mut machine, &mut ui, key_event(b'i' as u32, 0, 0));
        push_key(&mut machine, &mut ui, key_event(b'!' as u32, 0, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        let event = last_event(&machine, event_addr);
        assert_eq!(event[1], WINDOW_EVENT_PRESS);
        assert_eq!(event[2], 3);

        let mut get_text = [0u32; REQUEST_WORDS];
        get_text[0] = request::CONTROL_GET_TEXT;
        get_text[1] = 1;
        get_text[2] = handle;
        get_text[3] = 3;
        get_text[4] = 16;
        get_text[5] = stage_addr;
        write_request(&mut machine, request_addr, 2, &get_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            3
        );
        assert_eq!(
            machine.bus.read_ram32(stage_addr).unwrap() & 0x00ff_ffff,
            u32::from_le_bytes(*b"hi!\0") & 0x00ff_ffff
        );

        // Move the caret left and backspace: "hi!" becomes "h!".
        push_key(&mut machine, &mut ui, key_event(0, key_code::LEFT, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::BACKSPACE, 0));
        write_request(&mut machine, request_addr, 3, &get_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            2
        );
        assert_eq!(
            machine.bus.read_ram32(stage_addr).unwrap() & 0xffff,
            u32::from_le_bytes(*b"h!\0\0")
        );

        // Updating the same control keeps its value; only the label changes.
        write_stage_text(&mut machine, stage_addr, b"Other");
        set_field[5] = (32 << 16) | 8;
        write_request(&mut machine, request_addr, 4, &set_field);
        let _ = ui.service(&mut machine.bus, 0);
        write_request(&mut machine, request_addr, 5, &get_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            2
        );
        assert_eq!(
            machine.bus.read_ram32(stage_addr).unwrap() & 0xffff,
            u32::from_le_bytes(*b"h!\0\0")
        );

        // control_set_text replaces the value.
        write_stage_text(&mut machine, stage_addr, b"abc");
        let mut set_text = [0u32; REQUEST_WORDS];
        set_text[0] = request::CONTROL_SET_TEXT;
        set_text[1] = 1;
        set_text[2] = handle;
        set_text[3] = 3;
        set_text[4] = 3;
        set_text[5] = stage_addr;
        write_request(&mut machine, request_addr, 6, &set_text);
        let _ = ui.service(&mut machine.bus, 0);
        write_request(&mut machine, request_addr, 7, &get_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            3
        );
        assert_eq!(
            machine.bus.read_ram32(stage_addr).unwrap() & 0x00ff_ffff,
            u32::from_le_bytes(*b"abc\0") & 0x00ff_ffff
        );
    }

    #[test]
    fn list_scrollbar_pages_and_drags() {
        use sver_vm::Machine;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (120u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();

        write_stage_text(&mut machine, stage_addr, b"Pick");
        let mut set_list = [0u32; REQUEST_WORDS];
        set_list[0] = request::CONTROL_SET;
        set_list[1] = 1;
        set_list[2] = handle;
        set_list[3] = (4 << 16) | control_kind::LIST;
        set_list[4] = 4;
        set_list[5] = (8 << 16) | 8;
        set_list[6] = (72 << 16) | 120;
        set_list[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_list);
        let _ = ui.service(&mut machine.bus, 0);

        for (index, text) in [
            (2u32, "One"),
            (3, "Two"),
            (4, "Three"),
            (5, "Four"),
            (6, "Five"),
            (7, "Six"),
        ] {
            write_stage_text(&mut machine, stage_addr, text.as_bytes());
            let mut add = [0u32; REQUEST_WORDS];
            add[0] = request::CONTROL_LIST_ADD;
            add[1] = 1;
            add[2] = handle;
            add[3] = 4;
            add[4] = text.len() as u32;
            add[5] = stage_addr;
            write_request(&mut machine, request_addr, index, &add);
            let _ = ui.service(&mut machine.bus, 0);
        }
        assert_eq!(ui.lists.len(), 1);
        assert_eq!(ui.lists[0].items.len(), 6);
        assert!(list_scrollbar(&ui.windows[0].controls[0], &ui.lists[0]).is_some());

        // List at frame (49, 64), 120 x 72. The 12px scrollbar has an up
        // button at control rows 1..12, a track at 13..58 and a down button at
        // 59..70. The thumb at top 0 covers track rows 13..42.
        let list_y = 64;
        let sb_x = 49 + 120 - 1 - 12 + 6;
        let click = |machine: &mut Machine, ui: &mut UiService, y: u32| {
            machine.bus.push_mouse_sample(sb_x, y, mouse_button::LEFT);
            machine.bus.push_mouse_sample(sb_x, y, 0);
            machine.bus.set_mouse(sb_x, y, 0);
            let _ = ui.service(&mut machine.bus, 0);
        };
        // Down button moves one item, up button moves back.
        click(&mut machine, &mut ui, list_y + 65);
        assert_eq!(ui.lists[0].top, 1);
        click(&mut machine, &mut ui, list_y + 65);
        assert_eq!(ui.lists[0].top, 2);
        click(&mut machine, &mut ui, list_y + 65);
        assert_eq!(ui.lists[0].top, 2);
        click(&mut machine, &mut ui, list_y + 6);
        assert_eq!(ui.lists[0].top, 1);
        click(&mut machine, &mut ui, list_y + 6);
        assert_eq!(ui.lists[0].top, 0);
        // Click the track below the thumb: page down to the last page.
        click(&mut machine, &mut ui, list_y + 55);
        assert_eq!(ui.lists[0].top, 2);
        assert_eq!(ui.lists[0].selected, 0);
        // Click the track above the thumb: page back to the top.
        click(&mut machine, &mut ui, list_y + 20);
        assert_eq!(ui.lists[0].top, 0);
        // Drag the thumb to the bottom of the track.
        machine
            .bus
            .push_mouse_sample(sb_x, list_y + 20, mouse_button::LEFT);
        machine
            .bus
            .push_mouse_sample(sb_x, list_y + 55, mouse_button::LEFT);
        machine.bus.push_mouse_sample(sb_x, list_y + 55, 0);
        machine.bus.set_mouse(sb_x, list_y + 55, 0);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(ui.lists[0].top, 2);
        assert_eq!(ui.scroll_drag, 0);
    }

    #[test]
    fn service_scroll_area_syscalls_input_and_events() {
        use sver_vm::Machine;
        use sver_vm::input::{key_code, key_event};
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (120u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();

        // Scroll area 5 at client (8, 8), 120 x 72, placeholder "Area".
        write_stage_text(&mut machine, stage_addr, b"Area");
        let mut set_area = [0u32; REQUEST_WORDS];
        set_area[0] = request::CONTROL_SET;
        set_area[1] = 1;
        set_area[2] = handle;
        set_area[3] = (4 << 16) | control_kind::SCROLL_AREA;
        set_area[4] = 5;
        set_area[5] = (8 << 16) | 8;
        set_area[6] = (72 << 16) | 120;
        set_area[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_area);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );

        let mut set_scroll = [0u32; REQUEST_WORDS];
        set_scroll[0] = request::CONTROL_SCROLL_SET;
        set_scroll[1] = 1;
        set_scroll[2] = handle;
        set_scroll[3] = 5;
        set_scroll[4] = 100;
        let mut get_scroll = [0u32; REQUEST_WORDS];
        get_scroll[0] = request::CONTROL_SCROLL_GET;
        get_scroll[1] = 1;
        get_scroll[2] = handle;
        get_scroll[3] = 5;
        let mut req = 2u32;
        write_request(&mut machine, request_addr, req, &set_scroll);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );
        let read_top = |machine: &mut Machine, ui: &mut UiService, req: u32| -> u32 {
            write_request(machine, request_addr, req, &get_scroll);
            let _ = ui.service(&mut machine.bus, 0);
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap()
        };
        assert_eq!(read_top(&mut machine, &mut ui, req), 0);
        req += 1;
        assert!(scroll_area_scrollbar(&ui.windows[0].controls[0], &ui.scrolls[0]).is_some());

        // Control at frame (49, 64), 120 x 72. The scrollbar center is at
        // x 162; the down button is at y 123..134 and the up button at 65..76.
        let sb_x = 162;
        let top_y = 64;
        let click = |machine: &mut Machine, ui: &mut UiService, y: u32| {
            machine.bus.push_mouse_sample(sb_x, y, mouse_button::LEFT);
            machine.bus.push_mouse_sample(sb_x, y, 0);
            machine.bus.set_mouse(sb_x, y, 0);
            let _ = ui.service(&mut machine.bus, 0);
        };
        click(&mut machine, &mut ui, top_y + 65);
        assert_eq!(read_top(&mut machine, &mut ui, req), 16);
        req += 1;
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_SCROLL);
        assert_eq!(event[1], WINDOW_EVENT_SCROLL);
        assert_eq!(event[2], 5);
        assert_eq!(event[3], 16);
        click(&mut machine, &mut ui, top_y + 6);
        assert_eq!(read_top(&mut machine, &mut ui, req), 0);
        req += 1;
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_SCROLL)[3],
            0
        );

        // Keys scroll the focused area: Down 16, PageDown clamps to 30, Home
        // returns to 0.
        push_key(&mut machine, &mut ui, key_event(0, key_code::DOWN, 0));
        assert_eq!(ui.scrolls[0].top, 16);
        assert_eq!(last_event(&machine, event_addr)[1], WINDOW_EVENT_SCROLL);
        push_key(&mut machine, &mut ui, key_event(0, key_code::PAGE_DOWN, 0));
        assert_eq!(ui.scrolls[0].top, 30);
        push_key(&mut machine, &mut ui, key_event(0, key_code::HOME, 0));
        assert_eq!(ui.scrolls[0].top, 0);
        push_key(&mut machine, &mut ui, key_event(0, key_code::UP, 0));
        assert_eq!(ui.scrolls[0].top, 0);

        // Track click below the thumb pages down to the end; drag back to 0.
        click(&mut machine, &mut ui, top_y + 55);
        assert_eq!(ui.scrolls[0].top, 30);
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_SCROLL)[3],
            30
        );
        machine
            .bus
            .push_mouse_sample(sb_x, top_y + 40, mouse_button::LEFT);
        machine
            .bus
            .push_mouse_sample(sb_x, top_y + 15, mouse_button::LEFT);
        machine.bus.push_mouse_sample(sb_x, top_y + 15, 0);
        machine.bus.set_mouse(sb_x, top_y + 15, 0);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(ui.scrolls[0].top, 0);
        assert_eq!(ui.scroll_drag, 0);

        // Down button, then update the same control: scroll state is kept.
        click(&mut machine, &mut ui, top_y + 65);
        assert_eq!(ui.scrolls[0].top, 16);
        set_area[5] = (16 << 16) | 8;
        write_request(&mut machine, request_addr, req, &set_area);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(read_top(&mut machine, &mut ui, req), 16);
        req += 1;
        assert_eq!(ui.scrolls.len(), 1);
        assert_eq!(ui.scrolls[0].content_h, 100);

        // control_set_text is not valid for a scroll area.
        let mut set_text = [0u32; REQUEST_WORDS];
        set_text[0] = request::CONTROL_SET_TEXT;
        set_text[1] = 1;
        set_text[2] = handle;
        set_text[3] = 5;
        set_text[4] = 2;
        set_text[5] = stage_addr;
        write_request(&mut machine, request_addr, req, &set_text);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            0
        );

        // A smaller content height clamps the scroll position to 0.
        set_scroll[4] = 50;
        write_request(&mut machine, request_addr, req, &set_scroll);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(read_top(&mut machine, &mut ui, req), 0);
        req += 1;

        // Removing the control clears its scroll state; a read then fails.
        let mut remove = [0u32; REQUEST_WORDS];
        remove[0] = request::CONTROL_REMOVE;
        remove[1] = 1;
        remove[2] = handle;
        remove[3] = 5;
        write_request(&mut machine, request_addr, req, &remove);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(read_top(&mut machine, &mut ui, req), ERR_BAD_COMMAND);
        req += 1;
        assert!(ui.scrolls.is_empty());

        // Closing the window clears scroll state too.
        write_request(&mut machine, request_addr, req, &set_area);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        write_request(&mut machine, request_addr, req, &set_scroll);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(ui.scrolls.len(), 1);
        let mut close = [0u32; REQUEST_WORDS];
        close[0] = request::WINDOW_CLOSE;
        close[2] = handle;
        write_request(&mut machine, request_addr, req, &close);
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.scrolls.is_empty());
    }

    #[test]
    fn service_dialog_alert_confirm_and_cancel() {
        use sver_vm::Machine;
        use sver_vm::input::{key_code, key_event};
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();

        let mut req_index = 1u32;
        let dialog_request = |machine: &mut Machine,
                              ui: &mut UiService,
                              index: &mut u32,
                              kind: u32,
                              buttons: u32,
                              title: &[u8],
                              message: &[u8]|
         -> u32 {
            let mut text = Vec::new();
            text.extend_from_slice(title);
            text.extend_from_slice(message);
            write_stage_text(machine, stage_addr, &text);
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::DIALOG_REQUEST;
            words[1] = 1;
            words[2] = handle;
            words[3] = kind;
            words[4] = buttons;
            words[5] = title.len() as u32;
            words[6] = message.len() as u32;
            words[REQUEST_HEADER_WORDS] = stage_addr;
            write_request(machine, request_addr, *index, &words);
            *index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap()
        };

        // Alert: one OK button. A second dialog for the same window is
        // rejected while the first is open.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_ALERT,
                0,
                b"Alert",
                b"Hello"
            ),
            1
        );
        assert_eq!(ui.dialogs.len(), 1);
        assert_eq!(ui.dialogs[0].title_len, 5);
        assert_eq!(&ui.dialogs[0].title[..5], b"Alert");
        assert_eq!(&ui.dialogs[0].message[..5], b"Hello");
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_CONFIRM,
                DIALOG_BUTTON_YES,
                b"No",
                b""
            ),
            0
        );
        let layout = ui.dialog_layout(&ui.dialogs[0]);
        assert_eq!(layout.button_count, 1);
        assert_eq!(layout.buttons[0].0, DIALOG_BUTTON_OK);
        let (dialog_x, dialog_y) = (layout.x, layout.y);
        assert!(dialog_x >= 0 && dialog_y >= 0);
        assert!(layout.x + layout.w as i32 <= 640);
        // Clicking the owner window away from the dialog does not reach the
        // app while the dialog is open.
        machine.bus.set_mouse(61, 66, mouse_button::LEFT);
        let _ = ui.service(&mut machine.bus, 0);
        machine.bus.set_mouse(61, 66, 0);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(ui.dialogs.len(), 1);
        // Enter presses the focused OK button and answers the alert.
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert!(ui.dialogs.is_empty());
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_DIALOG);
        assert_eq!(event[0], handle);
        assert_eq!(event[1], WINDOW_EVENT_DIALOG);
        assert_eq!(event[2], DIALOG_BUTTON_OK);
        assert_eq!(event[3], 0);

        // Escape answers an alert with OK too.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_ALERT,
                0,
                b"Alert",
                b"Again"
            ),
            1
        );
        push_key(&mut machine, &mut ui, key_event(0, key_code::ESCAPE, 0));
        assert!(ui.dialogs.is_empty());
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_DIALOG)[2],
            DIALOG_BUTTON_OK
        );

        // Confirm with all three buttons: click No.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_CONFIRM,
                DIALOG_BUTTON_YES | DIALOG_BUTTON_NO | DIALOG_BUTTON_CANCEL,
                b"Confirm",
                b"Pick one"
            ),
            1
        );
        let layout = ui.dialog_layout(&ui.dialogs[0]);
        assert_eq!(layout.button_count, 3);
        assert_eq!(layout.buttons[0].0, DIALOG_BUTTON_YES);
        assert_eq!(layout.buttons[1].0, DIALOG_BUTTON_NO);
        assert_eq!(layout.buttons[2].0, DIALOG_BUTTON_CANCEL);
        let (button_x, button_w) = (layout.buttons[1].1, layout.buttons[1].2);
        let click_x = button_x + button_w as i32 / 2;
        let click_y = layout.button_y + 10;
        machine
            .bus
            .push_mouse_sample(click_x as u32, click_y as u32, mouse_button::LEFT);
        machine
            .bus
            .push_mouse_sample(click_x as u32, click_y as u32, 0);
        machine.bus.set_mouse(click_x as u32, click_y as u32, 0);
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.dialogs.is_empty());
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_DIALOG)[2],
            DIALOG_BUTTON_NO
        );

        // Escape chooses Cancel when the dialog has a Cancel button.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_CONFIRM,
                DIALOG_BUTTON_YES | DIALOG_BUTTON_NO | DIALOG_BUTTON_CANCEL,
                b"Confirm",
                b"Escape"
            ),
            1
        );
        push_key(&mut machine, &mut ui, key_event(0, key_code::ESCAPE, 0));
        assert!(ui.dialogs.is_empty());
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_DIALOG)[2],
            DIALOG_BUTTON_CANCEL
        );

        // Confirm with Yes and No: Escape does nothing; Tab moves focus from
        // Yes to No and Enter chooses No.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_CONFIRM,
                DIALOG_BUTTON_YES | DIALOG_BUTTON_NO,
                b"Confirm",
                b"Tab"
            ),
            1
        );
        let events_before = machine
            .bus
            .read_ram32(event_addr + (RING_WRITE as u32) * 4)
            .unwrap();
        push_key(&mut machine, &mut ui, key_event(0, key_code::ESCAPE, 0));
        assert_eq!(ui.dialogs.len(), 1);
        assert_eq!(
            machine
                .bus
                .read_ram32(event_addr + (RING_WRITE as u32) * 4)
                .unwrap(),
            events_before
        );
        push_key(&mut machine, &mut ui, key_event(0, key_code::TAB, 0));
        assert_eq!(ui.dialogs[0].focus, 1);
        push_key(
            &mut machine,
            &mut ui,
            key_event(0, key_code::TAB, key_flag::SHIFT),
        );
        assert_eq!(ui.dialogs[0].focus, 0);
        push_key(&mut machine, &mut ui, key_event(0, key_code::TAB, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert!(ui.dialogs.is_empty());
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_DIALOG)[2],
            DIALOG_BUTTON_NO
        );

        // Invalid requests are rejected.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_CONFIRM,
                0,
                b"Bad",
                b""
            ),
            0
        );
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_CONFIRM,
                DIALOG_BUTTON_OK,
                b"Bad",
                b""
            ),
            0
        );
        assert_eq!(
            dialog_request(&mut machine, &mut ui, &mut req_index, 9, 0, b"Bad", b""),
            0
        );
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_ALERT,
                0,
                &[b'x'; 32],
                b""
            ),
            0
        );

        // Closing the window cancels its dialog.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_CONFIRM,
                DIALOG_BUTTON_YES | DIALOG_BUTTON_NO,
                b"Confirm",
                b"Close"
            ),
            1
        );
        assert_eq!(ui.dialogs.len(), 1);
        let mut close = [0u32; REQUEST_WORDS];
        close[0] = request::WINDOW_CLOSE;
        close[2] = handle;
        write_request(&mut machine, request_addr, req_index, &close);
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.dialogs.is_empty());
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

    #[test]
    fn service_file_dialog_open_save_click_and_path() {
        use sver_vm::Machine;
        use sver_vm::input::{key_code, key_event};
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        machine.bus.set_host_files(Box::new(MockFiles {
            dirs: vec![
                "apps".to_string(),
                "apps/editor".to_string(),
                "apps/editor/sub".to_string(),
            ],
            files: vec![
                ("apps/editor/main.rs".to_string(), b"fn main() {}".to_vec()),
                ("apps/editor/notes.txt".to_string(), b"notes".to_vec()),
                ("apps/editor/sub/inner.txt".to_string(), b"inner".to_vec()),
            ],
            handles: Vec::new(),
        }));
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = reply_value(&machine, request_addr);

        let mut req_index = 1u32;
        let dialog_request = |machine: &mut Machine,
                              ui: &mut UiService,
                              index: &mut u32,
                              kind: u32,
                              title: &[u8],
                              app_id: &[u8]|
         -> u32 {
            let mut data = Vec::new();
            data.extend_from_slice(title);
            data.extend_from_slice(app_id);
            write_stage_text(machine, stage_addr, &data);
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::FILE_DIALOG;
            words[1] = 1;
            words[2] = handle;
            words[3] = kind;
            words[4] = title.len() as u32;
            words[5] = app_id.len() as u32;
            words[REQUEST_HEADER_WORDS] = stage_addr;
            write_request(machine, request_addr, *index, &words);
            *index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            reply_value(machine, request_addr)
        };
        let path_request =
            |machine: &mut Machine, ui: &mut UiService, index: &mut u32, capacity: u32| -> u32 {
                let mut words = [0u32; REQUEST_WORDS];
                words[0] = request::FILE_DIALOG_PATH;
                words[1] = 1;
                words[2] = handle;
                words[3] = capacity;
                words[REQUEST_HEADER_WORDS] = stage_addr;
                write_request(machine, request_addr, *index, &words);
                *index += 1;
                let _ = ui.service(&mut machine.bus, 0);
                reply_value(machine, request_addr)
            };

        // Open starts in apps/<id> and lists folders first, with ".." on top.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                FILE_DIALOG_OPEN,
                b"Open",
                b"editor"
            ),
            1
        );
        assert_eq!(ui.file_dialogs.len(), 1);
        assert_eq!(ui.file_dialogs[0].dir, "apps/editor");
        let names: Vec<&str> = ui.file_dialogs[0]
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, vec!["..", "sub", "main.rs", "notes.txt"]);
        assert!(ui.snapshot()[0].dialog.is_some());
        // A second dialog for the same window is rejected.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                FILE_DIALOG_OPEN,
                b"Again",
                b"editor"
            ),
            0
        );

        // Arrow keys select a row and fill the name field. Submitting a folder
        // opens it instead of choosing a path.
        push_key(&mut machine, &mut ui, key_event(0, key_code::DOWN, 0));
        assert_eq!(ui.file_dialogs[0].selected, Some(0));
        assert_eq!(ui.file_dialogs[0].name, b"..");
        push_key(&mut machine, &mut ui, key_event(0, key_code::DOWN, 0));
        assert_eq!(ui.file_dialogs[0].name, b"sub");
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert_eq!(ui.file_dialogs.len(), 1);
        assert_eq!(ui.file_dialogs[0].dir, "apps/editor/sub");
        assert!(ui.file_dialogs[0].name.is_empty());
        // ".." goes back to the parent folder.
        push_key(&mut machine, &mut ui, key_event(0, key_code::DOWN, 0));
        assert_eq!(ui.file_dialogs[0].name, b"..");
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert_eq!(ui.file_dialogs[0].dir, "apps/editor");

        // Typing a file name and pressing Enter chooses the path.
        for byte in b"main.rs" {
            push_key(&mut machine, &mut ui, key_event(*byte as u32, 0, 0));
        }
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert!(ui.file_dialogs.is_empty());
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_FILE_DIALOG);
        assert_eq!(event[0], handle);
        assert_eq!(event[1], WINDOW_EVENT_FILE_DIALOG);
        assert_eq!(event[2], 1);
        assert_eq!(event[3], 0);
        let length = path_request(&mut machine, &mut ui, &mut req_index, 64);
        assert_eq!(length, "apps/editor/main.rs".len() as u32);
        assert_eq!(
            stage_bytes(&machine, stage_addr, length as usize),
            b"apps/editor/main.rs"
        );
        assert_eq!(
            path_request(&mut machine, &mut ui, &mut req_index, 4),
            ERR_TOO_SMALL
        );

        // A click on a folder fills the name field. A click on a file fills it
        // too, and Enter chooses it.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                FILE_DIALOG_OPEN,
                b"Open",
                b"editor"
            ),
            1
        );
        let layout = ui.file_dialog_layout(&ui.file_dialogs[0]);
        let folder_x = layout.list_x + 20;
        let folder_y = layout.list_y + 1 + FILE_DIALOG_ROW_H as i32 + 8;
        machine
            .bus
            .push_mouse_sample(folder_x as u32, folder_y as u32, mouse_button::LEFT);
        machine
            .bus
            .push_mouse_sample(folder_x as u32, folder_y as u32, 0);
        machine.bus.set_mouse(folder_x as u32, folder_y as u32, 0);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(ui.file_dialogs.len(), 1);
        assert_eq!(ui.file_dialogs[0].name, b"sub");
        assert_eq!(ui.file_dialogs[0].selected, Some(1));
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert_eq!(ui.file_dialogs[0].dir, "apps/editor/sub");

        // Escape cancels and clears the chosen path.
        push_key(&mut machine, &mut ui, key_event(0, key_code::ESCAPE, 0));
        assert!(ui.file_dialogs.is_empty());
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_FILE_DIALOG);
        assert_eq!(event[2], 0);
        assert_eq!(
            path_request(&mut machine, &mut ui, &mut req_index, 64),
            ERR_BAD_COMMAND
        );

        // Save of an existing file asks Yes/No. No returns to the dialog;
        // Yes chooses the path.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                FILE_DIALOG_SAVE,
                b"Save",
                b"editor"
            ),
            1
        );
        for byte in b"main.rs" {
            push_key(&mut machine, &mut ui, key_event(*byte as u32, 0, 0));
        }
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert!(ui.file_dialogs[0].overwrite);
        assert_eq!(ui.file_dialogs[0].confirm_focus, 1);
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert!(!ui.file_dialogs[0].overwrite);
        assert_eq!(ui.file_dialogs.len(), 1);
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::RIGHT, 0));
        assert_eq!(ui.file_dialogs[0].confirm_focus, 0);
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert!(ui.file_dialogs.is_empty());
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_FILE_DIALOG);
        assert_eq!(event[2], 1);
        let length = path_request(&mut machine, &mut ui, &mut req_index, 64);
        assert_eq!(
            stage_bytes(&machine, stage_addr, length as usize),
            b"apps/editor/main.rs"
        );

        // Save of a new file chooses the path without a question.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                FILE_DIALOG_SAVE,
                b"Save",
                b"editor"
            ),
            1
        );
        for byte in b"new.txt" {
            push_key(&mut machine, &mut ui, key_event(*byte as u32, 0, 0));
        }
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert!(ui.file_dialogs.is_empty());
        let length = path_request(&mut machine, &mut ui, &mut req_index, 64);
        assert_eq!(
            stage_bytes(&machine, stage_addr, length as usize),
            b"apps/editor/new.txt"
        );

        // Closing the window cancels its file dialog and clears the path.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                FILE_DIALOG_OPEN,
                b"Open",
                b"editor"
            ),
            1
        );
        let mut close = [0u32; REQUEST_WORDS];
        close[0] = request::WINDOW_CLOSE;
        close[2] = handle;
        write_request(&mut machine, request_addr, req_index, &close);
        req_index += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.file_dialogs.is_empty());
        assert_eq!(
            path_request(&mut machine, &mut ui, &mut req_index, 64),
            ERR_BAD_COMMAND
        );
    }

    #[test]
    fn service_file_dialog_name_edit_and_new_folder() {
        use sver_vm::Machine;
        use sver_vm::input::{key_code, key_event};
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        machine.bus.set_host_files(Box::new(MockFiles {
            dirs: vec!["apps".to_string(), "apps/editor".to_string()],
            files: vec![("apps/editor/main.rs".to_string(), b"fn main() {}".to_vec())],
            handles: Vec::new(),
        }));
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = reply_value(&machine, request_addr);

        let mut data = Vec::new();
        data.extend_from_slice(b"Open");
        data.extend_from_slice(b"editor");
        write_stage_text(&mut machine, stage_addr, &data);
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::FILE_DIALOG;
        words[1] = 1;
        words[2] = handle;
        words[3] = FILE_DIALOG_OPEN;
        words[4] = 4;
        words[5] = 6;
        words[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &words);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);

        // Typing, arrows, Backspace and Shift+Right selection in the name field.
        for byte in b"abcd" {
            push_key(&mut machine, &mut ui, key_event(*byte as u32, 0, 0));
        }
        assert_eq!(ui.file_dialogs[0].name, b"abcd");
        assert_eq!(ui.file_dialogs[0].caret, 4);
        push_key(&mut machine, &mut ui, key_event(0, key_code::LEFT, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::LEFT, 0));
        assert_eq!(ui.file_dialogs[0].caret, 2);
        push_key(&mut machine, &mut ui, key_event(0, key_code::BACKSPACE, 0));
        assert_eq!(ui.file_dialogs[0].name, b"acd");
        assert_eq!(ui.file_dialogs[0].caret, 1);
        push_key(&mut machine, &mut ui, key_event(b'X' as u32, 0, 0));
        assert_eq!(ui.file_dialogs[0].name, b"aXcd");
        assert_eq!(ui.file_dialogs[0].caret, 2);
        push_key(
            &mut machine,
            &mut ui,
            key_event(0, key_code::RIGHT, key_flag::SHIFT),
        );
        assert_eq!(ui.file_dialogs[0].anchor, 2);
        assert_eq!(ui.file_dialogs[0].caret, 3);
        // Ctrl+A selects all; typing replaces the selection.
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'a' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(ui.file_dialogs[0].anchor, 0);
        assert_eq!(ui.file_dialogs[0].caret, 4);
        push_key(&mut machine, &mut ui, key_event(b'z' as u32, 0, 0));
        assert_eq!(ui.file_dialogs[0].name, b"z");
        assert_eq!(ui.file_dialogs[0].caret, 1);

        // A click in the name field moves the caret.
        let layout = ui.file_dialog_layout(&ui.file_dialogs[0]);
        let field_x = (layout.field_x + 4) as u32;
        let field_y = (layout.field_y + 6) as u32;
        machine
            .bus
            .push_mouse_sample(field_x, field_y, mouse_button::LEFT);
        machine.bus.push_mouse_sample(field_x, field_y, 0);
        machine.bus.set_mouse(field_x, field_y, 0);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(ui.file_dialogs[0].caret, 0);
        push_key(&mut machine, &mut ui, key_event(b'a' as u32, 0, 0));
        assert_eq!(ui.file_dialogs[0].name, b"az");
        assert_eq!(ui.file_dialogs[0].caret, 1);

        // New folder uses the name field, adds the folder and selects it.
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'a' as u32, 0, key_flag::CTRL),
        );
        for byte in b"made" {
            push_key(&mut machine, &mut ui, key_event(*byte as u32, 0, 0));
        }
        let layout = ui.file_dialog_layout(&ui.file_dialogs[0]);
        let (_, button_x, button_w) = layout.buttons[..layout.button_count]
            .iter()
            .find(|&&(button, _, _)| button == 2)
            .copied()
            .unwrap();
        let click_x = (button_x + button_w as i32 / 2) as u32;
        let click_y = (layout.button_y + DIALOG_BUTTON_H as i32 / 2) as u32;
        machine
            .bus
            .push_mouse_sample(click_x, click_y, mouse_button::LEFT);
        machine.bus.push_mouse_sample(click_x, click_y, 0);
        machine.bus.set_mouse(click_x, click_y, 0);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(ui.file_dialogs[0].dir, "apps/editor");
        let names: Vec<&str> = ui.file_dialogs[0]
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, vec!["..", "made", "main.rs"]);
        assert_eq!(ui.file_dialogs[0].name, b"made");
        assert_eq!(ui.file_dialogs[0].selected, Some(1));
        assert_eq!(ui.file_dialogs[0].caret, 4);
        // Enter opens the new folder.
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert_eq!(ui.file_dialogs[0].dir, "apps/editor/made");
        assert!(ui.file_dialogs[0].name.is_empty());
        // An empty name makes a folder called `new folder`.
        machine
            .bus
            .push_mouse_sample(click_x, click_y, mouse_button::LEFT);
        machine.bus.push_mouse_sample(click_x, click_y, 0);
        machine.bus.set_mouse(click_x, click_y, 0);
        let _ = ui.service(&mut machine.bus, 0);
        let names: Vec<&str> = ui.file_dialogs[0]
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, vec!["..", "new folder"]);
        assert_eq!(ui.file_dialogs[0].name, b"new folder");
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert_eq!(ui.file_dialogs[0].dir, "apps/editor/made/new folder");
        push_key(&mut machine, &mut ui, key_event(0, key_code::ESCAPE, 0));
        assert!(ui.file_dialogs.is_empty());
    }

    #[test]
    fn list_scroll_keeps_selection_visible() {
        let mut list = ListItems {
            window: 1,
            control: 1,
            items: vec![Vec::new(); 6],
            selected: 0,
            top: 0,
        };
        adjust_list_scroll(&mut list, 4);
        assert_eq!(list.top, 0);
        list.selected = 5;
        adjust_list_scroll(&mut list, 4);
        assert_eq!(list.top, 2);
        list.selected = 1;
        adjust_list_scroll(&mut list, 4);
        assert_eq!(list.top, 1);
        list.items.truncate(2);
        list.top = 5;
        adjust_list_scroll(&mut list, 4);
        assert_eq!(list.top, 0);
    }

    #[test]
    fn service_list_items_selection_scroll_and_keys() {
        use sver_vm::Machine;
        use sver_vm::input::{key_code, key_event};
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (120u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();

        // List control 4 at client (8, 8), 120 x 72, placeholder "Pick".
        write_stage_text(&mut machine, stage_addr, b"Pick");
        let mut set_list = [0u32; REQUEST_WORDS];
        set_list[0] = request::CONTROL_SET;
        set_list[1] = 1;
        set_list[2] = handle;
        set_list[3] = (4 << 16) | control_kind::LIST;
        set_list[4] = 4;
        set_list[5] = (8 << 16) | 8;
        set_list[6] = (72 << 16) | 120;
        set_list[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_list);
        let _ = ui.service(&mut machine.bus, 0);

        for (index, text) in [(2u32, "Alpha"), (3, "Beta"), (4, "Gamma")] {
            write_stage_text(&mut machine, stage_addr, text.as_bytes());
            let mut add = [0u32; REQUEST_WORDS];
            add[0] = request::CONTROL_LIST_ADD;
            add[1] = 1;
            add[2] = handle;
            add[3] = 4;
            add[4] = text.len() as u32;
            add[5] = stage_addr;
            write_request(&mut machine, request_addr, index, &add);
            let _ = ui.service(&mut machine.bus, 0);
            assert_eq!(
                machine
                    .bus
                    .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                    .unwrap(),
                1
            );
        }

        // Click row 1 ("Beta"): list top-left is at (49, 64), row 1 at y 81..97.
        machine.bus.push_mouse_sample(61, 89, mouse_button::LEFT);
        machine.bus.push_mouse_sample(61, 89, 0);
        machine.bus.set_mouse(61, 89, 0);
        let _ = ui.service(&mut machine.bus, 0);
        let slot = event_addr + event_slot_offset(0);
        assert_eq!(machine.bus.read_ram32(slot).unwrap(), handle);
        assert_eq!(
            machine.bus.read_ram32(slot + 4).unwrap(),
            WINDOW_EVENT_SELECT
        );
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), 4);
        assert_eq!(machine.bus.read_ram32(slot + 12).unwrap(), 1);

        let mut get_text = [0u32; REQUEST_WORDS];
        get_text[0] = request::CONTROL_GET_TEXT;
        get_text[1] = 1;
        get_text[2] = handle;
        get_text[3] = 4;
        get_text[4] = 16;
        get_text[5] = stage_addr;
        let mut req = 5u32;
        let read_selected = |machine: &mut Machine, ui: &mut UiService, req: u32| -> Vec<u8> {
            write_request(machine, request_addr, req, &get_text);
            let _ = ui.service(&mut machine.bus, 0);
            let len = machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap();
            stage_bytes(machine, stage_addr, len as usize)
        };
        assert_eq!(read_selected(&mut machine, &mut ui, req), b"Beta");
        req += 1;

        // Down selects Gamma, Up twice selects Alpha.
        push_key(&mut machine, &mut ui, key_event(0, key_code::DOWN, 0));
        let event = last_event(&machine, event_addr);
        assert_eq!(event[1], WINDOW_EVENT_SELECT);
        assert_eq!(event[3], 2);
        assert_eq!(read_selected(&mut machine, &mut ui, req), b"Gamma");
        req += 1;
        push_key(&mut machine, &mut ui, key_event(0, key_code::UP, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::UP, 0));
        let event = last_event(&machine, event_addr);
        assert_eq!(event[3], 0);
        assert_eq!(read_selected(&mut machine, &mut ui, req), b"Alpha");
        req += 1;

        // Enter sends a press event for the list.
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        let event = last_event(&machine, event_addr);
        assert_eq!(event[1], WINDOW_EVENT_PRESS);
        assert_eq!(event[2], 4);

        // Clear, add one item, update the same control: items are kept.
        let mut clear = [0u32; REQUEST_WORDS];
        clear[0] = request::CONTROL_LIST_CLEAR;
        clear[1] = 1;
        clear[2] = handle;
        clear[3] = 4;
        write_request(&mut machine, request_addr, req, &clear);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(read_selected(&mut machine, &mut ui, req), b"");
        req += 1;

        write_stage_text(&mut machine, stage_addr, b"One");
        let mut add = [0u32; REQUEST_WORDS];
        add[0] = request::CONTROL_LIST_ADD;
        add[1] = 1;
        add[2] = handle;
        add[3] = 4;
        add[4] = 3;
        add[5] = stage_addr;
        write_request(&mut machine, request_addr, req, &add);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(read_selected(&mut machine, &mut ui, req), b"One");
        req += 1;

        write_stage_text(&mut machine, stage_addr, b"Other");
        set_list[5] = (32 << 16) | 8;
        write_request(&mut machine, request_addr, req, &set_list);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(read_selected(&mut machine, &mut ui, req), b"One");
        req += 1;

        // control_set_text is not valid for a list.
        let mut set_text = [0u32; REQUEST_WORDS];
        set_text[0] = request::CONTROL_SET_TEXT;
        set_text[1] = 1;
        set_text[2] = handle;
        set_text[3] = 4;
        set_text[4] = 2;
        set_text[5] = stage_addr;
        write_request(&mut machine, request_addr, req, &set_text);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            0
        );

        // Removing the control clears its items.
        let mut remove = [0u32; REQUEST_WORDS];
        remove[0] = request::CONTROL_REMOVE;
        remove[1] = 1;
        remove[2] = handle;
        remove[3] = 4;
        write_request(&mut machine, request_addr, req, &remove);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        write_request(&mut machine, request_addr, req, &add);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            0
        );
        assert!(ui.lists.is_empty());
    }

    #[test]
    fn service_keeps_fast_clicks_from_the_sample_queue() {
        use sver_vm::Machine;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();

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
        write_request(&mut machine, request_addr, 1, &set_button);
        let _ = ui.service(&mut machine.bus, 0);

        // Two full clicks happen between host frames: only samples are queued
        // and the current button state is already released.
        for _ in 0..2 {
            machine.bus.push_mouse_sample(54, 93, mouse_button::LEFT);
            machine.bus.push_mouse_sample(54, 93, 0);
        }
        machine.bus.set_mouse(54, 93, 0);
        assert!(ui.service(&mut machine.bus, 0));
        assert_eq!(machine.bus.take_mouse_sample(), None);
        let press_slot = |index: usize| {
            let addr = event_addr + event_slot_offset(index as u32);
            [
                machine.bus.read_ram32(addr).unwrap(),
                machine.bus.read_ram32(addr + 4).unwrap(),
                machine.bus.read_ram32(addr + 8).unwrap(),
            ]
        };
        // Each click queues press, mouse down and mouse up events.
        assert_eq!(press_slot(0), [handle, WINDOW_EVENT_PRESS, 2]);
        assert_eq!(press_slot(3), [handle, WINDOW_EVENT_PRESS, 2]);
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
        ui.theme.border_w = 1;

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
        assert!(!ui.service(&mut machine.bus, 0));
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
        assert!(!ui.service(&mut machine.bus, 0));
        ui.render_if_dirty(&mut machine.bus, 0);
        // Window is at (40, 40); the button starts at client (8, 32).
        assert_eq!(machine.bus.display().gray_pixel(49, 88), Some(8));
        assert_eq!(machine.bus.display().gray_pixel(50, 89), Some(12));

        // A left click on the button sends a press event for control 2.
        machine.bus.set_mouse(54, 93, mouse_button::LEFT);
        assert!(ui.service(&mut machine.bus, 0));
        let slot = event_addr + event_slot_offset(0);
        assert_eq!(machine.bus.read_ram32(slot).unwrap(), handle);
        assert_eq!(
            machine.bus.read_ram32(slot + 4).unwrap(),
            WINDOW_EVENT_PRESS
        );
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
        assert_eq!(
            machine.bus.read_ram32(stage_addr).unwrap(),
            u32::from_le_bytes(*b"Hi\0\0")
        );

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
        assert_eq!(
            machine.bus.read_ram32(stage_addr).unwrap(),
            u32::from_le_bytes(*b"Hell")
        );
        assert_eq!(
            machine.bus.read_ram32(stage_addr + 4).unwrap() & 0xff,
            b'o' as u32
        );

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

        // A present request shows the current screen at once.
        let mut present = [0u32; REQUEST_WORDS];
        present[0] = request::WINDOW_PRESENT;
        present[1] = 1;
        present[2] = handle;
        write_request(&mut machine, request_addr, 8, &present);
        assert!(ui.service(&mut machine.bus, 0));
    }

    #[test]
    fn service_agent_snapshot_and_actions() {
        use sver_vm::Machine;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let event_write = |machine: &sver_vm::Machine| machine.bus.read_ram32(event_addr).unwrap();

        let mut req_index = 0u32;
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::WINDOW_CREATE;
        words[1] = 1;
        words[3] = (160u32 << 16) | 200;
        words[4] = 4;
        words[5] = 42;
        words[REQUEST_HEADER_WORDS] = u32::from_le_bytes(*b"Test");
        write_request(&mut machine, request_addr, req_index, &words);
        req_index += 1;
        let _ = ui.service(&mut machine.bus, 0);
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();
        assert_ne!(handle, 0);

        let set_control = |machine: &mut Machine,
                           ui: &mut UiService,
                           req_index: &mut u32,
                           kind: u32,
                           id: u32,
                           x: u16,
                           y: u16,
                           w: u16,
                           h: u16,
                           label: &[u8]|
         -> u32 {
            write_stage_text(machine, stage_addr, label);
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::CONTROL_SET;
            words[1] = 1;
            words[2] = handle;
            words[3] = ((label.len() as u32) << 16) | kind;
            words[4] = id;
            words[5] = ((y as u32) << 16) | x as u32;
            words[6] = ((h as u32) << 16) | w as u32;
            words[REQUEST_HEADER_WORDS] = stage_addr;
            write_request(machine, request_addr, *req_index, &words);
            *req_index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap()
        };
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::LABEL,
                1,
                8,
                8,
                80,
                16,
                b"Count"
            ),
            1
        );
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                2,
                8,
                28,
                80,
                20,
                b"Add"
            ),
            1
        );
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::TEXT_FIELD,
                3,
                8,
                52,
                120,
                20,
                b"Name"
            ),
            1
        );
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::LIST,
                4,
                8,
                76,
                120,
                48,
                b"Pick"
            ),
            1
        );
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::SCROLL_AREA,
                5,
                140,
                8,
                40,
                60,
                b"Items"
            ),
            1
        );

        let add_item = |machine: &mut Machine,
                        ui: &mut UiService,
                        req_index: &mut u32,
                        id: u32,
                        text: &[u8]|
         -> u32 {
            write_stage_text(machine, stage_addr, text);
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::CONTROL_LIST_ADD;
            words[1] = 1;
            words[2] = handle;
            words[3] = id;
            words[4] = text.len() as u32;
            words[5] = stage_addr;
            write_request(machine, request_addr, *req_index, &words);
            *req_index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap()
        };
        for item in [b"Apple".as_slice(), b"Pear".as_slice(), b"Fig".as_slice()] {
            assert_eq!(add_item(&mut machine, &mut ui, &mut req_index, 4, item), 1);
        }

        let mut scroll = [0u32; REQUEST_WORDS];
        scroll[0] = request::CONTROL_SCROLL_SET;
        scroll[1] = 1;
        scroll[2] = handle;
        scroll[3] = 5;
        scroll[4] = 200;
        write_request(&mut machine, request_addr, req_index, &scroll);
        req_index += 1;
        let _ = ui.service(&mut machine.bus, 0);

        let open_dialog = |machine: &mut Machine,
                           ui: &mut UiService,
                           req_index: &mut u32,
                           kind: u32,
                           buttons: u32,
                           title: &[u8],
                           message: &[u8]|
         -> u32 {
            let mut text = Vec::new();
            text.extend_from_slice(title);
            text.extend_from_slice(message);
            write_stage_text(machine, stage_addr, &text);
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::DIALOG_REQUEST;
            words[1] = 1;
            words[2] = handle;
            words[3] = kind;
            words[4] = buttons;
            words[5] = title.len() as u32;
            words[6] = message.len() as u32;
            words[REQUEST_HEADER_WORDS] = stage_addr;
            write_request(machine, request_addr, *req_index, &words);
            *req_index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap()
        };
        assert_eq!(
            open_dialog(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_CONFIRM,
                DIALOG_BUTTON_YES | DIALOG_BUTTON_NO,
                b"Confirm",
                b"Clear?"
            ),
            1
        );

        // Snapshot: one focused window with five controls and a dialog.
        let windows = ui.snapshot();
        assert_eq!(windows.len(), 1);
        let window = &windows[0];
        assert_eq!(window.handle, handle);
        assert_eq!(window.title, "Test");
        assert_eq!((window.x, window.y, window.w, window.h), (40, 40, 202, 177));
        assert!(window.focus);
        assert_eq!(window.controls.len(), 5);
        // Window at (40, 40); the button starts at client (8, 28).
        let button = &window.controls[1];
        assert_eq!(button.id, 2);
        assert_eq!(button.role, "button");
        assert_eq!(button.name, "Add");
        assert_eq!((button.x, button.y, button.w, button.h), (49, 84, 80, 20));
        assert!(!button.focus);
        assert!(button.list.is_none());
        let field = &window.controls[2];
        assert_eq!(field.role, "text_field");
        assert_eq!(field.name, "Name");
        assert_eq!(field.value, "");
        let list = window.controls[3].list.as_ref().unwrap();
        assert_eq!(list.selected, 0);
        assert_eq!(list.items, ["Apple", "Pear", "Fig"]);
        assert_eq!(window.controls[3].value, "Apple");
        assert_eq!(window.controls[4].scroll, Some((200, 0)));
        let dialog = window.dialog.as_ref().unwrap();
        assert_eq!(dialog.title, "Confirm");
        assert_eq!(dialog.message, "Clear?");
        assert_eq!(dialog.buttons, ["Yes", "No"]);
        assert_eq!(dialog.focus, "Yes");

        // Focus a control; no app event is sent.
        let before = event_write(&machine);
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Focus {
                    window: handle,
                    control: 3
                }
            ),
            Ok(())
        );
        assert_eq!(event_write(&machine), before);
        let windows = ui.snapshot();
        assert!(windows[0].controls[2].focus);
        assert!(!windows[0].controls[1].focus);

        // Set text replaces the value and sends a change event.
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::SetText {
                    window: handle,
                    control: 3,
                    text: "Bob Smith"
                }
            ),
            Ok(())
        );
        assert_eq!(ui.snapshot()[0].controls[2].value, "Bob Smith");
        let event = last_event(&machine, event_addr);
        assert_eq!(event, [handle, WINDOW_EVENT_CHANGE, 3, 9, 0]);

        // Press a button and a list; both send press events.
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Press {
                    window: handle,
                    control: 2
                }
            ),
            Ok(())
        );
        assert_eq!(ui.snapshot()[0].controls[1].focus, true);
        assert_eq!(
            last_event(&machine, event_addr),
            [handle, WINDOW_EVENT_PRESS, 2, 1, 0]
        );

        // Select a list item; the same index again sends no event.
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Select {
                    window: handle,
                    control: 4,
                    index: 2
                }
            ),
            Ok(())
        );
        assert_eq!(
            last_event(&machine, event_addr),
            [handle, WINDOW_EVENT_SELECT, 4, 2, 0]
        );
        let windows = ui.snapshot();
        assert_eq!(windows[0].controls[3].value, "Fig");
        assert_eq!(windows[0].controls[3].list.as_ref().unwrap().selected, 2);
        let before = event_write(&machine);
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Select {
                    window: handle,
                    control: 4,
                    index: 2
                }
            ),
            Ok(())
        );
        assert_eq!(event_write(&machine), before);

        // Answer the dialog with No.
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Answer {
                    window: handle,
                    button: DIALOG_BUTTON_NO
                }
            ),
            Ok(())
        );
        assert_eq!(
            last_event(&machine, event_addr),
            [handle, WINDOW_EVENT_DIALOG, DIALOG_BUTTON_NO, 0, 0]
        );
        assert!(ui.snapshot()[0].dialog.is_none());

        // Errors: bad targets, wrong roles, bad values and buttons.
        let err = |ui: &mut UiService, machine: &mut Machine, action: UiAction| {
            ui.action(&mut machine.bus, action).unwrap_err()
        };
        assert!(
            err(
                &mut ui,
                &mut machine,
                UiAction::Focus {
                    window: 99,
                    control: 1
                }
            )
            .contains("no window")
        );
        assert!(
            err(
                &mut ui,
                &mut machine,
                UiAction::Focus {
                    window: handle,
                    control: 99
                }
            )
            .contains("no control")
        );
        assert!(
            err(
                &mut ui,
                &mut machine,
                UiAction::Press {
                    window: handle,
                    control: 1
                }
            )
            .contains("cannot be pressed")
        );
        assert!(
            err(
                &mut ui,
                &mut machine,
                UiAction::SetText {
                    window: handle,
                    control: 2,
                    text: "x"
                }
            )
            .contains("not a text field")
        );
        assert!(
            err(
                &mut ui,
                &mut machine,
                UiAction::Select {
                    window: handle,
                    control: 4,
                    index: 3
                }
            )
            .contains("out of range")
        );
        assert!(
            err(
                &mut ui,
                &mut machine,
                UiAction::Select {
                    window: handle,
                    control: 2,
                    index: 0
                }
            )
            .contains("not a list")
        );
        let long = "x".repeat(CONTROL_TEXT_MAX + 1);
        assert!(
            err(
                &mut ui,
                &mut machine,
                UiAction::SetText {
                    window: handle,
                    control: 3,
                    text: &long
                }
            )
            .contains("too long")
        );
        assert!(
            err(
                &mut ui,
                &mut machine,
                UiAction::Answer {
                    window: handle,
                    button: DIALOG_BUTTON_YES
                }
            )
            .contains("no open dialog")
        );

        // An alert shows only OK; the snapshot names its focused button.
        assert_eq!(
            open_dialog(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_ALERT,
                0,
                b"Alert",
                b"Hello"
            ),
            1
        );
        let windows = ui.snapshot();
        let dialog = windows[0].dialog.as_ref().unwrap();
        assert_eq!(dialog.buttons, ["OK"]);
        assert_eq!(dialog.focus, "OK");
        assert!(
            err(
                &mut ui,
                &mut machine,
                UiAction::Answer {
                    window: handle,
                    button: DIALOG_BUTTON_YES
                }
            )
            .contains("no such button")
        );
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Answer {
                    window: handle,
                    button: DIALOG_BUTTON_OK
                }
            ),
            Ok(())
        );
        assert_eq!(
            last_event(&machine, event_addr),
            [handle, WINDOW_EVENT_DIALOG, DIALOG_BUTTON_OK, 0, 0]
        );
    }

    #[test]
    fn service_text_area_edits_scroll_actions_and_long_text() {
        use sver_vm::Machine;
        use sver_vm::input::key_event;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let write_stage = |machine: &mut Machine, bytes: &[u8]| {
            for (index, chunk) in bytes.chunks(4).enumerate() {
                let mut word = [0u8; 4];
                word[..chunk.len()].copy_from_slice(chunk);
                machine
                    .bus
                    .write_ram32(stage_addr + index as u32 * 4, u32::from_le_bytes(word))
                    .unwrap();
            }
        };
        let reply = |machine: &Machine| {
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap()
        };

        let mut req_index = 0u32;
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::WINDOW_CREATE;
        words[1] = 1;
        words[3] = (160u32 << 16) | 200;
        words[4] = 4;
        words[5] = 42;
        words[REQUEST_HEADER_WORDS] = u32::from_le_bytes(*b"Test");
        write_request(&mut machine, request_addr, req_index, &words);
        req_index += 1;
        let _ = ui.service(&mut machine.bus, 0);
        let handle = reply(&machine);
        assert_ne!(handle, 0);

        let set_control = |machine: &mut Machine,
                           ui: &mut UiService,
                           req_index: &mut u32,
                           kind: u32,
                           id: u32,
                           x: u16,
                           y: u16,
                           w: u16,
                           h: u16,
                           label: &[u8]|
         -> u32 {
            write_stage_text(machine, stage_addr, label);
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::CONTROL_SET;
            words[1] = 1;
            words[2] = handle;
            words[3] = ((label.len() as u32) << 16) | kind;
            words[4] = id;
            words[5] = ((y as u32) << 16) | x as u32;
            words[6] = ((h as u32) << 16) | w as u32;
            words[REQUEST_HEADER_WORDS] = stage_addr;
            write_request(machine, request_addr, *req_index, &words);
            *req_index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap()
        };
        // 120x50 text area: 12 columns, 3 rows.
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::TEXT_AREA,
                6,
                8,
                8,
                120,
                50,
                b"Write"
            ),
            1
        );
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::TEXT_FIELD,
                7,
                8,
                70,
                120,
                18,
                b"Name"
            ),
            1
        );

        // Set text longer than a text field limit: 6 lines, 305 bytes.
        let mut big = Vec::new();
        for line in 0..6u8 {
            big.extend(std::iter::repeat(b'a' + line).take(50));
            if line < 5 {
                big.push(b'\n');
            }
        }
        assert_eq!(big.len(), 305);
        write_stage(&mut machine, &big);
        let mut set_text = [0u32; REQUEST_WORDS];
        set_text[0] = request::CONTROL_SET_TEXT;
        set_text[1] = 1;
        set_text[2] = handle;
        set_text[3] = 6;
        set_text[4] = big.len() as u32;
        set_text[5] = stage_addr;
        write_request(&mut machine, request_addr, req_index, &set_text);
        req_index += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply(&machine), 1);

        let mut get_text = [0u32; REQUEST_WORDS];
        get_text[0] = request::CONTROL_GET_TEXT;
        get_text[1] = 1;
        get_text[2] = handle;
        get_text[3] = 6;
        get_text[4] = TEXT_AREA_TEXT_MAX as u32;
        get_text[5] = stage_addr;
        write_request(&mut machine, request_addr, req_index, &get_text);
        req_index += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply(&machine), 305);
        assert_eq!(stage_bytes(&machine, stage_addr, 305), big);

        // The field kind still rejects text longer than 255 bytes.
        write_stage(&mut machine, &vec![b'x'; 256]);
        let mut set_field = [0u32; REQUEST_WORDS];
        set_field[0] = request::CONTROL_SET_TEXT;
        set_field[1] = 1;
        set_field[2] = handle;
        set_field[3] = 7;
        set_field[4] = 256;
        set_field[5] = stage_addr;
        write_request(&mut machine, request_addr, req_index, &set_field);
        req_index += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply(&machine), 0);

        // Updating the control keeps its text and caret.
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::TEXT_AREA,
                6,
                8,
                8,
                120,
                50,
                b"Write"
            ),
            1
        );
        let windows = ui.snapshot();
        let area = &windows[0].controls[0];
        assert_eq!(area.id, 6);
        assert_eq!(area.role, "text_area");
        assert_eq!(area.name, "Write");
        assert_eq!(area.value, String::from_utf8(big.clone()).unwrap());
        assert_eq!((area.x, area.y, area.w, area.h), (49, 64, 120, 50));
        // Six lines of 50 characters wrap at 12 columns into 30 rows.
        assert_eq!(area.text_scroll, Some((30, 0)));
        assert!(!area.focus);

        // Focus moves the caret to the end (last line, column 50).
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Focus {
                    window: handle,
                    control: 6
                }
            ),
            Ok(())
        );
        let windows = ui.snapshot();
        assert!(windows[0].controls[0].focus);
        push_key(&mut machine, &mut ui, key_event(0, key_code::HOME, 0));
        push_key(&mut machine, &mut ui, key_event(b'Z' as u32, 0, 0));
        let event = last_event(&machine, event_addr);
        assert_eq!(event, [handle, WINDOW_EVENT_CHANGE, 6, 306, 0]);
        let mut expected = big.clone();
        expected.insert(255, b'Z');
        assert_eq!(
            ui.snapshot()[0].controls[0].value,
            String::from_utf8(expected.clone()).unwrap()
        );

        // End of line, Enter and a character make a new line below the visible rows.
        push_key(&mut machine, &mut ui, key_event(0, key_code::END, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        let event = last_event(&machine, event_addr);
        assert_eq!(event, [handle, WINDOW_EVENT_CHANGE, 6, 307, 0]);
        push_key(&mut machine, &mut ui, key_event(b'a' as u32, 0, 0));
        let event = last_event(&machine, event_addr);
        assert_eq!(event, [handle, WINDOW_EVENT_CHANGE, 6, 308, 0]);
        expected.extend_from_slice(b"\na");
        assert_eq!(
            ui.snapshot()[0].controls[0].value,
            String::from_utf8(expected.clone()).unwrap()
        );
        // Caret row 30 with 3 rows visible scrolls the view to row 28.
        let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
        assert_eq!((area.caret, area.top_line), (308, 28));
        assert_eq!(ui.snapshot()[0].controls[0].text_scroll, Some((31, 28)));
        // Backspace deletes the new character.
        push_key(&mut machine, &mut ui, key_event(0, key_code::BACKSPACE, 0));
        let event = last_event(&machine, event_addr);
        assert_eq!(event, [handle, WINDOW_EVENT_CHANGE, 6, 307, 0]);
        // Up moves to the same column on the previous wrapped row.
        push_key(&mut machine, &mut ui, key_event(0, key_code::UP, 0));
        let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
        assert_eq!(area.caret, 303);
        // Ctrl+S is not used by the area and goes to the app as a key event.
        let ctrl_s = key_event(b's' as u32, 0, key_flag::CTRL);
        push_key(&mut machine, &mut ui, ctrl_s);
        assert_eq!(
            last_event(&machine, event_addr),
            [handle, WINDOW_EVENT_KEY, ctrl_s, 0, 0]
        );
        // Text over the limit is ignored, with no event.
        let before = machine
            .bus
            .read_ram32(event_addr + (RING_WRITE as u32) * 4)
            .unwrap();
        let mut overflow = [0u32; REQUEST_WORDS];
        overflow[0] = request::CONTROL_SET_TEXT;
        overflow[1] = 1;
        overflow[2] = handle;
        overflow[3] = 6;
        overflow[4] = (TEXT_AREA_TEXT_MAX + 1) as u32;
        overflow[5] = stage_addr;
        write_request(&mut machine, request_addr, req_index, &overflow);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply(&machine), 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(event_addr + (RING_WRITE as u32) * 4)
                .unwrap(),
            before
        );

        // Agent set text accepts over 255 bytes and sends a change event.
        let agent_text = "ab\n".repeat(100);
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::SetText {
                    window: handle,
                    control: 6,
                    text: &agent_text
                }
            ),
            Ok(())
        );
        assert_eq!(ui.snapshot()[0].controls[0].value, agent_text);
        let event = last_event(&machine, event_addr);
        assert_eq!(event, [handle, WINDOW_EVENT_CHANGE, 6, 300, 0]);
        let too_long = "x".repeat(TEXT_AREA_TEXT_MAX + 1);
        assert!(
            ui.action(
                &mut machine.bus,
                UiAction::SetText {
                    window: handle,
                    control: 6,
                    text: &too_long
                }
            )
            .unwrap_err()
            .contains("too long")
        );
        // Press focuses the area and sends a press event like a click.
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Press {
                    window: handle,
                    control: 6
                }
            ),
            Ok(())
        );
        assert_eq!(
            last_event(&machine, event_addr),
            [handle, WINDOW_EVENT_PRESS, 6, 1, 0]
        );
    }

    #[test]
    fn text_area_scrollbar_pages_and_drags() {
        use sver_vm::Machine;
        use sver_vm::input::{key_code, key_event};
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (120u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();

        // Text area 6 at client (8, 8), 120 x 50: 12 columns, 3 rows.
        write_stage_text(&mut machine, stage_addr, b"Write");
        let mut set_area = [0u32; REQUEST_WORDS];
        set_area[0] = request::CONTROL_SET;
        set_area[1] = 1;
        set_area[2] = handle;
        set_area[3] = (5 << 16) | control_kind::TEXT_AREA;
        set_area[4] = 6;
        set_area[5] = (8 << 16) | 8;
        set_area[6] = (50 << 16) | 120;
        set_area[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_area);
        let _ = ui.service(&mut machine.bus, 0);

        // Eight lines, set from the guest: caret and top line start at 0.
        let text = b"L0\nL1\nL2\nL3\nL4\nL5\nL6\nL7";
        write_stage_text(&mut machine, stage_addr, text);
        let mut set_text = [0u32; REQUEST_WORDS];
        set_text[0] = request::CONTROL_SET_TEXT;
        set_text[1] = 1;
        set_text[2] = handle;
        set_text[3] = 6;
        set_text[4] = text.len() as u32;
        set_text[5] = stage_addr;
        write_request(&mut machine, request_addr, 2, &set_text);
        let _ = ui.service(&mut machine.bus, 0);

        let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
        assert_eq!((area.caret, area.top_line), (0, 0));
        let control = &ui.windows[0].controls[0];
        let sb = text_area_scrollbar(control, area).unwrap();
        assert_eq!((sb.visible, sb.max_top), (3, 5));
        assert_eq!(ui.snapshot()[0].controls[0].text_scroll, Some((8, 0)));

        // Frame at (49, 64), 120 x 50. The 12px scrollbar has an up button
        // at rows 1..12, a track at 13..36 and a down button at 37..48.
        let area_y = 64;
        let sb_x = 49 + 120 - 1 - 12 + 6;
        let click = |machine: &mut Machine, ui: &mut UiService, y: u32| {
            machine.bus.push_mouse_sample(sb_x, y, mouse_button::LEFT);
            machine.bus.push_mouse_sample(sb_x, y, 0);
            machine.bus.set_mouse(sb_x, y, 0);
            let _ = ui.service(&mut machine.bus, 0);
        };
        // Down button moves one line, up button moves back.
        click(&mut machine, &mut ui, area_y + 42);
        assert_eq!(
            find_text_area(&ui.text_areas, handle, 6).unwrap().top_line,
            1
        );
        click(&mut machine, &mut ui, area_y + 42);
        assert_eq!(
            find_text_area(&ui.text_areas, handle, 6).unwrap().top_line,
            2
        );
        click(&mut machine, &mut ui, area_y + 6);
        assert_eq!(
            find_text_area(&ui.text_areas, handle, 6).unwrap().top_line,
            1
        );
        click(&mut machine, &mut ui, area_y + 6);
        assert_eq!(
            find_text_area(&ui.text_areas, handle, 6).unwrap().top_line,
            0
        );
        // Track below the thumb pages down; track above pages back up.
        click(&mut machine, &mut ui, area_y + 32);
        assert_eq!(
            find_text_area(&ui.text_areas, handle, 6).unwrap().top_line,
            3
        );
        assert_eq!(ui.snapshot()[0].controls[0].text_scroll, Some((8, 3)));
        click(&mut machine, &mut ui, area_y + 14);
        assert_eq!(
            find_text_area(&ui.text_areas, handle, 6).unwrap().top_line,
            0
        );
        // Drag the thumb to the bottom of the track.
        machine
            .bus
            .push_mouse_sample(sb_x, area_y + 15, mouse_button::LEFT);
        machine
            .bus
            .push_mouse_sample(sb_x, area_y + 40, mouse_button::LEFT);
        machine.bus.push_mouse_sample(sb_x, area_y + 40, 0);
        machine.bus.set_mouse(sb_x, area_y + 40, 0);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            find_text_area(&ui.text_areas, handle, 6).unwrap().top_line,
            5
        );
        assert_eq!(ui.scroll_drag, 0);
        // A click on the text (not the bar) focuses the area and presses it;
        // the caret moves to the clicked column and the view follows it.
        machine
            .bus
            .push_mouse_sample(70, area_y + 20, mouse_button::LEFT);
        machine.bus.push_mouse_sample(70, area_y + 20, 0);
        machine.bus.set_mouse(70, area_y + 20, 0);
        let _ = ui.service(&mut machine.bus, 0);
        let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
        assert_eq!((area.caret, area.top_line), (20, 5));
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_PRESS),
            [handle, WINDOW_EVENT_PRESS, 6, 1, 0]
        );
        // The agent key action uses the same input path as real keys.
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Key {
                    window: handle,
                    event: key_event(0, key_code::UP, 0)
                }
            ),
            Ok(())
        );
        let _ = ui.service(&mut machine.bus, 0);
        let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
        assert_eq!((area.caret, area.top_line), (17, 5));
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
    fn service_apps_menu_launch_and_start_apps() {
        use sver_vm::Machine;
        use sver_vm::input::key_event;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let table_addr = 0x8001_6000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        machine.bus.write32(UI_APP_TABLE, table_addr).unwrap();
        let apps: [(&[u8], &[u8]); 2] = [(b"editor", b"Editor"), (b"files", b"File Manager")];
        write_app_table(&mut machine.bus, table_addr, &apps);
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        assert!(ui.service(&mut machine.bus, 0));
        assert_eq!(ui.apps.len(), 2);
        assert_eq!(ui.apps[1].name, b"File Manager");

        let click = |machine: &mut Machine, ui: &mut UiService, x: u32, y: u32| {
            machine.bus.push_mouse_sample(x, y, mouse_button::LEFT);
            machine.bus.push_mouse_sample(x, y, 0);
            machine.bus.set_mouse(x, y, 0);
            let _ = ui.service(&mut machine.bus, 0);
        };
        // The seVer button is at the left of the task bar (y 344..360).
        click(&mut machine, &mut ui, 10, 350);
        let menu = ui.menu.as_ref().unwrap();
        let labels: Vec<&[u8]> = menu
            .items
            .iter()
            .map(|item| item.label.as_slice())
            .collect();
        assert_eq!(labels, vec![&b"Other"[..], b"Settings", b"About", b"Quit"]);
        assert_eq!(menu.items[0].submenu.len(), 2);
        assert_eq!(menu.items[0].submenu[0].label, b"Editor");
        assert_eq!(menu.items[0].submenu[1].label, b"File Manager");
        // Settings is disabled when the volume has no settings app.
        assert!(menu.items[1].action.is_none());
        // Click Other to open its submenu, then click the second app.
        let (other_x, other_y) = (menu.x as u32 + 10, menu.y as u32 + 8);
        click(&mut machine, &mut ui, other_x, other_y);
        let sub = ui
            .menu
            .as_ref()
            .and_then(|menu| menu.submenu.as_ref())
            .expect("Other submenu");
        let item_x = sub.x as u32 + 10;
        let item_y = sub.y as u32 + 1 + MENU_ROW_H + 8;
        click(&mut machine, &mut ui, item_x, item_y);
        assert!(ui.menu.is_none());
        let slot = event_addr + event_slot_offset(0);
        assert_eq!(machine.bus.read_ram32(slot).unwrap(), 0);
        assert_eq!(
            machine.bus.read_ram32(slot + 4).unwrap(),
            system_event::APP_LAUNCH
        );
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), 1);

        // Escape closes an open menu.
        click(&mut machine, &mut ui, 10, 350);
        assert!(ui.menu.is_some());
        machine
            .bus
            .push_key_event(key_event(0, key_code::ESCAPE, 0));
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.menu.is_none());

        // Start apps match ids and display names without case.
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        ui.set_start_apps(vec!["editor".to_string(), "file manager".to_string()]);
        let _ = ui.service(&mut machine.bus, 0);
        let slot = event_addr + event_slot_offset(1);
        assert_eq!(machine.bus.read_ram32(slot).unwrap(), 0);
        assert_eq!(
            machine.bus.read_ram32(slot + 4).unwrap(),
            system_event::APP_LAUNCH
        );
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), 0);
        let slot = event_addr + event_slot_offset(2);
        assert_eq!(machine.bus.read_ram32(slot).unwrap(), 0);
        assert_eq!(
            machine.bus.read_ram32(slot + 4).unwrap(),
            system_event::APP_LAUNCH
        );
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), 1);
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

    #[test]
    fn service_sever_menu_categories_icons_about_and_quit() {
        use sver_vm::input::key_event;
        let (mut machine, _request_addr, event_addr, table_addr) = app_test_machine();
        machine.bus.set_host_files(Box::new(app_test_files()));
        let apps: [(&[u8], &[u8]); 4] = [
            (b"editor", b"Editor"),
            (b"balls", b"Balls"),
            (b"settings", b"Settings"),
            (b"weird", b"Weird"),
        ];
        write_app_table(&mut machine.bus, table_addr, &apps);
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        assert!(ui.service(&mut machine.bus, 0));
        assert_eq!(ui.apps.len(), 4);
        assert_eq!(ui.apps[0].category, 1);
        assert_eq!(ui.apps[1].category, 0);
        assert_eq!(ui.apps[2].category, 2);
        assert_eq!(ui.apps[3].category, 4);
        assert_eq!(ui.apps[0].icon.as_deref().map(|icon| icon.len()), Some(128));
        assert_eq!(ui.apps[0].icon.as_deref().map(|icon| icon[0]), Some(0x21));
        assert!(ui.apps[1].icon.is_none());
        assert!(ui.apps[3].icon.is_none());

        let click = |machine: &mut sver_vm::Machine, ui: &mut UiService, x: u32, y: u32| {
            machine.bus.push_mouse_sample(x, y, mouse_button::LEFT);
            machine.bus.push_mouse_sample(x, y, 0);
            machine.bus.set_mouse(x, y, 0);
            let _ = ui.service(&mut machine.bus, 0);
        };

        click(&mut machine, &mut ui, 10, 350);
        let menu = ui.menu.as_ref().unwrap();
        let labels: Vec<&[u8]> = menu
            .items
            .iter()
            .map(|item| item.label.as_slice())
            .collect();
        assert_eq!(
            labels,
            vec![
                &b"Games"[..],
                b"Tools",
                b"System",
                b"Other",
                b"Settings",
                b"About",
                b"Quit"
            ]
        );
        assert_eq!(menu.items[0].submenu[0].label, b"Balls");
        assert_eq!(menu.items[1].submenu[0].label, b"Editor");
        assert_eq!(menu.items[2].submenu[0].label, b"Settings");
        assert_eq!(menu.items[3].submenu[0].label, b"Weird");

        // Keyboard: Down selects Games, Right opens its submenu, Enter launches Balls.
        machine.bus.push_key_event(key_event(0, key_code::DOWN, 0));
        let _ = ui.service(&mut machine.bus, 0);
        machine.bus.push_key_event(key_event(0, key_code::RIGHT, 0));
        let _ = ui.service(&mut machine.bus, 0);
        let sub = ui
            .menu
            .as_ref()
            .and_then(|menu| menu.submenu.as_ref())
            .unwrap();
        assert_eq!(sub.hover, Some(0));
        machine.bus.push_key_event(key_event(0, key_code::ENTER, 0));
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.menu.is_none());
        let slot = event_addr + event_slot_offset(0);
        assert_eq!(
            machine.bus.read_ram32(slot + 4).unwrap(),
            system_event::APP_LAUNCH
        );
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), 1);
        assert_eq!(ui.recent, vec![b"balls".to_vec()]);

        // Mouse: click Tools to open the submenu, then click Editor.
        click(&mut machine, &mut ui, 10, 350);
        let menu = ui.menu.as_ref().unwrap();
        let tools_x = menu.x as u32 + 10;
        let tools_y = menu.y as u32 + 1 + MENU_ROW_H + 8;
        click(&mut machine, &mut ui, tools_x, tools_y);
        let sub = ui
            .menu
            .as_ref()
            .and_then(|menu| menu.submenu.as_ref())
            .expect("Tools submenu");
        let sub_x = sub.x as u32 + 10;
        let sub_y = sub.y as u32 + 8;
        click(&mut machine, &mut ui, sub_x, sub_y);
        assert!(ui.menu.is_none());
        let slot = event_addr + event_slot_offset(1);
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), 0);
        assert_eq!(ui.recent, vec![b"editor".to_vec(), b"balls".to_vec()]);

        // Settings launches the settings app (index 2).
        click(&mut machine, &mut ui, 10, 350);
        let menu = ui.menu.as_ref().unwrap();
        let settings_x = menu.x as u32 + 10;
        let settings_y = menu.y as u32 + 1 + 4 * MENU_ROW_H + 8;
        click(&mut machine, &mut ui, settings_x, settings_y);
        assert!(ui.menu.is_none());
        let slot = event_addr + event_slot_offset(2);
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), 2);

        // About opens a notice; a click closes it.
        click(&mut machine, &mut ui, 10, 350);
        let menu = ui.menu.as_ref().unwrap();
        let about_x = menu.x as u32 + 10;
        let about_y = menu.y as u32 + 1 + 5 * MENU_ROW_H + 8;
        click(&mut machine, &mut ui, about_x, about_y);
        assert!(ui.menu.is_none());
        assert!(matches!(
            ui.notice,
            Some(Notice {
                kind: NoticeKind::About,
                ..
            })
        ));
        click(&mut machine, &mut ui, 320, 180);
        assert!(ui.notice.is_none());

        // Quit: No starts focused; Left moves to Yes; with no windows exit is at once.
        click(&mut machine, &mut ui, 10, 350);
        let menu = ui.menu.as_ref().unwrap();
        let quit_x = menu.x as u32 + 10;
        let quit_y = menu.y as u32 + 1 + 6 * MENU_ROW_H + 8;
        click(&mut machine, &mut ui, quit_x, quit_y);
        assert!(matches!(
            ui.notice,
            Some(Notice {
                kind: NoticeKind::QuitConfirm,
                focus: 1
            })
        ));
        machine.bus.push_key_event(key_event(0, key_code::LEFT, 0));
        let _ = ui.service(&mut machine.bus, 0);
        assert!(matches!(
            ui.notice,
            Some(Notice {
                kind: NoticeKind::QuitConfirm,
                focus: 0
            })
        ));
        machine.bus.push_key_event(key_event(0, key_code::ENTER, 0));
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.notice.is_none());
        assert!(ui.take_exit_request());
    }

    #[test]
    fn service_launcher_filters_groups_recent_and_launches() {
        use sver_vm::input::key_event;
        let (mut machine, _request_addr, event_addr, table_addr) = app_test_machine();
        machine.bus.set_host_files(Box::new(app_test_files()));
        let apps: [(&[u8], &[u8]); 4] = [
            (b"editor", b"Editor"),
            (b"balls", b"Balls"),
            (b"settings", b"Settings"),
            (b"weird", b"Weird"),
        ];
        write_app_table(&mut machine.bus, table_addr, &apps);
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let _ = ui.service(&mut machine.bus, 0);
        let type_key = |machine: &mut sver_vm::Machine, ui: &mut UiService, character: char| {
            machine
                .bus
                .push_key_event(key_event(character as u32, 0, 0));
            let _ = ui.service(&mut machine.bus, 0);
        };

        ui.toggle_launcher();
        let rows = ui.launcher_rows();
        assert!(matches!(rows[0], LauncherRow::Header(b"Games")));
        assert!(matches!(rows[1], LauncherRow::App(1)));
        assert!(matches!(rows[2], LauncherRow::Header(b"Tools")));
        assert!(matches!(rows[3], LauncherRow::App(0)));
        assert!(matches!(rows[4], LauncherRow::Header(b"System")));
        assert!(matches!(rows[5], LauncherRow::App(2)));
        assert!(matches!(rows[6], LauncherRow::Header(b"Other")));
        assert!(matches!(rows[7], LauncherRow::App(3)));

        // Filter "ed" and launch Editor.
        type_key(&mut machine, &mut ui, 'e');
        type_key(&mut machine, &mut ui, 'd');
        let rows = ui.launcher_rows();
        assert_eq!(rows.len(), 1);
        assert!(matches!(rows[0], LauncherRow::App(0)));
        machine.bus.push_key_event(key_event(0, key_code::ENTER, 0));
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.launcher.is_none());
        let slot = event_addr + event_slot_offset(0);
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), 0);
        assert_eq!(ui.recent, vec![b"editor".to_vec()]);

        // Reopen: the query is empty and Recent comes first.
        ui.toggle_launcher();
        let rows = ui.launcher_rows();
        assert!(matches!(rows[0], LauncherRow::Header(b"Recent")));
        assert!(matches!(rows[1], LauncherRow::App(0)));
        assert!(matches!(rows[2], LauncherRow::Header(b"Games")));
        assert!(matches!(rows[3], LauncherRow::App(1)));
        // Down selects Balls; Enter launches it.
        machine.bus.push_key_event(key_event(0, key_code::DOWN, 0));
        let _ = ui.service(&mut machine.bus, 0);
        machine.bus.push_key_event(key_event(0, key_code::ENTER, 0));
        let _ = ui.service(&mut machine.bus, 0);
        let slot = event_addr + event_slot_offset(1);
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), 1);
        assert_eq!(ui.recent, vec![b"balls".to_vec(), b"editor".to_vec()]);

        // No match shows one empty row; Enter does nothing; Escape closes.
        ui.toggle_launcher();
        for character in "zzz".chars() {
            type_key(&mut machine, &mut ui, character);
        }
        let rows = ui.launcher_rows();
        assert_eq!(rows.len(), 1);
        assert!(matches!(rows[0], LauncherRow::Empty));
        machine.bus.push_key_event(key_event(0, key_code::ENTER, 0));
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.launcher.is_some());
        machine
            .bus
            .push_key_event(key_event(0, key_code::ESCAPE, 0));
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.launcher.is_none());

        // A click on an app row launches it.
        ui.toggle_launcher();
        let _ = ui.service(&mut machine.bus, 0);
        let rows = ui.launcher_rows();
        let (x, _y, _w, _h, _fx, _fy, _fw, row_y, row_w, _lh) = ui.launcher_geom(&rows);
        let mut cursor_y = row_y;
        let mut target = None;
        for row in &rows {
            let rh = UiService::launcher_row_height(row) as i32;
            if let LauncherRow::App(index) = row {
                target = Some((cursor_y + rh / 2, *index));
                break;
            }
            cursor_y += rh;
        }
        let (click_y, index) = target.unwrap();
        let click_x = x + LAUNCHER_PAD as i32 + row_w as i32 / 2;
        machine
            .bus
            .push_mouse_sample(click_x as u32, click_y as u32, mouse_button::LEFT);
        machine
            .bus
            .push_mouse_sample(click_x as u32, click_y as u32, 0);
        machine.bus.set_mouse(click_x as u32, click_y as u32, 0);
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.launcher.is_none());
        let slot = event_addr + event_slot_offset(2);
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), index as u32);

        // The launcher key toggles it closed again.
        ui.toggle_launcher();
        assert!(ui.launcher.is_some());
        ui.toggle_launcher();
        assert!(ui.launcher.is_none());
    }

    #[test]
    fn service_quit_sends_close_and_force_exits() {
        use sver_vm::input::key_event;
        let (mut machine, request_addr, event_addr, _table_addr) = app_test_machine();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let _ = ui.service(&mut machine.bus, 0);
        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = reply_value(&machine, request_addr);
        assert_ne!(handle, 0);

        let click = |machine: &mut sver_vm::Machine, ui: &mut UiService, x: u32, y: u32| {
            machine.bus.push_mouse_sample(x, y, mouse_button::LEFT);
            machine.bus.push_mouse_sample(x, y, 0);
            machine.bus.set_mouse(x, y, 0);
            let _ = ui.service(&mut machine.bus, 0);
        };
        // No apps: (no apps), Settings, About, Quit.
        click(&mut machine, &mut ui, 10, 350);
        let menu = ui.menu.as_ref().unwrap();
        assert_eq!(menu.items.last().unwrap().label, b"Quit");
        let quit_x = menu.x as u32 + 10;
        let quit_y = menu.y as u32 + 1 + 3 * MENU_ROW_H + 8;
        click(&mut machine, &mut ui, quit_x, quit_y);
        // Left moves to Yes; Enter sends WINDOW_EVENT_CLOSE to the window.
        machine.bus.push_key_event(key_event(0, key_code::LEFT, 0));
        machine.bus.push_key_event(key_event(0, key_code::ENTER, 0));
        let _ = ui.service(&mut machine.bus, 0);
        assert!(!ui.take_exit_request());
        let slot = event_addr + event_slot_offset(0);
        assert_eq!(machine.bus.read_ram32(slot).unwrap(), handle);
        assert_eq!(
            machine.bus.read_ram32(slot + 4).unwrap(),
            WINDOW_EVENT_CLOSE
        );
        // The app does not close: the host force-closes at the deadline.
        ui.quit_deadline = Some(Instant::now() - Duration::from_millis(1));
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.windows.iter().all(|window| !window.open));
        assert!(ui.take_exit_request());
    }

    #[test]
    fn service_quit_exits_when_windows_close() {
        let (mut machine, request_addr, event_addr, _table_addr) = app_test_machine();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let _ = ui.service(&mut machine.bus, 0);
        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = reply_value(&machine, request_addr);
        assert_ne!(handle, 0);
        ui.start_quit(&mut machine.bus, event_addr);
        assert!(!ui.take_exit_request());
        // The app closes its window with a WINDOW_CLOSE request.
        let mut close = [0u32; REQUEST_WORDS];
        close[0] = request::WINDOW_CLOSE;
        close[2] = handle;
        write_request(&mut machine, request_addr, 1, &close);
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.windows.iter().all(|window| !window.open));
        assert!(ui.take_exit_request());
    }

    #[test]
    fn service_menubar_sets_height_draws_and_sends_item() {
        use sver_vm::Machine;
        use sver_vm::input::key_event;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 4;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = u32::from_le_bytes(*b"Test");
        write_request(&mut machine, request_addr, 0, &create);
        assert!(ui.service(&mut machine.bus, 0));
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();
        assert_ne!(handle, 0);

        write_stage_text(&mut machine, stage_addr, b"Hi");
        let mut set_label = [0u32; REQUEST_WORDS];
        set_label[0] = request::CONTROL_SET;
        set_label[1] = 1;
        set_label[2] = handle;
        set_label[3] = (2 << 16) | control_kind::LABEL;
        set_label[4] = 1;
        set_label[5] = (4 << 16) | 8;
        set_label[6] = (16 << 16) | 80;
        set_label[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_label);
        assert!(!ui.service(&mut machine.bus, 0));

        let mut def = Vec::new();
        let add_menu = |def: &mut Vec<u8>, title: &[u8], items: &[(u32, &[u8])]| {
            def.extend_from_slice(&(title.len() as u32).to_le_bytes());
            def.extend_from_slice(title);
            def.extend_from_slice(&(items.len() as u32).to_le_bytes());
            for &(id, label) in items {
                def.extend_from_slice(&id.to_le_bytes());
                def.extend_from_slice(&(label.len() as u32).to_le_bytes());
                def.extend_from_slice(label);
            }
        };
        def.extend_from_slice(&2u32.to_le_bytes());
        add_menu(
            &mut def,
            b"File",
            &[(1u32, &b"Save"[..]), (2u32, &b"Close"[..])],
        );
        add_menu(&mut def, b"Edit", &[(3u32, &b"Copy"[..])]);
        write_stage_text(&mut machine, stage_addr, &def);
        let mut menubar = [0u32; REQUEST_WORDS];
        menubar[0] = request::MENUBAR_SET;
        menubar[1] = 1;
        menubar[2] = handle;
        menubar[3] = def.len() as u32;
        menubar[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 2, &menubar);
        assert!(!ui.service(&mut machine.bus, 0));
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );
        assert_eq!(ui.windows[0].h, 133);
        let snapshot = ui.snapshot();
        assert_eq!(snapshot[0].h, 133);
        assert_eq!(snapshot[0].controls[0].y, 76);

        let mut present = [0u32; REQUEST_WORDS];
        present[0] = request::WINDOW_PRESENT;
        present[1] = 1;
        present[2] = handle;
        write_request(&mut machine, request_addr, 3, &present);
        assert!(ui.service(&mut machine.bus, 0));
        ui.render_if_dirty(&mut machine.bus, 0);
        // The title bar ends at y=56; the menu bar fills y=56..72 at x=41.
        assert_eq!(machine.bus.display().gray_pixel(42, 60), Some(13));

        let click = |machine: &mut Machine, ui: &mut UiService, x: u32, y: u32| {
            machine.bus.push_mouse_sample(x, y, mouse_button::LEFT);
            machine.bus.push_mouse_sample(x, y, 0);
            machine.bus.set_mouse(x, y, 0);
            let _ = ui.service(&mut machine.bus, 0);
            ui.render_if_dirty(&mut machine.bus, 0);
        };
        click(&mut machine, &mut ui, 50, 62);
        let menu = ui.menu.as_ref().unwrap();
        assert_eq!(
            menu.source,
            MenuSource::Window {
                window: handle,
                menu: 0
            }
        );
        assert_eq!(menu.items[0].label, b"Save");
        assert_eq!(machine.bus.display().gray_pixel(42, 60), Some(15));

        // Click Save in the popup. It sends WINDOW_EVENT_MENU with id 1.
        let item_x = menu.x as u32 + 10;
        let item_y = menu.y as u32 + 1 + 8;
        click(&mut machine, &mut ui, item_x, item_y);
        assert!(ui.menu.is_none());
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_MENU);
        assert_eq!(&event[..5], &[handle, WINDOW_EVENT_MENU, 1, 0, 0]);

        // Moving to Edit while File is open switches the popup.
        click(&mut machine, &mut ui, 50, 62);
        assert_eq!(
            ui.menu.as_ref().unwrap().source,
            MenuSource::Window {
                window: handle,
                menu: 0
            }
        );
        machine.bus.set_mouse(90, 62, 0);
        let _ = ui.service(&mut machine.bus, 0);
        let menu = ui.menu.as_ref().unwrap();
        assert_eq!(
            menu.source,
            MenuSource::Window {
                window: handle,
                menu: 1
            }
        );
        assert_eq!(menu.items[0].label, b"Copy");
        let item_x = menu.x as u32 + 10;
        let item_y = menu.y as u32 + 1 + 8;
        click(&mut machine, &mut ui, item_x, item_y);
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_MENU);
        assert_eq!(&event[..5], &[handle, WINDOW_EVENT_MENU, 3, 0, 0]);

        // Escape closes the open menu.
        click(&mut machine, &mut ui, 50, 62);
        machine
            .bus
            .push_key_event(key_event(0, key_code::ESCAPE, 0));
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.menu.is_none());

        // Clearing the menu bar removes its height and closes its popup.
        click(&mut machine, &mut ui, 50, 62);
        assert!(ui.menu.is_some());
        let mut clear = [0u32; REQUEST_WORDS];
        clear[0] = request::MENUBAR_SET;
        clear[1] = 1;
        clear[2] = handle;
        clear[3] = 0;
        write_request(&mut machine, request_addr, 4, &clear);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );
        assert!(ui.menu.is_none());
        assert_eq!(ui.windows[0].h, 117);
        assert_eq!(ui.snapshot()[0].controls[0].y, 60);
    }

    #[test]
    fn control_set_text_mode_appends_and_keeps_caret_and_scroll() {
        use sver_vm::Machine;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8003_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (140u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();

        // Text area 6 at client (8, 8), 120 x 50: 3 rows.
        write_stage_text(&mut machine, stage_addr, b"Write");
        let mut set_area = [0u32; REQUEST_WORDS];
        set_area[0] = request::CONTROL_SET;
        set_area[1] = 1;
        set_area[2] = handle;
        set_area[3] = (5 << 16) | control_kind::TEXT_AREA;
        set_area[4] = 6;
        set_area[5] = (8 << 16) | 8;
        set_area[6] = (50 << 16) | 120;
        set_area[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_area);
        let _ = ui.service(&mut machine.bus, 0);

        // Text field 7 at client (8, 60), 120 x 18.
        write_stage_text(&mut machine, stage_addr, b"Name");
        let mut set_field = [0u32; REQUEST_WORDS];
        set_field[0] = request::CONTROL_SET;
        set_field[1] = 1;
        set_field[2] = handle;
        set_field[3] = (4 << 16) | control_kind::TEXT_FIELD;
        set_field[4] = 7;
        set_field[5] = (60 << 16) | 8;
        set_field[6] = (18 << 16) | 120;
        set_field[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 2, &set_field);
        let _ = ui.service(&mut machine.bus, 0);

        let mut set_text = [0u32; REQUEST_WORDS];
        set_text[0] = request::CONTROL_SET_TEXT;
        set_text[1] = 1;
        set_text[2] = handle;
        set_text[3] = 6;
        set_text[5] = stage_addr;

        // Replace with eight lines: caret and top line start at 0.
        let base = b"L0\nL1\nL2\nL3\nL4\nL5\nL6\nL7";
        write_stage_text(&mut machine, stage_addr, base);
        set_text[4] = base.len() as u32;
        set_text[6] = text_mode::REPLACE;
        write_request(&mut machine, request_addr, 3, &set_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
        assert_eq!((area.caret, area.top_line), (0, 0));

        // Append with KEEP_CARET and KEEP_SCROLL: the view and caret stay.
        {
            let area = ui
                .text_areas
                .iter_mut()
                .find(|area| area.window == handle && area.control == 6)
                .unwrap();
            area.top_line = 2;
            area.caret = 5;
        }
        write_stage_text(&mut machine, stage_addr, b"\nL8\nL9");
        set_text[4] = 6;
        set_text[6] = text_mode::APPEND | text_mode::KEEP_CARET | text_mode::KEEP_SCROLL;
        write_request(&mut machine, request_addr, 4, &set_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
        assert_eq!(
            &area.text[..],
            &b"L0\nL1\nL2\nL3\nL4\nL5\nL6\nL7\nL8\nL9"[..]
        );
        assert_eq!((area.caret, area.top_line), (5, 2));

        // Append without keep flags moves the caret to the end and follows it.
        write_stage_text(&mut machine, stage_addr, b"!");
        set_text[4] = 1;
        set_text[6] = text_mode::APPEND;
        write_request(&mut machine, request_addr, 5, &set_text);
        let _ = ui.service(&mut machine.bus, 0);
        let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
        assert_eq!(area.caret, area.text.len());
        assert_eq!(area.top_line, 7);
        assert_eq!(reply_value(&machine, request_addr), 1);

        // A bad mode or an append over the limit is rejected.
        set_text[6] = 0x80;
        write_request(&mut machine, request_addr, 6, &set_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 0);
        assert_eq!(
            find_text_area(&ui.text_areas, handle, 6)
                .unwrap()
                .text
                .len(),
            base.len() + 7
        );

        // Text field: replace, then append with the caret kept.
        set_text[3] = 7;
        write_stage_text(&mut machine, stage_addr, b"abc");
        set_text[4] = 3;
        set_text[6] = text_mode::REPLACE;
        write_request(&mut machine, request_addr, 7, &set_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        write_stage_text(&mut machine, stage_addr, b"de");
        set_text[4] = 2;
        set_text[6] = text_mode::APPEND;
        write_request(&mut machine, request_addr, 8, &set_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        {
            let field = &ui.windows[0].controls[1];
            assert_eq!(&field.value[..field.value_len], &b"abcde"[..]);
            assert_eq!(field.caret, 5);
        }
        write_stage_text(&mut machine, stage_addr, b"f");
        set_text[4] = 1;
        set_text[6] = text_mode::APPEND | text_mode::KEEP_CARET;
        write_request(&mut machine, request_addr, 9, &set_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        {
            let field = &ui.windows[0].controls[1];
            assert_eq!(&field.value[..field.value_len], &b"abcdef"[..]);
            assert_eq!(field.caret, 5);
        }
    }

    #[test]
    fn service_answers_host_info_queries() {
        use sver_vm::Machine;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        machine.bus.set_host_display(1920, 1000);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let length = info_query(
            &mut machine,
            &mut ui,
            request_addr,
            stage_addr,
            0,
            b"host.width",
            255,
        );
        assert_eq!(length, 4);
        assert_eq!(&stage_bytes(&machine, stage_addr, 4)[..], b"1920");
        let length = info_query(
            &mut machine,
            &mut ui,
            request_addr,
            stage_addr,
            1,
            b"host.height",
            255,
        );
        assert_eq!(length, 4);
        assert_eq!(&stage_bytes(&machine, stage_addr, 4)[..], b"1000");
        let length = info_query(
            &mut machine,
            &mut ui,
            request_addr,
            stage_addr,
            2,
            b"sver.version",
            255,
        );
        assert_eq!(length as usize, env!("CARGO_PKG_VERSION").len());
        assert_eq!(
            &stage_bytes(&machine, stage_addr, length as usize)[..],
            env!("CARGO_PKG_VERSION").as_bytes()
        );
        // Unknown names give NO INFO, and a short buffer is refused.
        let length = info_query(
            &mut machine,
            &mut ui,
            request_addr,
            stage_addr,
            3,
            b"nope",
            255,
        );
        assert_eq!(length, 7);
        assert_eq!(&stage_bytes(&machine, stage_addr, 7)[..], b"NO INFO");
        let length = info_query(
            &mut machine,
            &mut ui,
            request_addr,
            stage_addr,
            4,
            b"host.width",
            2,
        );
        assert_eq!(length, ERR_TOO_SMALL);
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

    #[test]
    fn clipboard_requests_read_and_write_the_host_clipboard() {
        use std::cell::RefCell;
        use std::rc::Rc;
        use sver_vm::Machine;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let clip = Rc::new(RefCell::new(String::new()));
        ui.set_clipboard(Box::new(FakeClipboard(clip.clone())));

        write_stage_text(&mut machine, stage_addr, b"hello");
        let mut set = [0u32; REQUEST_WORDS];
        set[0] = request::CLIP_SET;
        set[3] = 5;
        set[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 0, &set);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        assert_eq!(*clip.borrow(), "hello");

        let mut get = [0u32; REQUEST_WORDS];
        get[0] = request::CLIP_GET;
        get[3] = 8;
        get[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &get);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 5);
        assert_eq!(&stage_bytes(&machine, stage_addr, 5)[..], b"hello");

        // A short buffer is refused and the stage keeps its old bytes.
        write_stage_text(&mut machine, stage_addr, b"xxxx");
        get[3] = 3;
        write_request(&mut machine, request_addr, 2, &get);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), ERR_TOO_SMALL);
        assert_eq!(&stage_bytes(&machine, stage_addr, 4)[..], b"xxxx");

        // Text with a NUL byte is not sent to the host clipboard.
        write_stage_text(&mut machine, stage_addr, b"a\0b");
        set[3] = 3;
        write_request(&mut machine, request_addr, 3, &set);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 0);
        assert_eq!(*clip.borrow(), "hello");

        // An empty clipboard gives zero bytes.
        *clip.borrow_mut() = String::new();
        get[3] = 8;
        write_request(&mut machine, request_addr, 4, &get);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 0);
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

    #[test]
    fn clipboard_request_prompts_then_runs_after_allow() {
        use std::cell::RefCell;
        use std::rc::Rc;
        let (mut machine, request_addr, event_addr, stage_addr, _table_addr) =
            demo_capability_machine(b"name=Demo\nentry=demo.elf\nperm=clipboard\n");
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let clip = Rc::new(RefCell::new(String::new()));
        ui.set_clipboard(Box::new(FakeClipboard(clip.clone())));
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(ui.apps.len(), 1);
        assert_eq!(ui.apps[0].perm, perm::CLIPBOARD);

        write_stage_text(&mut machine, stage_addr, b"hello");
        let mut set = [0u32; REQUEST_WORDS];
        set[0] = request::CLIP_SET;
        set[3] = 5;
        set[REQUEST_APP_WORD] = 0;
        set[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 0, &set);
        let _ = ui.service(&mut machine.bus, 0);
        // The call waits and the Allow/Deny prompt is open.
        assert!(ui.has_perm_prompt());
        assert_eq!(ui.notice.unwrap().kind, NoticeKind::Permission);
        assert_eq!(ui.notice.unwrap().focus, 1);
        assert_eq!(reply_value(&machine, request_addr), 0);
        assert_eq!(*clip.borrow(), "");

        click_notice_button(&mut machine, &mut ui, event_addr, 0);
        assert!(!ui.has_perm_prompt());
        assert!(ui.take_perm_answer() == Some(true));
        assert!(ui.permissions().borrow().allows(b"demo", perm::CLIPBOARD));
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        assert_eq!(*clip.borrow(), "hello");

        // A later call uses the stored answer without a prompt.
        write_stage_text(&mut machine, stage_addr, b"world");
        write_request(&mut machine, request_addr, 1, &set);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        assert_eq!(*clip.borrow(), "world");
        assert!(!ui.has_perm_prompt());
    }

    #[test]
    fn clipboard_request_prompt_deny_is_stored_and_returns_denied() {
        use std::cell::RefCell;
        use std::rc::Rc;
        let (mut machine, request_addr, event_addr, stage_addr, _table_addr) =
            demo_capability_machine(b"name=Demo\nentry=demo.elf\nperm=clipboard\n");
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let clip = Rc::new(RefCell::new(String::new()));
        ui.set_clipboard(Box::new(FakeClipboard(clip.clone())));
        let _ = ui.service(&mut machine.bus, 0);

        write_stage_text(&mut machine, stage_addr, b"hello");
        let mut set = [0u32; REQUEST_WORDS];
        set[0] = request::CLIP_SET;
        set[3] = 5;
        set[REQUEST_APP_WORD] = 0;
        set[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 0, &set);
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.has_perm_prompt());

        click_notice_button(&mut machine, &mut ui, event_addr, 1);
        assert_eq!(ui.take_perm_answer(), Some(false));
        assert!(ui.permissions().borrow().has_answer(b"demo"));
        assert!(!ui.permissions().borrow().allows(b"demo", perm::CLIPBOARD));
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), ERR_DENIED);
        assert_eq!(*clip.borrow(), "");

        // The stored Deny answers later calls without a prompt.
        write_request(&mut machine, request_addr, 1, &set);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), ERR_DENIED);
        assert!(!ui.has_perm_prompt());
    }

    #[test]
    fn clipboard_call_without_perm_is_denied_without_prompt() {
        use std::cell::RefCell;
        use std::rc::Rc;
        let (mut machine, request_addr, _event_addr, stage_addr, _table_addr) =
            demo_capability_machine(b"name=Demo\nentry=demo.elf\nperm=files\n");
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let clip = Rc::new(RefCell::new(String::new()));
        ui.set_clipboard(Box::new(FakeClipboard(clip.clone())));
        let _ = ui.service(&mut machine.bus, 0);

        write_stage_text(&mut machine, stage_addr, b"hello");
        let mut set = [0u32; REQUEST_WORDS];
        set[0] = request::CLIP_SET;
        set[3] = 5;
        set[REQUEST_APP_WORD] = 0;
        set[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 0, &set);
        let _ = ui.service(&mut machine.bus, 0);
        assert!(!ui.has_perm_prompt());
        assert_eq!(reply_value(&machine, request_addr), ERR_DENIED);
        assert_eq!(*clip.borrow(), "");

        // Kernel calls (NO_APP) pass.
        set[REQUEST_APP_WORD] = NO_APP;
        write_request(&mut machine, request_addr, 1, &set);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        assert_eq!(*clip.borrow(), "hello");

        // No requested bits means no prompt even for a new app.
        ui.permissions().borrow_mut().set_answer(b"demo", 0);
        write_stage_text(&mut machine, stage_addr, b"world");
        set[REQUEST_APP_WORD] = 0;
        write_request(&mut machine, request_addr, 2, &set);
        let _ = ui.service(&mut machine.bus, 0);
        assert!(!ui.has_perm_prompt());
        assert_eq!(reply_value(&machine, request_addr), ERR_DENIED);
        assert_eq!(*clip.borrow(), "hello");
    }

    #[test]
    fn text_field_clipboard_shortcut_prompts_and_replays_after_allow() {
        use std::cell::RefCell;
        use std::rc::Rc;
        use sver_vm::input::{key_event, key_flag, mouse_button};
        let (mut machine, request_addr, event_addr, stage_addr, _table_addr) =
            demo_capability_machine(b"name=Demo\nentry=demo.elf\nperm=clipboard\n");
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let clip = Rc::new(RefCell::new(String::new()));
        ui.set_clipboard(Box::new(FakeClipboard(clip.clone())));

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = reply_value(&machine, request_addr);

        write_stage_text(&mut machine, stage_addr, b"Name");
        let mut set_field = [0u32; REQUEST_WORDS];
        set_field[0] = request::CONTROL_SET;
        set_field[1] = 1;
        set_field[2] = handle;
        set_field[3] = (4 << 16) | control_kind::TEXT_FIELD;
        set_field[4] = 3;
        set_field[5] = (8 << 16) | 8;
        set_field[6] = (18 << 16) | 120;
        set_field[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_field);
        let _ = ui.service(&mut machine.bus, 0);

        write_stage_text(&mut machine, stage_addr, b"hello");
        let mut set_text = [0u32; REQUEST_WORDS];
        set_text[0] = request::CONTROL_SET_TEXT;
        set_text[1] = 1;
        set_text[2] = handle;
        set_text[3] = 3;
        set_text[4] = 5;
        set_text[5] = stage_addr;
        write_request(&mut machine, request_addr, 2, &set_text);
        let _ = ui.service(&mut machine.bus, 0);

        let click_x = (ui.windows[0].client_left(&ui.theme) + 8 + 10) as u32;
        let click_y = (ui.windows[0].client_top(&ui.theme) + 8 + 9) as u32;
        machine
            .bus
            .push_mouse_sample(click_x, click_y, mouse_button::LEFT);
        machine.bus.push_mouse_sample(click_x, click_y, 0);
        machine.bus.set_mouse(click_x, click_y, 0);
        let _ = ui.service(&mut machine.bus, 0);
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'a' as u32, 0, key_flag::CTRL),
        );

        // The first copy from a new app opens the prompt and copies nothing.
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'c' as u32, 0, key_flag::CTRL),
        );
        assert!(ui.has_perm_prompt());
        assert_eq!(*clip.borrow(), "");

        // Allow stores the answer and replays the key event.
        click_notice_button(&mut machine, &mut ui, event_addr, 0);
        let _ = ui.service(&mut machine.bus, 0);
        assert!(!ui.has_perm_prompt());
        assert_eq!(*clip.borrow(), "hello");
    }

    #[test]
    fn file_dialog_hides_host_and_host_apps_without_capabilities() {
        let (mut machine, request_addr, _event_addr, _stage_addr, _table_addr) =
            demo_capability_machine(b"name=Demo\nentry=demo.elf\nperm=share,install\n");
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = reply_value(&machine, request_addr);
        ui.file_dialogs.push(FileDialog {
            window: handle,
            kind: FILE_DIALOG_OPEN,
            title: [0; DIALOG_TITLE_MAX],
            title_len: 0,
            dir: String::new(),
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
        let names = |ui: &UiService| -> Vec<String> {
            ui.file_dialogs[0]
                .entries
                .iter()
                .map(|entry| entry.name.clone())
                .collect()
        };
        ui.file_dialog_load(&mut machine.bus, 0);
        assert!(names(&ui).contains(&"apps".to_string()));
        assert!(!names(&ui).contains(&"host".to_string()));

        ui.permissions()
            .borrow_mut()
            .set_answer(b"demo", perm::SHARE);
        ui.file_dialog_load(&mut machine.bus, 0);
        assert!(names(&ui).contains(&"host".to_string()));

        ui.file_dialogs[0].dir = "host".to_string();
        ui.file_dialog_load(&mut machine.bus, 0);
        assert!(!names(&ui).contains(&"apps".to_string()));
        ui.permissions()
            .borrow_mut()
            .set_answer(b"demo", perm::SHARE | perm::INSTALL);
        ui.file_dialog_load(&mut machine.bus, 0);
        assert!(names(&ui).contains(&"apps".to_string()));
    }

    #[test]
    fn text_field_selection_cut_copy_and_paste_use_clipboard() {
        use std::cell::RefCell;
        use std::rc::Rc;
        use sver_vm::Machine;
        use sver_vm::input::{key_code, key_event, key_flag};
        use sver_vm::syscall::WINDOW_EVENT_CHANGE;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let clip = Rc::new(RefCell::new(String::new()));
        ui.set_clipboard(Box::new(FakeClipboard(clip.clone())));

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = reply_value(&machine, request_addr);

        write_stage_text(&mut machine, stage_addr, b"Name");
        let mut set_field = [0u32; REQUEST_WORDS];
        set_field[0] = request::CONTROL_SET;
        set_field[1] = 1;
        set_field[2] = handle;
        set_field[3] = (4 << 16) | control_kind::TEXT_FIELD;
        set_field[4] = 3;
        set_field[5] = (8 << 16) | 8;
        set_field[6] = (18 << 16) | 120;
        set_field[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_field);
        let _ = ui.service(&mut machine.bus, 0);

        write_stage_text(&mut machine, stage_addr, b"hello");
        let mut set_text = [0u32; REQUEST_WORDS];
        set_text[0] = request::CONTROL_SET_TEXT;
        set_text[1] = 1;
        set_text[2] = handle;
        set_text[3] = 3;
        set_text[4] = 5;
        set_text[5] = stage_addr;
        write_request(&mut machine, request_addr, 2, &set_text);
        let _ = ui.service(&mut machine.bus, 0);

        // Focus the field with a click.
        let click_x = (ui.windows[0].client_left(&ui.theme) + 8 + 10) as u32;
        let click_y = (ui.windows[0].client_top(&ui.theme) + 8 + 9) as u32;
        machine
            .bus
            .push_mouse_sample(click_x, click_y, mouse_button::LEFT);
        machine.bus.push_mouse_sample(click_x, click_y, 0);
        machine.bus.set_mouse(click_x, click_y, 0);
        let _ = ui.service(&mut machine.bus, 0);

        // Ctrl+A selects all, Ctrl+C copies the selection to the host.
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'a' as u32, 0, key_flag::CTRL),
        );
        {
            let field = &ui.windows[0].controls[0];
            assert_eq!((field.anchor, field.caret), (0, 5));
        }
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'c' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(*clip.borrow(), "hello");

        // Right collapses the selection to its end; Ctrl+V pastes there.
        push_key(&mut machine, &mut ui, key_event(0, key_code::RIGHT, 0));
        {
            let field = &ui.windows[0].controls[0];
            assert_eq!((field.anchor, field.caret), (5, 5));
        }
        *clip.borrow_mut() = " world".to_string();
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'v' as u32, 0, key_flag::CTRL),
        );
        {
            let field = &ui.windows[0].controls[0];
            assert_eq!(&field.value[..field.value_len], b"hello world");
        }
        let event = last_event(&machine, event_addr);
        assert_eq!(event[1], WINDOW_EVENT_CHANGE);
        assert_eq!(event[3], 11);

        // Ctrl+X copies the selection and removes it.
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'a' as u32, 0, key_flag::CTRL),
        );
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'x' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(*clip.borrow(), "hello world");
        assert_eq!(ui.windows[0].controls[0].value_len, 0);

        // Multi-line clipboard text goes in as spaces.
        *clip.borrow_mut() = "one\r\ntwo".to_string();
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'v' as u32, 0, key_flag::CTRL),
        );
        {
            let field = &ui.windows[0].controls[0];
            assert_eq!(&field.value[..field.value_len], b"one two");
        }

        // A mouse drag from column 1 to column 4 selects "ne ".
        let wx = ui.windows[0].client_left(&ui.theme);
        let wy = ui.windows[0].client_top(&ui.theme);
        let press_x = (wx + 8 + 4 + 8 + 4) as u32;
        let drag_x = (wx + 8 + 4 + 32 + 4) as u32;
        let y = (wy + 8 + 9) as u32;
        machine
            .bus
            .push_mouse_sample(press_x, y, mouse_button::LEFT);
        machine.bus.push_mouse_sample(drag_x, y, mouse_button::LEFT);
        machine.bus.push_mouse_sample(drag_x, y, 0);
        machine.bus.set_mouse(drag_x, y, 0);
        let _ = ui.service(&mut machine.bus, 0);
        {
            let field = &ui.windows[0].controls[0];
            assert_eq!((field.anchor, field.caret), (1, 4));
        }
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'c' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(*clip.borrow(), "ne ");
    }

    #[test]
    fn text_area_selection_cut_copy_and_paste_use_clipboard() {
        use std::cell::RefCell;
        use std::rc::Rc;
        use sver_vm::Machine;
        use sver_vm::input::{key_code, key_event, key_flag};
        use sver_vm::syscall::WINDOW_EVENT_CHANGE;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let clip = Rc::new(RefCell::new(String::new()));
        ui.set_clipboard(Box::new(FakeClipboard(clip.clone())));

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (120u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = reply_value(&machine, request_addr);

        write_stage_text(&mut machine, stage_addr, b"Write");
        let mut set_area = [0u32; REQUEST_WORDS];
        set_area[0] = request::CONTROL_SET;
        set_area[1] = 1;
        set_area[2] = handle;
        set_area[3] = (5 << 16) | control_kind::TEXT_AREA;
        set_area[4] = 6;
        set_area[5] = (8 << 16) | 8;
        set_area[6] = (50 << 16) | 120;
        set_area[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_area);
        let _ = ui.service(&mut machine.bus, 0);

        let text = b"one\ntwo\nthree";
        write_stage_text(&mut machine, stage_addr, text);
        let mut set_text = [0u32; REQUEST_WORDS];
        set_text[0] = request::CONTROL_SET_TEXT;
        set_text[1] = 1;
        set_text[2] = handle;
        set_text[3] = 6;
        set_text[4] = text.len() as u32;
        set_text[5] = stage_addr;
        write_request(&mut machine, request_addr, 2, &set_text);
        let _ = ui.service(&mut machine.bus, 0);

        // Focus the text area with a click.
        let click_x = (ui.windows[0].client_left(&ui.theme) + 8 + 10) as u32;
        let click_y = (ui.windows[0].client_top(&ui.theme) + 8 + 9) as u32;
        machine
            .bus
            .push_mouse_sample(click_x, click_y, mouse_button::LEFT);
        machine.bus.push_mouse_sample(click_x, click_y, 0);
        machine.bus.set_mouse(click_x, click_y, 0);
        let _ = ui.service(&mut machine.bus, 0);

        push_key(
            &mut machine,
            &mut ui,
            key_event(b'a' as u32, 0, key_flag::CTRL),
        );
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'c' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(*clip.borrow(), "one\ntwo\nthree");

        // Pasting replaces the selection; CRLF becomes LF.
        *clip.borrow_mut() = "X\r\nY".to_string();
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'v' as u32, 0, key_flag::CTRL),
        );
        {
            let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
            assert_eq!(&area.text[..], b"X\nY");
            assert_eq!((area.anchor, area.caret), (3, 3));
        }
        let event = last_event(&machine, event_addr);
        assert_eq!(event[1], WINDOW_EVENT_CHANGE);
        assert_eq!(event[3], 3);

        // Shift+Home selects "Y"; Ctrl+X copies it and deletes it.
        push_key(
            &mut machine,
            &mut ui,
            key_event(0, key_code::HOME, key_flag::SHIFT),
        );
        {
            let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
            assert_eq!((area.anchor, area.caret), (3, 2));
        }
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'x' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(*clip.borrow(), "Y");
        {
            let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
            assert_eq!(&area.text[..], b"X\n");
            assert_eq!((area.anchor, area.caret), (2, 2));
        }
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'v' as u32, 0, key_flag::CTRL),
        );
        {
            let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
            assert_eq!(&area.text[..], b"X\nY");
        }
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

    #[test]
    fn frame_pace_holds_an_early_present_to_the_deadline() {
        let start = Instant::now();
        let interval = Duration::from_millis(10);
        let mut pace = FramePace::with_start(interval, start);
        assert_eq!(pace.wait(start), None);
        assert!(!pace.due_now(start));
        pace.request();
        // The first deadline is 10 ms after the clock starts.
        assert_eq!(pace.wait(start), Some(interval));
        assert!(!pace.due_now(start + Duration::from_millis(4)));
        assert!(pace.due_now(start + interval));
        assert!(!pace.due_now(start + interval));
        // The next show waits for the next slot on the same grid.
        pace.request();
        assert_eq!(
            pace.wait(start + Duration::from_millis(12)),
            Some(Duration::from_millis(8))
        );
        assert!(pace.due_now(start + Duration::from_millis(20)));
    }

    #[test]
    fn frame_pace_late_show_moves_to_the_next_grid_slot() {
        let start = Instant::now();
        let mut pace = FramePace::with_start(Duration::from_millis(10), start);
        pace.request();
        // 45 ms is between slots 40 and 50; show now and keep the 10 ms grid.
        assert!(pace.due_now(start + Duration::from_millis(45)));
        pace.request();
        assert_eq!(
            pace.wait(start + Duration::from_millis(46)),
            Some(Duration::from_millis(4))
        );
        assert!(!pace.due_now(start + Duration::from_millis(49)));
        assert!(pace.due_now(start + Duration::from_millis(50)));
    }

    #[test]
    fn frame_ms_targets_the_next_window_and_skips_an_open_one() {
        let start = Instant::now();
        let pace = FramePace::with_start(Duration::from_millis(10), start);
        // With a 6 ms margin, the window for deadline 10 opens at 4 ms.
        assert_eq!(pace.ms_to_window(start), 4);
        assert_eq!(pace.ms_to_window(start + Duration::from_millis(1)), 3);
        assert_eq!(pace.ms_to_window(start + Duration::from_millis(3)), 1);
        // A fractional wait rounds up, so the caller wakes in the window.
        assert_eq!(pace.ms_to_window(start + Duration::from_micros(500)), 4);
        // A window that is open now is skipped; the next opens at 14 ms.
        assert_eq!(pace.ms_to_window(start + Duration::from_millis(4)), 10);
        assert_eq!(pace.ms_to_window(start + Duration::from_millis(5)), 9);
        assert_eq!(pace.ms_to_window(start + Duration::from_millis(10)), 4);
        // After a long idle, use the first window still ahead.
        assert_eq!(pace.ms_to_window(start + Duration::from_millis(105)), 9);
    }

    #[test]
    fn host_window_drag_requests_a_frame_for_the_next_deadline() {
        let (mut machine, request_addr, _event_addr, mut ui) = test_machine();
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 200, 100, 0);
        assert_ne!(handle, 0);
        // The create pass asks for the first frame. Show it, then restart the
        // display clock so only the drag can request a frame.
        let far = Instant::now() + Duration::from_secs(1);
        assert!(ui.frame_due(far));
        ui.set_frame_interval(Duration::from_millis(10));

        // Dragging the title bar moves the window and marks the screen dirty.
        machine
            .bus
            .set_mouse(100, 48, sver_vm::input::mouse_button::LEFT);
        machine
            .bus
            .push_mouse_sample(100, 48, sver_vm::input::mouse_button::LEFT);
        let _ = ui.service(&mut machine.bus, 0);
        machine
            .bus
            .set_mouse(120, 48, sver_vm::input::mouse_button::LEFT);
        machine
            .bus
            .push_mouse_sample(120, 48, sver_vm::input::mouse_button::LEFT);
        assert!(ui.service(&mut machine.bus, 0));
        assert_eq!((ui.windows[0].x, ui.windows[0].y), (60, 40));

        // The frame waits for the next deadline and does not show early.
        let now = Instant::now();
        let wait = ui.frame_wait(now).expect("host input requested a frame");
        assert!(wait <= Duration::from_millis(10));
        assert!(!ui.frame_due(now));
        assert!(ui.frame_due(now + Duration::from_millis(11)));
    }

    #[test]
    fn frame_ms_request_returns_a_time_up_to_one_frame() {
        use sver_vm::Machine;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        ui.set_frame_interval(Duration::from_millis(50));
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::FRAME_MS;
        write_request(&mut machine, request_addr, 0, &words);
        let _ = ui.service(&mut machine.bus, 0);
        let value = reply_value(&machine, request_addr);
        assert!((1..=48).contains(&value), "frame_ms gave {value}");
    }

    #[test]
    fn layout_kit_stacks_children_and_tab_follows_creation_order() {
        use sver_vm::Machine;
        use sver_vm::input::{key_code, key_event, key_flag};
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (200u32 << 16) | 300;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = reply_value(&machine, request_addr);
        let mut req_index = 1u32;

        #[allow(clippy::too_many_arguments)]
        let set = |machine: &mut Machine,
                   ui: &mut UiService,
                   req_index: &mut u32,
                   kind: u32,
                   id: u32,
                   x: u16,
                   y: u16,
                   w: u16,
                   h: u16,
                   parent: u32,
                   padding: u32,
                   spacing: u32,
                   anchors: u32|
         -> u32 {
            write_stage_text(machine, stage_addr, b"");
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::CONTROL_SET;
            words[1] = 1;
            words[2] = handle;
            words[3] = kind;
            words[4] = id;
            words[5] = ((y as u32) << 16) | x as u32;
            words[6] = ((h as u32) << 16) | w as u32;
            words[REQUEST_HEADER_WORDS] = stage_addr;
            words[CONTROL_SET_PARENT_WORD] = parent;
            words[CONTROL_SET_PADDING_WORD] = padding;
            words[CONTROL_SET_SPACING_WORD] = spacing;
            words[CONTROL_SET_ANCHORS_WORD] = anchors;
            write_request(machine, request_addr, *req_index, &words);
            *req_index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            reply_value(machine, request_addr)
        };
        let rect = |ui: &UiService, id: u32| {
            let slot = find_control(&ui.windows[0], id).expect("control missing");
            let c = &ui.windows[0].controls[slot];
            (c.x, c.y, c.w, c.h)
        };

        // Row container at (10, 20), 200x40, padding 4, spacing 6.
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::ROW,
                1,
                10,
                20,
                200,
                40,
                0,
                4,
                6,
                0
            ),
            1
        );
        // Children stack left to right in creation order.
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                2,
                99,
                99,
                30,
                16,
                1,
                0,
                0,
                0
            ),
            1
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::LABEL,
                3,
                99,
                99,
                20,
                16,
                1,
                0,
                0,
                0
            ),
            1
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                4,
                99,
                99,
                40,
                16,
                1,
                0,
                0,
                0
            ),
            1
        );
        assert_eq!(rect(&ui, 2), (14, 24, 30, 16));
        assert_eq!(rect(&ui, 3), (50, 24, 20, 16));
        assert_eq!(rect(&ui, 4), (76, 24, 40, 16));
        // Overflow is allowed: a wide child still succeeds and extends past
        // the row edge.
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                5,
                0,
                0,
                180,
                16,
                1,
                0,
                0,
                0
            ),
            1
        );
        assert_eq!(rect(&ui, 5), (122, 24, 180, 16));

        // A column nested in the row places its own children.
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::COLUMN,
                6,
                0,
                0,
                40,
                80,
                1,
                2,
                3,
                0
            ),
            1
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                7,
                0,
                0,
                20,
                14,
                6,
                0,
                0,
                0
            ),
            1
        );
        let (col_x, col_y, _, _) = rect(&ui, 6);
        assert_eq!(rect(&ui, 7), (col_x + 2, col_y + 2, 20, 14));

        // Layout values and parent rules are checked.
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                8,
                0,
                0,
                20,
                14,
                99,
                0,
                0,
                0
            ),
            0
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                8,
                0,
                0,
                20,
                14,
                3,
                0,
                0,
                0
            ),
            0
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::ROW,
                1,
                10,
                20,
                200,
                40,
                1,
                4,
                6,
                0
            ),
            0
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::ROW,
                1,
                10,
                20,
                200,
                40,
                6,
                4,
                6,
                0
            ),
            0
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                8,
                0,
                0,
                20,
                14,
                1,
                0,
                0,
                16
            ),
            0
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                8,
                0,
                0,
                20,
                14,
                1,
                70000,
                0,
                0
            ),
            0
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                1,
                0,
                0,
                20,
                14,
                0,
                0,
                0,
                0
            ),
            0
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::ROW,
                1,
                10,
                20,
                200,
                40,
                0,
                4,
                6,
                anchor::LEFT
            ),
            1
        );
        assert_eq!(rect(&ui, 2), (14, 24, 30, 16));

        // Removing a container removes its children too.
        let remove =
            |machine: &mut Machine, ui: &mut UiService, req_index: &mut u32, id: u32| -> u32 {
                let mut words = [0u32; REQUEST_WORDS];
                words[0] = request::CONTROL_REMOVE;
                words[1] = 1;
                words[2] = handle;
                words[3] = id;
                write_request(machine, request_addr, *req_index, &words);
                *req_index += 1;
                let _ = ui.service(&mut machine.bus, 0);
                reply_value(machine, request_addr)
            };
        assert_eq!(remove(&mut machine, &mut ui, &mut req_index, 1), 1);
        for id in 1..=7u32 {
            assert!(find_control(&ui.windows[0], id).is_none());
        }
        assert_eq!(remove(&mut machine, &mut ui, &mut req_index, 1), 0);

        // Tab order follows creation order and skips labels and containers.
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::LABEL,
                20,
                8,
                8,
                80,
                16,
                0,
                0,
                0,
                0
            ),
            1
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::ROW,
                21,
                8,
                28,
                200,
                40,
                0,
                0,
                0,
                0
            ),
            1
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                22,
                0,
                0,
                40,
                16,
                21,
                0,
                0,
                0
            ),
            1
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::TEXT_FIELD,
                23,
                0,
                0,
                80,
                18,
                21,
                0,
                0,
                0
            ),
            1
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                24,
                0,
                0,
                40,
                16,
                21,
                0,
                0,
                0
            ),
            1
        );
        let focused = |ui: &UiService| ui.windows[0].focus_control;
        assert_eq!(focused(&ui), 0);
        push_key(&mut machine, &mut ui, key_event(0, key_code::TAB, 0));
        assert_eq!(focused(&ui), 22);
        push_key(&mut machine, &mut ui, key_event(0, key_code::TAB, 0));
        assert_eq!(focused(&ui), 23);
        push_key(&mut machine, &mut ui, key_event(0, key_code::TAB, 0));
        assert_eq!(focused(&ui), 24);
        push_key(&mut machine, &mut ui, key_event(0, key_code::TAB, 0));
        assert_eq!(focused(&ui), 22);
        push_key(
            &mut machine,
            &mut ui,
            key_event(0, key_code::TAB, key_flag::SHIFT),
        );
        assert_eq!(focused(&ui), 24);
        // Arrow keys stay in the focused control.
        push_key(&mut machine, &mut ui, key_event(0, key_code::RIGHT, 0));
        assert_eq!(focused(&ui), 24);
    }

    #[test]
    fn read_only_and_no_focus_control_flags() {
        use sver_vm::input::{key_code, key_event, mouse_button};
        let (mut machine, request_addr, event_addr, mut ui) = test_machine();
        let stage_addr = 0x8001_4000u32;
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 220, 160, 0);
        assert_ne!(handle, 0);
        let mut req_index = 1u32;
        let set_control = |machine: &mut sver_vm::Machine,
                           ui: &mut UiService,
                           req_index: &mut u32,
                           kind: u32,
                           id: u32,
                           x: u16,
                           y: u16,
                           w: u16,
                           h: u16,
                           label: &[u8]|
         -> u32 {
            write_stage_text(machine, stage_addr, label);
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::CONTROL_SET;
            words[1] = 1;
            words[2] = handle;
            words[3] = ((label.len() as u32) << 16) | kind;
            words[4] = id;
            words[5] = ((y as u32) << 16) | x as u32;
            words[6] = ((h as u32) << 16) | w as u32;
            words[REQUEST_HEADER_WORDS] = stage_addr;
            write_request(machine, request_addr, *req_index, &words);
            *req_index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            reply_value(machine, request_addr)
        };
        let set_text = |machine: &mut sver_vm::Machine,
                        ui: &mut UiService,
                        req_index: &mut u32,
                        id: u32,
                        text: &[u8]|
         -> u32 {
            write_stage_text(machine, stage_addr, text);
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::CONTROL_SET_TEXT;
            words[1] = 1;
            words[2] = handle;
            words[3] = id;
            words[4] = text.len() as u32;
            words[5] = stage_addr;
            write_request(machine, request_addr, *req_index, &words);
            *req_index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            reply_value(machine, request_addr)
        };
        // A read-only text area that Tab skips, one normal button and one
        // button that Tab skips.
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::TEXT_AREA | control_flag::READ_ONLY | control_flag::NO_FOCUS,
                5,
                8,
                8,
                120,
                50,
                b"Read"
            ),
            1
        );
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                6,
                8,
                70,
                80,
                20,
                b"Btn"
            ),
            1
        );
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON | control_flag::NO_FOCUS,
                7,
                100,
                70,
                80,
                20,
                b"Skip"
            ),
            1
        );
        // READ_ONLY is rejected on other kinds and unknown flag bits fail.
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::TEXT_FIELD | control_flag::READ_ONLY,
                8,
                8,
                94,
                120,
                18,
                b"No"
            ),
            0
        );
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON | (1 << 26),
                9,
                8,
                116,
                80,
                18,
                b"Bad"
            ),
            0
        );
        // A read-only text area without NO_FOCUS for edit checks.
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::TEXT_AREA | control_flag::READ_ONLY,
                10,
                8,
                104,
                120,
                48,
                b""
            ),
            1
        );
        // App text updates work on a read-only area.
        assert_eq!(
            set_text(&mut machine, &mut ui, &mut req_index, 5, b"ab\ncd"),
            1
        );
        assert_eq!(
            set_text(&mut machine, &mut ui, &mut req_index, 10, b"ab\ncd"),
            1
        );
        let value = |ui: &UiService, id: u32| -> String {
            ui.snapshot()[0]
                .controls
                .iter()
                .find(|control| control.id == id)
                .map(|control| control.value.clone())
                .unwrap_or_default()
        };
        assert_eq!(value(&ui, 5), "ab\ncd");

        let click = |machine: &mut sver_vm::Machine, ui: &mut UiService, x: u32, y: u32| {
            machine.bus.set_mouse(x, y, mouse_button::LEFT);
            machine.bus.push_mouse_sample(x, y, mouse_button::LEFT);
            let _ = ui.service(&mut machine.bus, 0);
            machine.bus.set_mouse(x, y, 0);
            machine.bus.push_mouse_sample(x, y, 0);
            let _ = ui.service(&mut machine.bus, 0);
        };
        // A mouse click on a NO_FOCUS control does not focus it. Tab skips
        // the NO_FOCUS controls and visits normal controls in order.
        click(&mut machine, &mut ui, 70, 80);
        assert_eq!(ui.windows[0].focus_control, 0);
        push_key(&mut machine, &mut ui, key_event(0, key_code::TAB, 0));
        assert_eq!(ui.windows[0].focus_control, 6);
        push_key(&mut machine, &mut ui, key_event(0, key_code::TAB, 0));
        assert_eq!(ui.windows[0].focus_control, 10);
        push_key(&mut machine, &mut ui, key_event(0, key_code::TAB, 0));
        assert_eq!(ui.windows[0].focus_control, 6);
        push_key(
            &mut machine,
            &mut ui,
            key_event(0, key_code::TAB, key_flag::SHIFT),
        );
        assert_eq!(ui.windows[0].focus_control, 10);
        push_key(
            &mut machine,
            &mut ui,
            key_event(0, key_code::TAB, key_flag::SHIFT),
        );
        assert_eq!(ui.windows[0].focus_control, 6);

        // control_focus rejects NO_FOCUS controls and sets focusable ones.
        let focus_req = |machine: &mut sver_vm::Machine,
                         ui: &mut UiService,
                         req_index: &mut u32,
                         id: u32|
         -> u32 {
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::CONTROL_FOCUS;
            words[1] = 1;
            words[2] = handle;
            words[3] = id;
            write_request(machine, request_addr, *req_index, &words);
            *req_index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            reply_value(machine, request_addr)
        };
        assert_eq!(focus_req(&mut machine, &mut ui, &mut req_index, 5), 0);
        assert_eq!(ui.windows[0].focus_control, 6);
        assert_eq!(focus_req(&mut machine, &mut ui, &mut req_index, 10), 1);
        assert_eq!(ui.windows[0].focus_control, 10);

        // User edits and cut or paste do nothing on a read-only area and send
        // no change event.
        let before = machine
            .bus
            .read_ram32(event_addr + (RING_WRITE as u32) * 4)
            .unwrap();
        push_key(&mut machine, &mut ui, key_event(b'x' as u32, 0, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::BACKSPACE, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::DELETE, 0));
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'v' as u32, 0, key_flag::CTRL),
        );
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'x' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(value(&ui, 10), "ab\ncd");
        assert_eq!(
            machine
                .bus
                .read_ram32(event_addr + (RING_WRITE as u32) * 4)
                .unwrap(),
            before
        );
        // An app text update still replaces the text, with no change event.
        let before_set = machine
            .bus
            .read_ram32(event_addr + (RING_WRITE as u32) * 4)
            .unwrap();
        assert_eq!(
            set_text(&mut machine, &mut ui, &mut req_index, 5, b"new\ntext"),
            1
        );
        assert_eq!(value(&ui, 5), "new\ntext");
        assert_eq!(
            machine
                .bus
                .read_ram32(event_addr + (RING_WRITE as u32) * 4)
                .unwrap(),
            before_set
        );
    }

    #[test]
    fn terminal_control_writes_reads_history_and_input_events() {
        use sver_vm::input::{key_code, key_event};
        let (mut machine, request_addr, event_addr, mut ui) = test_machine();
        let stage_addr = 0x8001_4000u32;
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 340, 160, 0);
        assert_ne!(handle, 0);
        let mut req_index = 1u32;
        write_stage_text(&mut machine, stage_addr, b"");
        control_request(
            &mut machine,
            request_addr,
            req_index,
            handle,
            control_kind::TERMINAL,
            1,
            8,
            8,
            320,
            140,
            0,
            0,
            0,
            0,
        );
        req_index += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        let mut focus = [0u32; REQUEST_WORDS];
        focus[0] = request::CONTROL_FOCUS;
        focus[1] = 1;
        focus[2] = handle;
        focus[3] = 1;
        assert_eq!(
            send_request(&mut machine, &mut ui, request_addr, &mut req_index, focus),
            1
        );
        assert_eq!(ui.windows[0].focus_control, 1);

        // Output appends before the input line; the placeholder is hidden.
        assert_eq!(
            terminal_write_request(
                &mut machine,
                &mut ui,
                request_addr,
                &mut req_index,
                stage_addr,
                handle,
                1,
                b"> ",
                0
            ),
            1
        );
        let snap = ui.snapshot();
        let control = snap[0].controls.iter().find(|c| c.id == 1).unwrap();
        assert_eq!(control.role, "terminal");
        assert_eq!(control.value, "");
        assert_eq!(control.text_scroll, Some((1, 0)));

        // Invalid control characters and bad modes are rejected.
        assert_eq!(
            terminal_write_request(
                &mut machine,
                &mut ui,
                request_addr,
                &mut req_index,
                stage_addr,
                handle,
                1,
                b"bad\x07",
                0
            ),
            0
        );
        assert_eq!(
            terminal_write_request(
                &mut machine,
                &mut ui,
                request_addr,
                &mut req_index,
                stage_addr,
                handle,
                1,
                b"x",
                2
            ),
            0
        );

        // Typing edits the input line; Enter commits it and sends INPUT.
        push_key(&mut machine, &mut ui, key_event(b'l' as u32, 0, 0));
        push_key(&mut machine, &mut ui, key_event(b's' as u32, 0, 0));
        let value = |ui: &UiService| -> String {
            ui.snapshot()[0]
                .controls
                .iter()
                .find(|c| c.id == 1)
                .map(|c| c.value.clone())
                .unwrap_or_default()
        };
        let input = |ui: &UiService| -> String {
            find_terminal(&ui.terminals, handle, 1)
                .map(|t| String::from_utf8_lossy(&t.input).into_owned())
                .unwrap_or_default()
        };
        assert_eq!(value(&ui), "ls");
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        let write_events = |machine: &sver_vm::Machine| -> u32 {
            machine
                .bus
                .read_ram32(event_addr + (RING_WRITE as u32) * 4)
                .unwrap()
        };
        let after_first = write_events(&machine);
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_INPUT);
        assert_eq!(&event[..5], &[handle, WINDOW_EVENT_INPUT, 1, 0, 0]);
        assert_eq!(value(&ui), "");
        assert_eq!(
            find_terminal(&ui.terminals, handle, 1).unwrap().pending,
            Some(b"ls".to_vec())
        );

        // While a line is pending, Enter does nothing and keeps the text.
        push_key(&mut machine, &mut ui, key_event(b'x' as u32, 0, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert_eq!(value(&ui), "x");
        assert_eq!(write_events(&machine), after_first);

        // terminal_read returns the line without a newline and clears it.
        write_stage_text(&mut machine, stage_addr, b"");
        assert_eq!(
            terminal_read_request(
                &mut machine,
                &mut ui,
                request_addr,
                &mut req_index,
                stage_addr,
                handle,
                1,
                8
            ),
            2
        );
        assert_eq!(&stage_bytes(&machine, stage_addr, 2)[..], b"ls");
        assert_eq!(
            terminal_read_request(
                &mut machine,
                &mut ui,
                request_addr,
                &mut req_index,
                stage_addr,
                handle,
                1,
                8
            ),
            ERR_NOT_FOUND
        );
        // A short buffer keeps the pending line.
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert_eq!(
            terminal_read_request(
                &mut machine,
                &mut ui,
                request_addr,
                &mut req_index,
                stage_addr,
                handle,
                1,
                0
            ),
            ERR_TOO_SMALL
        );
        assert_eq!(
            terminal_read_request(
                &mut machine,
                &mut ui,
                request_addr,
                &mut req_index,
                stage_addr,
                handle,
                1,
                4
            ),
            1
        );
        assert_eq!(&stage_bytes(&machine, stage_addr, 1)[..], b"x");

        // Up and Down recall history and restore the draft past the newest.
        push_key(&mut machine, &mut ui, key_event(b'a' as u32, 0, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::UP, 0));
        assert_eq!(value(&ui), "x");
        push_key(&mut machine, &mut ui, key_event(0, key_code::UP, 0));
        assert_eq!(value(&ui), "ls");
        push_key(&mut machine, &mut ui, key_event(0, key_code::DOWN, 0));
        assert_eq!(value(&ui), "x");
        push_key(&mut machine, &mut ui, key_event(0, key_code::DOWN, 0));
        assert_eq!(value(&ui), "a");

        // CLEAR empties output and input and keeps history.
        assert_eq!(
            terminal_write_request(
                &mut machine,
                &mut ui,
                request_addr,
                &mut req_index,
                stage_addr,
                handle,
                1,
                b"fresh\n",
                terminal_mode::CLEAR
            ),
            1
        );
        let terminal = find_terminal(&ui.terminals, handle, 1).unwrap();
        assert_eq!(terminal.output, b"fresh\n".to_vec());
        assert_eq!(input(&ui), "");
        assert_eq!(terminal.pending, None);
        push_key(&mut machine, &mut ui, key_event(0, key_code::UP, 0));
        assert_eq!(value(&ui), "x");
        // Output trimming keeps at most 16384 bytes and drops whole lines.
        let mut lines = Vec::new();
        for _ in 0..100 {
            lines.extend_from_slice(&[b'a'; 99]);
            lines.push(b'\n');
        }
        assert_eq!(
            terminal_write_request(
                &mut machine,
                &mut ui,
                request_addr,
                &mut req_index,
                stage_addr,
                handle,
                1,
                &lines,
                terminal_mode::CLEAR
            ),
            1
        );
        assert_eq!(
            terminal_write_request(
                &mut machine,
                &mut ui,
                request_addr,
                &mut req_index,
                stage_addr,
                handle,
                1,
                &lines,
                0
            ),
            1
        );
        let terminal = find_terminal(&ui.terminals, handle, 1).unwrap();
        assert!(terminal.output.len() <= TERMINAL_TEXT_MAX);
        assert_eq!(terminal.output.len() % 100, 0);
        assert_eq!(terminal.output[0], b'a');
        assert_eq!(terminal.output[99], b'\n');
    }

    #[test]
    fn terminal_selection_clipboard_and_ctrl_tab_tabs() {
        use std::cell::RefCell;
        use std::rc::Rc;
        use sver_vm::input::{key_code, key_event, key_flag};
        let (mut machine, request_addr, event_addr, mut ui) = test_machine();
        let stage_addr = 0x8001_4000u32;
        let clip = Rc::new(RefCell::new(String::new()));
        ui.set_clipboard(Box::new(FakeClipboard(clip.clone())));
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 340, 160, 0);
        assert_ne!(handle, 0);
        let mut req_index = 1u32;
        let _ = event_addr;
        write_stage_text(&mut machine, stage_addr, b"");
        control_request(
            &mut machine,
            request_addr,
            req_index,
            handle,
            control_kind::TERMINAL,
            1,
            8,
            8,
            320,
            140,
            0,
            0,
            0,
            0,
        );
        req_index += 1;
        let _ = ui.service(&mut machine.bus, 0);
        let mut focus = [0u32; REQUEST_WORDS];
        focus[0] = request::CONTROL_FOCUS;
        focus[1] = 1;
        focus[2] = handle;
        focus[3] = 1;
        assert_eq!(
            send_request(&mut machine, &mut ui, request_addr, &mut req_index, focus),
            1
        );
        assert_eq!(
            terminal_write_request(
                &mut machine,
                &mut ui,
                request_addr,
                &mut req_index,
                stage_addr,
                handle,
                1,
                b"> ",
                0
            ),
            1
        );
        // Ctrl+Tab inserts a literal tab in the terminal input line.
        push_key(
            &mut machine,
            &mut ui,
            key_event(0, key_code::TAB, key_flag::CTRL),
        );
        let terminal = find_terminal(&ui.terminals, handle, 1).unwrap();
        assert_eq!(terminal.input, b"\t".to_vec());
        // Ctrl+A selects all combined text and Ctrl+C copies it.
        for ch in b"hi" {
            push_key(&mut machine, &mut ui, key_event(*ch as u32, 0, 0));
        }
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'a' as u32, 0, key_flag::CTRL),
        );
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'c' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(*clip.borrow(), "> \thi");
        // Ctrl+X does nothing when the selection reaches the output.
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'x' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(
            find_terminal(&ui.terminals, handle, 1).unwrap().input,
            b"\thi".to_vec()
        );
        // Ctrl+V pastes at the input caret: tabs stay, newlines become spaces.
        *clip.borrow_mut() = "P\tQ\nR".to_string();
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'v' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(
            find_terminal(&ui.terminals, handle, 1).unwrap().input,
            b"\thiP\tQ R".to_vec()
        );
    }

    #[test]
    fn ctrl_tab_inserts_tabs_in_text_field_and_text_area() {
        use std::cell::RefCell;
        use std::rc::Rc;
        use sver_vm::input::{key_code, key_event, key_flag};
        let (mut machine, request_addr, _event_addr, mut ui) = test_machine();
        let stage_addr = 0x8001_4000u32;
        let clip = Rc::new(RefCell::new(String::new()));
        ui.set_clipboard(Box::new(FakeClipboard(clip.clone())));
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 220, 160, 0);
        assert_ne!(handle, 0);
        let mut req_index = 1u32;
        write_stage_text(&mut machine, stage_addr, b"");
        control_request(
            &mut machine,
            request_addr,
            req_index,
            handle,
            control_kind::TEXT_FIELD,
            1,
            8,
            8,
            200,
            18,
            0,
            0,
            0,
            0,
        );
        req_index += 1;
        let _ = ui.service(&mut machine.bus, 0);
        control_request(
            &mut machine,
            request_addr,
            req_index,
            handle,
            control_kind::TEXT_AREA,
            2,
            8,
            32,
            200,
            60,
            0,
            0,
            0,
            0,
        );
        let _ = ui.service(&mut machine.bus, 0);
        // Tab focuses the field; Ctrl+Tab inserts a tab there.
        push_key(&mut machine, &mut ui, key_event(0, key_code::TAB, 0));
        assert_eq!(ui.windows[0].focus_control, 1);
        push_key(&mut machine, &mut ui, key_event(b'a' as u32, 0, 0));
        push_key(
            &mut machine,
            &mut ui,
            key_event(0, key_code::TAB, key_flag::CTRL),
        );
        push_key(&mut machine, &mut ui, key_event(b'b' as u32, 0, 0));
        assert_eq!(ui.windows[0].focus_control, 1);
        let field_value = |ui: &UiService| -> String {
            ui.snapshot()[0]
                .controls
                .iter()
                .find(|c| c.id == 1)
                .map(|c| c.value.clone())
                .unwrap_or_default()
        };
        assert_eq!(field_value(&ui), "a\tb");
        // Pasting into the field keeps tabs and turns line breaks to spaces.
        *clip.borrow_mut() = "x\ty\nz".to_string();
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'v' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(field_value(&ui), "a\tbx\ty z");
        // Tab moves to the text area; Ctrl+Tab inserts a tab and keeps focus.
        push_key(&mut machine, &mut ui, key_event(0, key_code::TAB, 0));
        assert_eq!(ui.windows[0].focus_control, 2);
        push_key(
            &mut machine,
            &mut ui,
            key_event(0, key_code::TAB, key_flag::CTRL),
        );
        assert_eq!(ui.windows[0].focus_control, 2);
        assert_eq!(
            find_text_area(&ui.text_areas, handle, 2).unwrap().text,
            b"\t".to_vec()
        );
        // Pasting into the text area keeps tabs and newlines.
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'v' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(
            find_text_area(&ui.text_areas, handle, 2).unwrap().text,
            b"\tx\ty\nz".to_vec()
        );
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

    #[test]
    fn theme_defaults_match_classic_chrome() {
        let theme = Theme::new();
        assert_eq!(theme.desktop, 2);
        assert_eq!(theme.border_w, 2);
        assert_eq!(theme.title_h, 16);
        assert_eq!(theme.taskbar_h, 16);
        assert_eq!(theme.border_on, 4);
        assert_eq!(theme.border_off, 8);
        assert_eq!(theme.title_on, 13);
        assert_eq!(theme.title_off, 7);
        assert_eq!(theme.title_fg, 0);
        assert_eq!(theme.taskbar_bg, 11);
        assert_eq!(theme.taskbar_fg, 0);
        assert_eq!(theme.control_bg, 15);
        assert_eq!(theme.control_fg, 0);
    }

    #[test]
    fn theme_controls_window_geometry_and_resize_zones() {
        let (mut machine, request_addr, _event_addr, mut ui) = test_machine();
        ui.theme.border_w = 3;
        ui.theme.title_h = 20;
        ui.theme.taskbar_h = 24;
        let handle = create_window_request(
            &mut machine,
            &mut ui,
            request_addr,
            0,
            200,
            100,
            window_resize::pack(100, 50),
        );
        assert_ne!(handle, 0);
        let window = &ui.windows[0];
        assert_eq!((window.x, window.y), (40, 40));
        assert_eq!((window.w, window.h), (206, 123));
        assert_eq!(window.client_left(&ui.theme), 43);
        assert_eq!(window.menubar_top(&ui.theme), 60);
        assert_eq!(window.client_top(&ui.theme), 60);
        let (close_x, close_y, close_size) = window.close_box(&ui.theme);
        assert_eq!((close_x, close_y, close_size), (40 + 206 - 20, 40, 20));
        // The resize zone is 4px inside the outer rectangle whatever the border.
        let window = &ui.windows[0];
        assert_eq!(window.resize_edges_at(&ui.theme, 41, 100), anchor::LEFT);
        assert_eq!(window.resize_edges_at(&ui.theme, 244, 100), anchor::RIGHT);
        assert_eq!(window.resize_edges_at(&ui.theme, 100, 41), anchor::TOP);
        assert_eq!(window.resize_edges_at(&ui.theme, 100, 161), anchor::BOTTOM);
        assert_eq!(
            window.resize_edges_at(&ui.theme, 41, 41),
            anchor::LEFT | anchor::TOP
        );
        assert_eq!(
            window.resize_edges_at(&ui.theme, 244, 161),
            anchor::RIGHT | anchor::BOTTOM
        );
        assert_eq!(window.resize_edges_at(&ui.theme, 100, 100), 0);
        // Compositing uses the theme sizes: a taller task bar starts higher.
        ui.render_if_dirty(&mut machine.bus, 0);
        assert_eq!(machine.bus.display().gray_pixel(1, 360 - 24 - 1), Some(2));
        assert_eq!(machine.bus.display().gray_pixel(1, 360 - 24 + 1), Some(11));
    }

    #[test]
    fn resize_request_rejects_bad_resize_words() {
        let (mut machine, request_addr, _event_addr, mut ui) = test_machine();
        // Flag without a minimum, a non-zero word without the flag, and a
        // minimum larger than the initial client size are rejected.
        assert_eq!(
            create_window_request(
                &mut machine,
                &mut ui,
                request_addr,
                0,
                200,
                100,
                window_resize::RESIZABLE
            ),
            0
        );
        assert_eq!(
            create_window_request(&mut machine, &mut ui, request_addr, 1, 200, 100, 1),
            0
        );
        assert_eq!(
            create_window_request(
                &mut machine,
                &mut ui,
                request_addr,
                2,
                200,
                100,
                window_resize::pack(201, 50)
            ),
            0
        );
        assert_eq!(ui.open_count(), 0);
    }

    #[test]
    fn resizable_window_drags_edges_with_limits_and_sends_resize_event() {
        let (mut machine, request_addr, event_addr, mut ui) = test_machine();
        let handle = create_window_request(
            &mut machine,
            &mut ui,
            request_addr,
            0,
            200,
            100,
            window_resize::pack(120, 80),
        );
        assert_ne!(handle, 0);
        assert!(ui.windows[0].resizable);
        assert_eq!((ui.windows[0].min_w, ui.windows[0].min_h), (120, 80));
        // Outer rectangle is 202x117 at (40, 40).
        drag_mouse(&mut machine, &mut ui, (240, 90), (260, 90));
        assert_eq!(ui.windows[0].client_w, 220);
        assert_eq!(ui.windows[0].w, 222);
        assert_eq!(ui.windows[0].x, 40);
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_RESIZE);
        assert_eq!(&event[..5], &[handle, WINDOW_EVENT_RESIZE, 220, 100, 0]);
        assert!(machine.bus.ui_resize_surface(handle, 220, 100));
        // Left edge: the right edge stays at 262.
        drag_mouse(&mut machine, &mut ui, (41, 90), (31, 90));
        assert_eq!(ui.windows[0].client_w, 230);
        assert_eq!(ui.windows[0].x, 30);
        // Bottom edge grows the client height.
        drag_mouse(&mut machine, &mut ui, (100, 155), (100, 165));
        assert_eq!(ui.windows[0].client_h, 110);
        // Top-left corner moves the origin and grows both sides.
        drag_mouse(&mut machine, &mut ui, (31, 41), (21, 31));
        assert_eq!(ui.windows[0].client_w, 240);
        assert_eq!(ui.windows[0].client_h, 120);
        assert_eq!((ui.windows[0].x, ui.windows[0].y), (20, 30));
        // Dragging the right edge left stops at the minimum width.
        drag_mouse(&mut machine, &mut ui, (260, 100), (30, 100));
        assert_eq!(ui.windows[0].client_w, 120);
        assert_eq!(ui.windows[0].x, 20);
        // Dragging past the screen edge stops at the screen width.
        drag_mouse(&mut machine, &mut ui, (140, 100), (639, 100));
        assert_eq!(ui.windows[0].client_w, 618);
        assert_eq!(ui.windows[0].x + ui.windows[0].w as i32, 640);
        // An open dialog blocks resize drags.
        ui.dialogs.push(Dialog {
            window: handle,
            kind: DIALOG_ALERT,
            buttons: 0,
            title: [0; DIALOG_TITLE_MAX],
            title_len: 0,
            message: [0; DIALOG_MESSAGE_MAX],
            message_len: 0,
            focus: 0,
            color: 0,
            channel: 0,
        });
        drag_mouse(&mut machine, &mut ui, (638, 100), (600, 100));
        assert_eq!(ui.windows[0].client_w, 618);
        ui.dialogs.clear();
        // A size request replies with the packed client size.
        let mut size_req = [0u32; REQUEST_WORDS];
        size_req[0] = request::WINDOW_GET_SIZE;
        size_req[1] = 1;
        size_req[2] = handle;
        write_request(&mut machine, request_addr, 1, &size_req);
        let _ = ui.service(&mut machine.bus, 0);
        let packed = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();
        assert_eq!(packed, (120u32 << 16) | 618);
        // A fixed window keeps its size when its edge is dragged.
        let fixed = create_window_request(&mut machine, &mut ui, request_addr, 2, 200, 100, 0);
        assert_ne!(fixed, 0);
        let index = ui.find_window(fixed).unwrap();
        let before = (ui.windows[index].x, ui.windows[index].y);
        let right = before.0 + ui.windows[index].w as i32;
        drag_mouse(
            &mut machine,
            &mut ui,
            ((right - 2) as u32, (before.1 + 80) as u32),
            ((right + 20) as u32, (before.1 + 80) as u32),
        );
        assert_eq!(ui.windows[index].client_w, 200);
        assert_eq!((ui.windows[index].x, ui.windows[index].y), before);
    }

    #[test]
    fn anchors_apply_on_client_resize_and_containers_relayout() {
        let (mut machine, request_addr, event_addr, mut ui) = test_machine();
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 200, 100, 0);
        assert_ne!(handle, 0);
        let mut index = 1u32;
        let set = |machine: &mut sver_vm::Machine,
                   ui: &mut UiService,
                   index: &mut u32,
                   kind: u32,
                   id: u32,
                   x: u16,
                   y: u16,
                   w: u16,
                   h: u16,
                   parent: u32,
                   padding: u32,
                   spacing: u32,
                   anchors: u32| {
            control_request(
                machine,
                request_addr,
                *index,
                handle,
                kind,
                id,
                x,
                y,
                w,
                h,
                parent,
                padding,
                spacing,
                anchors,
            );
            *index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            assert_eq!(
                machine
                    .bus
                    .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                    .unwrap(),
                1
            );
        };
        // 1: fixed top-left label.
        set(
            &mut machine,
            &mut ui,
            &mut index,
            control_kind::LABEL,
            1,
            4,
            4,
            50,
            16,
            0,
            0,
            0,
            anchor::LEFT | anchor::TOP,
        );
        // 2: bottom-right label follows the corner.
        set(
            &mut machine,
            &mut ui,
            &mut index,
            control_kind::LABEL,
            2,
            100,
            50,
            40,
            16,
            0,
            0,
            0,
            anchor::RIGHT | anchor::BOTTOM,
        );
        // 3: text area stretches on all sides.
        set(
            &mut machine,
            &mut ui,
            &mut index,
            control_kind::TEXT_AREA,
            3,
            4,
            24,
            192,
            70,
            0,
            0,
            0,
            anchor::LEFT | anchor::RIGHT | anchor::TOP | anchor::BOTTOM,
        );
        // 4: column container anchored bottom-right with padding 2, spacing 3.
        set(
            &mut machine,
            &mut ui,
            &mut index,
            control_kind::COLUMN,
            4,
            10,
            10,
            60,
            80,
            0,
            2,
            3,
            anchor::RIGHT | anchor::BOTTOM,
        );
        // 5 and 6: stack children. Anchors on a stack child are ignored.
        set(
            &mut machine,
            &mut ui,
            &mut index,
            control_kind::BUTTON,
            5,
            0,
            0,
            40,
            20,
            4,
            0,
            0,
            anchor::RIGHT | anchor::BOTTOM,
        );
        set(
            &mut machine,
            &mut ui,
            &mut index,
            control_kind::LABEL,
            6,
            0,
            0,
            30,
            16,
            4,
            0,
            0,
            0,
        );
        // 7: no anchors keeps its rectangle.
        set(
            &mut machine,
            &mut ui,
            &mut index,
            control_kind::LABEL,
            7,
            8,
            8,
            20,
            16,
            0,
            0,
            0,
            0,
        );
        let control = |ui: &UiService, id: u32| {
            let slot = find_control(&ui.windows[0], id).unwrap();
            let c = &ui.windows[0].controls[slot];
            (c.x, c.y, c.w, c.h)
        };
        assert_eq!(control(&ui, 5), (12, 12, 40, 20));
        assert_eq!(control(&ui, 6), (12, 35, 30, 16));
        // Grow the client from 200x100 to 240x130.
        ui.apply_client_size(&mut machine.bus, event_addr, 0, 40, 40, 240, 130);
        assert_eq!((ui.windows[0].client_w, ui.windows[0].client_h), (240, 130));
        assert_eq!(control(&ui, 1), (4, 4, 50, 16));
        assert_eq!(control(&ui, 2), (140, 80, 40, 16));
        assert_eq!(control(&ui, 3), (4, 24, 232, 100));
        assert_eq!(control(&ui, 4), (50, 40, 60, 80));
        assert_eq!(control(&ui, 5), (52, 42, 40, 20));
        assert_eq!(control(&ui, 6), (52, 65, 30, 16));
        assert_eq!(control(&ui, 7), (8, 8, 20, 16));
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_RESIZE);
        assert_eq!(&event[..5], &[handle, WINDOW_EVENT_RESIZE, 240, 130, 0]);
        // Shrink: stretched sizes stay at least 1 and moved controls clamp at 0.
        ui.apply_client_size(&mut machine.bus, event_addr, 0, 40, 40, 100, 60);
        assert_eq!(control(&ui, 3), (4, 24, 92, 30));
        assert_eq!(control(&ui, 2), (0, 10, 40, 16));
        assert_eq!(control(&ui, 5), (2, 2, 40, 20));
    }

    #[test]
    fn service_slider_requests_click_and_snapshot() {
        let (mut machine, request_addr, event_addr, mut ui) = test_machine();
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 200, 100, 0);
        let mut set = [0u32; REQUEST_WORDS];
        set[0] = request::CONTROL_SET;
        set[1] = 1;
        set[2] = handle;
        set[3] = control_kind::SLIDER;
        set[4] = 5;
        set[5] = (20 << 16) | 10;
        set[6] = (16 << 16) | 120;
        set[REQUEST_HEADER_WORDS] = 0;
        write_request(&mut machine, request_addr, 1, &set);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );
        // Set the range to 10..20.
        let mut range = [0u32; REQUEST_WORDS];
        range[0] = request::CONTROL_SET_SLIDER;
        range[1] = 1;
        range[2] = handle;
        range[3] = 5;
        range[4] = 10;
        range[5] = 20;
        write_request(&mut machine, request_addr, 2, &range);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );
        // Set and clamp the value through the requests.
        let mut value = [0u32; REQUEST_WORDS];
        value[0] = request::CONTROL_SET_SLIDER_VALUE;
        value[1] = 1;
        value[2] = handle;
        value[3] = 5;
        value[4] = 15;
        write_request(&mut machine, request_addr, 3, &value);
        let _ = ui.service(&mut machine.bus, 0);
        let mut get = [0u32; REQUEST_WORDS];
        get[0] = request::CONTROL_GET_SLIDER;
        get[1] = 1;
        get[2] = handle;
        get[3] = 5;
        write_request(&mut machine, request_addr, 4, &get);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            15
        );
        let windows = ui.snapshot();
        let slider = &windows[0].controls[0];
        assert_eq!(slider.role, "slider");
        assert_eq!(slider.value, "15");
        // Click the right end of the slider: the value goes to the maximum.
        let screen_x = windows[0].controls[0].x + 120 - 4;
        let screen_y = windows[0].controls[0].y + 8;
        machine
            .bus
            .push_mouse_sample(screen_x as u32, screen_y as u32, mouse_button::LEFT);
        machine
            .bus
            .push_mouse_sample(screen_x as u32, screen_y as u32, 0);
        machine.bus.set_mouse(screen_x as u32, screen_y as u32, 0);
        let _ = ui.service(&mut machine.bus, 0);
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_CHANGE);
        assert_eq!(&event[..4], &[handle, WINDOW_EVENT_CHANGE, 5, 20]);
    }

    #[test]
    fn service_gray_and_rgb_pickers_return_colors() {
        let (mut machine, request_addr, event_addr, mut ui) = test_machine();
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 200, 100, 0);
        let stage = 0x8001_4000u32;
        let open_picker = |machine: &mut sver_vm::Machine,
                           ui: &mut UiService,
                           index: u32,
                           kind: u32,
                           initial: u32| {
            write_stage_text(machine, stage, b"Pick");
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::DIALOG_REQUEST;
            words[1] = 1;
            words[2] = handle;
            words[3] = kind;
            words[4] = 0;
            words[5] = 4;
            words[6] = 0;
            words[REQUEST_HEADER_WORDS] = stage;
            words[REQUEST_HEADER_WORDS + 1] = initial;
            write_request(machine, request_addr, index, &words);
            let _ = ui.service(&mut machine.bus, 0);
        };
        open_picker(&mut machine, &mut ui, 1, DIALOG_GRAY_PICKER, 7);
        assert_eq!(ui.dialogs.len(), 1);
        assert_eq!(ui.dialogs[0].color, 7);
        let layout = ui.dialog_layout(&ui.dialogs[0]);
        let (sx, sy, sw, sh) = layout.swatches[12];
        let click = |machine: &mut sver_vm::Machine, ui: &mut UiService, x: i32, y: i32| {
            machine
                .bus
                .push_mouse_sample(x as u32, y as u32, mouse_button::LEFT);
            machine.bus.push_mouse_sample(x as u32, y as u32, 0);
            machine.bus.set_mouse(x as u32, y as u32, 0);
            let _ = ui.service(&mut machine.bus, 0);
        };
        click(
            &mut machine,
            &mut ui,
            sx + sw as i32 / 2,
            sy + sh as i32 / 2,
        );
        assert_eq!(ui.dialogs[0].color, 12);
        let (_, bx, bw) = layout.buttons[0];
        click(
            &mut machine,
            &mut ui,
            bx + bw as i32 / 2,
            layout.button_y + 10,
        );
        assert!(ui.dialogs.is_empty());
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_DIALOG);
        assert_eq!(
            &event[..4],
            &[handle, WINDOW_EVENT_DIALOG, DIALOG_BUTTON_OK, 12]
        );

        // RGB picker starts at 0x112233; clicking the right end of red sets 255.
        open_picker(
            &mut machine,
            &mut ui,
            3,
            DIALOG_RGB_PICKER,
            sver_vm::settings::RGB_FLAG | 0x112233,
        );
        assert_eq!(ui.dialogs[0].color, 0x112233);
        let layout = ui.dialog_layout(&ui.dialogs[0]);
        let (sx, sy, sw, _sh) = layout.sliders[0];
        click(&mut machine, &mut ui, sx + sw as i32 - 4, sy + 8);
        assert_eq!(ui.dialogs[0].color, 0xff2233);
        let (_, bx, bw) = layout.buttons[0];
        click(
            &mut machine,
            &mut ui,
            bx + bw as i32 / 2,
            layout.button_y + 10,
        );
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_DIALOG);
        assert_eq!(
            &event[..4],
            &[handle, WINDOW_EVENT_DIALOG, DIALOG_BUTTON_OK, 0xff2233]
        );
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

    #[test]
    fn service_theme_art_draws_frame_tiles_and_close_cells() {
        use sver_vm::Machine;
        use sver_vm::input::mouse_button;
        let (mut machine, request_addr, _event_addr, mut ui) = test_machine();
        machine.bus.set_host_files(Box::new(test_theme_files()));
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 39, 20, 0);
        assert_ne!(handle, 0);
        assert_eq!((ui.windows[0].w, ui.windows[0].h), (43, 38));
        assert_eq!(ui.theme_art.id, b"test");
        ui.render_if_dirty(&mut machine.bus, 0);
        let gray = |machine: &Machine, x: u32, y: u32| {
            machine.bus.display().gray_pixel(x as usize, y as usize)
        };
        // Top left corner, tiled top edge, clipped last tile and right corner.
        assert_eq!(gray(&machine, 40, 41), Some(5));
        assert_eq!(gray(&machine, 42, 41), Some(9));
        assert_eq!(gray(&machine, 43, 41), Some(10));
        assert_eq!(gray(&machine, 44, 41), Some(11));
        assert_eq!(gray(&machine, 45, 41), Some(12));
        assert_eq!(gray(&machine, 80, 41), Some(11));
        assert_eq!(gray(&machine, 81, 41), Some(5));
        assert_eq!(gray(&machine, 40, 76), Some(5));
        // Close art sits before the right corner, centered in the title bar.
        let (close_x, close_y, close_size) = ui.windows[0].close_rect(&ui.theme, true);
        assert_eq!((close_x, close_y, close_size), (69, 42, 12));
        assert_eq!(gray(&machine, 70, 43), Some(3));
        // Hover and press cells follow the pointer.
        let move_mouse =
            |machine: &mut Machine, ui: &mut UiService, x: u32, y: u32, buttons: u32| {
                machine.bus.push_mouse_sample(x, y, buttons);
                machine.bus.set_mouse(x, y, buttons);
                let _ = ui.service(&mut machine.bus, 0);
                ui.render_if_dirty(&mut machine.bus, 0);
            };
        move_mouse(&mut machine, &mut ui, 70, 43, 0);
        assert_eq!(gray(&machine, 70, 43), Some(4));
        move_mouse(&mut machine, &mut ui, 70, 43, mouse_button::LEFT);
        assert_eq!(gray(&machine, 70, 43), Some(5));
        move_mouse(&mut machine, &mut ui, 70, 43, 0);
        assert_eq!(gray(&machine, 70, 43), Some(4));
        move_mouse(&mut machine, &mut ui, 10, 10, 0);
        assert_eq!(gray(&machine, 70, 43), Some(3));
        // A new focused window makes the first one use the unfocused art.
        let second = create_window_request(&mut machine, &mut ui, request_addr, 1, 20, 20, 0);
        assert_ne!(second, 0);
        ui.render_if_dirty(&mut machine.bus, 0);
        assert_eq!(gray(&machine, 40, 41), Some(6));
        assert_eq!(gray(&machine, 70, 43), Some(7));
        assert_eq!(gray(&machine, 64, 65), Some(5));
    }

    #[test]
    fn service_dialogs_use_focused_frame_and_content_area() {
        use sver_vm::Machine;
        let (mut machine, request_addr, _event_addr, mut ui) = test_machine();
        machine.bus.set_host_files(Box::new(test_theme_files()));
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 80, 60, 0);
        assert_ne!(handle, 0);
        let stage = 0x8001_4000u32;
        write_stage_text(&mut machine, stage, b"AlertHello");
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::DIALOG_REQUEST;
        words[1] = 1;
        words[2] = handle;
        words[3] = DIALOG_ALERT;
        words[4] = 0;
        words[5] = 5;
        words[6] = 5;
        words[REQUEST_HEADER_WORDS] = stage;
        write_request(&mut machine, request_addr, 1, &words);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(ui.dialogs.len(), 1);
        let layout = ui.dialog_layout(&ui.dialogs[0]);
        assert_eq!(layout.content_x, layout.x + 2);
        assert_eq!(layout.content_y, layout.y + 16);
        assert_eq!(layout.content_w, layout.w - 4);
        assert_eq!(layout.h, 16 + layout.content_h + 2);
        assert_eq!(layout.text_x, layout.content_x + DIALOG_PAD as i32);
        assert_eq!(layout.text_y, layout.content_y + DIALOG_PAD as i32);
        ui.render_if_dirty(&mut machine.bus, 0);
        let gray = |machine: &Machine, x: u32, y: u32| {
            machine.bus.display().gray_pixel(x as usize, y as usize)
        };
        // Frame corner art and frame body fill.
        assert_eq!(
            gray(&machine, layout.x as u32, (layout.y + 1) as u32),
            Some(5)
        );
        assert_eq!(
            gray(
                &machine,
                (layout.content_x + 1) as u32,
                (layout.content_y + 1) as u32
            ),
            Some(15)
        );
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

    #[test]
    fn service_set_theme_uses_request_theme_id() {
        let (mut machine, request_addr, _event_addr, mut ui) = test_machine();
        machine.bus.set_host_files(Box::new(test_theme_files()));
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 40, 30, 0);
        assert_ne!(handle, 0);
        ui.render_if_dirty(&mut machine.bus, 0);
        assert_eq!(machine.bus.display().gray_pixel(40, 41), Some(5));
        // A SET_THEME request with the id of theme test2 loads its art, even
        // though the settings file still says theme=test.
        let focus = gray_svi(8, 22, |_, _| 4);
        let unfocused = gray_svi(8, 22, |_, _| 3);
        let close = gray_svi(36, 12, |_, _| 2);
        let files = MockFiles {
            dirs: vec!["themes".to_string(), "themes/test2".to_string()],
            files: vec![
                ("settings".to_string(), b"theme=test\n".to_vec()),
                (
                    "themes/test2/manifest".to_string(),
                    b"frame_focus=f.svi 2,16,4,4\nframe_unfocused=u.svi 2,16,4,4\nclose_focus=c.svi\nclose_unfocused=c.svi\n".to_vec(),
                ),
                ("themes/test2/f.svi".to_string(), focus),
                ("themes/test2/u.svi".to_string(), unfocused),
                ("themes/test2/c.svi".to_string(), close),
            ],
            handles: Vec::new(),
        };
        machine.bus.set_host_files(Box::new(files));
        let mut words = [0u32; REQUEST_WORDS];
        set_theme_request(&mut words, &AbiTheme::default(), b"test2");
        write_request(&mut machine, request_addr, 1, &words);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        assert_eq!(ui.theme_art.id, b"test2");
        ui.render_if_dirty(&mut machine.bus, 0);
        assert_eq!(machine.bus.display().gray_pixel(40, 41), Some(4));
        // The same theme id does not reload the art.
        let focus = gray_svi(8, 22, |_, _| 13);
        let unfocused = gray_svi(8, 22, |_, _| 12);
        let close = gray_svi(36, 12, |_, _| 11);
        let files = MockFiles {
            dirs: vec!["themes".to_string(), "themes/test2".to_string()],
            files: vec![
                ("settings".to_string(), b"theme=test\n".to_vec()),
                (
                    "themes/test2/manifest".to_string(),
                    b"frame_focus=f.svi 2,16,4,4\nframe_unfocused=u.svi 2,16,4,4\nclose_focus=c.svi\nclose_unfocused=c.svi\n".to_vec(),
                ),
                ("themes/test2/f.svi".to_string(), focus),
                ("themes/test2/u.svi".to_string(), unfocused),
                ("themes/test2/c.svi".to_string(), close),
            ],
            handles: Vec::new(),
        };
        machine.bus.set_host_files(Box::new(files));
        write_request(&mut machine, request_addr, 2, &words);
        let _ = ui.service(&mut machine.bus, 0);
        ui.render_if_dirty(&mut machine.bus, 0);
        assert_eq!(machine.bus.display().gray_pixel(40, 41), Some(4));
        // An empty id drops the art and returns to the flat look.
        set_theme_request(&mut words, &AbiTheme::default(), b"");
        write_request(&mut machine, request_addr, 3, &words);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        assert!(ui.theme_art.id.is_empty());
        assert!(ui.theme_art.frames.is_none());
        // A bad theme id is rejected and leaves the theme alone.
        set_theme_request(&mut words, &AbiTheme::default(), b"bad id");
        write_request(&mut machine, request_addr, 4, &words);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 0);
    }

    #[test]
    fn service_set_theme_applies_live_and_resyncs_windows() {
        let (mut machine, request_addr, _event_addr, mut ui) = test_machine();
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 200, 100, 0);
        assert_eq!((ui.windows[0].w, ui.windows[0].h), (202, 117));
        let mut theme = AbiTheme::default();
        theme.desktop = 5;
        theme.border_w = 3;
        theme.title_h = 20;
        theme.taskbar_h = 24;
        let words16 = theme.to_words();
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::SET_THEME;
        for (index, &word) in words16.iter().enumerate() {
            words[REQUEST_HEADER_WORDS + index] = word;
        }
        write_request(&mut machine, request_addr, 1, &words);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );
        assert_eq!(ui.theme.desktop, 5);
        assert_eq!(ui.theme.border_w, 3);
        assert_eq!(ui.theme.title_h, 20);
        assert_eq!(ui.theme.taskbar_h, 24);
        assert_eq!((ui.windows[0].w, ui.windows[0].h), (206, 123));
        assert_ne!(handle, 0);
    }

    #[test]
    fn hostile_raw_requests_are_rejected_without_panic() {
        let (mut machine, request_addr, _event_addr, mut ui) = test_machine();
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 200, 100, 0);
        assert_ne!(handle, 0);
        let handles = [0, handle, handle.wrapping_add(1), 0x7fff_ffff, 0xffff_ffff];
        let mut state = 0x1234_5678_9abc_def0u64;
        let mut index = 1u32;
        // Every opcode, with random fields, bad handles and stage pointers at
        // and above the top of the RAM window.
        for opcode in 1..=31u32 {
            for scenario in 0..16u32 {
                let mut words = [0u32; REQUEST_WORDS];
                for word in words.iter_mut() {
                    state = state
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    *word = (state >> 32) as u32;
                }
                words[0] = opcode;
                words[1] = u32::MAX; // NO_APP: no app quota applies.
                words[2] = handles[(scenario as usize + opcode as usize) % handles.len()];
                if scenario % 4 == 0 {
                    words[3] = 0xffff_ffff;
                }
                if scenario % 4 == 1 {
                    words[REQUEST_HEADER_WORDS] = 0x8000_0000;
                    words[REQUEST_HEADER_WORDS + 1] = 0xffff_fff0;
                }
                write_request(&mut machine, request_addr, index, &words);
                let _ = ui.service(&mut machine.bus, 0);
                index += 1;
                assert!(ui.windows.len() < 64);
            }
        }
    }
