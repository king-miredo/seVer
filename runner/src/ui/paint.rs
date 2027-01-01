use super::*;

/// Draw one 16x16 app icon with its 128 pixel bytes (two 4-bit levels per
/// byte, high nibble first). Same-level pixels in a row become one fill.
pub(super) fn draw_icon(list: &mut List, x: i32, y: i32, pixels: &[u8]) {
    if pixels.len() < 128 {
        return;
    }
    for row in 0..16i32 {
        let mut col = 0usize;
        while col < 16 {
            let mut run = 0usize;
            let mut level = 0u8;
            while col + run < 16 {
                let current = col + run;
                let byte = pixels[row as usize * 8 + current / 2];
                let value = if current % 2 == 0 {
                    byte >> 4
                } else {
                    byte & 0x0f
                };
                if run == 0 {
                    level = value;
                } else if value != level {
                    break;
                }
                run += 1;
            }
            list.fill(x + col as i32, y + row, run as u32, 1, draw::gray(level));
            col += run.max(1);
        }
    }
}

pub(super) struct List {
    ops: Vec<u32>,
    data: Vec<u8>,
    /// Word index of each TEXT op offset field and its data-relative offset.
    fixups: Vec<(usize, u32)>,
}

impl List {
    pub(super) fn new() -> Self {
        Self {
            ops: Vec::new(),
            data: Vec::new(),
            fixups: Vec::new(),
        }
    }

    pub(super) fn push_word(&mut self, word: u32) {
        self.ops.push(word);
    }

    pub(super) fn begin(&mut self, target: u32) {
        self.ops.clear();
        self.data.clear();
        self.fixups.clear();
        self.push_word(LIST_MAGIC);
        self.push_word(LIST_VERSION);
        self.push_word(target);
        self.push_word(0);
    }

    pub(super) fn push_op(&mut self, opcode: u32, fields: &[u32]) {
        self.push_word(opcode);
        self.push_word(fields.len() as u32 + 2);
        for &field in fields {
            self.push_word(field);
        }
    }

    pub(super) fn push_data(&mut self, bytes: &[u8]) -> u32 {
        while self.data.len() % 4 != 0 {
            self.data.push(0);
        }
        let offset = self.data.len() as u32;
        self.data.extend_from_slice(bytes);
        offset
    }

    pub(super) fn fill(&mut self, x: i32, y: i32, w: u32, h: u32, color: u32) {
        self.push_op(op::FILL, &[x as u32, y as u32, w, h, color]);
    }

    pub(super) fn copy(&mut self, x: i32, y: i32, w: u32, h: u32, source: u32, source_x: i32, source_y: i32) {
        self.push_op(
            op::COPY,
            &[
                x as u32,
                y as u32,
                w,
                h,
                source,
                source_x as u32,
                source_y as u32,
            ],
        );
    }

    pub(super) fn text(&mut self, x: i32, y: i32, color: u32, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let offset = self.push_data(bytes);
        // Fields are x, y, color, data offset, byte length, scale.
        let offset_word = self.ops.len() + 5;
        self.push_op(
            op::TEXT,
            &[x as u32, y as u32, color, offset, bytes.len() as u32, 1],
        );
        self.fixups.push((offset_word, offset));
    }

    pub(super) fn image(&mut self, x: i32, y: i32, w: u32, h: u32, format: u32, data: &[u8]) {
        let offset = self.push_data(data);
        // Fields are x, y, w, h, data offset, source format, scale.
        let offset_word = self.ops.len() + 6;
        self.push_op(
            op::IMAGE_BLIT,
            &[x as u32, y as u32, w, h, offset, format, 1],
        );
        self.fixups.push((offset_word, offset));
    }

    /// Place the text data right after the ops and patch the data offsets.
    pub(super) fn finish(mut self) -> Vec<u32> {
        self.push_op(op::END, &[]);
        let data_base_words = (self.ops.len() + 3) & !3;
        let data_base_bytes = (data_base_words * 4) as u32;
        for &(word, offset) in &self.fixups {
            self.ops[word] = data_base_bytes + offset;
        }
        while self.ops.len() < data_base_words {
            self.ops.push(0);
        }
        while self.data.len() % 4 != 0 {
            self.data.push(0);
        }
        for chunk in self.data.chunks_exact(4) {
            self.ops
                .push(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        self.ops
    }
}

/// Pointer state of a close box drawn with art.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CloseState {
    Normal,
    Hover,
    Press,
}

/// Draw one cropped tile of an art image.
pub(super) fn draw_image_crop(
    list: &mut List,
    image: &SviImage,
    src_x: u32,
    src_y: u32,
    w: u32,
    h: u32,
    dst_x: i32,
    dst_y: i32,
) {
    if let Some((data, format)) = image.crop(src_x, src_y, w, h) {
        list.image(dst_x, dst_y, w, h, format, &data);
    }
}

/// Tile one horizontal edge strip from `dx` to `dx + area_w`.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_tiled_horizontal(
    list: &mut List,
    image: &SviImage,
    src_x: u32,
    src_y: u32,
    tile_w: u32,
    tile_h: u32,
    dst_x: i32,
    dst_y: i32,
    area_w: u32,
) {
    if tile_w == 0 || tile_h == 0 {
        return;
    }
    let mut done = 0u32;
    while done < area_w {
        let take = (area_w - done).min(tile_w);
        draw_image_crop(
            list,
            image,
            src_x,
            src_y,
            take,
            tile_h,
            dst_x + done as i32,
            dst_y,
        );
        done += take;
    }
}

/// Tile one vertical edge strip from `dy` to `dy + area_h`.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_tiled_vertical(
    list: &mut List,
    image: &SviImage,
    src_x: u32,
    src_y: u32,
    tile_w: u32,
    tile_h: u32,
    dst_x: i32,
    dst_y: i32,
    area_h: u32,
) {
    if tile_w == 0 || tile_h == 0 {
        return;
    }
    let mut done = 0u32;
    while done < area_h {
        let take = (area_h - done).min(tile_h);
        draw_image_crop(
            list,
            image,
            src_x,
            src_y,
            tile_w,
            take,
            dst_x,
            dst_y + done as i32,
        );
        done += take;
    }
}

