use super::*;

pub(super) fn find_terminal(terminals: &[TerminalState], window: u32, control: u32) -> Option<&TerminalState> {
    terminals
        .iter()
        .find(|terminal| terminal.window == window && terminal.control == control)
}

pub(super) fn ensure_terminal(terminals: &mut Vec<TerminalState>, window: u32, control: u32) -> usize {
    match terminals
        .iter()
        .position(|terminal| terminal.window == window && terminal.control == control)
    {
        Some(pos) => pos,
        None => {
            terminals.push(TerminalState::new(window, control));
            terminals.len() - 1
        }
    }
}

/// True when terminal output text is valid UTF-8 with no NUL and no control
/// characters other than newline and tab.
pub(super) fn terminal_text_valid(text: &[u8]) -> bool {
    match std::str::from_utf8(text) {
        Ok(value) => value
            .chars()
            .all(|c| !c.is_control() || c == '\n' || c == '\t'),
        Err(_) => false,
    }
}

/// Drop the oldest whole lines of terminal output until it fits
/// `TERMINAL_TEXT_MAX`. A single longer line keeps its newest bytes at a
/// UTF-8 boundary. A selection that reaches dropped text is cleared.
pub(super) fn terminal_trim_output(terminal: &mut TerminalState) {
    if terminal.output.len() <= TERMINAL_TEXT_MAX {
        return;
    }
    let mut drop = 0usize;
    while terminal.output.len() - drop > TERMINAL_TEXT_MAX {
        match terminal.output[drop..]
            .iter()
            .position(|&byte| byte == b'\n')
        {
            Some(pos) => drop += pos + 1,
            None => {
                let excess = terminal.output.len() - drop - TERMINAL_TEXT_MAX;
                let mut cut = drop + excess;
                while cut < terminal.output.len() && (terminal.output[cut] & 0xc0) == 0x80 {
                    cut += 1;
                }
                drop = cut;
                break;
            }
        }
    }
    if drop == 0 {
        return;
    }
    let selection = if terminal.has_selection() {
        Some(terminal.selection())
    } else {
        None
    };
    terminal.output.drain(..drop);
    match selection {
        Some((start, _)) if start < drop => terminal.clear_selection(),
        Some(_) => {
            terminal.anchor -= drop;
            terminal.sel_caret -= drop;
        }
        None => terminal.clear_selection(),
    }
}

/// Keep the terminal scroll position valid. The view follows the bottom when
/// `follow` is set.
pub(super) fn adjust_terminal_scroll(terminal: &mut TerminalState, rows: usize, cols: usize) {
    let combined = terminal.combined();
    let lines = text_area_line_count(&combined, cols);
    let max_top = lines.saturating_sub(rows);
    if terminal.follow {
        terminal.top_line = max_top;
    } else if terminal.top_line > max_top {
        terminal.top_line = max_top;
    }
}

pub(super) fn terminal_scrollbar(control: &Control, terminal: &TerminalState) -> Option<ScrollGeom> {
    let cols = text_area_cols(control.w);
    let combined = terminal.combined();
    scroll_geom(
        control.h,
        text_area_line_count(&combined, cols) as u32,
        text_area_rows(control.h) as u32,
        terminal.top_line as u32,
    )
}

/// Apply one `TERMINAL_WRITE` request to a terminal.
pub(super) fn terminal_apply_write(
    terminal: &mut TerminalState,
    text: &[u8],
    mode: u32,
    rows: usize,
    cols: usize,
) {
    let clear = mode & terminal_mode::CLEAR != 0;
    if clear {
        terminal.output.clear();
        terminal.input.clear();
        terminal.caret = 0;
        terminal.pending = None;
        terminal.history_pos = None;
        terminal.draft.clear();
        terminal.anchor = 0;
        terminal.sel_caret = 0;
        terminal.top_line = 0;
        terminal.follow = true;
    }
    if text.is_empty() {
        if clear {
            adjust_terminal_scroll(terminal, rows, cols);
        }
        return;
    }
    let selection = if terminal.has_selection() {
        Some(terminal.selection())
    } else {
        None
    };
    let old_output_len = terminal.output.len();
    terminal.output.extend_from_slice(text);
    if let Some((start, _)) = selection {
        if start >= old_output_len {
            terminal.anchor += text.len();
            terminal.sel_caret += text.len();
        }
    }
    terminal_trim_output(terminal);
    adjust_terminal_scroll(terminal, rows, cols);
}

