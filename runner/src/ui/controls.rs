use super::*;

/// Clamp a window position so a grab area stays on the desktop. At least
/// `WINDOW_GRAB` pixels of the window width and the top `WINDOW_GRAB` pixels
/// (or the whole window when it is smaller) stay between the desktop edges
/// and above the task bar. The window may hang off the left, right and bottom
/// edges, but not off the top.
pub(super) fn clamp_window_position(
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    screen_w: i32,
    usable_h: i32,
) -> (i32, i32) {
    let w = w as i32;
    let h = h as i32;
    let keep_w = WINDOW_GRAB.min(w);
    let keep_h = WINDOW_GRAB.min(h);
    let min_x = keep_w - w;
    let max_x = (screen_w - keep_w).max(min_x);
    let min_y = 0;
    let max_y = (usable_h - keep_h).max(min_y);
    (x.clamp(min_x, max_x), y.clamp(min_y, max_y))
}

pub(super) fn find_list(lists: &[ListItems], window: u32, control: u32) -> Option<&ListItems> {
    lists
        .iter()
        .find(|list| list.window == window && list.control == control)
}

/// Number of list rows that fit in a control of height `h`.
pub(super) fn list_visible_rows(h: u32) -> usize {
    (h.saturating_sub(2) / LIST_ROW_H).max(1) as usize
}

/// Height in pixels of the inside of a scroll area control.
pub(super) fn scroll_view_h(h: u32) -> u32 {
    h.saturating_sub(2)
}

/// Scrollbar geometry inside a control, relative to the control's top-left
/// corner. Has an up button, a track with a thumb and a down button.
pub(super) struct ScrollGeom {
    pub(super) up_y: i32,
    pub(super) track_y: i32,
    pub(super) track_h: u32,
    pub(super) thumb_y: i32,
    pub(super) thumb_h: u32,
    pub(super) down_y: i32,
    /// Rows for a list, or pixels for a scroll area, that fit in the view.
    pub(super) visible: u32,
    /// Largest valid scroll position.
    pub(super) max_top: u32,
}

pub(super) fn scroll_geom(h: u32, total: u32, visible: u32, top: u32) -> Option<ScrollGeom> {
    if h <= 2 || visible == 0 || total <= visible {
        return None;
    }
    let inner_h = h - 2;
    if inner_h < 2 * SCROLLBAR_BTN_H + 4 {
        return None;
    }
    let up_y = 1;
    let track_y = 1 + SCROLLBAR_BTN_H as i32;
    let track_h = inner_h - 2 * SCROLLBAR_BTN_H;
    let down_y = 1 + inner_h as i32 - SCROLLBAR_BTN_H as i32;
    let max_top = total - visible;
    let min_thumb = SCROLLBAR_MIN_THUMB.min(track_h) as u64;
    let thumb_h = ((track_h as u64 * visible as u64) / total as u64)
        .max(min_thumb)
        .min(track_h as u64) as u32;
    let track_range = track_h - thumb_h;
    let top = top.min(max_top);
    let thumb_y = if max_top > 0 {
        track_y + ((track_range as u64 * top as u64) / max_top as u64) as i32
    } else {
        track_y
    };
    Some(ScrollGeom {
        up_y,
        track_y,
        track_h,
        thumb_y,
        thumb_h,
        down_y,
        visible,
        max_top,
    })
}

pub(super) fn list_scrollbar(control: &Control, list: &ListItems) -> Option<ScrollGeom> {
    let visible = list_visible_rows(control.h) as u32;
    let total = list.items.len() as u32;
    scroll_geom(control.h, total, visible, list.top as u32)
}

pub(super) fn scroll_area_scrollbar(control: &Control, state: &ScrollAreaState) -> Option<ScrollGeom> {
    scroll_geom(
        control.h,
        state.content_h,
        scroll_view_h(control.h),
        state.top,
    )
}

pub(super) fn find_scroll(scrolls: &[ScrollAreaState], window: u32, control: u32) -> Option<&ScrollAreaState> {
    scrolls
        .iter()
        .find(|state| state.window == window && state.control == control)
}

pub(super) fn find_text_area(
    text_areas: &[TextAreaState],
    window: u32,
    control: u32,
) -> Option<&TextAreaState> {
    text_areas
        .iter()
        .find(|area| area.window == window && area.control == control)
}


