# Drawing app - Design

Draft for review (2026-12-30). Items marked Proposed wait for a yes.

The drawing app edits SVI1 images: icons, sprites, theme art and general
pixel art. It is a stock app with its own window. It is separate from the
theme editor, which comes next. Both apps use the same drawing core for
SVI1 read and write, pixels, tools, undo and canvas drawing. The image
viewer shares the SVI1 read and write code later.

No guest ABI or memory-map change. The app uses the existing window,
control, draw, file, dialog and key syscalls. It draws its canvas into its
own window surface with the normal draw engine.

## App identity and window (proposed)

- **Folder and id:** `apps/draw/`, id `draw`.
- **Name and category:** name `Draw`, category `tool`.
- **Icon:** a 16x16 SVI1 format 0 icon, checked by `sver app build`.
- **Permission:** stock trusted app, like Editor and Files. Add `draw` to
  the trusted stock list in `runner/src/perm.rs` and to the Settings trusted
  list. It has no `perm` line in its manifest. It writes files through the
  host file dialog and the normal file syscalls.
- **Window:** starts at 480x300 client pixels. It is resizable with a
  400x240 minimum. On a 640x360 screen it fits with room to spare.
- **Layout:**
  - A menu bar: `File` (`New`, `Open`, `Save`, `Save as`, `Close`) and
    `Edit` (`Undo`, `Redo`).
  - A top tool row: a radio group for `Pencil`, `Line`, `Rect`, `Fill` and
    `Pick`, then `Undo` and `Redo` buttons. The checked radio shows the
    current tool.
  - A canvas view area in the middle. It fills the space between the tool
    row and the bottom bars. The app draws the canvas here.
  - A palette row drawn by the app at the bottom: 16 swatches and a
    selection mark. A click on a swatch picks that color. For a color
    image, a native `Color...` button sits at the right end of this row
    and opens the host RGB picker. It is removed for a gray image.
  - A status label at the bottom: the path or `untitled`, the image size
    and format, and a short status message (`saved`, `modified`, and so
    on).
- **Resize:** the tool row and bottom bars stay at their edges. The canvas
  view area and the app-drawn background follow the new client size.
- **Input:** mouse events in the canvas area edit the image. A click on a
  palette swatch picks a color. Native controls handle their own clicks
  and keys. The existing window focus and mouse capture rules apply.

## Canvas and SVI1 files (proposed)

- **Format:** SVI1 version 1 only, the same format as theme art and icons:
  an 8-byte header `[SVI1, version 1, format, width, height]`, then pixel
  bytes. Format 0 is 16-tone gray, row stride `ceil(width / 2)`, high nibble
  first. Format 1 is 32-bit `0x00RRGGBB`, 4 bytes little-endian per pixel.
  The file size must match the header exactly.
- **Size:** width and height 1 to 255, the limit of the header bytes. The
  app rejects 0 and bad sizes, formats or file sizes.
- **New image:** 128x128, filled with white (level 15 in gray format, or
  `0x00FFFFFF` in format 1). Format follows the active screen mode: gray
  screen uses format 0, color screen uses format 1.
- **Open:** keeps the file's format and size. A format 1 image on a gray
  screen shows as nearest gray, as the draw engine does for any RGB color.
  Saving keeps the original format and RGB values. (See open question 3.)
- **Save and Save as:** write the current format and size. Save with no
  path opens the host Save dialog. Save as always opens the Save dialog.
- **Launch argument:** if the app starts with a path, it opens that file,
  or uses the path for a new blank image when the file does not exist.
  Without an argument it starts with an untitled 128x128 image.
- **Unsaved changes:** any pixel change sets a changed flag. New, Open and
  Close ask `Save changes?` with Yes, No and Cancel when it is set. Yes
  saves first (Save as when there is no path), No discards, Cancel stays.
  A failed save keeps the app on the current image and shows `save failed`.
- **Memory:** the app keeps one `u32` per pixel (0 to 15 for gray, or
  `0x00RRGGBB` for RGB) so all tools and color pick compare one value.
  The largest 255x255 RGB image uses about 260 KiB. Files are read in
  4096-byte chunks by the existing file calls.

## Palettes and color (proposed)

- **16-tone format:** 16 swatches for ramp levels 0 to 15. A gray image uses
  16-tone colors. In color mode the swatches follow the active ramp.
- **32-bit format:** 16 fixed classic colors plus a `Color...` button. The
  fixed colors are black `000000`, blue `0000aa`, green `00aa00`, cyan
  `00aaaa`, red `aa0000`, magenta `aa00aa`, brown `aa5500`, light gray
  `aaaaaa`, dark gray `555555`, light blue `5555ff`, light green `55ff55`,
  light cyan `55ffff`, light red `ff5555`, light magenta `ff55ff`, yellow
  `ffff55` and white `ffffff`. `Color...` opens the host RGB picker dialog
  with the current color and accepts any `0x00RRGGBB` value.
- **Current color:** shown by a selection mark on the swatch, or by the
  palette border when the color comes from `Color...` or Pick. Switching
  between a gray and a color image selects a sensible swatch for the new
  format.