/// Draw the 9-cell frame from one frame image. Corners stay fixed, edge strips
/// tile and clip at the far corner, and the center stays open for the body.
pub(super) fn draw_frame_art(
    list: &mut List,
    art: &FrameArt,
    image: &SviImage,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
) {
    let left = art.inner_x;
    let top = art.inner_y;
    let inner_w = art.inner_w;
    let inner_h = art.inner_h;
    let right = art.right();
    let bottom = art.bottom();
    let fw = image.width;
    let fh = image.height;
    let right_x = x + w.saturating_sub(right) as i32;
    let bottom_y = y + h.saturating_sub(bottom) as i32;
    let inner_dest_w = w.saturating_sub(left + right);
    let inner_dest_h = h.saturating_sub(top + bottom);
    if left > 0 && top > 0 {
        draw_image_crop(list, image, 0, 0, left, top, x, y);
    }
    if right > 0 && top > 0 {
        draw_image_crop(list, image, fw - right, 0, right, top, right_x, y);
    }
    if left > 0 && bottom > 0 {
        draw_image_crop(list, image, 0, fh - bottom, left, bottom, x, bottom_y);
    }
    if right > 0 && bottom > 0 {
        draw_image_crop(
            list,
            image,
            fw - right,
            fh - bottom,
            right,
            bottom,
            right_x,
            bottom_y,
        );
    }
    draw_tiled_horizontal(
        list,
        image,
        left,
        0,
        inner_w,
        top,
        x + left as i32,
        y,
        inner_dest_w,
    );
    draw_tiled_horizontal(
        list,
        image,
        left,
        fh - bottom,
        inner_w,
        bottom,
        x + left as i32,
        bottom_y,
        inner_dest_w,
    );
    draw_tiled_vertical(
        list,
        image,
        0,
        top,
        left,
        inner_h,
        x,
        y + top as i32,
        inner_dest_h,
    );
    draw_tiled_vertical(
        list,
        image,
        fw - right,
        top,
        right,
        inner_h,
        right_x,
        y + top as i32,
        inner_dest_h,
    );
}

/// Draw the outer frame and title bar of a window or dialog: bitmap frame art
/// when loaded, else the flat border and title fills.
pub(super) fn draw_chrome_frame(
    list: &mut List,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    theme: &Theme,
    art: &ThemeArt,
    focused: bool,
) {
    if let Some(frames) = art.frames.as_ref() {
        let image = if focused {
            &frames.focus
        } else {
            &frames.unfocused
        };
        draw_frame_art(list, frames, image, x, y, w, h);
    } else {
        let border = if focused {
            theme.border_on
        } else {
            theme.border_off
        };
        let title_bg = if focused {
            theme.title_on
        } else {
            theme.title_off
        };
        list.fill(x, y, w, h, border);
        list.fill(x, y, w, theme.top(), title_bg);
    }
}

/// Draw the close box: the close art cell for its state, or the flat box.
pub(super) fn draw_close_box(
    list: &mut List,
    window: &Window,
    theme: &Theme,
    art: &ThemeArt,
    focused: bool,
    state: CloseState,
) {
    let (x, y, size) = window.close_rect(theme, focused);
    let cell = theme.close_cell(focused);
    let close_art = if focused {
        art.close_focus.as_ref()
    } else {
        art.close_unfocused.as_ref()
    };
    if cell > 0 {
        if let Some(close) = close_art {
            let index = match state {
                CloseState::Normal => 0,
                CloseState::Hover => 1,
                CloseState::Press => 2,
            };
            draw_image_crop(list, &close.image, index * cell, 0, cell, cell, x, y);
            return;
        }
    }
    list.fill(x, y, size, theme.top(), draw::gray(12));
    let close_text_x = x + ((size as i32 - 8) / 2).max(0);
    let title_y = window.y + ((theme.top() as i32 - 16).max(0) / 2);
    list.text(close_text_x, title_y, theme.title_fg, b"x");
}

pub(super) fn draw_window(
    list: &mut List,
    window: &Window,
    focused: bool,
    open_menubar: Option<(u32, usize)>,
    lists: &[ListItems],
    scrolls: &[ScrollAreaState],
    text_areas: &[TextAreaState],
    terminals: &[TerminalState],
    theme: &Theme,
    art: &ThemeArt,
    close_state: CloseState,
) {
    if !window.open {
        return;
    }
    let title_bg = if focused {
        theme.title_on
    } else {
        theme.title_off
    };
    draw_chrome_frame(
        list, window.x, window.y, window.w, window.h, theme, art, focused,
    );

    let title_h = theme.top() as i32;
    let title_y = window.y + ((title_h - 16).max(0) / 2);
    let (close_x, _close_y, _close_size) = window.close_rect(theme, focused);
    let title_x = window.x
        + if theme.frame.is_some() {
            theme.left() as i32
        } else {
            0
        }
        + 4;
    let max_cells = if close_x > title_x + 4 {
        ((close_x - title_x - 4) / 8) as usize
    } else {
        0
    };
    let title = truncate_utf8_cells(&window.title[..window.title_len], max_cells);
    list.text(title_x, title_y, theme.title_fg, title);

    draw_close_box(list, window, theme, art, focused, close_state);

    if window.has_menubar() {
        let bar_y = window.menubar_top(theme);
        list.fill(
            window.client_left(theme),
            bar_y,
            window.client_w,
            MENUBAR_H,
            title_bg,
        );
        for index in 0..window.menubar.count as usize {
            if let Some((x, w, len)) = window.menubar_title_rect(theme, index) {
                let open = open_menubar == Some((window.handle, index));
                if open {
                    list.fill(x, bar_y, w, MENUBAR_H, theme.control_bg);
                }
                let title = &window.menubar.menus[index].title[..len];
                let color = if open {
                    theme.control_fg
                } else {
                    theme.title_fg
                };
                list.text(x + MENUBAR_TITLE_PAD as i32, bar_y, color, title);
            }
        }
    }

    let client_x = window.client_left(theme);
    let client_y = window.client_top(theme);
    list.copy(
        client_x,
        client_y,
        window.client_w,
        window.client_h,
        window.handle,
        0,
        0,
    );
    for control in &window.controls {
        if control.used && control_visible(window, control) {
            draw_control(
                list, window, control, focused, lists, scrolls, text_areas, terminals, theme,
            );
        }
    }
}

