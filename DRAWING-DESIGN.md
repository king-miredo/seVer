# Drawing app - Design

Decided (2026-12-30).

The drawing app edits SVI1 images: icons, sprites, theme art and general
pixel art. It is a stock app with its own window. It is separate from the
theme editor, which comes next. Both apps use the same drawing core for
SVI1 read and write, pixels, tools, undo and canvas drawing. The image
viewer shares the SVI1 read and write code later.

No guest ABI or memory-map change. The app uses the existing window,
control, draw, file, dialog and key syscalls. It draws its canvas into its
own window surface with the normal draw engine.

## App identity and window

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
  - A menu bar: `File` (`New gray`, `New RGB`, `Open`, `Save`, `Save as`,
    `Close`), `Edit` (`Undo`, `Redo`) and `View` (`Zoom in`, `Zoom out`,
    `100%`).
  - A top tool row: a radio group for `Pencil`, `Line`, `Rect`, `Fill` and
    `Pick`, then `Undo` and `Redo` buttons. The checked radio shows the
    current tool.
  - A canvas view area in the middle. It fills the space between the tool
    row and the bottom bars. The app draws the canvas here.
  - A bottom-right button row: `Color`, `Zoom -` and `Zoom +`. `Color`
    opens the host gray picker for a gray image and the host RGB picker for
    a color image. `Zoom -` and `Zoom +` step through the zoom levels.
  - A palette row drawn by the app at the bottom left: 16 swatches and a
    selection mark. A click on a swatch picks that color.
  - A status label at the bottom: the file name or `untitled`, the image
    size and format, and a short status message (`saved`, `modified`, and
    so on).
- **Resize:** the tool row and bottom rows stay at their edges. The canvas
  view area and the app-drawn background follow the new client size.
- **Input:** mouse events in the canvas area edit or pan the image. A click
  on a palette swatch picks a color. Native controls handle their own
  clicks and keys. The existing window focus and mouse capture rules apply.

## Canvas and SVI1 files

- **Format:** SVI1 version 1 only, the same format as theme art and icons:
  an 8-byte header `[SVI1, version 1, format, width, height]`, then pixel
  bytes. Format 0 is 16-tone gray, row stride `ceil(width / 2)`, high nibble
  first. Format 1 is 32-bit `0x00RRGGBB`, 4 bytes little-endian per pixel.
  The file size must match the header exactly.
- **Size:** width and height 1 to 255, the limit of the header bytes. The
  app rejects 0 and bad sizes, formats or file sizes.
- **New image:** 128x128, filled with white (level 15 in gray format, or
  `0x00FFFFFF` in format 1). Use `File` then `New gray` or `New RGB`.
  `New gray` always works. `New RGB` needs the color screen mode; on a gray
  screen it shows an alert and does nothing.
- **Open:** keeps the file's format and size. A format 1 image on a gray
  screen shows as nearest gray, as the draw engine does for any RGB color.
  Saving keeps the original format and RGB values.
- **Save and Save as:** write the current format and size. Save with no
  path opens the host Save dialog. Save as always opens the Save dialog.
- **Launch argument:** if the app starts with a path, it opens that file,
  or uses the path for a new blank image when the file does not exist.
  Without an argument it starts with an untitled 128x128 image. The blank
  image format follows the screen mode: gray on a gray screen, RGB on a
  color screen.
- **Unsaved changes:** any pixel change sets a changed flag. New, Open and
  Close ask `Save changes?` with Yes, No and Cancel when it is set. Yes
  saves first (Save as when there is no path), No discards, Cancel stays.
  A failed save keeps the app on the current image and shows `save failed`.
- **Memory:** the app keeps one `u32` per pixel (0 to 15 for gray, or
  `0x00RRGGBB` for RGB) so all tools and color pick compare one value.
  The largest 255x255 RGB image uses about 260 KiB. Files are read in
  4096-byte chunks by the existing file calls.

## Palettes and color

- **16-tone format:** 16 swatches for ramp levels 0 to 15. A gray image uses
  16-tone colors. In color mode the swatches follow the active ramp.
- **32-bit format:** 16 fixed classic colors plus a `Color` button. The
  fixed colors are black `000000`, blue `0000aa`, green `00aa00`, cyan
  `00aaaa`, red `aa0000`, magenta `aa00aa`, brown `aa5500`, light gray
  `aaaaaa`, dark gray `555555`, light blue `5555ff`, light green `55ff55`,
  light cyan `55ffff`, light red `ff5555`, light magenta `ff55ff`, yellow
  `ffff55` and white `ffffff`. `Color` opens the host RGB picker dialog
  with the current color and accepts any `0x00RRGGBB` value.
- **Current color:** the app keeps one current gray level and one current
  RGB color. The active format picks which one is in use. The selection
  mark sits on the matching swatch. When a picked or typed RGB color is not
  in the fixed palette, the palette row gets a border in that color.
- **Pick:** reads the pixel under the click. In a gray image it selects that
  level. In a color image it selects that RGB value, including one that is
  not in the fixed palette.