/// Combined byte index for a click at `client_x`, `client_y` in a terminal.
pub(super) fn terminal_caret_at(
    terminal: &TerminalState,
    control: &Control,
    client_x: i32,
    client_y: i32,
) -> usize {
    let cols = text_area_cols(control.w);
    let combined = terminal.combined();
    let rows = text_area_display_rows(&combined, cols);
    let rel_y = client_y - (control.y + 1);
    let row = if rel_y < 0 {
        0
    } else {
        (rel_y / TEXT_AREA_ROW_H as i32) as usize
    };
    let target = terminal.top_line + row;
    let (start, end) = rows
        .get(target)
        .copied()
        .unwrap_or((combined.len(), combined.len()));
    let clicked = ((client_x - (control.x + 1 + TEXT_AREA_PAD as i32)) / 8).max(0) as usize;
    start + caret_at_cells_tab(&combined[start..end], clicked)
}

/// Insert bytes at the terminal input caret. Returns false when the line has
/// no room.
pub(super) fn terminal_insert(terminal: &mut TerminalState, bytes: &[u8]) -> bool {
    if terminal.input.len() + bytes.len() > TERMINAL_LINE_MAX {
        return false;
    }
    let caret = terminal.caret.min(terminal.input.len());
    terminal.input.splice(caret..caret, bytes.iter().copied());
    terminal.caret = caret + bytes.len();
    true
}

/// Delete a selection that is entirely inside the input line. Clears any
/// other selection. Returns true when input bytes were deleted.
pub(super) fn terminal_take_input_selection(terminal: &mut TerminalState) -> bool {
    if !terminal.has_selection() {
        return false;
    }
    let out_len = terminal.output.len();
    let (start, end) = terminal.selection();
    if start >= out_len && end > start {
        terminal.input.drain(start - out_len..end - out_len);
        terminal.caret = start - out_len;
        terminal.clear_selection();
        true
    } else {
        terminal.clear_selection();
        false
    }
}

pub(super) fn terminal_history_up(terminal: &mut TerminalState) {
    if terminal.history.is_empty() {
        return;
    }
    let pos = match terminal.history_pos {
        None => {
            terminal.draft = terminal.input.clone();
            terminal.history.len() - 1
        }
        Some(pos) => pos.saturating_sub(1),
    };
    terminal.history_pos = Some(pos);
    terminal.input = terminal.history[pos].clone();
    terminal.caret = terminal.input.len();
    terminal.clear_selection();
}

pub(super) fn terminal_history_down(terminal: &mut TerminalState) {
    let Some(pos) = terminal.history_pos else {
        return;
    };
    if pos + 1 < terminal.history.len() {
        terminal.history_pos = Some(pos + 1);
        terminal.input = terminal.history[pos + 1].clone();
    } else {
        terminal.history_pos = None;
        terminal.input = terminal.draft.clone();
    }
    terminal.caret = terminal.input.len();
    terminal.clear_selection();
}

/// Commit the input line to the output and history. Returns false while a
/// pending line waits for the app.
pub(super) fn terminal_commit(terminal: &mut TerminalState, rows: usize, cols: usize) -> bool {
    if terminal.pending.is_some() {
        return false;
    }
    let line = terminal.input.clone();
    terminal.output.extend_from_slice(&terminal.input);
    terminal.output.push(b'\n');
    if !line.is_empty() {
        terminal.history.push(line.clone());
        if terminal.history.len() > TERMINAL_HISTORY_MAX {
            let extra = terminal.history.len() - TERMINAL_HISTORY_MAX;
            terminal.history.drain(..extra);
        }
    }
    terminal.pending = Some(line);
    terminal.input.clear();
    terminal.caret = 0;
    terminal.anchor = terminal.output.len();
    terminal.sel_caret = terminal.anchor;
    terminal.history_pos = None;
    terminal.draft.clear();
    terminal.follow = true;
    terminal_trim_output(terminal);
    adjust_terminal_scroll(terminal, rows, cols);
    true
}