- **Pick:** reads the pixel under the click. In a gray image it selects that
  level. In a color image it selects that RGB value, including one that is
  not in the fixed palette.

## Tools (proposed)

All tools work on integer canvas pixels. Left button drags stay captured
by the window; positions outside the canvas clamp to the nearest edge.

- **Pencil:** 1-pixel freehand. A click paints one pixel. A drag paints a
  1-pixel line from each sample to the next so fast moves leave no gaps.
  One undo step per stroke.
- **Line:** drag from the first point. A preview line follows the pointer.
  Release commits it; Escape cancels the preview. 1 pixel wide. One undo
  step.
- **Rect:** drag from the first corner. A preview 1-pixel outline
  rectangle follows the pointer. Release commits it; Escape cancels the
  preview. One undo step.
- **Fill:** 4-connected flood fill from the clicked pixel. Fills the
  contiguous area that matches the old pixel color with the current color.
  A click on the same color does nothing. One undo step.
- **Pick:** selects the color under the click. It does not change the
  image and adds no undo step.
- **Undo and Redo:** full snapshots of the pixel buffer, 8 steps deep.
  Undo and Redo buttons and `Ctrl+Z` and `Ctrl+Y` (also `Ctrl+Shift+Z`)
  work. A new edit clears the redo stack. New and Open clear both stacks.
  Undo with no step shows `nothing to undo`; Redo with no step shows
  `nothing to redo`.

## Canvas drawing (proposed)

- The canvas view is the image at 1:1 pixels, centered horizontally in the
  view area. If the image is taller than the view area, the mouse wheel
  scrolls it vertically by 16 pixels per notch. The 400-pixel minimum
  window width always fits a 255-pixel image.
- The app draws a neutral background, a 1-pixel border around the image,
  the visible image pixels, preview shapes for Line and Rect, the palette
  row and the current color mark. Native controls stay above the app
  surface as usual.
- The image goes to the surface with `IMAGE_BLIT` strips. Each strip
  carries at most 12 KiB of pixel data so it stays well inside the 32 KiB
  kernel staging buffer. Format 0 strips are repacked from SVI1 high-nibble
  order to the draw engine's low-nibble order, like the host theme code.
  Format 1 strips use RGB32 directly.
- After each change the app redraws the affected area and calls
  `window_present` once. No change means no present.

## Shared drawing core (proposed)

Add one module under `sver-sdk` (`sdk/src/paint/` or `sdk/src/paint.rs`), not
a new crate. It holds the code shared by Draw, the theme editor and the
later image viewer:

- `SviImage` parse and encode, size and format checks, pixel get and set.
- `Canvas`: width, height, format, pixels, line, rectangle, flood fill and
  color pick helpers, plus the conversion between SVI1 nibble order and
  draw-engine nibble order.
- `Undo`: the snapshot stack with a fixed depth.
- A strip-blit helper that turns a visible canvas range into draw list
  submissions.

The app keeps its layout, controls, menus, dialogs, file paths and event
loop. The theme editor adds theme rules and its own layout. The host theme
parser stays where it is; it is host code and does not depend on the SDK.

## Tests and checks (proposed)

- Unit tests for the shared core on the host: SVI1 parse and encode round
  trip for odd and even widths, high-nibble order, bad headers and bad
  sizes, pixel get and set, line, rectangle, flood fill, pick, undo and
  redo, redo clear, and undo depth.
- App and image builds, plus the stock trusted list update.
- Xvfb check of the window: each tool, palette and `Color...`, Pick, Undo
  and Redo, New/Open/Save/Save as, close prompt, resize and minimum size,
  wheel scroll on a tall image, and a save/open round trip.

## Out of scope for the first version

- Selection, move, copy and paste, layers, text, ellipse or other shapes,
  eraser, brush size, palette editing, zoom, multiple documents and
  animation. PNG, JPG and GIF are not drawing-app formats; GIF belongs to
  the later image viewer. Theme rules and theme preview belong to the
  theme editor.

## Open questions

1. **Name and id.** Is `apps/draw`, name `Draw`, category `tool` fine, or
   do you prefer `Paint` / `apps/paint`?
2. **Canvas size.** Proposed: max 255x255 from the SVI1 header, new image
   128x128, File > New always uses 128x128. Do you want a size chooser or
   presets (for example 64, 128, 255) in the first version? Or should the
   first version stay at 128x128?
3. **Color image on a gray screen.** Proposed: keep the RGB format and
   show nearest gray, so no color data is lost. The other choices are to
   convert the image to 16-tone for editing (saving loses color) or refuse
   to open it.
4. **RGB palette.** Proposed: 16 fixed classic-color swatches plus
   `Color...` with the host RGB picker. Is that enough, or do you want a
   larger fixed palette (for example 32 colors)?
5. **Undo depth.** Proposed: 8 snapshots. More is possible, but it uses
   more heap on large RGB images.
6. **View.** Proposed: 1:1 pixels with vertical wheel scroll and no zoom
   in the first version. Zoom comes later unless you want it now.
