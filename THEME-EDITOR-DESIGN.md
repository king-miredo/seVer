# Theme editor - Design

Decided (2026-12-30).

The theme editor edits seVer bitmap themes: the manifest and the four SVI1 art
files (`focus`, `unfocused`, `close_focus`, `close_unfocused`). It is a stock
app with its own window, separate from Draw. It shares the SVI1 read and write
core in `sver-sdk` (`sdk/src/paint.rs`) with Draw and the later image viewer:
same image type, canvas tools, undo and strip drawing. The editor adds theme
rules, a split guide and live preview.

The app uses the existing window, control, draw, file, dialog, key and theme
syscalls, plus the new `file_mkdir` syscall (65) that creates one folder. No
memory-map change. One small host change is needed for preview reload; it is
listed below.

## App identity and window

- **Folder and id:** `apps/theme-edit/`, id `theme-edit`.
- **Name and category:** name `Theme Editor`, category `tool`.
- **Icon:** a 16x16 SVI1 format 0 icon, checked by `sver app build`.
- **Permission:** stock trusted app, like Draw. Add `theme-edit` to the
  trusted stock list in `runner/src/perm.rs` and to the Settings trusted
  list. It has no `perm` line in its manifest. It writes theme files with the
  normal file calls.
- **Window:** starts at 560x310 client pixels. It is resizable with a
  480x280 minimum. It fits a 640x360 screen with the task bar and title bar.
- **Layout:**
  - A menu bar: `File` (`New theme`, `Open theme`, `Save`, `Save as`,
    `Close`), `Edit` (`Undo`, `Redo`, `Copy to other variant`) and `View`
    (`Zoom in`, `Zoom out`, `100%`, `Show split guide`).
  - A top row: art radios `Focus`, `Unfocused`, `Close focus` and
    `Close unfocused`. The checked radio is the art in the canvas.
  - A second row: tool radios `Pencil`, `Line`, `Rect`, `Fill`, `Pick`, then
    `Undo` and `Redo` buttons.
  - A canvas view area in the middle, plus a right-side panel with four
    fields `X`, `Y`, `W`, `H` for the inner rectangle and an `Apply` button.
    A facts label below the fields shows the frame size, the corner widths
    and the title bar height. The fields apply to a frame art only.
  - A bottom row: the app-drawn palette (16 swatches and a selection mark),
    `Color`, `Zoom -`, `Zoom +`, `Preview`, `Stop preview` and `Preview
    dialog`.
  - A status label at the bottom: the theme folder id, the art name, the
    image size and format, and a short status message (`saved`, `modified`,
    `previewing`, and so on).
- **Resize:** the top rows and bottom row stay at their edges. The canvas
  view, the right panel and the app-drawn background follow the new client
  size.
- **Input:** mouse events in the canvas area edit or pan the art, like Draw.
  A click on a palette swatch picks a color. Native controls handle their
  own clicks and keys.

## Theme folder and files

- **Folder:** `<volume>/themes/<id>/`. The id follows the `theme` settings
  key rule: 1 to 63 bytes of ASCII letters, digits, `-` or `_`. The folder
  holds a `manifest` and the four art files the manifest names.
- **Manifest:** the host rules in `DESIGN.md`. UTF-8 text up to 512 bytes,
  `key=value` lines, `#` comments, blank lines ignored. Keys
  `frame_focus` and `frame_unfocused` (file name, then inner rectangle
  `<x>,<y>,<w>,<h>`), and `close_focus` and `close_unfocused` (file name).
  A file name has no `/` and is not `.` or `..`. The editor writes the four
  keys in that order and rewrites the whole manifest on save.
- **Frame art rules:** an SVI1 image 1 to 128 pixels per side. Both frame
  images must have the same size and the same inner rectangle. The inner
  rectangle must fit the image, with `w` and `h` at least 1, and `inner_y`
  (the title bar height) from 16 to 48.
- **Close art rules:** an SVI1 image with three equal square cells in one
  row: width equals three times the height, height 1 to 42.
