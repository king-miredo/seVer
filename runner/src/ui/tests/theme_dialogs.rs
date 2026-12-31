use super::*;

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
    fn window_drag_keeps_grab_area_on_screen() {
        let (mut machine, request_addr, _event_addr, mut ui) = test_machine();
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 200, 100, 0);
        assert_ne!(handle, 0);
        // Outer 202x117 at (40,40): x may be -178..616, y 0..320 on a
        // 640x360 desktop with a 16px task bar.
        assert_eq!(
            clamp_window_position(-500, 400, 202, 117, 640, 344),
            (-178, 320)
        );
        assert_eq!(
            clamp_window_position(800, -50, 202, 117, 640, 344),
            (616, 0)
        );
        // A window smaller than 24 px stays fully on screen.
        assert_eq!(clamp_window_position(-10, 400, 20, 10, 640, 344), (0, 334));
        // Drag right to the limit: 24 px stay visible on the right.
        drag_mouse(&mut machine, &mut ui, (50, 50), (639, 50));
        assert_eq!(ui.windows[0].x, 616);
        // Drag left: the window hangs off the left edge.
        drag_mouse(&mut machine, &mut ui, (630, 50), (0, 50));
        assert_eq!((ui.windows[0].x, ui.windows[0].y), (-14, 40));
        // Drag up: the top edge cannot go above the desktop.
        drag_mouse(&mut machine, &mut ui, (10, 50), (10, 0));
        assert_eq!(ui.windows[0].y, 0);
        // Drag down: the top 24 px stay above the task bar.
        drag_mouse(&mut machine, &mut ui, (10, 8), (10, 359));
        assert_eq!(ui.windows[0].y, 320);
    }

    #[test]
    fn default_theme_is_classic_and_missing_folder_falls_back_flat() {
        let (mut machine, _request_addr, _event_addr, mut ui) = test_machine();
        // No settings file: the default theme is classic. A missing folder
        // keeps the flat look.
        machine.bus.set_host_files(Box::new(MockFiles {
            dirs: Vec::new(),
            files: Vec::new(),
            handles: Vec::new(),
        }));
        ui.load_theme(&mut machine.bus);
        assert_eq!(ui.theme_art.id, b"classic");
        assert!(ui.theme_art.frames.is_none());
        assert!(ui.theme.frame.is_none());
        // With the classic folder present, its art loads.
        let mut files = test_theme_files();
        files.files.retain(|(name, _)| name != "settings");
        files.dirs.push("themes/classic".to_string());
        for (name, _) in files.files.iter_mut() {
            if let Some(rest) = name.strip_prefix("themes/test/") {
                *name = format!("themes/classic/{rest}");
            }
        }
        machine.bus.set_host_files(Box::new(files));
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        ui.load_theme(&mut machine.bus);
        assert_eq!(ui.theme_art.id, b"classic");
        assert!(ui.theme_art.frames.is_some());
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
    fn resize_adjusts_terminal_text_area_list_and_scroll_view() {
        let (mut machine, request_addr, event_addr, mut ui) = test_machine();
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 300, 160, 0);
        assert_ne!(handle, 0);
        let anchors = anchor::LEFT | anchor::RIGHT | anchor::TOP | anchor::BOTTOM;
        let set = |machine: &mut sver_vm::Machine,
                   ui: &mut UiService,
                   index: u32,
                   kind: u32,
                   id: u32,
                   y: u16,
                   h: u16| {
            control_request(
                machine,
                request_addr,
                index,
                handle,
                kind,
                id,
                8,
                y,
                200,
                h,
                0,
                0,
                0,
                anchors,
            );
            let _ = ui.service(&mut machine.bus, 0);
        };
        set(&mut machine, &mut ui, 1, control_kind::TERMINAL, 1, 8, 50);
        set(&mut machine, &mut ui, 2, control_kind::TEXT_AREA, 2, 8, 50);
        set(&mut machine, &mut ui, 3, control_kind::LIST, 3, 8, 50);
        set(&mut machine, &mut ui, 4, control_kind::SCROLL_AREA, 4, 8, 50);
        let mut terminal = TerminalState::new(handle, 1);
        terminal.output = (0..12).map(|i| format!("l{i}\n")).collect::<String>().into_bytes();
        terminal.follow = true;
        adjust_terminal_scroll(&mut terminal, text_area_rows(50), text_area_cols(200));
        assert_eq!(terminal.top_line, 10);
        ui.terminals.push(terminal);
        let text = (0..10).map(|i| format!("L{i}\n")).collect::<String>().into_bytes();
        let mut area = TextAreaState {
            window: handle,
            control: 2,
            caret: text.len(),
            anchor: text.len(),
            top_line: 7,
            text,
        };
        adjust_text_area_scroll(&mut area, text_area_rows(50), text_area_cols(200));
        assert_eq!(area.top_line, 8);
        ui.text_areas.push(area);
        let mut list = ListItems {
            window: handle,
            control: 3,
            items: (0..10).map(|i| format!("item {i}").into_bytes()).collect(),
            selected: 9,
            top: 0,
        };
        adjust_list_scroll(&mut list, list_visible_rows(50));
        assert_eq!(list.top, 7);
        ui.lists.push(list);
        ui.scrolls.push(ScrollAreaState {
            window: handle,
            control: 4,
            content_h: 100,
            top: 50,
        });
        // Growing the client by 60 px grows every anchored control.
        ui.apply_client_size(&mut machine.bus, event_addr, 0, 40, 40, 300, 220);
        assert_eq!(ui.terminals[0].top_line, 7);
        assert_eq!(ui.terminals[0].follow, true);
        assert_eq!(ui.text_areas[0].top_line, 5);
        assert_eq!(ui.lists[0].top, 4);
        assert_eq!(ui.scrolls[0].top, 0);
        // Shrinking returns to the bottom and keeps the list selection in view.
        ui.apply_client_size(&mut machine.bus, event_addr, 0, 40, 40, 300, 160);
        assert_eq!(ui.terminals[0].top_line, 10);
        assert_eq!(ui.text_areas[0].top_line, 8);
        assert_eq!(ui.lists[0].top, 7);
        assert_eq!(ui.scrolls[0].top, 0);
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
        // A preview request (arg1 = 1) reloads the same theme id from disk.
        words[4] = 1;
        write_request(&mut machine, request_addr, 3, &words);
        let _ = ui.service(&mut machine.bus, 0);
        ui.render_if_dirty(&mut machine.bus, 0);
        assert_eq!(machine.bus.display().gray_pixel(40, 41), Some(13));
        words[4] = 0;
        // An empty id drops the art and returns to the flat look.
        set_theme_request(&mut words, &AbiTheme::default(), b"");
        write_request(&mut machine, request_addr, 4, &words);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        assert!(ui.theme_art.id.is_empty());
        assert!(ui.theme_art.frames.is_none());
        // A bad theme id is rejected and leaves the theme alone.
        set_theme_request(&mut words, &AbiTheme::default(), b"bad id");
        write_request(&mut machine, request_addr, 5, &words);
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