pub(super) fn draw_control(
    list: &mut List,
    window: &Window,
    control: &Control,
    window_focused: bool,
    lists: &[ListItems],
    scrolls: &[ScrollAreaState],
    text_areas: &[TextAreaState],
    terminals: &[TerminalState],
    theme: &Theme,
) {
    let x = window.client_left(theme) + control.x;
    let y = window.client_top(theme) + control.y;
    let text_y = y + (control.h.saturating_sub(16) / 2) as i32;
    match control.kind {
        control_kind::LABEL => {
            let max_cells = (control.w / 8) as usize;
            let visible = truncate_utf8_cells(&control.text[..control.text_len], max_cells);
            if !visible.is_empty() {
                list.text(x, text_y, theme.control_fg, visible);
            }
        }
        control_kind::TAB => {
            let focused = window_focused && window.focus_control == control.id;
            for index in 0..window.page_count {
                let Some((tab_x, tab_w, title_len)) = tab_rect(window, control, index) else {
                    break;
                };
                let page = &window.pages[index];
                let tx = window.client_left(theme) + tab_x;
                let mut ty = control.y + (control.h.saturating_sub(16) / 2) as i32;
                if control.h < 16 {
                    ty = control.y;
                }
                let ty = window.client_top(theme) + ty;
                let active = page.id == window.active_page;
                if active {
                    list.fill(tx, y, tab_w, control.h, theme.control_bg);
                    if control.h >= TAB_ACCENT_H {
                        list.fill(
                            tx,
                            y + control.h as i32 - TAB_ACCENT_H as i32,
                            tab_w,
                            TAB_ACCENT_H,
                            theme.control_fg,
                        );
                    }
                } else {
                    list.fill(tx, y, tab_w, control.h, draw::gray(12));
                }
                let title = &page.title[..title_len];
                list.text(tx + TAB_PAD as i32, ty, theme.control_fg, title);
            }
            if focused && control.w > 2 && control.h > 2 {
                let c = theme.control_fg;
                list.fill(x, y, control.w, 1, c);
                list.fill(x, y + control.h as i32 - 1, control.w, 1, c);
                list.fill(x, y, 1, control.h, c);
                list.fill(x + control.w as i32 - 1, y, 1, control.h, c);
            }
        }
        control_kind::BUTTON => {
            let focused = window_focused && window.focus_control == control.id;
            let border = if focused {
                theme.control_fg
            } else {
                theme.border_off
            };
            let fill = draw::gray(if focused { 14 } else { 12 });
            list.fill(x, y, control.w, control.h, border);
            if control.w > 2 && control.h > 2 {
                list.fill(x + 1, y + 1, control.w - 2, control.h - 2, fill);
            }
            let padding = 4u32;
            let max_cells = (control.w.saturating_sub(padding + 4) / 8) as usize;
            let visible = truncate_utf8_cells(&control.text[..control.text_len], max_cells);
            if !visible.is_empty() {
                list.text(x + padding as i32, text_y, theme.control_fg, visible);
            }
        }
        control_kind::SLIDER => {
            let focused = window_focused && window.focus_control == control.id;
            if focused && control.w > 2 && control.h > 2 {
                let c = theme.control_fg;
                list.fill(x, y, control.w, 1, c);
                list.fill(x, y + control.h as i32 - 1, control.w, 1, c);
                list.fill(x, y, 1, control.h, c);
                list.fill(x + control.w as i32 - 1, y, 1, control.h, c);
            }
            let track_y = y + (control.h / 2) as i32 - 1;
            if control.w > 8 {
                list.fill(x + 4, track_y, control.w - 8, 2, draw::gray(8));
            }
            let tx = slider_thumb_x(
                x,
                control.w,
                control.slider_min,
                control.slider_max,
                control.slider_value,
            );
            let thumb_w = 8u32.min(control.w);
            if control.h > 2 {
                list.fill(tx, y + 1, thumb_w, control.h - 2, theme.control_fg);
            }
        }
        control_kind::TEXT_FIELD => {
            let focused = window_focused && window.focus_control == control.id;
            let border = if focused {
                theme.control_fg
            } else {
                theme.border_off
            };
            list.fill(x, y, control.w, control.h, border);
            if control.w > 2 && control.h > 2 {
                list.fill(x + 1, y + 1, control.w - 2, control.h - 2, theme.control_bg);
            }
            let padding = 4u32;
            let cols = text_field_cols(control.w);
            let value = &control.value[..control.value_len];
            let (display, color) = if control.value_len > 0 {
                (value, theme.control_fg)
            } else {
                (&control.text[..control.text_len], draw::gray(9))
            };
            let caret = control.caret.min(control.value_len);
            let (start, start_cell) = field_view(value, caret, cols);
            let visible = expand_tabs(&display[start..], start_cell, cols);
            if focused {
                let anchor = control.anchor.min(control.value_len);
                let (sel_start, sel_end) = text_selection(value, anchor, caret);
                if sel_end > sel_start {
                    let start_col = text_cells_tab(&value[..sel_start])
                        .saturating_sub(start_cell)
                        .min(cols);
                    let end_col = text_cells_tab(&value[..sel_end])
                        .saturating_sub(start_cell)
                        .min(cols);
                    if end_col > start_col {
                        list.fill(
                            x + padding as i32 + (start_col as i32) * 8,
                            text_y,
                            ((end_col - start_col) as u32) * 8,
                            16,
                            draw::gray(11),
                        );
                    }
                }
            }
            if !visible.is_empty() {
                list.text(x + padding as i32, text_y, color, &visible);
            }
            if focused {
                let caret_cell = text_cells_tab(&value[..caret]);
                let col = caret_cell.saturating_sub(start_cell).min(cols);
                let caret_x = x + padding as i32 + (col as i32) * 8;
                list.fill(caret_x, text_y, 2, 16, theme.control_fg);
            }
        }
        control_kind::TEXT_AREA => {
            let focused = window_focused && window.focus_control == control.id;
            let border = if focused {
                theme.control_fg
            } else {
                theme.border_off
            };
            list.fill(x, y, control.w, control.h, border);
            if control.w > 2 && control.h > 2 {
                list.fill(x + 1, y + 1, control.w - 2, control.h - 2, theme.control_bg);
            }
            let cols = text_area_cols(control.w);
            let rows = text_area_rows(control.h);
            let inner_x = x + 1 + TEXT_AREA_PAD as i32;
            let inner_y = y + 1;
            let area = find_text_area(text_areas, window.handle, control.id);
            let text: &[u8] = area.map(|area| &area.text[..]).unwrap_or(&[]);
            if text.is_empty() {
                let placeholder = &control.text[..control.text_len];
                let visible = truncate_utf8_cells(placeholder, cols);
                if !visible.is_empty() {
                    list.text(inner_x, inner_y, draw::gray(9), visible);
                }
            } else {
                let display_rows = text_area_display_rows(text, cols);
                let top_row = area
                    .map(|area| area.top_line)
                    .unwrap_or(0)
                    .min(display_rows.len().saturating_sub(1));
                for (row, &(line_start, line_end)) in
                    display_rows.iter().enumerate().skip(top_row).take(rows)
                {
                    let line = &text[line_start..line_end];
                    let visible = expand_tabs(line, 0, cols);
                    let line_y = inner_y + ((row - top_row) as i32) * TEXT_AREA_ROW_H as i32;
                    if focused {
                        if let Some(area) = area {
                            let (sel_start, sel_end) =
                                text_selection(&area.text, area.anchor, area.caret);
                            let seg_start = sel_start.max(line_start);
                            let seg_end = sel_end.min(line_end);
                            if seg_end > seg_start {
                                let start_col =
                                    text_cells_tab(&text[line_start..seg_start]).min(cols);
                                let end_col = text_cells_tab(&text[line_start..seg_end]).min(cols);
                                if end_col > start_col {
                                    list.fill(
                                        inner_x + (start_col as i32) * 8,
                                        line_y,
                                        ((end_col - start_col) as u32) * 8,
                                        16,
                                        draw::gray(11),
                                    );
                                }
                            }
                        }
                    }
                    if !visible.is_empty() {
                        list.text(inner_x, line_y, theme.control_fg, &visible);
                    }
                }
                if focused {
                    if let Some(area) = area {
                        let caret = area.caret.min(area.text.len());
                        let (caret_row, caret_col) =
                            text_area_caret_row_col(&area.text, caret, cols);
                        if caret_row >= top_row && caret_row - top_row < rows {
                            let col = caret_col.min(cols);
                            let caret_x = inner_x + (col as i32) * 8;
                            let caret_y =
                                inner_y + ((caret_row - top_row) as i32) * TEXT_AREA_ROW_H as i32;
                            list.fill(caret_x, caret_y, 2, 16, theme.control_fg);
                        }
                    }
                }
            }
            if let Some(area) = area {
                if let Some(sb) = text_area_scrollbar(control, area) {
                    let sb_x = x + control.w as i32 - 1 - SCROLLBAR_W as i32;
                    draw_scrollbar(list, sb_x, y, &sb, focused);
                }
            }
        }
        control_kind::TERMINAL => {
            let focused = window_focused && window.focus_control == control.id;
            let border = if focused {
                theme.control_fg
            } else {
                theme.border_off
            };
            list.fill(x, y, control.w, control.h, border);
            if control.w > 2 && control.h > 2 {
                list.fill(x + 1, y + 1, control.w - 2, control.h - 2, theme.control_bg);
            }
            let cols = text_area_cols(control.w);
            let rows = text_area_rows(control.h);
            let inner_x = x + 1 + TEXT_AREA_PAD as i32;
            let inner_y = y + 1;
            let terminal = find_terminal(terminals, window.handle, control.id);
            let combined = terminal.map(|t| t.combined()).unwrap_or_default();
            if combined.is_empty() {
                let placeholder = &control.text[..control.text_len];
                let visible = truncate_utf8_cells(placeholder, cols);
                if !visible.is_empty() {
                    list.text(inner_x, inner_y, draw::gray(9), visible);
                }
            } else {
                let display_rows = text_area_display_rows(&combined, cols);
                let top_row = terminal
                    .map(|t| t.top_line)
                    .unwrap_or(0)
                    .min(display_rows.len().saturating_sub(1));
                let (sel_start, sel_end) = terminal.map(|t| t.selection()).unwrap_or((0, 0));
                for (row, &(line_start, line_end)) in
                    display_rows.iter().enumerate().skip(top_row).take(rows)
                {
                    let line = &combined[line_start..line_end];
                    let visible = expand_tabs(line, 0, cols);
                    let line_y = inner_y + ((row - top_row) as i32) * TEXT_AREA_ROW_H as i32;
                    if sel_end > sel_start {
                        let seg_start = sel_start.max(line_start);
                        let seg_end = sel_end.min(line_end);
                        if seg_end > seg_start {
                            let start_col =
                                text_cells_tab(&combined[line_start..seg_start]).min(cols);
                            let end_col = text_cells_tab(&combined[line_start..seg_end]).min(cols);
                            if end_col > start_col {
                                list.fill(
                                    inner_x + (start_col as i32) * 8,
                                    line_y,
                                    ((end_col - start_col) as u32) * 8,
                                    16,
                                    draw::gray(11),
                                );
                            }
                        }
                    }
                    if !visible.is_empty() {
                        list.text(inner_x, line_y, theme.control_fg, &visible);
                    }
                }
                if focused {
                    if let Some(terminal) = terminal {
                        let caret =
                            terminal.output.len() + terminal.caret.min(terminal.input.len());
                        let (caret_row, caret_col) =
                            text_area_caret_row_col(&combined, caret, cols);
                        if caret_row >= top_row && caret_row - top_row < rows {
                            let col = caret_col.min(cols);
                            let caret_x = inner_x + (col as i32) * 8;
                            let caret_y =
                                inner_y + ((caret_row - top_row) as i32) * TEXT_AREA_ROW_H as i32;
                            list.fill(caret_x, caret_y, 2, 16, theme.control_fg);
                        }
                    }
                }
            }
            if let Some(terminal) = terminal {
                if let Some(sb) = terminal_scrollbar(control, terminal) {
                    let sb_x = x + control.w as i32 - 1 - SCROLLBAR_W as i32;
                    draw_scrollbar(list, sb_x, y, &sb, focused);
                }
            }
        }
        control_kind::LIST => {
            let focused = window_focused && window.focus_control == control.id;
            let border = if focused {
                theme.control_fg
            } else {
                theme.border_off
            };
            list.fill(x, y, control.w, control.h, border);
            if control.w > 2 && control.h > 2 {
                list.fill(x + 1, y + 1, control.w - 2, control.h - 2, theme.control_bg);
            }
            let padding = 4u32;
            let visible = list_visible_rows(control.h);
            let inner_w = control.w.saturating_sub(2);
            let entry = find_list(lists, window.handle, control.id);
            let has_scrollbar = entry
                .map(|entry| entry.items.len() > visible && control.h > 2)
                .unwrap_or(false);
            let row_w = inner_w.saturating_sub(if has_scrollbar { SCROLLBAR_W + 2 } else { 0 });
            let max_cells = (row_w.saturating_sub(padding + 4) / 8) as usize;
            match entry {
                Some(entry) if !entry.items.is_empty() => {
                    let top = entry.top.min(entry.items.len().saturating_sub(visible));
                    for row in 0..visible {
                        let item_index = top + row;
                        if item_index >= entry.items.len() {
                            break;
                        }
                        let row_y = y + 1 + (row as i32) * LIST_ROW_H as i32;
                        let selected = item_index == entry.selected;
                        if selected {
                            list.fill(
                                x + 1,
                                row_y,
                                row_w,
                                LIST_ROW_H,
                                draw::gray(if focused { 5 } else { 11 }),
                            );
                        }
                        let item = &entry.items[item_index];
                        let visible = truncate_utf8_cells(item, max_cells);
                        if !visible.is_empty() {
                            list.text(
                                x + padding as i32,
                                row_y,
                                if selected && focused {
                                    theme.control_bg
                                } else {
                                    theme.control_fg
                                },
                                visible,
                            );
                        }
                    }
                    if let Some(sb) = list_scrollbar(control, entry) {
                        let sb_x = x + control.w as i32 - 1 - SCROLLBAR_W as i32;
                        draw_scrollbar(list, sb_x, y, &sb, focused);
                    }
                }
                _ => {
                    let placeholder =
                        truncate_utf8_cells(&control.text[..control.text_len], max_cells);
                    if !placeholder.is_empty() {
                        list.text(x + padding as i32, y + 1, draw::gray(9), placeholder);
                    }
                }
            }
            if focused && control.w > 2 && control.h > 2 {
                let frame_w = control.w - 2;
                let frame_h = control.h - 2;
                let c = theme.control_fg;
                list.fill(x + 1, y + 1, frame_w, 1, c);
                list.fill(x + 1, y + control.h as i32 - 2, frame_w, 1, c);
                list.fill(x + 1, y + 1, 1, frame_h, c);
                list.fill(x + control.w as i32 - 2, y + 1, 1, frame_h, c);
            }
        }
        control_kind::SCROLL_AREA => {
            let focused = window_focused && window.focus_control == control.id;
            let border = if focused {
                theme.control_fg
            } else {
                theme.border_off
            };
            list.fill(x, y, control.w, control.h, border);
            if control.w > 2 && control.h > 2 {
                list.fill(x + 1, y + 1, control.w - 2, control.h - 2, theme.control_bg);
            }
            let state = find_scroll(scrolls, window.handle, control.id);
            let sb = state.and_then(|state| scroll_area_scrollbar(control, state));
            let inner_w = control.w.saturating_sub(2);
            let view_w = inner_w.saturating_sub(if sb.is_some() { SCROLLBAR_W + 2 } else { 0 });
            let content_h = state.map(|state| state.content_h).unwrap_or(0);
            if content_h == 0 {
                let max_cells = (view_w.saturating_sub(4) / 8) as usize;
                let placeholder = truncate_utf8_cells(&control.text[..control.text_len], max_cells);
                if !placeholder.is_empty() {
                    list.text(x + 2, y + 1, draw::gray(9), placeholder);
                }
            } else if view_w > 0 && control.h > 2 {
                let visible = scroll_view_h(control.h);
                let view_h = visible.min(content_h);
                if view_h > 0 {
                    // The app draws the visible part of its content on its own
                    // surface inside the control rectangle. The host copies
                    // only the viewport, so content outside it is clipped.
                    list.copy(
                        x + 1,
                        y + 1,
                        view_w,
                        view_h,
                        window.handle,
                        control.x + 1,
                        control.y + 1,
                    );
                }
            }
            if let Some(sb) = sb {
                let sb_x = x + control.w as i32 - 1 - SCROLLBAR_W as i32;
                draw_scrollbar(list, sb_x, y, &sb, focused);
            }
            if focused && control.w > 2 && control.h > 2 {
                let frame_w = control.w - 2;
                let frame_h = control.h - 2;
                let c = theme.control_fg;
                list.fill(x + 1, y + 1, frame_w, 1, c);
                list.fill(x + 1, y + control.h as i32 - 2, frame_w, 1, c);
                list.fill(x + 1, y + 1, 1, frame_h, c);
                list.fill(x + control.w as i32 - 2, y + 1, 1, frame_h, c);
            }
        }
        control_kind::CHECKBOX | control_kind::RADIO => {
            let focused = window_focused && window.focus_control == control.id;
            if focused && control.w > 2 && control.h > 2 {
                let c = theme.control_fg;
                list.fill(x, y, control.w, 1, c);
                list.fill(x, y + control.h as i32 - 1, control.w, 1, c);
                list.fill(x, y, 1, control.h, c);
                list.fill(x + control.w as i32 - 1, y, 1, control.h, c);
            }
            if control.w >= 12 && control.h >= 12 {
                let box_x = x + 1;
                let box_y = y + (control.h - 12) as i32 / 2;
                if control.kind == control_kind::RADIO {
                    draw_radio_box(list, box_x, box_y, control.checked);
                } else {
                    draw_check_box(list, box_x, box_y, control.checked);
                }
            }
            let max_cells = (control.w.saturating_sub(18) / 8) as usize;
            let visible = truncate_utf8_cells(&control.text[..control.text_len], max_cells);
            if !visible.is_empty() {
                list.text(x + 18, text_y, theme.control_fg, visible);
            }
        }
        _ => {}
    }
}

