use super::*;

fn wheel_at(
    machine: &mut sver_vm::Machine,
    ui: &mut UiService,
    x: i32,
    y: i32,
    delta: i32,
) {
    machine.bus.set_mouse(x as u32, y as u32, 0);
    machine.bus.push_wheel(delta);
    let _ = ui.service(&mut machine.bus, 0);
}

#[test]
fn wheel_scrolls_list_and_scroll_area() {
    let (mut machine, request_addr, event_addr, mut ui) = test_machine();
    let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 300, 120, 0);
    assert_ne!(handle, 0);
    // List 1 at client (8, 8), 120x50: three visible rows.
    control_request(
        &mut machine,
        request_addr,
        1,
        handle,
        control_kind::LIST,
        1,
        8,
        8,
        120,
        50,
        0,
        0,
        0,
        0,
    );
    let _ = ui.service(&mut machine.bus, 0);
    // Scroll area 2 at client (150, 8), 120x50.
    control_request(
        &mut machine,
        request_addr,
        2,
        handle,
        control_kind::SCROLL_AREA,
        2,
        150,
        8,
        120,
        50,
        0,
        0,
        0,
        0,
    );
    let _ = ui.service(&mut machine.bus, 0);
    let mut index = 3u32;
    let mut scroll = [0u32; REQUEST_WORDS];
    scroll[0] = request::CONTROL_SCROLL_SET;
    scroll[1] = 1;
    scroll[2] = handle;
    scroll[3] = 2;
    scroll[4] = 100;
    assert_eq!(
        send_request(&mut machine, &mut ui, request_addr, &mut index, scroll),
        1
    );
    assert!(ui.lists.is_empty());
    ui.lists.push(ListItems {
        window: handle,
        control: 1,
        items: (0..10).map(|i| format!("item {i}").into_bytes()).collect(),
        selected: 0,
        top: 0,
    });
    // Window at (40, 40), border 1: client starts at (41, 57).
    let list_x = 41 + 8 + 60;
    let list_y = 57 + 8 + 25;
    wheel_at(&mut machine, &mut ui, list_x, list_y, -1);
    assert_eq!(ui.lists[0].top, 3);
    wheel_at(&mut machine, &mut ui, list_x, list_y, -1);
    assert_eq!(ui.lists[0].top, 6);
    wheel_at(&mut machine, &mut ui, list_x, list_y, -1);
    assert_eq!(ui.lists[0].top, 7);
    wheel_at(&mut machine, &mut ui, list_x, list_y, -1);
    assert_eq!(ui.lists[0].top, 7);
    wheel_at(&mut machine, &mut ui, list_x, list_y, 1);
    assert_eq!(ui.lists[0].top, 4);

    // Scroll area: one notch is three 16px steps. It sends scroll events.
    let area_x = 41 + 150 + 60;
    let area_y = 57 + 8 + 25;
    wheel_at(&mut machine, &mut ui, area_x, area_y, -1);
    assert_eq!(ui.scrolls[0].top, 48);
    let event = last_event_of(&machine, event_addr, WINDOW_EVENT_SCROLL);
    assert_eq!(&event[..5], &[handle, WINDOW_EVENT_SCROLL, 2, 48, 0]);
    wheel_at(&mut machine, &mut ui, area_x, area_y, -1);
    assert_eq!(ui.scrolls[0].top, 52);
    wheel_at(&mut machine, &mut ui, area_x, area_y, 1);
    assert_eq!(ui.scrolls[0].top, 4);
}