/// Move a list's scroll position so the selected item stays visible.
pub(super) fn adjust_list_scroll(list: &mut ListItems, visible: usize) {
    if list.selected < list.top {
        list.top = list.selected;
    }
    if visible > 0 && list.selected >= list.top + visible {
        list.top = list.selected + 1 - visible;
    }
    let max_top = list.items.len().saturating_sub(visible);
    if list.top > max_top {
        list.top = max_top;
    }
}

pub(super) fn find_control(window: &Window, id: u32) -> Option<usize> {
    (0..CONTROL_MAX).find(|&slot| {
        let control = &window.controls[slot];
        control.used && control.id == id
    })
}

pub(super) fn free_control(window: &Window) -> Option<usize> {
    (0..CONTROL_MAX).find(|&slot| !window.controls[slot].used)
}

/// True when `control` is visible on the window active page: shared controls
/// (page 0) are always visible, others only on their page.
pub(super) fn control_visible(window: &Window, control: &Control) -> bool {
    control.page == 0 || control.page == window.active_page
}

/// Position of tab `index` inside tab control `control`, in client
/// coordinates: start x, width and the byte length of the title that fits.
/// `None` when the index is past the pages or the tab is clipped away.
pub(super) fn tab_rect(
    window: &Window,
    control: &Control,
    index: usize,
) -> Option<(i32, u32, usize)> {
    if index >= window.page_count {
        return None;
    }
    let mut x = control.x;
    let right = control.x + control.w as i32;
    for page_index in 0..=index {
        let page = &window.pages[page_index];
        let remaining = right - x;
        if remaining <= 2 * TAB_PAD as i32 {
            return None;
        }
        let cells = ((remaining - 2 * TAB_PAD as i32) / 8) as usize;
        let title = &page.title[..page.title_len];
        let prefix = truncate_utf8_cells(title, cells);
        let visible = text_cells(prefix);
        if visible == 0 {
            return None;
        }
        let w = visible as u32 * 8 + 2 * TAB_PAD;
        if page_index == index {
            return Some((x, w, prefix.len()));
        }
        x += w as i32;
    }
    None
}

/// Page id of the tab under the client point, or `None`.
pub(super) fn tab_at(
    window: &Window,
    control: &Control,
    client_x: i32,
    client_y: i32,
) -> Option<u32> {
    if client_y < control.y || client_y >= control.y + control.h as i32 {
        return None;
    }
    for index in 0..window.page_count {
        let Some((x, w, _)) = tab_rect(window, control, index) else {
            break;
        };
        if client_x >= x && client_x < x + w as i32 {
            return Some(window.pages[index].id);
        }
    }
    None
}

pub(super) fn is_container(kind: u32) -> bool {
    kind == control_kind::ROW || kind == control_kind::COLUMN
}

/// True when a control of `kind` with `flags` can take keyboard focus.
pub(super) fn control_focusable(kind: u32, flags: u32) -> bool {
    if flags & control_flag::NO_FOCUS != 0 {
        return false;
    }
    kind == control_kind::BUTTON
        || kind == control_kind::TEXT_FIELD
        || kind == control_kind::LIST
        || kind == control_kind::SCROLL_AREA
        || kind == control_kind::TEXT_AREA
        || kind == control_kind::CHECKBOX
        || kind == control_kind::RADIO
        || kind == control_kind::SLIDER
        || kind == control_kind::TERMINAL
        || kind == control_kind::TAB
}

/// Check the parent rules for control `id`. The parent must be an existing
/// row or column in the same window, cannot be `id`, and must not form a
/// cycle. A control with children cannot change to a non-container kind.
pub(super) fn parent_allowed(window: &Window, id: u32, kind: u32, parent: u32) -> bool {
    if parent > CONTROL_ID_MAX {
        return false;
    }
    if !is_container(kind)
        && (0..CONTROL_MAX).any(|slot| {
            let control = &window.controls[slot];
            control.used && control.parent == id && control.id != id
        })
    {
        return false;
    }
    if parent == 0 {
        return true;
    }
    if parent == id {
        return false;
    }
    let mut current = parent;
    for _ in 0..=CONTROL_MAX {
        if current == id {
            return false;
        }
        if current == 0 {
            return true;
        }
        let Some(slot) = find_control(window, current) else {
            return false;
        };
        let control = &window.controls[slot];
        if current == parent && !is_container(control.kind) {
            return false;
        }
        current = control.parent;
    }
    false
}

