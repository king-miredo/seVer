use super::*;

/// Split text into lines of at most `max_cells` cells at space boundaries.
pub(super) fn wrap_text(text: &[u8], max_cells: usize) -> Vec<Vec<u8>> {
    let max_cells = max_cells.max(1);
    let mut lines = Vec::new();
    let mut line: Vec<u8> = Vec::new();
    for word in text.split(|&byte| byte == b' ') {
        if word.is_empty() {
            continue;
        }
        let extra = if line.is_empty() { 0 } else { 1 };
        if !line.is_empty() && text_cells(&line) + extra + text_cells(word) > max_cells {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(b' ');
        }
        line.extend_from_slice(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// Encode one Unicode code point as UTF-8. Returns the byte count.
pub(super) fn encode_utf8(code: u32, out: &mut [u8; 4]) -> usize {
    if code < 0x80 {
        out[0] = code as u8;
        1
    } else if code < 0x800 {
        out[0] = (0xc0 | (code >> 6)) as u8;
        out[1] = (0x80 | (code & 0x3f)) as u8;
        2
    } else if code < 0x10000 {
        out[0] = (0xe0 | (code >> 12)) as u8;
        out[1] = (0x80 | ((code >> 6) & 0x3f)) as u8;
        out[2] = (0x80 | (code & 0x3f)) as u8;
        3
    } else {
        out[0] = (0xf0 | (code >> 18)) as u8;
        out[1] = (0x80 | ((code >> 12) & 0x3f)) as u8;
        out[2] = (0x80 | ((code >> 6) & 0x3f)) as u8;
        out[3] = (0x80 | (code & 0x3f)) as u8;
        4
    }
}

pub(super) fn prev_char_boundary(text: &[u8], mut index: usize) -> usize {
    if index == 0 {
        return 0;
    }
    index -= 1;
    while index > 0 && (text[index] & 0xc0) == 0x80 {
        index -= 1;
    }
    index
}

pub(super) fn next_char_boundary(text: &[u8], mut index: usize) -> usize {
    if index >= text.len() {
        return text.len();
    }
    index += 1;
    while index < text.len() && (text[index] & 0xc0) == 0x80 {
        index += 1;
    }
    index
}

/// Width of UTF-8 text in 8-pixel cells, using the Unifont glyph widths.
pub(super) fn text_cells(bytes: &[u8]) -> usize {
    sver_vm::text_cells(bytes)
}

/// Next 8-column tab stop after `col`.
pub(super) fn tab_stop(col: usize) -> usize {
    (col / 8 + 1) * 8
}

/// Width in cells of text with tabs expanded to the next 8-column stop.
pub(super) fn text_cells_tab(bytes: &[u8]) -> usize {
    text_cells_tab_from(bytes, 0)
}

/// End column of text starting at `start_col`, with tabs expanded.
pub(super) fn text_cells_tab_from(bytes: &[u8], start_col: usize) -> usize {
    let mut col = start_col;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\t' {
            col = tab_stop(col);
            index += 1;
        } else {
            let next = next_char_boundary(bytes, index);
            col += text_cells(&bytes[index..next]);
            index = next;
        }
    }
    col
}

/// Expand tabs to spaces for drawing. `start_col` is the column of the first
/// byte and `max_cells` the number of cells to fill.
pub(super) fn expand_tabs(bytes: &[u8], start_col: usize, max_cells: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut col = start_col;
    let mut produced = 0usize;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\t' {
            let width = tab_stop(col) - col;
            let take = width.min(max_cells.saturating_sub(produced));
            out.extend(std::iter::repeat_n(b' ', take));
            col += width;
            produced += width;
            index += 1;
            if produced >= max_cells {
                break;
            }
            continue;
        }
        let next = next_char_boundary(bytes, index);
        let width = text_cells(&bytes[index..next]);
        if produced + width > max_cells {
            break;
        }
        out.extend_from_slice(&bytes[index..next]);
        col += width;
        produced += width;
        index = next;
    }
    out
}