#[test]
fn wheel_scrolls_text_area_and_terminal() {
    let (mut machine, request_addr, _event_addr, mut ui) = test_machine();
    let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 300, 160, 0);
    assert_ne!(handle, 0);
    let stage_addr = 0x8001_4000u32;
    // Text area 3 at client (8, 8), 120x50: three rows, ten lines.
    control_request(
        &mut machine,
        request_addr,
        1,
        handle,
        control_kind::TEXT_AREA,
        3,
        8,
        8,
        120,
        50,
        0,
        0,
        0,
        0,
    );
    let _ = ui.service(&mut machine.bus, 0);
    let text = b"L0\nL1\nL2\nL3\nL4\nL5\nL6\nL7\nL8\nL9";
    write_stage_text(&mut machine, stage_addr, text);
    let mut set_text = [0u32; REQUEST_WORDS];
    set_text[0] = request::CONTROL_SET_TEXT;
    set_text[1] = 1;
    set_text[2] = handle;
    set_text[3] = 3;
    set_text[4] = text.len() as u32;
    set_text[5] = stage_addr;
    set_text[6] = text_mode::REPLACE;
    let mut index = 2u32;
    assert_eq!(
        send_request(&mut machine, &mut ui, request_addr, &mut index, set_text),
        1
    );
    // Terminal 4 at client (150, 8), 140x70: four rows, twelve lines.
    control_request(
        &mut machine,
        request_addr,
        index,
        handle,
        control_kind::TERMINAL,
        4,
        150,
        8,
        140,
        70,
        0,
        0,
        0,
        0,
    );
    index += 1;
    let _ = ui.service(&mut machine.bus, 0);
    let mut output = Vec::new();
    for line in 0..12 {
        output.extend_from_slice(format!("l{line}\n").as_bytes());
    }
    assert_eq!(
        terminal_write_request(
            &mut machine,
            &mut ui,
            request_addr,
            &mut index,
            stage_addr,
            handle,
            4,
            &output,
            0
        ),
        1
    );
    let area_x = 41 + 8 + 60;
    let area_y = 57 + 8 + 25;
    wheel_at(&mut machine, &mut ui, area_x, area_y, -1);
    assert_eq!(ui.text_areas[0].top_line, 3);
    wheel_at(&mut machine, &mut ui, area_x, area_y, -1);
    assert_eq!(ui.text_areas[0].top_line, 6);
    wheel_at(&mut machine, &mut ui, area_x, area_y, -1);
    assert_eq!(ui.text_areas[0].top_line, 7);
    wheel_at(&mut machine, &mut ui, area_x, area_y, 1);
    assert_eq!(ui.text_areas[0].top_line, 4);

    // The terminal starts at the bottom; the wheel scrolls it up and back.
    let terminal_x = 41 + 150 + 70;
    let terminal_y = 57 + 8 + 35;
    let terminal = find_terminal(&ui.terminals, handle, 4).unwrap();
    assert_eq!((terminal.top_line, terminal.follow), (9, true));
    wheel_at(&mut machine, &mut ui, terminal_x, terminal_y, 1);
    let terminal = find_terminal(&ui.terminals, handle, 4).unwrap();
    assert_eq!((terminal.top_line, terminal.follow), (6, false));
    wheel_at(&mut machine, &mut ui, terminal_x, terminal_y, 1);
    let terminal = find_terminal(&ui.terminals, handle, 4).unwrap();
    assert_eq!(terminal.top_line, 3);
    wheel_at(&mut machine, &mut ui, terminal_x, terminal_y, -1);
    let terminal = find_terminal(&ui.terminals, handle, 4).unwrap();
    assert_eq!((terminal.top_line, terminal.follow), (6, false));
}