/// Draw a 12x12 check box with a dark border, a white fill and an optional
/// check mark, from fixed pixel rows.
pub(super) fn draw_check_box(list: &mut List, x: i32, y: i32, checked: bool) {
    list.fill(x, y, 12, 12, draw::gray(0));
    list.fill(x + 1, y + 1, 10, 10, draw::gray(15));
    if checked {
        for (dx, dy) in [(2, 5), (3, 6), (4, 7), (5, 6), (6, 5), (7, 4), (8, 3)] {
            list.fill(x + dx, y + dy, 2, 2, draw::gray(0));
        }
    }
}

/// Draw a 12x12 round radio box with a dark border, a white fill and an
/// optional dark dot, from fixed pixel rows.
pub(super) fn draw_radio_box(list: &mut List, x: i32, y: i32, checked: bool) {
    // Left inset and width of each of the 12 rows of the round box.
    const ROWS: [(i32, u32); 12] = [
        (4, 4),
        (2, 8),
        (1, 10),
        (1, 10),
        (0, 12),
        (0, 12),
        (0, 12),
        (0, 12),
        (1, 10),
        (1, 10),
        (2, 8),
        (4, 4),
    ];
    for (row, &(inset, width)) in ROWS.iter().enumerate() {
        let row_y = y + row as i32;
        list.fill(x + inset, row_y, width, 1, draw::gray(0));
        if width > 2 {
            list.fill(x + inset + 1, row_y, width - 2, 1, draw::gray(15));
        }
    }
    if checked {
        list.fill(x + 5, y + 4, 2, 1, draw::gray(0));
        list.fill(x + 4, y + 5, 4, 2, draw::gray(0));
        list.fill(x + 5, y + 7, 2, 1, draw::gray(0));
    }
}