/// Byte index for a click at `target_cells` in text with tabs, from column 0.
pub(super) fn caret_at_cells_tab(bytes: &[u8], target_cells: usize) -> usize {
    let mut index = 0;
    let mut cells = 0;
    while index < bytes.len() {
        if bytes[index] == b'\t' {
            if target_cells <= cells {
                return index;
            }
            let next = tab_stop(cells);
            if target_cells < next {
                return index + 1;
            }
            cells = next;
            index += 1;
            continue;
        }
        let next = next_char_boundary(bytes, index);
        let width = text_cells(&bytes[index..next]);
        if target_cells <= cells {
            return index;
        }
        if target_cells < cells + width {
            return next;
        }
        cells += width;
        index = next;
    }
    bytes.len()
}

/// The longest prefix of `bytes` that fits in `max_cells` cells.
pub(super) fn truncate_utf8_cells(bytes: &[u8], max_cells: usize) -> &[u8] {
    let mut index = 0;
    let mut cells = 0;
    while index < bytes.len() {
        let next = next_char_boundary(bytes, index);
        let width = text_cells(&bytes[index..next]);
        if cells + width > max_cells {
            break;
        }
        cells += width;
        index = next;
    }
    &bytes[..index]
}

/// Byte index for a click at `target_cells` in `bytes`.
pub(super) fn caret_at_cells(bytes: &[u8], target_cells: usize) -> usize {
    let mut index = 0;
    let mut cells = 0;
    while index < bytes.len() {
        let next = next_char_boundary(bytes, index);
        let width = text_cells(&bytes[index..next]);
        if target_cells <= cells {
            return index;
        }
        if target_cells < cells + width {
            return next;
        }
        cells += width;
        index = next;
    }
    bytes.len()
}

/// First visible byte index and its cell offset for a text field scrolled to
/// keep `caret` inside `cols` cells. The caret stays at most at cell `cols-1`.
pub(super) fn field_view(value: &[u8], caret: usize, cols: usize) -> (usize, usize) {
    let caret = caret.min(value.len());
    let caret_cell = text_cells_tab(&value[..caret]);
    let target = if cols == 0 || caret_cell < cols {
        0
    } else {
        caret_cell + 1 - cols
    };
    let mut index = 0;
    let mut cells = 0;
    while index < value.len() && cells < target {
        if value[index] == b'\t' {
            cells = tab_stop(cells);
            index += 1;
            continue;
        }
        let next = next_char_boundary(value, index);
        cells += text_cells(&value[index..next]);
        index = next;
    }
    (index, cells)
}

/// Visible cell columns of a single-line text field.
pub(super) fn text_field_cols(w: u32) -> usize {
    (w.saturating_sub(8) / 8) as usize
}


/// Clipboard text for a single-line text field: line breaks become spaces,
/// tabs stay tabs, and other control characters are dropped.
pub(super) fn clean_single_line_paste(text: &str) -> Vec<u8> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = Vec::new();
    for ch in normalized.chars() {
        match ch {
            '\n' => out.push(b' '),
            '\t' => out.push(b'\t'),
            c if c.is_control() => {}
            c => {
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
        }
    }
    out
}

/// Clipboard text for a multi-line text area: line breaks become `\n`, tabs
/// stay tabs, and other control characters are dropped.
pub(super) fn clean_multi_line_paste(text: &str) -> Vec<u8> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = Vec::new();
    for ch in normalized.chars() {
        match ch {
            '\n' => out.push(b'\n'),
            '\t' => out.push(b'\t'),
            c if c.is_control() => {}
            c => {
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
        }
    }
    out
}

/// Caret byte index for a click at `client_x` in a text field.
pub(super) fn text_field_caret_at(control: &Control, client_x: i32, cols: usize) -> usize {
    let padding = 4i32;
    let value = &control.value[..control.value_len];
    let caret = control.caret.min(value.len());
    let (_, start_cell) = field_view(value, caret, cols);
    let clicked = ((client_x - (control.x + padding)) / 8).max(0) as usize;
    caret_at_cells_tab(value, start_cell.saturating_add(clicked))
}