#[test]
fn wheel_scrolls_file_dialog_list_and_launcher() {
    let (mut machine, request_addr, _event_addr, mut ui) = test_machine();
    let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 200, 100, 0);
    assert_ne!(handle, 0);
    ui.file_dialogs.push(FileDialog {
        window: handle,
        kind: FILE_DIALOG_OPEN,
        title: [0; DIALOG_TITLE_MAX],
        title_len: 0,
        dir: String::new(),
        entries: (0..12)
            .map(|i| FileDialogEntry {
                name: format!("f{i}"),
                kind: FileKind::File,
            })
            .collect(),
        selected: None,
        top: 0,
        name: Vec::new(),
        caret: 0,
        anchor: 0,
        overwrite: false,
        confirm_focus: 0,
        focus: 0,
    });
    let layout = ui.file_dialog_layout(&ui.file_dialogs[0]);
    let list_x = layout.list_x + 10;
    let list_y = layout.list_y + 10;
    wheel_at(&mut machine, &mut ui, list_x, list_y, -1);
    assert_eq!(ui.file_dialogs[0].top, 3);
    wheel_at(&mut machine, &mut ui, list_x, list_y, -1);
    assert_eq!(ui.file_dialogs[0].top, 4);
    wheel_at(&mut machine, &mut ui, list_x, list_y, 1);
    assert_eq!(ui.file_dialogs[0].top, 1);
    // Outside the list the dialog is modal: the list does not scroll.
    wheel_at(&mut machine, &mut ui, 2, 2, -1);
    assert_eq!(ui.file_dialogs[0].top, 1);

    // Launcher: twenty apps give a list taller than the visible area.
    let (mut machine, _request_addr, _event_addr, table_addr) = app_test_machine();
    let ids: Vec<String> = (0..20).map(|i| format!("app{i}")).collect();
    let names: Vec<String> = (0..20).map(|i| format!("App {i}")).collect();
    let apps: Vec<(&[u8], &[u8])> = ids
        .iter()
        .zip(names.iter())
        .map(|(id, name)| (id.as_bytes(), name.as_bytes()))
        .collect();
    write_app_table(&mut machine.bus, table_addr, &apps);
    let mut ui = UiService::new();
    ui.theme.border_w = 1;
    let _ = ui.service(&mut machine.bus, 0);
    assert_eq!(ui.apps.len(), 20);
    for app in ui.apps.iter_mut() {
        app.category = CATEGORY_OTHER;
    }
    ui.toggle_launcher();
    let rows = ui.launcher_rows();
    let (x, y, w, h, _fx, _fy, _fw, _ry, _rw, _lh) = ui.launcher_geom(&rows);
    let lx = x + (w / 2) as i32;
    let ly = y + (h / 2) as i32;
    // The list shows the last twelve app rows at the end: scroll max is 9.
    wheel_at(&mut machine, &mut ui, lx, ly, -1);
    assert_eq!(ui.launcher.as_ref().unwrap().scroll, 3);
    wheel_at(&mut machine, &mut ui, lx, ly, -1);
    assert_eq!(ui.launcher.as_ref().unwrap().scroll, 6);
    wheel_at(&mut machine, &mut ui, lx, ly, -1);
    assert_eq!(ui.launcher.as_ref().unwrap().scroll, 9);
    wheel_at(&mut machine, &mut ui, lx, ly, -1);
    assert_eq!(ui.launcher.as_ref().unwrap().scroll, 9);
    wheel_at(&mut machine, &mut ui, lx, ly, 1);
    assert_eq!(ui.launcher.as_ref().unwrap().scroll, 6);
}

#[test]
fn wheel_over_app_background_queues_wheel_event() {
    let (mut machine, request_addr, event_addr, mut ui) = test_machine();
    let first = create_window_request(&mut machine, &mut ui, request_addr, 0, 120, 120, 0);
    assert_ne!(first, 0);
    let second = create_window_request(&mut machine, &mut ui, request_addr, 1, 80, 80, 0);
    assert_ne!(second, 0);
    // A button covers client (8, 8) to (48, 28) in the first window.
    control_request(
        &mut machine,
        request_addr,
        2,
        first,
        control_kind::BUTTON,
        1,
        8,
        8,
        40,
        20,
        0,
        0,
        0,
        0,
    );
    let _ = ui.service(&mut machine.bus, 0);
    // The first window is not focused. Its lower client point is outside the
    // second window and the button. One window is at (40, 40), border 1:
    // its client top is at (41, 56).
    let bx = 41 + 10;
    let by = 56 + 100;
    wheel_at(&mut machine, &mut ui, bx, by, -2);
    let event = last_event_of(&machine, event_addr, WINDOW_EVENT_WHEEL);
    assert_eq!(&event[..5], &[first, WINDOW_EVENT_WHEEL, 10, 100, -2i32 as u32]);
    // Over the button the wheel is swallowed and no new event is queued.
    let write = machine
        .bus
        .read_ram32(event_addr + (RING_WRITE as u32) * 4)
        .unwrap();
    wheel_at(&mut machine, &mut ui, 41 + 20, 57 + 15, 1);
    let after = machine
        .bus
        .read_ram32(event_addr + (RING_WRITE as u32) * 4)
        .unwrap();
    assert_eq!(after, write);
    // Over the title bar the wheel is swallowed too.
    wheel_at(&mut machine, &mut ui, 41 + 20, 41, -1);
    let after = machine
        .bus
        .read_ram32(event_addr + (RING_WRITE as u32) * 4)
        .unwrap();
    assert_eq!(after, write);
}