/// Draw one scrollbar with an up button, a track with a thumb and a down
/// button. `x` is the left edge of the bar and `y` the top of the control.
pub(super) fn draw_scrollbar(list: &mut List, x: i32, y: i32, sb: &ScrollGeom, focused: bool) {
    list.fill(x, y + sb.up_y, SCROLLBAR_W, SCROLLBAR_BTN_H, draw::gray(12));
    list.fill(x, y + sb.track_y, SCROLLBAR_W, sb.track_h, draw::gray(13));
    list.fill(
        x,
        y + sb.down_y,
        SCROLLBAR_W,
        SCROLLBAR_BTN_H,
        draw::gray(12),
    );
    list.fill(x, y + sb.track_y - 1, SCROLLBAR_W, 1, draw::gray(8));
    list.fill(x, y + sb.down_y, SCROLLBAR_W, 1, draw::gray(8));
    draw_arrow(list, x, y + sb.up_y, true);
    draw_arrow(list, x, y + sb.down_y, false);
    list.fill(
        x + 1,
        y + sb.thumb_y,
        SCROLLBAR_W - 2,
        sb.thumb_h,
        draw::gray(if focused { 4 } else { 8 }),
    );
}

/// Draw a small triangle arrow centered in one scrollbar button.
pub(super) fn draw_arrow(list: &mut List, x: i32, y: i32, up: bool) {
    for row in 0..4u32 {
        let width = if up { 1 + 2 * row } else { 7 - 2 * row };
        let left = x + (SCROLLBAR_W as i32 - width as i32) / 2;
        list.fill(left, y + 4 + row as i32, width, 1, draw::gray(0));
    }
}

