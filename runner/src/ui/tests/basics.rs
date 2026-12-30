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

        // Shrink the screen to 200x150. The window is 202x117 at (40,40).
        // The grab rule keeps a 24x24 area on screen: x may be from -178 to
        // 176 and y from 0 to (150 - 16) - 24 = 110, so the position stays.
        machine
            .bus
            .write32(sver_vm::DISPLAY_SIZE_SET, (150 << 16) | 200)
            .unwrap();
        assert!(ui.service(&mut machine.bus, 0));
        let after = ui.snapshot();
        assert_eq!((after[0].x, after[0].y), (40, 40));
        assert_eq!(machine.bus.display().width(), 200);
        assert_eq!(machine.bus.display().height(), 150);
        // The desktop is redrawn at the new size: the task bar spans 200 px.
        ui.render_if_dirty(&mut machine.bus, 0);
        assert_eq!(machine.bus.display().gray_pixel(199, 149), Some(11));
    }