/// Apply anchor bits to free controls after a client size change from
/// `old_cw` x `old_ch` to `new_cw` x `new_ch`. Children of containers and
/// controls with anchors 0 keep their rectangles. Stretched widths and heights
/// stay at least 1; moved controls do not cross the top or left edge.
pub(super) fn apply_anchors(window: &mut Window, old_cw: u32, old_ch: u32, new_cw: u32, new_ch: u32) {
    let dx = new_cw as i32 - old_cw as i32;
    let dy = new_ch as i32 - old_ch as i32;
    for control in window.controls.iter_mut() {
        if !control.used || control.parent != 0 || control.anchors == 0 {
            continue;
        }
        let a = control.anchors;
        let left = a & anchor::LEFT != 0;
        let right = a & anchor::RIGHT != 0;
        let top = a & anchor::TOP != 0;
        let bottom = a & anchor::BOTTOM != 0;
        if left && right {
            control.w = (control.w as i32 + dx).max(1) as u32;
        } else if right {
            control.x = (control.x + dx).max(0);
        }
        if top && bottom {
            control.h = (control.h as i32 + dy).max(1) as u32;
        } else if bottom {
            control.y = (control.y + dy).max(0);
        }
    }
}

/// Recompute child rectangles for every row and column in `window`. Children
/// stack in creation order; overflow is allowed.
pub(super) fn relayout_window(window: &mut Window) {
    let mut roots: Vec<(u32, usize)> = (0..CONTROL_MAX)
        .filter(|&slot| {
            let control = &window.controls[slot];
            control.used && control.parent == 0 && is_container(control.kind)
        })
        .map(|slot| (window.controls[slot].order, slot))
        .collect();
    roots.sort_by_key(|&(order, _)| order);
    for (_, slot) in roots {
        layout_container_children(window, slot, 0);
    }
}

pub(super) fn layout_container_children(window: &mut Window, slot: usize, depth: u32) {
    if depth as usize >= CONTROL_MAX {
        return;
    }
    let control = window.controls[slot];
    if !control.used || !is_container(control.kind) {
        return;
    }
    let id = control.id;
    let is_row = control.kind == control_kind::ROW;
    let (container_x, container_y) = (control.x, control.y);
    let padding = control.padding as i32;
    let spacing = control.spacing as i32;
    let mut children: Vec<(u32, usize)> = (0..CONTROL_MAX)
        .filter(|&child| {
            let child_control = &window.controls[child];
            child_control.used && child_control.parent == id && child_control.id != id
        })
        .map(|child| (window.controls[child].order, child))
        .collect();
    children.sort_by_key(|&(order, _)| order);
    let mut cursor = if is_row {
        container_x + padding
    } else {
        container_y + padding
    };
    for (_, child) in children {
        let w = window.controls[child].w as i32;
        let h = window.controls[child].h as i32;
        if is_row {
            window.controls[child].x = cursor;
            window.controls[child].y = container_y + padding;
            cursor += w + spacing;
        } else {
            window.controls[child].x = container_x + padding;
            window.controls[child].y = cursor;
            cursor += h + spacing;
        }
        layout_container_children(window, child, depth + 1);
    }
}

/// Collect control `id` and all its descendants into `out`.
pub(super) fn collect_control_tree(window: &Window, id: u32, out: &mut Vec<u32>) {
    if out.len() >= CONTROL_MAX || out.contains(&id) {
        return;
    }
    out.push(id);
    for slot in 0..CONTROL_MAX {
        let control = &window.controls[slot];
        if control.used && control.parent == id && control.id != id {
            collect_control_tree(window, control.id, out);
        }
    }
}

/// Turn off the radios in `group`, except radio `except`.
pub(super) fn clear_radio_group(window: &mut Window, group: u32, except: u32) {
    for control in window.controls.iter_mut() {
        if control.used
            && control.kind == control_kind::RADIO
            && control.group == group
            && control.id != except
        {
            control.checked = false;
        }
    }
}
