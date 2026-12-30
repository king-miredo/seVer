use super::*;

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
        // Output trimming keeps at most TERMINAL_TEXT_MAX bytes and drops whole lines.
        let mut lines = Vec::new();
        let line_count = TERMINAL_TEXT_MAX / 100;
        for _ in 0..line_count {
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
    fn terminal_input_edits_return_the_view_to_the_bottom() {
        use sver_vm::input::{key_code, key_event};
        let (mut machine, request_addr, _event_addr, mut ui) = test_machine();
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
        let mut focus = [0u32; REQUEST_WORDS];
        focus[0] = request::CONTROL_FOCUS;
        focus[1] = 1;
        focus[2] = handle;
        focus[3] = 1;
        assert_eq!(
            send_request(&mut machine, &mut ui, request_addr, &mut req_index, focus),
            1
        );
        let mut output = Vec::new();
        for line in 0..20 {
            output.extend_from_slice(format!("line {line}\n").as_bytes());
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
                &output,
                0
            ),
            1
        );
        let bottom = |ui: &UiService| -> usize {
            let terminal = find_terminal(&ui.terminals, handle, 1).unwrap();
            text_area_line_count(&terminal.combined(), text_area_cols(320)).saturating_sub(text_area_rows(140))
        };
        assert!(bottom(&ui) > 0);
        let scroll_up = |machine: &mut sver_vm::Machine, ui: &mut UiService| {
            push_key(machine, ui, key_event(0, key_code::PAGE_UP, 0));
            let terminal = find_terminal(&ui.terminals, handle, 1).unwrap();
            assert!(!terminal.follow);
            assert!(terminal.top_line < bottom(ui));
        };
        for event in [
            key_event(b'a' as u32, 0, 0),
            key_event(0, key_code::BACKSPACE, 0),
            key_event(0, key_code::DELETE, 0),
            key_event(0, key_code::LEFT, 0),
            key_event(0, key_code::RIGHT, 0),
            key_event(0, key_code::HOME, 0),
            key_event(0, key_code::END, 0),
            key_event(0, key_code::UP, 0),
            key_event(0, key_code::DOWN, 0),
        ] {
            scroll_up(&mut machine, &mut ui);
            push_key(&mut machine, &mut ui, event);
            let terminal = find_terminal(&ui.terminals, handle, 1).unwrap();
            assert!(terminal.follow);
            assert_eq!(terminal.top_line, bottom(&ui));
        }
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

