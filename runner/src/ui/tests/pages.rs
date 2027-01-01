use super::*;

const STAGE: u32 = 0x8001_4000;

fn page_request(
    machine: &mut sver_vm::Machine,
    ui: &mut UiService,
    request_addr: u32,
    index: &mut u32,
    handle: u32,
    opcode: u32,
    arg0: u32,
    arg1: u32,
    data: &[u8],
) -> u32 {
    let mut words = [0u32; REQUEST_WORDS];
    words[0] = opcode;
    words[1] = 1;
    words[2] = handle;
    words[3] = arg0;
    words[4] = arg1;
    for (offset, &byte) in data.iter().enumerate() {
        words[REQUEST_HEADER_WORDS + offset / 4] |= (byte as u32) << ((offset % 4) * 8);
    }
    write_request(machine, request_addr, *index, &words);
    *index += 1;
    let _ = ui.service(&mut machine.bus, 0);
    machine
        .bus
        .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
        .unwrap()
}

fn page_create(
    machine: &mut sver_vm::Machine,
    ui: &mut UiService,
    request_addr: u32,
    index: &mut u32,
    handle: u32,
    page: u32,
    title: &[u8],
) -> u32 {
    page_request(
        machine,
        ui,
        request_addr,
        index,
        handle,
        request::PAGE_CREATE,
        page,
        title.len() as u32,
        title,
    )
}

#[allow(clippy::too_many_arguments)]
fn set_control(
    machine: &mut sver_vm::Machine,
    ui: &mut UiService,
    request_addr: u32,
    index: &mut u32,
    handle: u32,
    kind: u32,
    id: u32,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    page: u32,
    label: &[u8],
) -> u32 {
    write_stage_text(machine, STAGE, label);
    let mut words = [0u32; REQUEST_WORDS];
    words[0] = request::CONTROL_SET;
    words[1] = 1;
    words[2] = handle;
    words[3] = ((label.len() as u32) << 16) | kind;
    words[4] = id;
    words[5] = ((y as u32) << 16) | x as u32;
    words[6] = ((h as u32) << 16) | w as u32;
    words[REQUEST_HEADER_WORDS] = STAGE;
    words[CONTROL_SET_PAGE_WORD] = page;
    write_request(machine, request_addr, *index, &words);
    *index += 1;
    let _ = ui.service(&mut machine.bus, 0);
    machine
        .bus
        .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
        .unwrap()
}

#[allow(clippy::too_many_arguments)]
fn child_control(
    machine: &mut sver_vm::Machine,
    ui: &mut UiService,
    request_addr: u32,
    index: &mut u32,
    handle: u32,
    kind: u32,
    id: u32,
    parent: u32,
    page: u32,
) -> u32 {
    let mut words = [0u32; REQUEST_WORDS];
    words[0] = request::CONTROL_SET;
    words[1] = 1;
    words[2] = handle;
    words[3] = kind;
    words[4] = id;
    words[5] = 0;
    words[6] = (16u32 << 16) | 40;
    words[REQUEST_HEADER_WORDS] = STAGE;
    words[CONTROL_SET_PARENT_WORD] = parent;
    words[CONTROL_SET_PAGE_WORD] = page;
    write_request(machine, request_addr, *index, &words);
    *index += 1;
    let _ = ui.service(&mut machine.bus, 0);
    machine
        .bus
        .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
        .unwrap()
}

fn set_text(
    machine: &mut sver_vm::Machine,
    ui: &mut UiService,
    request_addr: u32,
    index: &mut u32,
    handle: u32,
    id: u32,
    text: &[u8],
) -> u32 {
    write_stage_text(machine, STAGE, text);
    let mut words = [0u32; REQUEST_WORDS];
    words[0] = request::CONTROL_SET_TEXT;
    words[1] = 1;
    words[2] = handle;
    words[3] = id;
    words[4] = text.len() as u32;
    words[5] = STAGE;
    words[6] = text_mode::REPLACE;
    write_request(machine, request_addr, *index, &words);
    *index += 1;
    let _ = ui.service(&mut machine.bus, 0);
    machine
        .bus
        .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
        .unwrap()
}