- **SVI1 format:** the shared core rules. Format 0 is 16-tone gray with the
  high nibble first. Format 1 is 32-bit RGB. The file size must match the
  header. A theme art image saved on a gray screen keeps RGB values, like
  Draw.
- **Limits:** the theme limit is 128x128 for frames, not 255x255 as in Draw.
  The editor rejects larger files with an alert and a reason.
- **Open theme:** `File > Open theme` opens the host open dialog in
  `themes/`. The user picks a file in `themes/<id>/` (the manifest or an art
  file). The editor loads the manifest and all four art files. A missing or
  bad file shows an alert with the reason and stays on the current theme.
- **New theme:** `File > New theme` opens the host Save dialog in
  `themes/`. The user types a new theme id in the name field and submits.
  The dialog returns the path `themes/<id>`. The editor checks the id rule, then calls `file_mkdir` (65)
  on `themes/<id>`. If the call fails, for example because the path exists,
  it shows an alert with the reason and writes nothing. Then it writes a
  default manifest and four default art files:
  - `focus.svi` and `unfocused.svi`: 64x48, format 0, filled with level 15,
    inner rectangle `4,16,56,28`.
  - `close_focus.svi` and `close_unfocused.svi`: 36x12, format 0, filled with
    level 15.
  - The default format follows the screen mode, as in Draw.
- **Save and Save as:** `Save` writes the manifest and all four art files in
  the current folder. `Save as` opens the Save dialog in `themes/` and
  copies the theme to the chosen folder. Save runs the full theme validation first. A bad rule
  shows an alert and writes nothing.
- **Launch argument:** if the app starts with a path under `themes/<id>/`,
  it opens that theme. Without an argument it opens the theme named by the
  `theme` key in `settings` when it is valid, else it starts with no theme
  loaded and a blank canvas.
- **Unsaved changes:** any art pixel change, inner rectangle change or theme
  id change sets a changed flag. New theme, Open theme and Close ask
  `Save changes?` with Yes, No and Cancel, like Draw.
- **Memory:** the editor keeps the four art images in memory as one `u32`
  per pixel, the same as Draw. Each art has its own 8-step undo stack. The
  largest case is four 128x128 RGB images (64 KiB each) with 8 snapshots
  each, about 2.3 MiB, well inside the app image area and heap.

## Editing

- **Art choice:** the checked art radio picks which image the canvas shows.
  Each art keeps its own pixels, format, zoom and undo stack. Switching art
  always redraws and does not add an undo step.
- **Tools:** the same tools and rules as Draw: Pencil, Line, Rect, Fill and
  Pick, 1 pixel wide, with drag previews, Escape cancel, clamping outside
  the image, and one undo step per stroke. Undo and Redo buttons, menu items
  and `Ctrl+Z` / `Ctrl+Y` (also `Ctrl+Shift+Z`) work on the current art.
- **Copy to other variant:** `Edit > Copy to other variant` copies the
  current art to its partner: focus to unfocused and back, close focus to
  close unfocused and back. The partner gets the same pixels, size and
  format. When the size and format match, the partner's undo stack records
  the old art as one step; otherwise the partner's undo stack clears. When
  the art is already the same, nothing changes and the status shows `art is
  the same`. Otherwise the editor sets the changed flag and the status shows
  `copied to unfocused`, `copied to focus`, `copied to close unfocused` or
  `copied to close focus`.
- **Palette and color:** the same as Draw. A gray art uses 16 gray swatches.
  An RGB art uses the 16 fixed RGB colors and the `Color` button for the host
  RGB picker. `Pick` selects the color under the click. A gray art on a
  color screen follows the active ramp.
- **Inner rectangle:** the `X`, `Y`, `W`, `H` fields edit the inner
  rectangle of the frame pair. `Apply` validates the values and sets the
  rectangle on both frame specs. A bad value shows `inner rectangle must fit
  the image` or `title bar height must be 16 to 48` and changes nothing. The
  fields fill from the frame spec when a theme opens or the art changes to a
  frame.
