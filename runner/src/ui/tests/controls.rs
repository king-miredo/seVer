use super::*;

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