fn get_text(
    machine: &mut sver_vm::Machine,
    ui: &mut UiService,
    request_addr: u32,
    index: &mut u32,
    handle: u32,
    id: u32,
) -> String {
    let mut words = [0u32; REQUEST_WORDS];
    words[0] = request::CONTROL_GET_TEXT;
    words[1] = 1;
    words[2] = handle;
    words[3] = id;
    words[4] = 255;
    words[5] = STAGE;
    write_request(machine, request_addr, *index, &words);
    *index += 1;
    let _ = ui.service(&mut machine.bus, 0);
    let count = machine
        .bus
        .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
        .unwrap() as usize;
    let bytes = stage_bytes(machine, STAGE, count);
    String::from_utf8_lossy(&bytes).into_owned()
}

fn list_add(
    machine: &mut sver_vm::Machine,
    ui: &mut UiService,
    request_addr: u32,
    index: &mut u32,
    handle: u32,
    id: u32,
    text: &[u8],
) -> u32 {
    write_stage_text(machine, STAGE, text);
    let mut words = [0u32; REQUEST_WORDS];
    words[0] = request::CONTROL_LIST_ADD;
    words[1] = 1;
    words[2] = handle;
    words[3] = id;
    words[4] = text.len() as u32;
    words[5] = STAGE;
    write_request(machine, request_addr, *index, &words);
    *index += 1;
    let _ = ui.service(&mut machine.bus, 0);
    machine
        .bus
        .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
        .unwrap()
}

fn click_control(machine: &mut sver_vm::Machine, ui: &mut UiService, client_x: i32, client_y: i32) {
    use sver_vm::input::mouse_button;
    let window = ui.windows[0];
    let sx = (window.client_left(&ui.theme) + client_x) as u32;
    let sy = (window.client_top(&ui.theme) + client_y) as u32;
    machine.bus.set_mouse(sx, sy, mouse_button::LEFT);
    machine.bus.push_mouse_sample(sx, sy, mouse_button::LEFT);
    let _ = ui.service(&mut machine.bus, 0);
    machine.bus.set_mouse(sx, sy, 0);
    machine.bus.push_mouse_sample(sx, sy, 0);
    let _ = ui.service(&mut machine.bus, 0);
}

#[test]
fn page_requests_and_limits() {
    let (mut machine, req, _event, mut ui) = test_machine();
    let handle = create_window_request(&mut machine, &mut ui, req, 0, 240, 160, 0);
    assert_ne!(handle, 0);
    let mut index = 1u32;

    // Page 0, page 33 and a 32-byte title are rejected.
    assert_eq!(
        page_create(&mut machine, &mut ui, req, &mut index, handle, 0, b"Zero"),
        0
    );
    assert_eq!(
        page_create(&mut machine, &mut ui, req, &mut index, handle, 33, b"High"),
        0
    );
    let long_title = [b'T'; 32];
    assert_eq!(
        page_create(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            1,
            &long_title
        ),
        0
    );
    assert_eq!(
        page_create(&mut machine, &mut ui, req, &mut index, handle, 1, b""),
        0
    );

    // The first page created becomes active.
    assert_eq!(
        page_create(&mut machine, &mut ui, req, &mut index, handle, 4, b"Four"),
        1
    );
    assert_eq!(ui.windows[0].active_page, 4);
    assert_eq!(
        page_create(&mut machine, &mut ui, req, &mut index, handle, 2, b"Two"),
        1
    );
    assert_eq!(
        page_create(&mut machine, &mut ui, req, &mut index, handle, 4, b"Dup"),
        0
    );
    assert_eq!(ui.windows[0].page_count, 2);
    assert_eq!(ui.windows[0].pages[0].id, 4);
    assert_eq!(ui.windows[0].pages[1].id, 2);

    // All 32 pages fit, then create fails.
    for page in 1..=32u32 {
        if page == 2 || page == 4 {
            continue;
        }
        let title = [b'A' + (page % 26) as u8];
        assert_eq!(
            page_create(&mut machine, &mut ui, req, &mut index, handle, page, &title),
            1
        );
    }
    assert_eq!(ui.windows[0].page_count, PAGE_MAX);
    assert_eq!(
        page_create(&mut machine, &mut ui, req, &mut index, handle, 3, b"X"),
        0
    );

    // Set and title.
    assert_eq!(
        page_set(&mut machine, &mut ui, req, &mut index, handle, 2),
        1
    );
    assert_eq!(ui.windows[0].active_page, 2);
    assert_eq!(
        page_set(&mut machine, &mut ui, req, &mut index, handle, 33),
        0
    );
    assert_eq!(
        page_set(&mut machine, &mut ui, req, &mut index, handle, 0),
        1
    );
    assert_eq!(ui.windows[0].active_page, 0);
    assert_eq!(
        page_request(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            request::PAGE_SET_TITLE,
            2,
            3,
            b"New"
        ),
        1
    );
    let page_two = ui.windows[0].page_index(2).unwrap();
    assert_eq!(&ui.windows[0].pages[page_two].title[..3], b"New");
    assert_eq!(
        page_request(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            request::PAGE_SET_TITLE,
            33,
            1,
            b"N"
        ),
        0
    );

    // Remove the active page picks the next one, then the previous, then 0.
    assert_eq!(
        page_request(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            request::PAGE_REMOVE,
            4,
            0,
            &[]
        ),
        1
    );
    assert_eq!(ui.windows[0].page_count, PAGE_MAX - 1);
    assert_eq!(
        page_request(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            request::PAGE_REMOVE,
            33,
            0,
            &[]
        ),
        0
    );
    assert_eq!(
        page_set(&mut machine, &mut ui, req, &mut index, handle, 2),
        1
    );
    assert_eq!(
        page_request(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            request::PAGE_REMOVE,
            2,
            0,
            &[]
        ),
        1
    );
    // Page 2 was first in creation order; the next page is 1.
    assert_eq!(ui.windows[0].active_page, 1);
    assert_eq!(
        page_request(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            request::PAGE_REMOVE,
            1,
            0,
            &[]
        ),
        1
    );
    assert_eq!(ui.windows[0].active_page, 3);
    for page in (3..=32u32).filter(|&page| page != 4) {
        assert_eq!(
            page_request(
                &mut machine,
                &mut ui,
                req,
                &mut index,
                handle,
                request::PAGE_REMOVE,
                page,
                0,
                &[]
            ),
            1
        );
    }
    assert_eq!(ui.windows[0].page_count, 0);
    assert_eq!(ui.windows[0].active_page, 0);
}

