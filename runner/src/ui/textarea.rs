use super::*;

/// Visible text columns of a text area control. The right edge always
/// reserves room for the scrollbar so text does not reflow.
pub(super) fn text_area_cols(w: u32) -> usize {
    (w.saturating_sub(2 + 2 * TEXT_AREA_PAD + SCROLLBAR_W) / 8).max(1) as usize
}

/// Display rows of text area text after soft wrap at `cols` cells. Each row is
/// a byte range without the line break. Empty text has one empty row.
pub(super) fn text_area_display_rows(text: &[u8], cols: usize) -> Vec<(usize, usize)> {
    let cols = cols.max(1);
    let mut rows = Vec::new();
    let mut line_start = 0usize;
    loop {
        let line_end = match text[line_start..].iter().position(|&byte| byte == b'\n') {
            Some(offset) => line_start + offset,
            None => text.len(),
        };
        let mut row_start = line_start;
        let mut cells = 0usize;
        let mut index = line_start;
        while index < line_end {
            let next = next_char_boundary(&text[..line_end], index);
            let width = if text[index] == b'\t' {
                tab_stop(cells) - cells
            } else {
                text_cells(&text[index..next])
            };
            if index > row_start && cells + width > cols {
                rows.push((row_start, index));
                row_start = index;
                cells = 0;
                continue;
            }
            cells += width;
            index = next;
        }
        rows.push((row_start, line_end));
        if line_end >= text.len() {
            break;
        }
        line_start = line_end + 1;
    }
    rows
}

/// Number of display rows in text area text after soft wrap.
pub(super) fn text_area_line_count(text: &[u8], cols: usize) -> usize {
    text_area_display_rows(text, cols).len()
}

pub(super) fn text_area_scrollbar(control: &Control, area: &TextAreaState) -> Option<ScrollGeom> {
    let cols = text_area_cols(control.w);
    scroll_geom(
        control.h,
        text_area_line_count(&area.text, cols) as u32,
        text_area_rows(control.h) as u32,
        area.top_line as u32,
    )
}

/// Visible text rows of a text area control.
pub(super) fn text_area_rows(h: u32) -> usize {
    (h.saturating_sub(2) / TEXT_AREA_ROW_H).max(1) as usize
}

pub(super) fn text_area_line_start(text: &[u8], pos: usize) -> usize {
    let mut start = pos.min(text.len());
    while start > 0 && text[start - 1] != b'\n' {
        start -= 1;
    }
    start
}

pub(super) fn text_area_line_end(text: &[u8], pos: usize) -> usize {
    let mut end = pos.min(text.len());
    while end < text.len() && text[end] != b'\n' {
        end += 1;
    }
    end
}

/// Display row and column of a caret after soft wrap at `cols` cells.
pub(super) fn text_area_caret_row_col(text: &[u8], caret: usize, cols: usize) -> (usize, usize) {
    let caret = caret.min(text.len());
    let rows = text_area_display_rows(text, cols);
    for (index, &(start, end)) in rows.iter().enumerate() {
        if caret < start {
            return (index, 0);
        }
        let continues = rows.get(index + 1).is_some_and(|&(next_start, _)| {
            next_start == end && end < text.len() && text[end] != b'\n'
        });
        if caret < end || (caret == end && !continues) {
            return (index, text_cells_tab(&text[start..caret]));
        }
    }
    let last = rows.len().saturating_sub(1);
    let start = rows.get(last).map(|row| row.0).unwrap_or(0);
    (last, text_cells_tab(&text[start..caret]))
}

/// Keep the caret row inside the visible rows of the text area and keep
/// the top row inside the text.
pub(super) fn adjust_text_area_scroll(area: &mut TextAreaState, rows: usize, cols: usize) {
    let (row, _) = text_area_caret_row_col(&area.text, area.caret, cols);
    if row < area.top_line {
        area.top_line = row;
    }
    if rows > 0 && row >= area.top_line + rows {
        area.top_line = row + 1 - rows;
    }
    let max_top = text_area_line_count(&area.text, cols).saturating_sub(rows);
    if area.top_line > max_top {
        area.top_line = max_top;
    }
}

/// Insert bytes at the caret and move the caret after them. Returns false
/// when the text area has no room.
pub(super) fn text_area_insert(area: &mut TextAreaState, bytes: &[u8], rows: usize, cols: usize) -> bool {
    if area.text.len() + bytes.len() > TEXT_AREA_TEXT_MAX {
        return false;
    }
    let caret = area.caret.min(area.text.len());
    area.text.splice(caret..caret, bytes.iter().copied());
    area.caret = caret + bytes.len();
    adjust_text_area_scroll(area, rows, cols);
    true
}

/// Start and end byte index of the selection in `text`. Both ends are
/// clamped to the text length. An empty range means there is no selection.
pub(super) fn text_selection(text: &[u8], anchor: usize, caret: usize) -> (usize, usize) {
    let a = anchor.min(text.len());
    let b = caret.min(text.len());
    (a.min(b), a.max(b))
}

/// Replace the selected text area text with `bytes` and move the caret after
/// them. Returns false when the text area has no room.
pub(super) fn text_area_replace_with(
    area: &mut TextAreaState,
    bytes: &[u8],
    rows: usize,
    cols: usize,
) -> bool {
    let (start, end) = text_selection(&area.text, area.anchor, area.caret);
    if area.text.len() - (end - start) + bytes.len() > TEXT_AREA_TEXT_MAX {
        return false;
    }
    if end > start {
        area.text.drain(start..end);
        area.caret = start;
    }
    area.anchor = area.caret;
    let inserted = text_area_insert(area, bytes, rows, cols);
    if inserted {
        area.anchor = area.caret;
    }
    inserted
}

/// Delete the selected text area text. Returns false when nothing is selected.
pub(super) fn text_area_delete_selection(area: &mut TextAreaState, rows: usize, cols: usize) -> bool {
    let (start, end) = text_selection(&area.text, area.anchor, area.caret);
    if end <= start {
        return false;
    }
    area.text.drain(start..end);
    area.caret = start;
    area.anchor = start;
    adjust_text_area_scroll(area, rows, cols);
    true
}


/// Caret byte index for a click at `client_x`, `client_y` in a text area.
pub(super) fn text_area_caret_at(
    area: &TextAreaState,
    control: &Control,
    client_x: i32,
    client_y: i32,
) -> usize {
    let cols = text_area_cols(control.w);
    let rel_y = client_y - (control.y + 1);
    let row = if rel_y < 0 {
        0
    } else {
        (rel_y / TEXT_AREA_ROW_H as i32) as usize
    };
    let text = &area.text;
    let rows = text_area_display_rows(text, cols);
    let target = area.top_line + row;
    let (start, end) = rows
        .get(target)
        .copied()
        .unwrap_or((text.len(), text.len()));
    let clicked = ((client_x - (control.x + 1 + TEXT_AREA_PAD as i32)) / 8).max(0) as usize;
    start + caret_at_cells_tab(&text[start..end], clicked)
}

/// Move the caret one display row up or down and keep its column if the
/// target row is long enough.
pub(super) fn text_area_move_vertical(area: &mut TextAreaState, down: bool, cols: usize) {
    let rows = text_area_display_rows(&area.text, cols);
    let (current, column) = text_area_caret_row_col(&area.text, area.caret, cols);
    let target = if down {
        current + 1
    } else {
        if current == 0 {
            return;
        }
        current - 1
    };
    let Some(&(start, end)) = rows.get(target) else {
        return;
    };
    let offset = caret_at_cells_tab(&area.text[start..end], column);
    area.caret = start + offset;
}