pub(super) struct DialogLayout {
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) w: u32,
    pub(super) h: u32,
    pub(super) content_x: i32,
    pub(super) content_y: i32,
    pub(super) content_w: u32,
    pub(super) content_h: u32,
    pub(super) text_x: i32,
    pub(super) text_y: i32,
    pub(super) lines: Vec<(usize, usize)>,
    pub(super) button_y: i32,
    pub(super) buttons: [(u32, i32, u32); 3],
    pub(super) button_count: usize,
    /// Gray picker swatch rectangles.
    pub(super) swatches: [(i32, i32, u32, u32); 16],
    /// RGB picker slider rectangles.
    pub(super) sliders: [(i32, i32, u32, u32); 3],
    /// RGB picker preview swatch rectangle.
    pub(super) preview: Option<(i32, i32, u32, u32)>,
}

#[derive(Clone, Copy)]
pub(super) enum DialogClick {
    Button(u32),
    Swatch(usize),
    Slider(usize),
}

pub(super) fn picker_gray_level(color: u32, _ramp: &[u32; 16]) -> u32 {
    if color <= 15 {
        color
    } else {
        let rgb = color & 0x00ff_ffff;
        let r = (rgb >> 16) & 0xff;
        let g = (rgb >> 8) & 0xff;
        let b = rgb & 0xff;
        let lum = (r * 299 + g * 587 + b * 114) / 1000;
        ((lum * 15 + 127) / 255).min(15)
    }
}

pub(super) fn picker_rgb(color: u32, ramp: &[u32; 16]) -> u32 {
    if color <= 15 {
        ramp[(color & 15) as usize] & 0x00ff_ffff
    } else {
        color & 0x00ff_ffff
    }
}

pub(super) fn rgb_channel(color: u32, channel: usize) -> u32 {
    ((color >> (16 - channel.min(2) * 8)) & 0xff) as u32
}

pub(super) fn set_rgb_channel(color: u32, channel: usize, value: u32) -> u32 {
    let shift = 16 - channel.min(2) * 8;
    (color & !(0xff << shift)) | ((value & 0xff) << shift)
}

/// Value of a horizontal slider from a pointer x position.
pub(super) fn slider_value_at(x: i32, w: u32, mx: i32, min: u32, max: u32) -> u32 {
    if max <= min {
        return min;
    }
    let thumb = 8u32.min(w);
    let usable = w.saturating_sub(thumb);
    if usable == 0 {
        return min;
    }
    let offset = (mx - (x + thumb as i32 / 2)).clamp(0, usable as i32) as u64;
    min + ((offset * u64::from(max - min) + u64::from(usable) / 2) / u64::from(usable)) as u32
}

/// Thumb left edge of a horizontal slider for `value`.
pub(super) fn slider_thumb_x(x: i32, w: u32, min: u32, max: u32, value: u32) -> i32 {
    if max <= min {
        return x;
    }
    let thumb = 8u32.min(w);
    let usable = w.saturating_sub(thumb);
    let clamped = value.clamp(min, max) - min;
    x + ((u64::from(clamped) * u64::from(usable)) / u64::from(max - min)) as i32
}

pub(super) enum FileDialogClick {
    Row(usize),
    Button(u32),
    Field(i32),
}

pub(super) struct FileDialogLayout {
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) w: u32,
    pub(super) h: u32,
    pub(super) content_x: i32,
    pub(super) content_y: i32,
    pub(super) content_w: u32,
    pub(super) content_h: u32,
    pub(super) dir_y: i32,
    pub(super) list_x: i32,
    pub(super) list_y: i32,
    pub(super) list_w: u32,
    pub(super) list_h: u32,
    pub(super) field_x: i32,
    pub(super) field_y: i32,
    pub(super) field_w: u32,
    pub(super) field_h: u32,
    pub(super) button_y: i32,
    pub(super) buttons: [(u32, i32, u32); 3],
    pub(super) button_count: usize,
}

pub(super) fn file_dialog_button_label(dialog: &FileDialog, button: u32) -> &'static [u8] {
    if dialog.overwrite {
        if button == 0 { b"Yes" } else { b"No" }
    } else if button == 2 {
        b"New folder"
    } else if dialog.kind == FILE_DIALOG_OPEN {
        if button == 0 { b"Open" } else { b"Cancel" }
    } else {
        if button == 0 { b"Save" } else { b"Cancel" }
    }
}