fn page_set(
    machine: &mut sver_vm::Machine,
    ui: &mut UiService,
    request_addr: u32,
    index: &mut u32,
    handle: u32,
    page: u32,
) -> u32 {
    page_request(
        machine,
        ui,
        request_addr,
        index,
        handle,
        request::PAGE_SET,
        page,
        0,
        &[],
    )
}

#[test]
fn pages_hide_controls_and_keep_state() {
    let (mut machine, req, event, mut ui) = test_machine();
    let handle = create_window_request(&mut machine, &mut ui, req, 0, 240, 160, 0);
    assert_ne!(handle, 0);
    let mut index = 1u32;
    assert_eq!(
        page_create(&mut machine, &mut ui, req, &mut index, handle, 1, b"One"),
        1
    );
    assert_eq!(
        page_create(&mut machine, &mut ui, req, &mut index, handle, 2, b"Two"),
        1
    );
    assert_eq!(
        page_create(&mut machine, &mut ui, req, &mut index, handle, 3, b"Three"),
        1
    );

    // Unknown page is rejected.
    assert_eq!(
        set_control(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            control_kind::LABEL,
            9,
            8,
            130,
            80,
            16,
            9,
            b"Bad"
        ),
        0
    );
    assert_eq!(
        set_control(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            control_kind::LABEL,
            1,
            8,
            130,
            80,
            16,
            0,
            b"Shared"
        ),
        1
    );
    assert_eq!(
        set_control(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            control_kind::TEXT_FIELD,
            10,
            8,
            100,
            80,
            18,
            1,
            b""
        ),
        1
    );
    assert_eq!(
        set_control(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            control_kind::BUTTON,
            11,
            8,
            40,
            60,
            20,
            1,
            b"One"
        ),
        1
    );
    assert_eq!(
        set_control(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            control_kind::BUTTON,
            20,
            8,
            60,
            60,
            20,
            2,
            b"Two"
        ),
        1
    );
    assert_eq!(
        set_control(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            control_kind::LIST,
            21,
            100,
            60,
            90,
            60,
            2,
            b""
        ),
        1
    );
    assert_eq!(
        set_control(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            control_kind::ROW,
            30,
            8,
            20,
            120,
            20,
            1,
            b""
        ),
        1
    );
    // A child inherits the container page; a different page is rejected.
    assert_eq!(
        child_control(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            control_kind::LABEL,
            31,
            30,
            2
        ),
        0
    );
    assert_eq!(
        child_control(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            control_kind::LABEL,
            31,
            30,
            0
        ),
        1
    );
    assert_eq!(
        child_control(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            control_kind::LABEL,
            32,
            30,
            1
        ),
        1
    );
    let row_child = find_control(&ui.windows[0], 31).unwrap();
    assert_eq!(ui.windows[0].controls[row_child].page, 1);

    // Page 1 active: shared, page 1 and the row children are visible.
    let roles = |ui: &UiService| -> Vec<u32> {
        ui.snapshot()[0]
            .controls
            .iter()
            .map(|control| control.id)
            .collect()
    };
    assert_eq!(roles(&ui), [1, 10, 11, 30, 31, 32]);
    assert_eq!(
        page_set(&mut machine, &mut ui, req, &mut index, handle, 2),
        1
    );
    assert_eq!(roles(&ui), [1, 20, 21]);
    assert_eq!(
        page_set(&mut machine, &mut ui, req, &mut index, handle, 3),
        1
    );
    assert_eq!(roles(&ui), [1]);

    // A hidden control cannot take focus; a visible one can.
    assert_eq!(
        page_request(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            request::CONTROL_FOCUS,
            20,
            0,
            &[]
        ),
        0
    );
    assert_eq!(
        page_request(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            request::CONTROL_FOCUS,
            1,
            0,
            &[]
        ),
        0
    );
    assert_eq!(
        page_set(&mut machine, &mut ui, req, &mut index, handle, 1),
        1
    );
    assert_eq!(
        page_request(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            request::CONTROL_FOCUS,
            10,
            0,
            &[]
        ),
        1
    );
    assert_eq!(ui.windows[0].focus_control, 10);
    // Focus step skips hidden controls: page 1 has the text field and button 11.
    ui.focus_step(0, false);
    assert_eq!(ui.windows[0].focus_control, 11);

    // State is kept across page changes.
    assert_eq!(
        set_text(&mut machine, &mut ui, req, &mut index, handle, 10, b"kept"),
        1
    );
    assert_eq!(
        list_add(&mut machine, &mut ui, req, &mut index, handle, 21, b"item"),
        1
    );
    assert_eq!(
        page_set(&mut machine, &mut ui, req, &mut index, handle, 2),
        1
    );
    // The hidden text field is no longer focused.
    assert_eq!(ui.windows[0].focus_control, 0);
    // Hidden page 2 control takes focus; focus step stays on the page.
    assert_eq!(
        page_request(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            request::CONTROL_FOCUS,
            20,
            0,
            &[]
        ),
        1
    );
    ui.focus_step(0, false);
    assert_eq!(ui.windows[0].focus_control, 21);
    ui.focus_step(0, false);
    assert_eq!(ui.windows[0].focus_control, 20);
    // A hidden control is not clickable: clicking page 1's button on page 2 does nothing.
    let before = event_count(&machine, event, WINDOW_EVENT_PRESS);
    click_control(&mut machine, &mut ui, 10, 45);
    assert_eq!(event_count(&machine, event, WINDOW_EVENT_PRESS), before);
    assert_eq!(ui.windows[0].focus_control, 20);

    assert_eq!(
        page_set(&mut machine, &mut ui, req, &mut index, handle, 1),
        1
    );
    assert_eq!(
        get_text(&mut machine, &mut ui, req, &mut index, handle, 10),
        "kept"
    );
    assert_eq!(roles(&ui), [1, 10, 11, 30, 31, 32]);
    assert_eq!(
        page_set(&mut machine, &mut ui, req, &mut index, handle, 2),
        1
    );
    assert_eq!(
        ui.snapshot()[0].controls[2].list.as_ref().unwrap().items,
        ["item"]
    );

    // Removing a page removes its controls and their state.
    assert_eq!(
        page_request(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            request::PAGE_REMOVE,
            2,
            0,
            &[]
        ),
        1
    );
    assert!(find_control(&ui.windows[0], 20).is_none());
    assert!(find_control(&ui.windows[0], 21).is_none());
    assert_eq!(ui.windows[0].active_page, 3);
    assert!(ui.lists.iter().all(|list| list.control != 21));
    assert_eq!(roles(&ui), [1]);
}

