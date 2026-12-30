use super::*;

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

    #[test]
    fn service_answers_host_fullscreen_and_stores_fullscreen_requests() {
        use sver_vm::Machine;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        let length = info_query(
            &mut machine,
            &mut ui,
            request_addr,
            stage_addr,
            0,
            b"host.fullscreen",
            255,
        );
        assert_eq!(length, 1);
        assert_eq!(&stage_bytes(&machine, stage_addr, 1)[..], b"0");
        machine.bus.set_host_fullscreen(true);
        let length = info_query(
            &mut machine,
            &mut ui,
            request_addr,
            stage_addr,
            1,
            b"host.fullscreen",
            255,
        );
        assert_eq!(length, 1);
        assert_eq!(&stage_bytes(&machine, stage_addr, 1)[..], b"1");
        // SET_FULLSCREEN accepts 0 and 1, rejects other values, and stores
        // the requested state for the runner poll.
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::SET_FULLSCREEN;
        words[3] = 0;
        write_request(&mut machine, request_addr, 2, &words);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );
        assert_eq!(ui.take_fullscreen_request(), Some(false));
        words[3] = 1;
        write_request(&mut machine, request_addr, 3, &words);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(ui.take_fullscreen_request(), Some(true));
        words[3] = 2;
        write_request(&mut machine, request_addr, 4, &words);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            0
        );
        assert_eq!(ui.take_fullscreen_request(), None);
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

