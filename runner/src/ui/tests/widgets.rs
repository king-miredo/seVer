use super::*;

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
    fn service_file_dialog_start_folder_and_fallback() {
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
                "themes".to_string(),
                "themes/classic".to_string(),
            ],
            files: Vec::new(),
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
                              start: &[u8]|
         -> u32 {
            let title = b"Open";
            let app_id = b"editor";
            let mut data = Vec::new();
            data.extend_from_slice(title);
            data.extend_from_slice(app_id);
            data.extend_from_slice(start);
            write_stage_text(machine, stage_addr, &data);
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::FILE_DIALOG;
            words[1] = 1;
            words[2] = handle;
            words[3] = FILE_DIALOG_OPEN;
            words[4] = title.len() as u32;
            words[5] = app_id.len() as u32;
            words[6] = start.len() as u32;
            words[REQUEST_HEADER_WORDS] = stage_addr;
            write_request(machine, request_addr, *index, &words);
            *index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            reply_value(machine, request_addr)
        };
        let close_dialog = |machine: &mut Machine, ui: &mut UiService| {
            push_key(machine, ui, key_event(0, key_code::ESCAPE, 0));
        };

        // A valid start folder is used.
        assert_eq!(dialog_request(&mut machine, &mut ui, &mut req_index, b"themes"), 1);
        assert_eq!(ui.file_dialogs.len(), 1);
        assert_eq!(ui.file_dialogs[0].dir, "themes");
        close_dialog(&mut machine, &mut ui);
        assert!(ui.file_dialogs.is_empty());

        // Empty, missing and unsafe start folders fall back to apps/<id>.
        for start in [&b""[..], &b"missing"[..], &b"../themes"[..], &b"themes/"[..]] {
            assert_eq!(dialog_request(&mut machine, &mut ui, &mut req_index, start), 1);
            assert_eq!(ui.file_dialogs[0].dir, "apps/editor");
            close_dialog(&mut machine, &mut ui);
        }

        // A start folder over the path limit is rejected.
        let long = [b'a'; 256];
        assert_eq!(dialog_request(&mut machine, &mut ui, &mut req_index, &long), 0);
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