pub(super) fn dialog_buttons(dialog: &Dialog) -> ([u32; 3], usize) {
    if dialog.kind == DIALOG_ALERT {
        return ([DIALOG_BUTTON_OK, 0, 0], 1);
    }
    if dialog.kind == DIALOG_GRAY_PICKER || dialog.kind == DIALOG_RGB_PICKER {
        return ([DIALOG_BUTTON_OK, DIALOG_BUTTON_CANCEL, 0], 2);
    }
    let mut values = [0u32; 3];
    let mut count = 0;
    for button in [DIALOG_BUTTON_YES, DIALOG_BUTTON_NO, DIALOG_BUTTON_CANCEL] {
        if dialog.buttons & button != 0 {
            values[count] = button;
            count += 1;
        }
    }
    (values, count)
}

pub(super) fn dialog_button_label(button: u32) -> &'static [u8] {
    match button {
        DIALOG_BUTTON_OK => b"OK",
        DIALOG_BUTTON_YES => b"Yes",
        DIALOG_BUTTON_NO => b"No",
        DIALOG_BUTTON_CANCEL => b"Cancel",
        _ => b"",
    }
}

/// Split a dialog message into byte ranges that fit in `cols` characters.
pub(super) fn wrap_dialog_message(text: &[u8], cols: usize) -> Vec<(usize, usize)> {
    let mut lines = Vec::new();
    if cols == 0 || text.is_empty() {
        return lines;
    }
    let mut line_start = 0usize;
    let mut line_cols = 0usize;
    let mut index = 0usize;
    while index < text.len() {
        if text[index] == b'\n' {
            lines.push((line_start, index - line_start));
            index += 1;
            line_start = index;
            line_cols = 0;
            continue;
        }
        let next = next_char_boundary(text, index);
        let cells = text_cells(&text[index..next]);
        if line_cols + cells > cols && index > line_start {
            lines.push((line_start, index - line_start));
            line_start = index;
            line_cols = 0;
        }
        line_cols += cells;
        index = next;
    }
    if line_start < text.len() {
        lines.push((line_start, text.len() - line_start));
    }
    lines
}

pub(super) fn draw_file_dialog(
    list: &mut List,
    dialog: &FileDialog,
    layout: &FileDialogLayout,
    theme: &Theme,
    art: &ThemeArt,
) {
    let x = layout.x;
    let y = layout.y;
    let title_y = y + ((theme.top() as i32 - 16).max(0) / 2);
    draw_chrome_frame(list, x, y, layout.w, layout.h, theme, art, true);
    list.fill(
        layout.content_x,
        layout.content_y,
        layout.content_w,
        layout.content_h,
        theme.control_bg,
    );
    let title_x =
        x + if theme.frame.is_some() {
            theme.left() as i32
        } else {
            0
        } + 4;
    let max_cells = ((layout.content_w.saturating_sub(8)) / 8) as usize;
    let title = truncate_utf8_cells(&dialog.title[..dialog.title_len], max_cells);
    if !title.is_empty() {
        list.text(title_x, title_y, theme.title_fg, title);
    }
    let dir_x = x + FILE_DIALOG_PAD as i32;
    let focus = if dialog.overwrite {
        dialog.confirm_focus
    } else {
        dialog.focus
    };
    if dialog.overwrite {
        let name = String::from_utf8_lossy(&dialog.name);
        let message = format!("Overwrite {name}?");
        let visible = truncate_utf8_cells(message.as_bytes(), max_cells);
        list.text(dir_x, layout.dir_y, theme.control_fg, visible);
    } else {
        let dir_text = if dialog.dir.is_empty() {
            "/".to_string()
        } else {
            format!("{}/", dialog.dir)
        };
        let visible = truncate_utf8_cells(dir_text.as_bytes(), max_cells);
        list.text(dir_x, layout.dir_y, theme.control_fg, visible);
        list.fill(
            layout.list_x,
            layout.list_y,
            layout.list_w,
            layout.list_h,
            theme.border_off,
        );
        if layout.list_w > 2 && layout.list_h > 2 {
            list.fill(
                layout.list_x + 1,
                layout.list_y + 1,
                layout.list_w - 2,
                layout.list_h - 2,
                theme.control_bg,
            );
        }
        let cols = ((layout.list_w.saturating_sub(10)) / 8) as usize;
        for row in 0..FILE_DIALOG_ROWS {
            let entry_index = dialog.top + row;
            let Some(entry) = dialog.entries.get(entry_index) else {
                break;
            };
            let row_y = layout.list_y + 1 + row as i32 * FILE_DIALOG_ROW_H as i32;
            let selected = dialog.selected == Some(entry_index);
            if selected {
                list.fill(
                    layout.list_x + 1,
                    row_y,
                    layout.list_w.saturating_sub(2),
                    FILE_DIALOG_ROW_H,
                    theme.control_fg,
                );
            }
            let label = if entry.name == ".." {
                b"..".to_vec()
            } else if entry.kind == FileKind::Dir {
                format!("{}/", entry.name).into_bytes()
            } else {
                entry.name.as_bytes().to_vec()
            };
            let visible = truncate_utf8_cells(&label, cols);
            if !visible.is_empty() {
                list.text(
                    layout.list_x + 5,
                    row_y,
                    if selected {
                        theme.control_bg
                    } else {
                        theme.control_fg
                    },
                    visible,
                );
            }
        }
        if dialog.entries.len() > FILE_DIALOG_ROWS {
            let track_h = layout.list_h.saturating_sub(2);
            let thumb_h = ((FILE_DIALOG_ROWS as u32 * track_h) / dialog.entries.len() as u32)
                .max(4)
                .min(track_h);
            let scroll_max = dialog.entries.len() - FILE_DIALOG_ROWS;
            let thumb_y = layout.list_y
                + 1
                + if scroll_max > 0 {
                    ((dialog.top as u32) * (track_h - thumb_h)) / scroll_max as u32
                } else {
                    0
                } as i32;
            list.fill(
                layout.list_x + layout.list_w as i32 - 7,
                thumb_y,
                4,
                thumb_h,
                draw::gray(9),
            );
        }
        list.fill(
            layout.field_x,
            layout.field_y,
            layout.field_w,
            layout.field_h,
            theme.control_fg,
        );
        if layout.field_w > 2 && layout.field_h > 2 {
            list.fill(
                layout.field_x + 1,
                layout.field_y + 1,
                layout.field_w - 2,
                layout.field_h - 2,
                theme.control_bg,
            );
        }
        let padding = 4u32;
        let cols = text_field_cols(layout.field_w);
        let text_y = layout.field_y + (layout.field_h.saturating_sub(16) / 2) as i32;
        let field = &dialog.name[..];
        let (display, color) = if field.is_empty() {
            (&b"Name"[..], draw::gray(9))
        } else {
            (field, theme.control_fg)
        };
        let caret = dialog.caret.min(field.len());
        let (start, start_cell) = field_view(field, caret, cols);
        if !field.is_empty() {
            let anchor = dialog.anchor.min(field.len());
            let (sel_start, sel_end) = text_selection(field, anchor, caret);
            if sel_end > sel_start {
                let start_col = text_cells_tab(&field[..sel_start])
                    .saturating_sub(start_cell)
                    .min(cols);
                let end_col = text_cells_tab(&field[..sel_end])
                    .saturating_sub(start_cell)
                    .min(cols);
                if end_col > start_col {
                    list.fill(
                        layout.field_x + padding as i32 + (start_col as i32) * 8,
                        text_y,
                        ((end_col - start_col) as u32) * 8,
                        16,
                        draw::gray(11),
                    );
                }
            }
        }
        let visible = expand_tabs(&display[start..], start_cell, cols);
        if !visible.is_empty() {
            list.text(layout.field_x + padding as i32, text_y, color, &visible);
        }
        let col = text_cells_tab(&field[..caret])
            .saturating_sub(start_cell)
            .min(cols);
        list.fill(
            layout.field_x + padding as i32 + col as i32 * 8,
            text_y,
            2,
            16,
            theme.control_fg,
        );
    }
    for &(button, button_x, button_w) in &layout.buttons[..layout.button_count] {
        let focused = button as usize == focus;
        let border = if focused {
            theme.control_fg
        } else {
            theme.border_off
        };
        let fill = draw::gray(if focused { 14 } else { 12 });
        list.fill(button_x, layout.button_y, button_w, DIALOG_BUTTON_H, border);
        if button_w > 2 && DIALOG_BUTTON_H > 2 {
            list.fill(
                button_x + 1,
                layout.button_y + 1,
                button_w - 2,
                DIALOG_BUTTON_H - 2,
                fill,
            );
        }
        let label = file_dialog_button_label(dialog, button);
        if !label.is_empty() {
            list.text(
                button_x + DIALOG_BUTTON_PAD as i32,
                layout.button_y + 2,
                theme.control_fg,
                label,
            );
        }
    }
}