## Tools

All tools work on integer canvas pixels. A click must start on the image.
Left button drags stay captured by the window; positions outside the image
clamp to the nearest edge.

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
- **Preview:** Line, Rect and Pencil keep a copy of the pixel buffer from
  the drag start. Line and Rect restore that copy and draw the current
  shape on each drag sample. Release keeps the result when it changed;
  Escape restores the copy. The pre-drag copy is the undo snapshot.
- **Undo and Redo:** full snapshots of the pixel buffer, 8 steps deep.
  Undo and Redo buttons, menu items and `Ctrl+Z` and `Ctrl+Y` (also
  `Ctrl+Shift+Z`) work. A new edit clears the redo stack. New and Open
  clear both stacks. Undo with no step shows `nothing to undo`; Redo with
  no step shows `nothing to redo`.

## Canvas view and zoom

- **Zoom levels:** 1x, 2x, 4x, 8x and 16x, starting at 1x. `Zoom -`,
  `Zoom +`, the View menu and `Ctrl+-`, `Ctrl+=` (or `Ctrl++`) and `Ctrl+0`
  change or reset the zoom. Zoom keeps the source point at the view center
  in place when it can. New, Open and `100%` go back to 1x.
- **Placement:** the image is centered in the view when it fits at the
  current zoom. When it is larger than the view, scroll offsets pick the
  visible part. The mouse wheel over the view scrolls vertically by 32
  view pixels per notch. A right-button or middle-button drag in the view
  pans both axes.
- **Drawing input:** the pointer maps to a source pixel through the zoom
  and scroll offset. A drag that leaves the image clamps to the nearest
  edge. Palette and control clicks never draw.
- **Rendering:** on each redraw the app draws the visible image strips
  first, then the neutral background only in the view around the image,
  then the 1-pixel border, the palette row and the current color mark. A
  full-window background is drawn only on the first frame and after a
  resize, so a redraw never flashes a blank white frame. Native controls
  stay above the app surface as usual.
- **Strips:** each visible image strip carries at most 12 KiB of pixel data.
  The app uses an SDK draw-list buffer of 28 KiB (4 KiB op area and 24 KiB
  data area), so one strip plus its ops fits, and the whole list stays well
  inside the 32 KiB kernel staging buffer. Format 0 strips are repacked
  from SVI1 high-nibble order to the draw engine's low-nibble order, like
  the host theme code. Format 1 strips use RGB32 directly. The draw engine
  `IMAGE_BLIT` scale field is the zoom level, and the strip lists clip to
  the view area.
- After a change the app redraws and calls `window_present` once. No change
  means no present.

## Shared drawing core

Add one module under `sver-sdk` (`sdk/src/paint.rs`), not a new crate. It
holds the code shared by Draw, the theme editor and the later image viewer:

- `SviImage`: parse and encode, size and format checks, pixel get and set.
- `Canvas`: width, height, format, pixels, pixel get and set, line,
  rectangle, flood fill and color pick helpers, plus region packing between
  SVI1 nibble order and draw-engine nibble order.
- `Undo`: the snapshot stack with a fixed depth.
- `for_each_strip`: turn a visible source rectangle into strips of at most
  12 KiB, with a callback that sends each strip to a draw list. The SDK
  `DrawList` gets an `image_blit` method and a constructor that takes a
  larger static word buffer.

The app keeps its layout, controls, menus, dialogs, file paths and event
loop. The theme editor adds theme rules and its own layout. The host theme
parser stays where it is; it is host code and does not depend on the SDK.

## Tests and checks

- Unit tests for the shared core on the host: SVI1 parse and encode round
  trip for odd and even widths, high-nibble order, bad headers and bad
  sizes, pixel get and set, line, rectangle, flood fill, pick, undo and
  redo, redo clear, undo depth, region packing and strip splitting.
- App and image builds, plus the stock trusted list update.
- Xvfb check of the window: each tool, palette and `Color`, Pick, Undo
  and Redo, zoom and pan, New gray and New RGB in color mode, Open/Save/
  Save as, close prompt, resize and minimum size, and a save/open round
  trip.

## Out of scope for the first version

- Selection, move, copy and paste, layers, text, ellipse or other shapes,
  eraser, brush size, palette editing, multiple documents and animation.
  PNG, JPG and GIF are not drawing-app formats; GIF belongs to the later
  image viewer. Theme rules and theme preview belong to the theme editor.
  Sizes above 255x255 use other formats later.

## Answers recorded from review

- Zoom is in the first version. It steps 1x, 2x, 4x, 8x and 16x.
- On a color screen, File > New lets you pick gray or RGB. On a gray screen
  it makes gray images only.
- 255x255 is the canvas limit. Larger images use other formats later.
- A color SVI1 on a gray screen shows as nearest gray and keeps its RGB
  values when saved.
- The 16-color RGB palette is fine.
- Undo keeps 8 snapshots.
- The shared `sver-sdk` paint module is the core for Draw, the theme editor
  and the image viewer.
