use super::*;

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