pub(super) fn draw_dialog(
    list: &mut List,
    dialog: &Dialog,
    layout: &DialogLayout,
    theme: &Theme,
    art: &ThemeArt,
) {
    let x = layout.x;
    let y = layout.y;
    let title_y = y + ((theme.top() as i32 - 16).max(0) / 2);
    draw_chrome_frame(list, x, y, layout.w, layout.h, theme, art, true);
    list.fill(
        layout.content_x,
        layout.content_y,
        layout.content_w,
        layout.content_h,
        theme.control_bg,
    );
    let title_x =
        x + if theme.frame.is_some() {
            theme.left() as i32
        } else {
            0
        } + 4;
    let max_cells = ((layout.content_w.saturating_sub(8)) / 8) as usize;
    let title = truncate_utf8_cells(&dialog.title[..dialog.title_len], max_cells);
    if !title.is_empty() {
        list.text(title_x, title_y, theme.title_fg, title);
    }
    for (line_index, &(start, len)) in layout.lines.iter().enumerate() {
        if len > 0 {
            list.text(
                layout.text_x,
                layout.text_y + line_index as i32 * LIST_ROW_H as i32,
                theme.control_fg,
                &dialog.message[start..start + len],
            );
        }
    }
    if dialog.kind == DIALOG_GRAY_PICKER {
        for (level, &(sx, sy, sw, sh)) in layout.swatches.iter().enumerate() {
            list.fill(sx, sy, sw, sh, level as u32);
            if dialog.color as usize == level {
                let c = theme.control_fg;
                list.fill(sx - 1, sy - 1, sw + 2, 1, c);
                list.fill(sx - 1, sy + sh as i32, sw + 2, 1, c);
                list.fill(sx - 1, sy - 1, 1, sh + 2, c);
                list.fill(sx + sw as i32, sy - 1, 1, sh + 2, c);
            }
        }
    } else if dialog.kind == DIALOG_RGB_PICKER {
        let labels = [b"R", b"G", b"B"];
        for (channel, &(sx, sy, sw, sh)) in layout.sliders.iter().enumerate() {
            list.text(layout.content_x + 8, sy, theme.control_fg, labels[channel]);
            if sw > 8 {
                list.fill(sx + 4, sy + (sh / 2) as i32 - 1, sw - 8, 2, draw::gray(8));
            }
            let value = rgb_channel(dialog.color, channel);
            let tx = slider_thumb_x(sx, sw, 0, 255, value);
            list.fill(
                tx,
                sy + 1,
                8u32.min(sw),
                sh.saturating_sub(2),
                theme.control_fg,
            );
        }
        if let Some((px, py, pw, ph)) = layout.preview {
            list.fill(px, py, pw, ph, draw::gray(8));
            if pw > 4 && ph > 4 {
                list.fill(
                    px + 2,
                    py + 2,
                    pw - 4,
                    ph - 4,
                    sver_vm::settings::RGB_FLAG | (dialog.color & 0x00ff_ffff),
                );
            }
        }
    }
    for button_index in 0..layout.button_count {
        let (value, button_x, button_w) = layout.buttons[button_index];
        let focused = button_index == dialog.focus;
        let border = if focused {
            theme.control_fg
        } else {
            theme.border_off
        };
        let fill = draw::gray(if focused { 14 } else { 12 });
        list.fill(button_x, layout.button_y, button_w, DIALOG_BUTTON_H, border);
        if button_w > 2 && DIALOG_BUTTON_H > 2 {
            list.fill(
                button_x + 1,
                layout.button_y + 1,
                button_w - 2,
                DIALOG_BUTTON_H - 2,
                fill,
            );
        }
        let label = dialog_button_label(value);
        if !label.is_empty() {
            list.text(
                button_x + DIALOG_BUTTON_PAD as i32,
                layout.button_y + 2,
                theme.control_fg,
                label,
            );
        }
    }
}