- **Split guide:** with `View > Show split guide` on, the app draws thin
  contrasting lines over the frame canvas: the inner rectangle edges, the
  top/bottom and left/right corners, and the title bar height mark at the
  left edge. The guide is pixels on top of the view only; it is not part of
  the image and never saved. For close art it shows the two cell dividers.
  The guide defaults to on.
- **Zoom and pan:** the same as Draw. Zoom 1x, 2x, 4x, 8x and 16x, the wheel
  scrolls vertically by 32 view pixels per notch, and a right- or middle-button
  drag pans. `100%` resets to 1x. The view is centered when the art fits.
- **Rendering:** the same image-first redraw order as Draw. Visible strips of
  the art draw first, then the view background only around the visible art,
  then the split guide, border and palette. A full-window background draws
  only on the first frame and after a resize. Each strip carries at most
  12 KiB of pixel data, using the SDK strip helpers and draw-list buffer. A
  change redraws and calls `window_present` once.

## Preview

- **What preview shows:** `Preview` saves the theme to its folder, then calls
  `theme_preview` (51) with the theme id and the current saved theme
  descriptor. The whole desktop then uses the theme: the editor window, other
  windows in focused and unfocused states, dialogs and the task bar. The user
  can click another window to see the unfocused frame. `Preview dialog` opens
  a short host message dialog so the dialog frame shows with the theme.
- **Descriptor:** the editor reads the `theme` settings keys from the
  volume `settings` file and builds the 16-word descriptor with the same
  rules as the Settings app. A missing or bad `settings` file uses the
  defaults. The editor does not change those keys; the active theme stays a
  Settings choice.
- **Timeout:** the kernel reverts a preview after 10 seconds
  (`settings::PREVIEW_SECONDS`). The status shows `preview ended` when the
  time is up; the edited theme files stay saved.
- **Stop preview:** `Stop preview` calls `theme_set` (50) with the saved
  descriptor and saved theme id. Closing the window or exiting the app also
  cancels the preview, as the kernel already does.
- **Host change:** today the host loads art only when the preview
  id differs from the loaded id. The editor edits one folder in place, so
  its id does not change between previews. Change the host to reload the
  theme folder art on each `theme_preview` call with a valid id, even when
  the id matches the loaded id. The host still reads files only on a preview
  call, not each frame. `theme_set` keeps the current rule.
- **No Keep and Revert:** the editor has no Keep or Revert. It saves files;
  temporary preview reverts by timer or on exit. Choosing the active theme
  and keeping its colors stays in Settings.

## Shared core and app code

- The editor uses `SviImage`, `Canvas`, `Undo`, `for_each_strip` and
  `DrawList::image_blit` from `sdk/src/paint.rs` and adds no new crate.
- Theme manifest text, the theme rules and the SVI1 size limits live in the
  app. The host `runner/src/theme.rs` parser stays the authority. Add host
  unit tests for the preview reload change.
- The app keeps its layout, controls, menus, dialogs, file paths and event
  loop, like Draw.

## Tests and checks

- Host tests for the preview reload change: a second `theme_preview` with
  the same id loads changed art from disk. `file_mkdir` (65) is in the file
  API and has bridge, backend and kernel bad-input tests.
- App build, image build and trusted list updates.
-   Xvfb check: open `classic`, edit each art with the tools, palette, `Color`,
  Pick, undo and redo, copy between variants, inner rectangle fields and
  errors, split guide, zoom and pan, preview with changed art and dialog,
  timeout, stop preview, New theme, Save and Save as (dialogs start in
  `themes`), close prompt, resize and minimum size, and a save/open round
  trip.
- Verify that the editor writes `themes/<id>/manifest` and art with its
  trusted capability and that a fresh boot loads the saved theme.

## Out of scope for the first version

- Palette editing, task bar and menu bar bitmaps (the host has no bitmap
  support for them yet), multiple themes open at once, selection, move,
  general copy and paste, layers, text, ellipse, eraser and brush size. PNG and JPG are not theme
  formats. A theme list view with thumbnails comes later if needed.
- Art canvas resize after creation comes later. It is smart: each close
  button cell stays centered, and the title bar and borders stretch like real
  windows to fit the new size.