#[test]
fn tab_control_click_and_keys_change_page() {
    let (mut machine, req, event, mut ui) = test_machine();
    let handle = create_window_request(&mut machine, &mut ui, req, 0, 240, 160, 0);
    assert_ne!(handle, 0);
    let mut index = 1u32;

    // Tab control with no pages ignores clicks.
    assert_eq!(
        set_control(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            control_kind::TAB,
            5,
            8,
            8,
            200,
            20,
            0,
            b""
        ),
        1
    );
    click_control(&mut machine, &mut ui, 12, 12);
    assert_eq!(event_count(&machine, event, WINDOW_EVENT_PAGE), 0);

    assert_eq!(
        page_create(&mut machine, &mut ui, req, &mut index, handle, 1, b"One"),
        1
    );
    assert_eq!(
        page_create(&mut machine, &mut ui, req, &mut index, handle, 2, b"Two"),
        1
    );
    assert_eq!(
        page_create(&mut machine, &mut ui, req, &mut index, handle, 3, b"Three"),
        1
    );
    // Tab is not a list: list and text calls are rejected.
    assert_eq!(
        list_add(&mut machine, &mut ui, req, &mut index, handle, 5, b"x"),
        0
    );
    let tab_slot = find_control(&ui.windows[0], 5).unwrap();
    assert_eq!(ui.windows[0].controls[tab_slot].page, 0);
    assert_eq!(ui.snapshot()[0].controls[0].role, "tab");

    // Tabs: "One" 8..44, "Two" 44..80, "Three" 80..132.
    click_control(&mut machine, &mut ui, 10, 18);
    assert_eq!(ui.windows[0].active_page, 1);
    assert_eq!(event_count(&machine, event, WINDOW_EVENT_PAGE), 0);
    click_control(&mut machine, &mut ui, 50, 18);
    assert_eq!(ui.windows[0].active_page, 2);
    let page_event = last_event_of(&machine, event, WINDOW_EVENT_PAGE);
    assert_eq!(page_event, [handle, WINDOW_EVENT_PAGE, 2, 5, 0]);
    assert_eq!(ui.windows[0].focus_control, 5);
    // Click on the active tab does nothing.
    click_control(&mut machine, &mut ui, 50, 18);
    assert_eq!(event_count(&machine, event, WINDOW_EVENT_PAGE), 1);

    // Keys: Left, Right, Home, End.
    push_key(
        &mut machine,
        &mut ui,
        sver_vm::input::key_event(0, sver_vm::input::key_code::LEFT, 0),
    );
    assert_eq!(ui.windows[0].active_page, 1);
    assert_eq!(
        last_event_of(&machine, event, WINDOW_EVENT_PAGE)[2..4],
        [1, 5]
    );
    push_key(
        &mut machine,
        &mut ui,
        sver_vm::input::key_event(0, sver_vm::input::key_code::LEFT, 0),
    );
    assert_eq!(ui.windows[0].active_page, 1);
    assert_eq!(event_count(&machine, event, WINDOW_EVENT_PAGE), 2);
    push_key(
        &mut machine,
        &mut ui,
        sver_vm::input::key_event(0, sver_vm::input::key_code::END, 0),
    );
    assert_eq!(ui.windows[0].active_page, 3);
    push_key(
        &mut machine,
        &mut ui,
        sver_vm::input::key_event(0, sver_vm::input::key_code::HOME, 0),
    );
    assert_eq!(ui.windows[0].active_page, 1);
    push_key(
        &mut machine,
        &mut ui,
        sver_vm::input::key_event(0, sver_vm::input::key_code::RIGHT, 0),
    );
    assert_eq!(ui.windows[0].active_page, 2);
    assert_eq!(event_count(&machine, event, WINDOW_EVENT_PAGE), 5);

    // The app's own page_set sends no event; a title change redraws the strip.
    assert_eq!(
        page_set(&mut machine, &mut ui, req, &mut index, handle, 3),
        1
    );
    assert_eq!(event_count(&machine, event, WINDOW_EVENT_PAGE), 5);
    assert_eq!(
        page_request(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            request::PAGE_SET_TITLE,
            1,
            3,
            b"Uno"
        ),
        1
    );
    assert_eq!(ui.windows[0].pages[0].title_len, 3);

    // A NO_FOCUS tab changes page on click but does not take focus.
    assert_eq!(
        set_control(
            &mut machine,
            &mut ui,
            req,
            &mut index,
            handle,
            control_kind::TAB | control_flag::NO_FOCUS,
            6,
            8,
            30,
            200,
            20,
            0,
            b""
        ),
        1
    );
    click_control(&mut machine, &mut ui, 50, 18);
    assert_eq!(ui.windows[0].active_page, 2);
    assert_eq!(ui.windows[0].focus_control, 5);
    // Tab focus order includes visible tab controls.
    assert_eq!(
        ui.windows[0].controls[find_control(&ui.windows[0], 6).unwrap()].flags
            & control_flag::NO_FOCUS,
        control_flag::NO_FOCUS
    );
}
