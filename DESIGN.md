# seVer - Design

seVer (simple extraneous Virtual environment, retro) is a small virtual computer: a windowed desktop with a 16-level gray display by default (and an optional full-color mode) that runs as a program on a normal OS and on small Linux boards like the Pi Zero. It has its own programs, files and display.

How to read this file:

- **Decided** items are settled. **Proposed** items are tentative and can change.
- Working notes, history and open ideas live in `seVer-design-doc`.
- Milestones and current status live in `ROADMAP.md`.
- If code and this file disagree, stop and ask. Do not guess.

## Goals

- **Oldschool**: 16-level gray display by default (black to white, with a user-chosen color ramp), GNU Unifont, small, fast boot, runs on a Pi Zero, simple apps, Lua scripting. The UI can stay pure black and white on gray values 0 and 15.
- **Modern**: Rust, memory protection, a real window manager, good tools, crisp output at native resolution.
- Small and fast is the name of the game.

## System pieces

1. **Runner** - a Rust program on the host and the seVer runtime. It opens a window, passes pixels and input, runs the VM, and offers debug and agent text access. In the target design, the seVer UI service (windows, task bar, controls and dialogs) runs here as native host code and draws its own controls. It does not use host widget libraries. The current window server still runs in the guest kernel; the move is planned.
2. **Machine** - the virtual hardware: CPU, RAM, timer, disk images, display and draw engine, input, sound, a network and a host bridge. Guest code sees only this.
3. **Environment** - the seVer runtime exposed to apps. Apps are RV32 code. The guest kernel currently provides processes, memory, files and syscalls. It can later shrink or move into the runtime one service at a time.

The runner is the only part that knows the host OS. The same disk image runs on every host with the runtime.

## Decided

### Platform and ISA

- **Hosted first.** seVer runs as a Rust program on a normal OS. Bare metal is far off and not a near-term goal.
- **Pi Zero is a real target, but hosted.** It runs in a Linux desktop like any other host. Direct framebuffer or DRM output is not a first concern.
- **VM ISA: RISC-V RV32 (I + M + C)**, supervisor and user mode, Sv32 paging. No machine mode: the runner owns the machine, and seVer will not boot other operating systems.
- **Current VM: RV32IM.** The compressed (C) instructions are planned but not decoded yet.
- **No F or D extension, for now.** Floats use compiler soft-float routines (libgcc or compiler-builtins). This keeps CPU state small: no 32 floating-point registers to save and restore on a process switch, and plain `ilp32` works for C and Rust. Add F later only if float-heavy code (Lua, games) is too slow. Adding F changes the C ABI to `ilp32f`, so programs must be rebuilt. That is fine before the ABI is stable.
- **RV32M is implemented.** Multiply, divide and high-half multiplies are native. C and Rust programs need no software multiply or divide routines. Division by zero and signed overflow follow the RISC-V spec.
- Real toolchains exist (rustc, LLVM, GCC, Zig, TCC). A basic interpreter is a few hundred lines of Rust; a JIT can come later.
- **Apps: Rust `no_std` SDK** is the main path. Lua comes later as a system app.

### Display

- **Arbitrary resolution, no UI scale inside seVer.** The framebuffer is the actual canvas in framebuffer pixels. One framebuffer pixel is one seVer pixel: there is no UI scale inside the OS. 640x360 is the minimum target, not a fixed canvas. A larger framebuffer gives more room; it does not make the UI bigger. The runner may show each framebuffer pixel as an N×N block of host physical pixels with `--scale N` (1 to 8, default 1), so the window is readable on a HiDPI screen. Guest coordinates, input and the draw engine stay in framebuffer pixels. A draw list can still scale text and images by an integer factor.
- **Safe zone: 632x320 (79x20 Unifont cells).** The desktop and its chrome fit inside it.
- **Chrome layout (current):** treat the whole display area as the safe zone. The task bar spans the bottom edge and windows stay above it.
- **Chrome: 16px title row plus 16px task bar, always visible.** The smallest guaranteed app content is 632x288 (79x18 cells). That size works.
- The task bar lists open windows and the local clock.

### Screen modes

- **Two screen modes: 16-level gray (default) and 32-bit full color.** The user picks the mode at boot or in settings. Apps ask the OS which mode is active. Color is much heavier, so it is optional.
- **Gray format:** 4 bits per pixel, values 0 to 15. 0 is dark and 15 is bright. A 640x360 gray screen is 115,200 bytes.
- **Color ramp:** the display has a 16-entry ramp. Each entry is an RGB color. A gray value maps to a screen color through the ramp. Default: black to white. The user can change the ramp (for example, a green screen or sepia).
- **Palette stops:** the ramp is built from two or three color stops: dark and light, or dark, mid and light. Two stops: level `i` goes from dark to light at `i/15`. Three stops: levels 0–7 go from dark to mid, and levels 8–15 go from mid to light, at `i/15` across the whole ramp. Each channel is rounded to the nearest value. The Settings app edits the stops; users do not edit the 16 entries by hand.
- **Settings file:** `settings` at the volume root is plain text with `key=value` lines: `mode=gray` or `mode=color`, and `ramp=rrggbb,rrggbb` or `ramp=rrggbb,rrggbb,rrggbb` (six hex digits per stop). Unknown keys are ignored. A missing file or a bad known value means the defaults: gray mode and `000000` to `ffffff`. The kernel reads the file at boot and sets the mode and ramp before apps start. The Settings app writes the file on Apply.
- **Ramp preview:** a preview sets a temporary ramp. The kernel saves the ramp from before the preview, and the timer interrupt restores it after 10 seconds (`settings::PREVIEW_SECONDS`). A new preview keeps the saved ramp and restarts the time. `display_set_ramp` (Apply or Undo) or the app exit cancels the preview.
- **Apps trust only the order of gray values:** 0 is dark, 15 is bright. They do not depend on the real colors.
- **Color format:** 32 bits per pixel, 8 bits each for red, green and blue, 8 bits unused. A 640x360 color screen is 921,600 bytes. Use a small resolution in color mode on a Pi Zero.
- The UI can stay pure black and white on the gray display: use gray values 0 and 15.
- 1-bit is not a mode. The old 1-bit buffer is replaced.

### Draw engine (basic GPU)

- **The draw engine is a basic GPU and runs on the host** as part of the VM (native Rust in the runner). It is the only path to a surface. Hardware acceleration is not in scope now.
- **The engine owns all surfaces.** The screen is handle 0. App surfaces are created and destroyed by engine commands and have handles with a generation counter, so a stale handle fails. The kernel decides which process owns which handle. The screen cannot be destroyed. A screen mode change clears and reformats every surface and keeps handles valid. At most 64 surfaces exist (including the screen); a created surface has width and height 1 to 8192.
- **Apps never map a surface or the framebuffer.** An app that needs free-form pixels draws into its own RAM bitmap, then sends one image blit op. The source is the app's own memory; the target is a surface handle the app owns.
- **Draw lists:** an app builds a command list in its own memory. The header names the target surface and a clip list. The list has a capped length.
- **Clip list:** every list carries a list of clip rectangles. The engine clips each op to those rectangles.
- **Ops (basic set):** fill rectangle, copy rectangle, mask blit, text, line, image blit. Nothing more at first.
- **Logical colors:** a color in a list is a ramp level (0 to 15) or an RGB value. In gray mode, RGB is reduced to the nearest ramp level. In color mode, a ramp level maps through the ramp. A gray app runs in both modes without changes.
- **Text:** the machine holds the GNU Unifont JP 16.0.04 ROM: dual-width 8x16 and 16x16 glyphs for the whole BMP, including Japanese kana and kanji. Apps do not carry the font. A text op gives a string, a position, a color and an integer scale.
- **Submission:** one syscall submits a list. The kernel checks that the target surface belongs to the calling process, then passes the list to the engine. The engine checks bounds again.
- **Synchronous run:** the engine runs the whole list at submission and returns. The capped list length keeps the guest from stalling and keeps the timer interrupt on time.
- **Graphics are draw-list driven.** There is no direct app path to the framebuffer. Games and other free-form drawing use an app bitmap plus an image blit.
- **The window server uses the same engine** to composite app surfaces onto the screen with a clip list.
- Surfaces use the format of the active screen mode.

#### Draw list format (version 1)

- **Buffer:** one block of 32-bit words, little-endian. It holds the header, clips, ops and data. Offsets are byte offsets from the start of the buffer and are 4-byte aligned. The engine reads nothing outside the buffer.
- **Coordinates:** origin is the top-left corner of the surface. Coordinates are signed 32-bit pixel positions; widths and heights are unsigned 32-bit pixel counts.
- **Limits:** buffer at most 4 MiB. Clip list at most 64 rectangles.
- **Header (4 words):** magic (`SVDL`), version (1), target surface handle, clip count.
- **Clip list:** `clip count` rectangles follow the header. Each has four words: `x` (signed), `y` (signed), `w` (unsigned), `h` (unsigned). A clip is the union of these rectangles, cut to the surface bounds. Clip count 0 means the whole surface.
- **Ops:** each op starts with two words: `opcode` and `words` (total words in this op, including these two). Each known opcode must use its exact size. The engine rejects an unknown opcode.
- **Colors:** a color word is `0x0000_0000` to `0x0000_000F` for ramp level 0 to 15, or `0x8000_0000 | 0x00RRGGBB` for a direct RGB color. In gray mode, an RGB color becomes the nearest ramp level by brightness. In color mode, a ramp level maps through the ramp.
- **Data:** strings, masks and bitmaps sit in the same buffer, after the `END` op. Ops name them by byte offset.
- **Validation:** the engine checks the whole list before it draws: structure, sizes, offsets, colors and bounds. A bad list draws nothing and returns an error.
- **Status codes** (in `DRAW_STATUS`): 0 OK, 1 BAD_BUFFER, 2 BAD_HEADER, 3 BAD_OP, 4 BAD_DATA, 5 BAD_SURFACE, 6 BAD_COMMAND.
- **Scale:** all coordinates and sizes are surface pixels. There is no UI scale. `TEXT`, `MASK_BLIT` and `IMAGE_BLIT` each take an integer scale from 1 to 16. `COPY` stays 1:1.

| Op | Opcode | Fields after the 2-word op header |
| --- | --- | --- |
| `FILL` | 1 | x, y, w, h, color |
| `COPY` | 2 | dst x, dst y, w, h, src surface handle, src x, src y |
| `MASK_BLIT` | 3 | x, y, w, h, color, mask offset, scale |
| `TEXT` | 4 | x, y, color, string offset, string byte length, scale |
| `LINE` | 5 | x0, y0, x1, y1, color |
| `IMAGE_BLIT` | 6 | x, y, w, h, data offset, source format, scale |
| `END` | 7 | none |

- `FILL` fills a rectangle with one color.
- `COPY` copies opaque pixels from one surface to another, or within one surface. An overlapping copy in the same surface gives the result of a full copy (no smear). Pixels outside the source surface are skipped.
- `MASK_BLIT` uses a 1-bit mask. `w` and `h` are the source mask size. Each row is `(w + 7) / 8` bytes. Bit `x % 8` of byte `x / 8` is the bit for column x. A 1 paints the color; a 0 leaves the pixel unchanged. Scale N makes each mask pixel an N x N block, so the drawn size is (w x N) by (h x N) pixels.
- `TEXT` draws UTF-8 text with the Unifont JP ROM. A narrow glyph is 8x16 pixels and advances 8 pixels; a wide glyph is 16x16 pixels and advances 16 pixels. Scale N makes each glyph pixel an N x N block. There is no wrapping and no newline handling. The caller splits lines. A bad UTF-8 byte becomes the replacement glyph U+FFFD. Code points outside the BMP also use U+FFFD.
- `LINE` draws a 1-pixel line with both endpoints included.
- `IMAGE_BLIT` copies a bitmap from the buffer in the target surface mode. `w` and `h` are the source bitmap size. Scale N makes each source pixel an N x N block, so the drawn size is (w x N) by (h x N) pixels. Source formats: 0 = 4-bit gray (same nibble order as the gray framebuffer), 1 = 32-bit `0x00RRGGBB`.
- `END` ends the op list and has no fields. Data after it is reached only by offsets. A list without `END` is invalid.

### Windows and multitasking

- **Windows are floating.** Drag by title bar, resize, close, click to focus. No tiling.
- **Multitasking: several apps visible at once.** Preemptive round-robin. Each process has its own address space.

### Files

- **Custom disk image plus folder mode.** No FAT. One API, two backends.
- **File API:** `file_open`, `file_read`, `file_write`, `file_close`, `file_stat`, `file_list`, `file_create` and `file_delete`. Files open sequentially; there is no seek yet. `file_create` creates or truncates a file. `file_open` for writing does not truncate. Directories cannot be created or deleted through the API. An empty path in `file_list` lists the volume root. Each process has up to 8 open file descriptors; the host bridge allows up to 16 open files.
- **Paths:** relative to the volume root, separated by `/`. Absolute paths, empty parts, `.`, `..`, NUL, non-UTF-8 and symlinks are rejected. The volume stays inside its root folder.
- **Host file bridge:** the kernel sends file operations to MMIO registers at `0x1000_0500`; the VM checks guest RAM ranges and calls the host backend. The runner attaches one volume per run: `--folder <dir>` or `--image <file>`, not both. Without a volume, file calls return `ERR_IO`. Both backends implement the same VM trait `HostFiles`.
- **Data limits:** paths are at most 255 bytes. Each read, write or list call moves at most 4096 bytes. `file_stat` returns kind (`1` file, `2` dir) and size as two little-endian `u32` words. `file_list` records are `[name_len, kind, size, name bytes, zero pad to 4 bytes]`; the list buffer must hold all entries, or the call returns `ERR_TOO_SMALL`.
- **Image format (version 1):** one host file of 4096-byte blocks. Block 0 is the superblock: magic `SVERIMG\0`, version 1, block size, block count, bitmap block 1, root node block 2. Block 1 is the allocation bitmap, one bit per block; the maximum is 32768 blocks (128 MiB). Block 2 is the root directory node. Each file or directory has one node block: magic `SVND`, kind, size, block count, and a direct list of up to 1020 data blocks (maximum file size 4,177,920 bytes). Directory data is a byte stream in its data blocks with records `[name_len u16, reserved u16, node_block u32, name bytes, zero pad to 4 bytes]`. The host file grows as blocks are allocated; freed blocks are reused. There is no journal yet.
- **Image backend:** `--image <file>` uses an existing image, or creates an empty image if the file does not exist. The backend supports the same file operations as the folder backend. A file node that is open cannot be deleted or truncated until its handles close.
- **Image tools:** `sver image mkimage <image>` creates a new empty image and fails if the file exists. `sver image import <image> <folder>` opens or creates the image and copies files and folders into it (overwrites existing files; rejects symlinks and special files). `sver image export <image> <folder>` writes the image tree into a new or empty host folder. `sver image compact <image>` copies the image into a tightly packed new file and replaces the old file. All tool paths use the same 255-byte limit and 4,177,920-byte file limit.
- Folder mode is for development and for users who want files in a normal place. Image mode is for shipping a self-contained disk.
- An app is a folder or an image with a manifest. "Install" means "copy it in".
- **App folder layout (v1):** `<volume>/apps/<id>/` with `manifest` and the entry binary. The manifest is UTF-8 text up to 512 bytes, one `key=value` per line. `#` starts a comment line; blank lines are ignored; whitespace around keys and values is trimmed; unknown keys and duplicate keys are rejected. Keys: `name` (1 to 31 bytes) and `entry` (file name in the app folder, no `/`, not `.` or `..`). Numeric app ids are not required; the folder name is the id. The id is at most 64 bytes.
- **App binary:** ELF32 little-endian RISC-V executable. PT_LOAD segments are mapped RX or RW; W+X and segments without R are rejected. The entry must be in an X page. All segments fit in the 128 KiB user area. User pages are cleared before load, so BSS is zero. Non-PT_LOAD program headers are skipped. The ELF file is at most 256 KiB and has 1 to 8 program headers.
- **Boot and launch:** boot lists `/apps` and starts one process per app folder, with an empty launch argument. `app_launch` starts a new process for an app folder with an argument path; it uses the first free process slot. There are 4 process slots; a process exit frees its slot.

### Networking

- **Some form, through the host.** No emulated network card and no TCP/IP stack inside the VM at first. The runner proxies network calls to the host and does DNS and TLS.
- **Deferred** until after the first apps. The first API follows the first real app.
- Aim: a small RSS/Atom feed reader as the first network app.

### Sound

- **First version: 3 square-wave voices plus 1 noise voice, mono.** Registers for frequency, volume and duration. Not a copy of a real chip.
- The Master System chip was a reference and was rejected as a literal target: it has no good low bass tone without periodic-noise tricks.
- **No PCM stream in the first version.** A sampler comes later.

### Clipboard and data in and out

- **One shared UTF-8 text clipboard** (`clip_get` and `clip_set`), synced both ways with the host clipboard.
- **A shared host folder** mounted as a volume (e.g. `/host` or `/share`) covers file import and export. Building an image from a folder and exporting a folder also works.

### Permissions

- **Manifest v1 has only `name` and `entry`.** Permission fields, icons and minimum window size come later. The kernel shows no permission prompt until the manifest has permission fields and the prompt exists.
- Every app has a manifest that lists the permissions it asks for. The list is fixed for now:
  - files: read and/or write, per volume (own folder, shared host folder, disk image)
  - clipboard: read and write
  - network: host bridge access
  - sound: play sound
  - window: open its own window (likely always allowed)
  - input: only the focused window gets key and mouse events, so this one is not a prompt
- **First launch prompt.** The user sees the list: "This app asks for X and Y. Allow?" The answer is stored per app. Settings lets the user change or revoke permissions.
- **Deny is a real answer.** A denied call is a no-op and returns a "denied" error. The app keeps running. It does not ask again.
- **Same model for every app.** Native Rust apps and Lua apps get the same checks. The check lives in the kernel and the host bridge, not in the language runtime.
- No user accounts, no login, no per-file UNIX-style permissions.

### Scripting: Lua

- **Lua 5.4** comes as a system app ("Lua runtime"), compiled for the VM. It is vendor C code used as a library; apps stay Lua. The Rust side talks to Lua with the `mlua` crate. No pure-Rust Lua.
- A Lua app is a folder with `main.lua` and a manifest (name, icon, minimum window size).
- Lua apps are **first-class**: same permission model as native apps.
- It comes after the Rust SDK and first apps. A REPL tab in the built-in editor is a nice extra.
- Why Lua: small, fast enough, easy to embed, and editable inside seVer without a host toolchain.

### Building apps

- **SDK:** `sdk/` is the `sver-sdk` crate for `no_std` RV32 apps. It provides startup and panic handling, window and event wrappers, draw list helpers and raw `sver-abi` access. It is the home for system control wrappers later. Apps do not copy `apps/ui.rs`.
- **App project:** a source folder has `manifest`, `Cargo.toml`, `.cargo/config.toml`, `app.ld` and `src/main.rs`. The manifest lives in the source root. The folder name is the app id. A template app depends on `sver-sdk` by local path. `sver app new` uses the SDK path compiled into `sver`, with `--sdk <path>` as an override. A published SDK crate can come later.
- **CLI:** `sver app new <dir>` writes the template. `sver app build [dir]` builds the ELF and writes `dist/apps/<id>/manifest` plus the entry ELF named by the manifest. `sver app install --folder <dir> [app-dir]` and `sver app install --image <file> [app-dir]` copy a built app into a volume `apps/<id>/` folder. Build output `dist/` is itself a valid folder volume.
- **Built-in apps (current):** `apps/editor` and `apps/files` are `no_std` Rust binaries built with `sver-sdk`. They link with `apps/app.ld` as ELF32 at `0x4000_0000`. Build each from its own folder with cargo. They stay at top level in `apps/`, not under `programs/`, because `programs/.cargo/config.toml` merges its rustflags into child crates.
- **Debugger:** `sver debug [run options] <program>` starts paused and accepts text commands: breakpoints, continue, step, registers, memory, syscall trace and agent control commands. Breakpoints use virtual instruction addresses. Memory view reads physical RAM. The monitor core is separate from the terminal front end, so a local socket and GDB can use it later.
- **SeVer debug commands (current plan):** `b <addr>`, `b` (list), `bd <addr>`, `c`, `s`, `r`, `x <addr> [words]`, `trace syscalls on|off`, `ui`, `ui focus <handle> <id>`, `ui press <handle> <id>`, `ui set <handle> <id> <text>` (quoted text accepts the snapshot escapes), `ui key <handle> <key>`, `ui select <handle> <id> <index>`, `ui answer <handle> <button>`, `help` and `q`.
- C is not the main path, but is not blocked. TCC or GCC can still produce VM code for experiments. A small C runtime and example live in `programs/c/`. The C flags use RV32IM and no C library, so C apps link only libgcc (for soft-float when they use floats).

### Runtime, UI and accessibility (decided)

- **Runtime is the OS.** The runner/runtime is the seVer environment exposed to apps. Apps are emulated code. The guest kernel is an implementation layer; it can shrink or move into the runtime service by service.
- **Native seVer UI.** The target UI service runs in the runner as native host code. It uses seVer's own widget system and drawing code, not GTK or Qt. The runner still owns the host window and pixel output.
- **One window per app.** Each app gets one window. It can ask for system dialogs. Dialogs are owned by the runtime, are modal to the requesting app and have no task bar button. Start with message and yes/no/cancel dialogs. File dialogs come once the host UI can get directory lists from the file service. A closed window or an exited app cancels its dialogs.
- **No raw app framebuffer access.** Apps draw only through draw lists. The UI service owns pixels, window frames, the task bar, controls and dialogs. When the UI moves to the host, the guest framebuffer and input devices can go away.
- **System-owned controls.** Standard controls are kept by the system between frames. An app declares a control with a stable id, position, size and label. The system draws it, handles focus, editing and scrolling, and sends events to the app. The app keeps its file data and meaning, reads or changes control values, and handles press and change events. The system never calls app code directly. Start with label, button, single-line text field, multi-line text area, list and scroll area, using fixed rectangles first. Row and column containers follow later. Custom content uses a custom drawing area with a clipped draw list.
- **Control values and limits.** The runtime owns control values and text. Apps copy values in and out. Text is UTF-8. Limits on controls, text and queued events protect the runtime. No clipboard at first.
- **UI service channel (decided).** Two fixed-size rings live in guest kernel RAM: a request ring (16 slots of 64 words) and an event ring (64 slots of 8 words). Each ring starts with a 4-word header `[write, read, reply token, reply value]`; the producer owns `write`, the consumer owns `read`, and both count total slots with wrapping `u32` values. A request slot has an 8-word header `[opcode, owner, handle, arg0, arg1, arg2, arg3, 0]` followed by data bytes. An event slot is `[handle, event type, word 1, word 2, word 3, 0, 0, 0]`, using the existing `WINDOW_EVENT_*` values. The kernel writes the physical address of each ring to UI registers at `0x1000_0700` (`UI_REQUEST_RING`, `UI_EVENT_RING`) and rings `UI_DOORBELL` to wake the host. The host handles both rings between VM chunks. Window create is synchronous: the kernel posts it, rings the doorbell and waits for the reply token and value. Other window requests are non-blocking. Control requests are synchronous too: the kernel waits until the host advances the ring read count and then reads the reply value. This keeps the shared staging buffer valid while the host reads or writes label and text bytes. The host writes events into the event ring; the kernel drains them into per-window queues, so the app event format does not change. The kernel still validates app pointers and window ownership before it forwards a request. The contract lives in `sver-abi::ui`.
- **Input ownership (decided).** The host UI takes keyboard and mouse input once the guest creates its first window. Before the first window, input registers work as before for bare programs. Closing all windows does not give input back to the guest.
- **Control syscalls (decided; label, button, text field, text area, list and scroll area done).** `control_set` creates or updates a control in the app's window. `a0` is the window, `a1` points to a 4-word descriptor `[kind, id, (y << 16) | x, (h << 16) | w]`, `a2` is the label address and `a3` the label length. Kind `1` is a label, kind `2` is a button, kind `3` is a single-line text field, kind `4` is a list, kind `5` is a scroll area and kind `6` is a multi-line text area. Updating an existing id replaces its kind, rectangle and label; for a text field it keeps the value and caret, for a list it keeps the items, selection and scroll position, for a scroll area it keeps the content height and scroll position, and for a text area it keeps the text and caret. For a text field the label is placeholder text shown while the value is empty; for a text area it is placeholder text shown while its text is empty; for a list it is placeholder text shown while the list is empty; for a scroll area it is placeholder text shown while the content height is zero. The system edits a focused text field with printable characters (UTF-8), Backspace, Delete, Left, Right, Home and End. Ctrl and Alt keys go to the app. Enter sends a press event. Each edit sends a change event with the new text byte length as the data word. A text area is a multi-line text field with a block caret on an 8x16 grid. It holds up to 8,192 UTF-8 bytes and edits with printable characters, Enter (new line), Backspace, Delete, Left, Right, Up, Down, Home, End, PageUp and PageDown. Up and Down keep the caret column where the target line has room, and PageUp and PageDown move by one visible view. Ctrl and Alt keys go to the app. Each edit sends a change event with the new text byte length. The host scrolls vertically to keep the caret line visible. A line-based vertical scrollbar appears on the right edge when there are more lines than visible rows: it has up and down buttons, a thumb to drag and a track that pages by one view. The right edge always reserves the 12 px bar width so text does not reflow, and the bar does not send app events. Setting the text puts the caret at the start. A list holds up to 256 items of up to 255 UTF-8 bytes each, added with `control_list_add` and cleared with `control_list_clear`. The first item is selected by default. Up, Down, Home, End, PageUp, PageDown and a click select an item and send a select event with the item index as the data word; Enter sends a press event for the list. A scroll area shows app-drawn content. The app draws the visible part of its content on its own window surface inside the control rectangle. The host copies only the viewport, so content outside it is clipped. `control_scroll_set` sets the content height in pixels and `control_scroll_get` reads the scroll position in pixels. The host draws a scrollbar, handles the scrollbar and Up, Down, PageUp, PageDown, Home and End when the scroll area has focus (16 pixels per Up or Down key, one view per page), and sends a scroll event with the new scroll position in pixels when it changes. The scroll position is clamped to the content height minus the view height. Scrollbars are 12 pixels wide and have an up button and a down button at their ends, a track with a thumb, and page the view on a track click. A list or scroll area shows its scrollbar when the content does not fit and the control is at least 30 pixels tall. `control_remove` takes the window and id and removes a list's items, a scroll area's state or a text area's text. `control_get_text` takes the window, id, user buffer and length and returns the byte count, or `ERR_TOO_SMALL` when the buffer is too small; for a list it returns the selected item's text, and for a text area it returns its full text. `control_set_text` takes the window, id, text address and length and does not apply to lists or scroll areas; for a text area it accepts up to 8,192 bytes and puts the caret at the start. Limits: 32 controls per window, id 1 to 65535, labels, text fields, list items and other control text up to 255 bytes, and text area text up to 8,192 bytes. Controls use fixed rectangles in client coordinates that must fit inside the client area; the host rejects others. Control events (`press`, `change`, `select`) arrive through `window_get_event` as new event types (`WINDOW_EVENT_PRESS` 4, `WINDOW_EVENT_CHANGE` 5, `WINDOW_EVENT_SELECT` 6), with the control id in word 1 and one data word in word 2. For a press, data is 1. A click on a button, or Enter or Space while a button has focus, sends a press event. A custom drawing area is a control kind that gives the app a clipped region to draw in.
- **Dialog syscall (decided; alert and confirm done).** `dialog_request` takes a window handle, kind (`alert` or `confirm`), a button mask and a 4-word descriptor `[title_ptr, title_len, message_ptr, message_len]`. An alert has one OK button and needs a mask of 0. A confirm dialog shows the Yes, No and Cancel buttons selected by the mask bits; at least one bit is needed. Title is at most 31 bytes and message is at most 160 bytes. The host shows one modal dialog per window; a second request while one is open returns an error. The dialog is centered on the screen above the task bar, has no task bar button, and wraps the message to fit. The answer arrives later as a `WINDOW_EVENT_DIALOG` event whose word 1 is OK, Yes, No or Cancel. A closed window or an exited app cancels its dialogs.
- **Staged move (decided).** Stage 1: the host owns windows, chrome, task bar, compositing and input; the kernel becomes a forwarder; Editor and Files keep drawing their content as before. Stage 2: control syscalls and the host control tree (label, button, text field, list and scroll area done). Stage 3: dialogs (alert and confirm done). Stage 4: agent snapshot and action commands in the debug monitor (done). Stage 5: Editor and Files move to controls (done; Editor uses a multi-line text area with a vertical scrollbar, Files uses a list, labels and buttons). Follow-ups done: `ui set` quoted escapes, `ui key` and the text area scrollbar.
- **Accessibility and agent access (decided; debug monitor commands done).** The system control tree is the single source for agents and assistive use. A text control channel in the runner has a terminal monitor (`sver debug`) and, later, a local socket with one client. It shares the debugger core. The monitor `ui` command prints a snapshot: one line per window with handle, title, screen rectangle and focus; one line per open dialog with title, message, screen rectangle, focused button and button names; one line per control with id, role (`label`, `button`, `text_field`, `text_area`, `list` or `scroll_area`), name (label or placeholder), value (text field or text area text, or selected list item), screen rectangle, focus and enabled state, plus the selected index and items for a list, the content height and scroll position for a scroll area, and the total line count and first visible line for a text area (`lines=N top=N`). `enabled` is always `yes` until controls have a disabled state. The `ui focus`, `ui press`, `ui set`, `ui key`, `ui select` and `ui answer` commands focus a control, press a button (Enter on a text field or list), replace a text field or text area value, send a key to the window's focused control, select a list item, or answer an open dialog with ok, yes, no or cancel. Quoted `ui set` text uses the snapshot escapes (`\\`, `\"`, `\n`, `\r`, `\t`, `\xNN`) so snapshot output can be set back. `ui key` takes one character or a key name (`enter`, `tab`, `up`, `pageup` and so on), with `shift+`, `ctrl+` and `alt+` prefixes, and sends one press event through the normal input path. Actions use the same state changes and app events as real input (`WINDOW_EVENT_PRESS`, `CHANGE`, `SELECT`, `DIALOG` or `KEY`) and also focus the window and control they act on. A select of the current item sends no event, like real input. Events wait in the guest event ring until the guest runs. Draw lists are not the accessibility path. Screenshots can follow for vision agents.
- **Guest text console.** Guest console output exists now. A host-to-guest input side comes with the shell, as a separate ABI change.
- **Order.** Item 1: SDK core, app CLI and debugger core. Done: host UI service stage 1 (windows, task bar, compositing and input in the runner), stage 2 controls for label, button, text field, list and scroll area, stage 3 alert and confirm dialogs, stage 4 agent control snapshot and actions in the debug monitor, and stage 5, Editor and Files on SDK controls with a multi-line text area. Next: the shell and terminal (design on hold), boot to shell and editor from an image, and the Settings app's remaining fields when their features exist. Later: layout containers, checkboxes and radio buttons, socket front end, guest console input, screenshots and possibly GDB.

### Memory protection and multitasking

- **Modes: supervisor (S) and user (U) only.** The VM resets in supervisor mode. It has no machine mode: the runner is the real machine owner and already does the machine-mode job. seVer is not a general RISC-V platform and will not boot other operating systems.
- **MMU: Sv32 paging.** 4 KiB pages and 4 MiB superpages, two-level page tables. `satp` holds the root physical page number and the mode. Each process has its own page table. The interpreter walks the table on each access. There is no TLB yet, so `sfence.vma` is a no-op.
- **Address space:** three fixed regions, the same sizes for every RAM size:
  - `0x0000_0000`–`0x3FFF_FFFF` (1 GB): device window. Console, timer and display registers at `0x1000_0000`, framebuffer at `0x2000_0000`, draw engine at `0x1000_0300`, input at `0x1000_0400`, host file bridge at `0x1000_0500`, and room for sound, disk and the rest of the host bridge. Supervisor-only, the same in every space.
  - `0x4000_0000`–`0x7FFF_FFFF` (1 GB): user space. Private per process. For now the kernel reserves a fixed 32 pages (128 KiB) per process slot; dynamic user-page allocation comes later.
  - `0x8000_0000`–`0xFFFF_FFFF` (2 GB): kernel area. An identity map of RAM. RAM above the configured size is not mapped.
  - A process switch changes `satp`, not the supervisor maps.
- **Page table layout:** the Sv32 root has 1024 entries: 0–255 map the device window, 256–511 map user space, 512–1023 map the kernel area. Mappings use 4 MiB superpages; 1 GB of RAM is 256 entries. Sv32 can name physical addresses above 32 bits, but the VM uses `u32` and faults above 32 bits.
- **Protection:** pages have U, R, W and X bits. W without R is reserved and faults. Supervisor mode cannot execute user pages and needs `sstatus.SUM = 1` to load or store them. User mode needs paging: a user access with `satp` in Bare mode is an access fault.
- **Faults:** bad accesses give separate causes: instruction, load or store page fault (12, 13, 15), access fault (1, 5, 7), misaligned load or store (4, 6, also used when an unaligned access crosses a page), illegal instruction (2), breakpoint (3), and ecall from U or S (8, 9). Instruction address misaligned is cause 0.
- **CSRs:** `sstatus` (SIE, SPIE, SPP, SUM), `sie` and `sip` (SSIE/STIE, SSIP/STIP), `stvec`, `sscratch`, `sepc`, `scause`, `stval`, `satp`. Instructions: `sret`, `ecall`, `ebreak`, `sfence.vma` and `wfi` (no-ops), and the CSR instructions. User mode access to a supervisor CSR is an illegal instruction.
- **Trap entry:** traps go to supervisor mode at `stvec` (direct mode, or vectored for interrupts). Trap entry sets `sepc`, `scause` and `stval`, copies `SIE` to `SPIE`, clears `SIE`, sets `SPP` to the old mode, and clears `SPP` on `sret`. If the `stvec` base is 0, no handler is installed: the trap stops the VM and goes to the host.
- **Interrupts:** supervisor software interrupt (cause 1, raised by writing `sip.SSIP`) and supervisor timer interrupt (cause 5). In user mode supervisor interrupts are always enabled; in supervisor mode they need `sstatus.SIE = 1`.
- **Timer:** memory-mapped 64-bit `mtime` (read-only) and `mtimecmp` at `0x1000_0200`, as four 32-bit registers. `mtime` counts executed instructions, one per step, so tests are deterministic. The timer interrupt is pending while `mtime >= mtimecmp`. The kernel round-robins processes on the timer interrupt.
- **Page table details:** the hardware sets A on any access and D on stores, so there are no A/D faults. Page table walks only read RAM. A physical address above 32 bits is an access fault.

- **Kernel (current):** `kernel/` is a `no_std` Rust crate with its own linker script. It is a flat binary at `0x8000_0000`, loaded by the same runner. `_start` sets the boot stack and clears `.bss` with word stores. `stvec` uses direct mode, and the trap entry saves all general-purpose registers on a separate trap stack (swapped with `sscratch`) before it calls Rust. Each process slot has its own Sv32 root table, second-level table and 32 statically reserved 4 KiB pages for the 128 KiB user area at `0x4000_0000`; device and kernel areas are identity-mapped with supervisor superpages, currently for the default 16 MiB of RAM. There are 4 process slots; an exited process frees its slot. On the timer interrupt, the kernel saves the current process frame, checks the ramp preview deadline, switches `satp`, selects the next runnable process in round-robin order, restores that frame and returns with `sret`. User calls use `ecall`; the kernel handles them in the same trap path, checks user buffers before copying, and includes a small window server, the file syscalls and the app syscalls. At boot the kernel reads the volume file `settings` and sets the display mode and ramp before apps start. The kernel reads app manifests and ELF files through its file helpers and starts one process per app folder in `/apps` at boot. When every process has exited, the kernel prints `kernel: all processes exited` and halts 0 if every exit code is 0; otherwise it prints `kernel: a process exited with an error` and halts 1. A boot app failure prints `kernel: apps failed: <message>` and halts 1. The fixed assembly demo and file self-test are gone.

### Syscall ABI

- **Calling convention:** user code executes `ecall` with the syscall number in `a7`, arguments in `a0`, `a1`, `a2` and `a3`, and the result in `a0`. The kernel handles the call and returns to the instruction after `ecall`. A result is a value when it is below `ERR_NO_SPACE`; errors are at or above it (negative as signed 32-bit). `sver_abi::syscall::is_error` tests this.
- **`yield` (0):** saves the current process and switches to the next runnable process. It returns 0 when the caller runs again.
- **`exit` (1):** marks the process exited with the code in `a0` and switches to the next runnable process. The kernel halts when every process has exited.
- **`console_write` (2):** copies `a1` bytes from the user address in `a0` to the console and returns the byte count. The kernel checks every page before writing. Bad, unmapped or overflowing memory returns `ERR_BAD_BUFFER` (`0xFFFF_FFFF`) and writes nothing.
- **`draw_submit` (3):** copies a draw list from user address `a0`, byte length `a1`, into a kernel staging buffer, checks that the header's target surface is a window owned by the caller, then runs it on the draw engine. Returns a draw status code, or `ERR_BAD_BUFFER` for bad user memory. The staging buffer is 16 KiB for now; longer lists return `BAD_BUFFER`.
- **`window_create` (4):** `a0` packs the client width in bits 0–15 and height in bits 16–31; `a1` is the title address and `a2` the title length, at most 31 bytes. Creates a client surface and a window and returns the window handle (the same value as the surface handle). Bad arguments return `ERR_BAD_COMMAND`, bad user memory `ERR_BAD_BUFFER`.
- **`window_set_title` (5):** sets the title of window `a0` from the user bytes at `a1`, length `a2`.
- **`window_present` (6):** checks that window `a0` belongs to the caller, composites the screen and presents it. Returns 0 or `ERR_BAD_WINDOW`.
- **`window_get_event` (7):** `a0` window handle, `a1` user buffer, `a2` buffer length, at least 16 bytes. Pops the next event for the window and writes a 16-byte record (4 words). Word 0 is the event type: `WINDOW_EVENT_CLOSE` (1), `WINDOW_EVENT_KEY` (2), `WINDOW_EVENT_MOUSE` (3), a control event: `WINDOW_EVENT_PRESS` (4), `WINDOW_EVENT_CHANGE` (5), `WINDOW_EVENT_SELECT` (6) or `WINDOW_EVENT_SCROLL` (7), or a dialog event `WINDOW_EVENT_DIALOG` (8). For a key event, word 1 is the keyboard event word from `input::key_event` and words 2–3 are 0. For a mouse event, word 1 is signed client X, word 2 is signed client Y and word 3 is the `mouse_button` state bits. For a control event, word 1 is the control id, word 2 is one data word (1 for a press, the new byte length for a change, the item index for a select, the new scroll position in pixels for a scroll) and word 3 is 0. For a dialog event, word 1 is the chosen button value (`1` OK, `2` Yes, `4` No, `8` Cancel) and words 2–3 are 0. Returns 1 when an event was written, 0 when none is ready, `ERR_BAD_WINDOW` or `ERR_BAD_BUFFER`.
- **`file_open` (8):** `a0` path address, `a1` path length, `a2` mode (`0` read, `1` write). Opens an existing file and returns a file descriptor. Write mode does not truncate.
- **`file_read` (9):** `a0` fd, `a1` user buffer, `a2` length. Returns the byte count, at most 4096 per call. The buffer must be user-writable.
- **`file_write` (10):** `a0` fd, `a1` user buffer, `a2` length. Returns the byte count, at most 4096 per call. The buffer must be user-readable.
- **`file_close` (11):** `a0` fd. Returns 0. The process exit path closes all open files.
- **`file_stat` (12):** `a0` path address, `a1` path length, `a2` 8-byte user stat buffer (kind, size). Returns 0.
- **`file_list` (13):** `a0` path address, `a1` path length, `a2` user buffer, `a3` buffer length. An empty path lists the root. Returns the byte count or `ERR_TOO_SMALL`.
- **`file_create` (14):** `a0` path address, `a1` path length. Creates or truncates the file. Returns 0.
- **`file_delete` (15):** `a0` path address, `a1` path length. Deletes a file, not a directory. Returns 0.
- **`app_launch` (16):** `a0` app id bytes, `a1` id length (1 to 64), `a2` argument bytes, `a3` argument length (0 to 255). Starts a new process from app folder `apps/<id>` and returns 0. The new process reads the argument path with `app_arg`. Errors: `ERR_BAD_PATH` for a bad id or overlong argument, `ERR_NOT_FOUND` for a missing app or file, `ERR_BAD_COMMAND` for a bad manifest or ELF, `ERR_NO_SPACE` when all 4 process slots are busy, `ERR_IO`, and `ERR_BAD_BUFFER` for bad user memory.
- **`app_arg` (17):** `a0` user buffer, `a1` buffer length. Copies up to `a1` bytes of the process launch argument into the buffer and returns the byte count. The argument is not NUL-terminated. Bad or unwritable user memory returns `ERR_BAD_BUFFER`.
- **`control_set` (18):** `a0` window handle, `a1` 4-word user descriptor `[kind, id, (y << 16) | x, (h << 16) | w]`, `a2` label address, `a3` label length (0 to 255). Kinds: `1` label, `2` button, `3` text field, `4` list, `5` scroll area. Creates or updates the control with this id. A label or button shows the label text; a text field or list shows the label as placeholder text while it is empty; a scroll area shows the label as placeholder text while its content height is zero. An update with the same id and kind keeps a text field's value and caret, a list's items, selection and scroll position, or a scroll area's content height and scroll position. Returns 0, `ERR_BAD_WINDOW`, `ERR_BAD_BUFFER` or `ERR_BAD_COMMAND` (bad kind, id, size or rectangle outside the client area).
- **`control_remove` (19):** `a0` window handle, `a1` control id. Removes the control. Returns 0, `ERR_BAD_WINDOW` or `ERR_BAD_COMMAND` when the control does not exist.
- **`control_get_text` (20):** `a0` window handle, `a1` control id, `a2` user buffer, `a3` buffer length. Copies the control text into the buffer and returns its byte count, or `ERR_TOO_SMALL` when the buffer is shorter than the text. For a text field the text is its value; for a list it is the selected item's text (empty when the list is empty); for a label or button it is the label. Errors: `ERR_BAD_WINDOW`, `ERR_BAD_BUFFER`, `ERR_BAD_COMMAND`.
- **`control_set_text` (21):** `a0` window handle, `a1` control id, `a2` text address, `a3` text length (0 to 255). Sets the text field value (caret at the end), or the label of a label or button. A list or scroll area returns `ERR_BAD_COMMAND`; use `control_list_clear` and `control_list_add` for a list. Returns 0, `ERR_BAD_WINDOW`, `ERR_BAD_BUFFER` or `ERR_BAD_COMMAND`.
- **`control_list_clear` (22):** `a0` window handle, `a1` list control id. Removes all items, clears the selection and resets the scroll position. Returns 0, `ERR_BAD_WINDOW` or `ERR_BAD_COMMAND` when the control is not a list.
- **`control_list_add` (23):** `a0` window handle, `a1` list control id, `a2` text address, `a3` text length (0 to 255). Appends one item. Returns 0, `ERR_NO_SPACE` when the list already has 256 items, `ERR_BAD_WINDOW`, `ERR_BAD_BUFFER` or `ERR_BAD_COMMAND` when the control is not a list.
- **`control_scroll_set` (24):** `a0` window handle, `a1` scroll area control id, `a2` content height in pixels. Stores the content height and clamps the scroll position to the new range. Returns 0, `ERR_BAD_WINDOW` or `ERR_BAD_COMMAND` when the control is not a scroll area.
- **`control_scroll_get` (25):** `a0` window handle, `a1` scroll area control id. Returns the scroll position in pixels (0 when not scrolled), `ERR_BAD_WINDOW` or `ERR_BAD_COMMAND` when the control is not a scroll area.
- **`dialog_request` (26):** `a0` window handle, `a1` kind (`1` alert, `2` confirm), `a2` button mask (`0` for alert; bits `2` Yes, `4` No, `8` Cancel for confirm), `a3` 4-word user descriptor `[title_ptr, title_len, message_ptr, message_len]`. Opens a modal dialog for the window and returns 0. Title is at most 31 bytes and message at most 160 bytes. Returns `ERR_BAD_WINDOW`, `ERR_BAD_BUFFER` or `ERR_BAD_COMMAND` (bad kind, mask, length, or a dialog is already open for the window). The answer arrives as `WINDOW_EVENT_DIALOG`.
- **`display_get_mode` (27):** returns the screen mode: `0` gray or `1` color.
- **`display_set_mode` (28):** `a0` is `0` gray or `1` color. Sets the screen mode. Surfaces convert to the new format and keep their content. Returns 0 or `ERR_BAD_COMMAND`.
- **`display_set_ramp` (29):** `a0` is a 16-word user buffer of `0x00RRGGBB` ramp entries. Sets the ramp, cancels any active preview, and returns 0, `ERR_BAD_BUFFER` or another error.
- **`display_preview_ramp` (30):** `a0` is a 16-word user buffer of `0x00RRGGBB` ramp entries. Shows the ramp as a preview. The first preview saves the current ramp; the kernel restores the saved ramp after 10 seconds (`settings::PREVIEW_SECONDS`) on a timer interrupt. A later preview keeps the saved ramp and restarts the time. `display_set_ramp` or the exit of the app cancels the preview. Returns 0, `ERR_BAD_BUFFER` or another error.
- **Errors:** an unknown syscall number returns `ERR_BAD_NUMBER` (`0xFFFF_FFFE`). A bad, closed or unowned window returns `ERR_BAD_WINDOW` (`0xFFFF_FFFD`). Bad arguments, no free slot or a bad manifest or ELF return `ERR_BAD_COMMAND` (`0xFFFF_FFFC`). `ERR_BAD_FD` (`0xFFFF_FFFB`), `ERR_BAD_PATH` (`0xFFFF_FFFA`), `ERR_NOT_FOUND` (`0xFFFF_FFF9`), `ERR_TOO_SMALL` (`0xFFFF_FFF8`), `ERR_IO` (`0xFFFF_FFF7`) and `ERR_NO_SPACE` (`0xFFFF_FFF6`) are file errors; `ERR_NO_SPACE` also means no free process slot or a full list. A bad user buffer returns `ERR_BAD_BUFFER` (`0xFFFF_FFFF`).

### UI service (current)

- **Host UI service:** the runner runs it as native host code (`runner/src/ui.rs`) between VM chunks. It owns up to 8 windows, one draw-engine surface per window, up to 32 controls per window and open dialogs, and it keeps window handles equal to surface handles. The guest kernel keeps a table of open windows per owner, validates requests and checks draw-list surface ownership; it forwards window create, set title, present and close, control requests and dialog requests through the UI channel rings. The host redraws only with draw lists targeting screen handle 0: desktop, then windows from back to front with their controls, then dialogs, then the task bar.
- **Chrome:** each window has a 1px border, a 16px title bar with its title and a 16px close box. The client surface is composited at 1:1 inside the border below the title bar. Controls draw on top of the client surface in client coordinates: a label draws its text; a button draws a 1px border with a light fill and centered text; a text field draws a 1px border with a white fill, its value or gray placeholder text, and a 2px caret at the end when it has focus in the focused window. A list draws a 1px border with a white fill and 16px rows; the selected row has a dark fill and light text when the list has focus and a light gray fill with dark text when it does not. A focused list has a 2px dark frame. When the items do not fit and the control is at least 30px tall, a 12px scrollbar on the right has an up button, a track with a thumb and a down button. An empty list shows its gray placeholder. A scroll area draws a 1px border with a white fill, copies the app's viewport from the window surface inside the border, clips it, and draws the same scrollbar when the content height is larger than the view. It has the same focus frame as a list. A scroll area with content height 0 shows its gray placeholder. The focused button in the focused window uses a dark border and a brighter fill. Text fields scroll horizontally by characters to keep the caret visible; lists scroll vertically to keep the selected row visible. A focused window is raised and uses bright chrome; other windows use dim chrome. A 16px task bar spans the bottom of the screen and stays above the windows. It shows one button per open window in creation order, with the window title; the focused button is bright. The local `HH:MM` clock is at the right end. A dialog is a topmost box with a 1px border, a 16px bright title bar, wrapped message lines and a right-aligned button row. The focused button uses a dark border and a brighter fill. The server redraws the screen when chrome changes and when the clock minute changes.
- **Mouse:** a left click on a title bar focuses and raises the window and starts a drag. The window moves with the pointer and stays above the task bar. A click in the client area focuses and raises the window and captures the pointer for that window until all buttons are released. A click on the close box queues a close event; a click on a task bar button focuses and raises that window; a click on the desktop clears focus. A left press on a button, text field or text area focuses that control and queues a press event for its control id; a text field or text area puts its caret at the end. A left press on a list focuses it, selects the clicked row and queues a select event when the selection changes. A press on a list or scroll area scrollbar button moves one step (one item for a list, 16 pixels for a scroll area); a press on the track drags the thumb or pages the view toward the click. A list scrollbar does not change the selected row. A scroll change in a scroll area queues a scroll event. While a window has an open dialog, mouse input to that window and its controls is blocked except for its close box and task bar button; a click on a dialog button answers the dialog and queues its dialog event, and clicks inside the dialog elsewhere do nothing. The runner records each SDL button press and release with its position and button state, and the host UI service handles every queued change in order before the current mouse state. A fast click between frames is not lost. Resize by corner waits for engine surface resizing.
- **Events:** each window has a queue of 32 events; new events are dropped when it is full. A close-box click queues `WINDOW_EVENT_CLOSE`. Keyboard events from the VM input queue go to the focused window as `WINDOW_EVENT_KEY`, with press and release flags. When a button control has focus in that window, Enter or Space sends a `WINDOW_EVENT_PRESS` event for that button instead of the key event. When a text field has focus, printable characters, Backspace, Delete, Left, Right, Home, End and Enter edit it or send its events instead of going to the app; each edit sends `WINDOW_EVENT_CHANGE` with the new byte length, and Enter sends `WINDOW_EVENT_PRESS`. When a text area has focus, printable characters, Enter, Backspace, Delete, Left, Right, Up, Down, Home, End, PageUp and PageDown edit it or move its caret instead of going to the app; each edit sends `WINDOW_EVENT_CHANGE` with the new byte length, and Ctrl and Alt combinations still go to the app. When a list has focus, Up, Down, Home, End, PageUp and PageDown move the selection and send `WINDOW_EVENT_SELECT` with the item index when the selection changes; Enter sends `WINDOW_EVENT_PRESS`. When a scroll area has focus, Up and Down scroll by 16 pixels, PageUp and PageDown scroll by one view, and Home and End go to the start or end; each change sends `WINDOW_EVENT_SCROLL` with the new scroll position in pixels. Other keys, including Ctrl and Alt combinations, still go to the app. When the focused window has an open dialog, every key goes to the dialog instead: Left, Right, Up, Down, Tab and Shift+Tab move between buttons, Enter and Space press the focused button, and Escape chooses Cancel when present, or OK for an alert. Answering a dialog queues `WINDOW_EVENT_DIALOG` with the chosen button value, and closing the window cancels its dialogs. Mouse moves and button changes go to the focused window's client area as `WINDOW_EVENT_MOUSE` with client-relative signed coordinates and button bits; a press on a button also queues its `WINDOW_EVENT_PRESS` first, and a press on a list queues its `WINDOW_EVENT_SELECT` first. While a client holds a capture, mouse events go to it even outside its client area. Mouse events during a title-bar drag are not sent. Events are polled on timer interrupts and on window syscalls.
- **Apps (current):** boot launches every app folder in `/apps` when the volume has the Editor, Files and Controls apps. Each app creates its window, drains events, presents and yields; apps with custom content draw and present each frame, while Editor and Files fill their background once and then only update controls. On `WINDOW_EVENT_CLOSE` an app exits; the kernel posts a close request and the host UI destroys the window and its surface. `Settings` reads the volume file `settings` (or uses the defaults), and shows a screen mode label, `Gray` and `Color` buttons, `Dark`, `Mid` and `Light` color text fields, a 16-band palette strip, `Preview`, `Apply`, `Undo` and `Reset` buttons, and a status label. A blank `Mid` field means a two-color palette. In color mode the strip shows the pending palette directly; in gray mode it shows gray levels, so the screen ramp (applied or previewed) supplies the colors. `Apply` sets the mode and ramp and writes the file; `Preview` shows the pending ramp for 10 seconds; `Undo` goes back to the applied values and ramp; `Reset` puts the defaults into the fields without applying them. Bad hex text shows `bad color (use RRGGBB)` and changes nothing. `Editor` opens its launch argument or `notes.txt`, edits up to 8 KiB of text in a multi-line text area control, and saves with Ctrl+S or its `Save` button; it also shows a path label and a status label. `Files` shows a path label, a list control of entries (with `/` after folder names), `Open`, `Up`, `New` and `Delete` buttons and a status/hint label. Up/Down or a click select, Enter or `Open` opens a folder or starts `editor` with the file path for a file, Backspace or `Up` goes up, Delete or `Delete` deletes a file and `n` or `New` creates `new.txt`/`newN.txt`; the list handles its own scrolling. `Controls` is a demo app with system-drawn labels, three buttons (`Add one`, `Reset` and `Dialog`), a text field, a list of five items and a scroll area with twenty rows of app-drawn content. The app draws the visible rows clipped to the viewport with `DrawList::clip`. It changes its counter label on press, opens a confirm dialog on `Dialog`, and prints the read-back counter, name, selected list item, scroll position and dialog answer to the console.

### Machine contract (current)

- **RAM**: physical base `0x8000_0000`. Default 16 MB. Target 1 GB. Hard maximum 2 GB (the 32-bit address limit). 8, 16 and 32-bit loads and stores, any alignment. A flat program image loads at the RAM base and the program counter starts there. Host RAM is allocated in 4 KiB pages on first write, so a large `--ram` does not commit host memory up front. Unwritten RAM reads as zero.
- **Console**: `0x1000_0000`. An 8-bit store writes one byte to stdout. An 8-bit load returns 0.
- **Halt**: `0x1000_0004`. A 32-bit store stops the machine. The low byte is the exit code. A load returns 0.
- **Display registers**: `0x1000_0100` width (read), `0x1000_0104` height (read), `0x1000_0108` present (write), `0x1000_010C` mode (read/write: 0 = gray, 1 = color; the machine starts in gray mode). A present store makes a frame ready for the runner. A mode change converts the framebuffer and every draw engine surface to the new format and keeps their content; surface handles stay valid. Gray pixels become their ramp color; color pixels become the nearest gray level by brightness. The color ramp is 16 read/write 32-bit entries at `0x1000_0110`–`0x1000_014F`; each is `0x00RRGGBB` and the top 8 bits are ignored. Default entries run black to white: entry `i` is `i * 17` in all three channels. The ramp is kept across mode switches. All display registers need 32-bit accesses at their exact address.
- **Framebuffer**: `0x2000_0000`. The format follows the active screen mode. Gray mode: 4 bits per pixel, two pixels per byte, low nibble first (even `x` in bits 0–3, odd `x` in bits 4–7), `stride = (width + 1) / 2`, row-major. Color mode: one 32-bit `0x00RRGGBB` word per pixel, `stride = width * 4`, row-major. 8, 16 and 32-bit loads and stores, any alignment. Only the host UI service and the draw engine may access the screen surface; apps use the draw engine.
- **Draw engine registers**: 32-bit access only, at `0x1000_0300`:

  | Offset | Register | Access | Use |
  | --- | --- | --- | --- |
  | `+0x00` | `LIST_ADDR` | read/write | Guest physical address of the list buffer in RAM; must be 4-byte aligned. |
  | `+0x04` | `LIST_LEN` | read/write | List length in bytes; a nonzero multiple of 4, at most 4 MiB. |
  | `+0x08` | `GO` | write-only | Write 1 to run the list synchronously; a read returns 0. |
  | `+0x0C` | `STATUS` | read-only | Result code of the last draw run or surface command. |
  | `+0x10` | `SURFACE_CMD` | write-only | Write 1 to create a surface, 2 to destroy one; a read returns 0. |
  | `+0x14` | `SURFACE_W` | read/write | Width for create. |
  | `+0x18` | `SURFACE_H` | read/write | Height for create. |
  | `+0x1C` | `SURFACE_HANDLE` | read/write | Handle input for destroy, or handle output for create. |

  A `GO` store checks the buffer range and alignment, copies the list out of RAM, validates and runs it, then stores the result in `STATUS`. A bad address, length or alignment sets `BAD_BUFFER`. `SURFACE_CMD` = 1 creates a surface from `SURFACE_W` and `SURFACE_H` and writes its handle; on failure the handle becomes `0xFFFF_FFFF` and `STATUS` is `BAD_COMMAND`. `SURFACE_CMD` = 2 destroys `SURFACE_HANDLE`; on success or failure the handle register becomes `0xFFFF_FFFF`, and a failed destroy sets `STATUS` to `BAD_SURFACE`. Other command values fault. Writing `GO` a value other than 1 faults.
- **Host file bridge registers**: 32-bit access only, at `0x1000_0500`: `+0x00` operation (write), `+0x04`–`+0x10` arguments 0–3 (write), `+0x14` go (write 1 to run), `+0x18` result (read), `+0x1C` available (read, 1 when the runner has a folder). Operations: 1 open, 2 read, 3 write, 4 close, 5 stat, 6 list, 7 create, 8 delete. The VM checks guest RAM ranges, copies path and data, and calls the host backend. Bad guest ranges return `ERR_BAD_BUFFER`; unknown operations return `ERR_BAD_COMMAND`. Without a backend every operation returns `ERR_IO`.
- **Keyboard and mouse registers**: 32-bit access only, at `0x1000_0400`:

  | Offset | Register | Access | Use |
  | --- | --- | --- | --- |
  | `+0x00` | `KEY_EVENT` | read-only (read pops) | Next keyboard event, or 0 when the queue is empty. |
  | `+0x04` | `MOUSE_X` | read-only | Mouse X in framebuffer pixels. |
  | `+0x08` | `MOUSE_Y` | read-only | Mouse Y in framebuffer pixels. |
  | `+0x0C` | `MOUSE_BUTTONS` | read-only | Bit 0 left, bit 1 right, bit 2 middle. |

  A keyboard event word has: bits 0–15 = Unicode code point (0 for special keys); bits 16–23 = special key code (1 up, 2 down, 3 left, 4 right, 5 escape, 6 enter, 7 backspace, 8 tab, 9 delete, 10 home, 11 end, 12 page up, 13 page down, 14 insert, 15–26 F1–F12); bits 24–31 = flags (bit 0 released, bit 1 shift, bit 2 ctrl, bit 3 alt). Event word 0 means no event. The queue holds 256 events; new events are dropped when it is full. The runner maps keys with a US layout and clamps the mouse position to the display.
- **Wall clock**: read-only 32-bit registers at `0x1000_0600`: seconds since 1970 low (`+0x00`) and high (`+0x04`), and signed local UTC offset in minutes (`+0x08`). Supervisor-only. The runner sets them from the host clock before each run chunk. Values start at 0. Other widths and writes fault.
- **UI channel registers**: 32-bit access only, at `0x1000_0700`: `+0x00` request ring physical address (read/write, supervisor only), `+0x04` event ring physical address (read/write, supervisor only), `+0x08` doorbell (write-only: write 1 wakes the host UI service and returns the VM as a presented event; a read returns 0). Other values or writes at the wrong width fault. Ring layout is in `sver-abi::ui`.
- **Bad accesses fault.** A device register accepts only its listed width at its exact address. Any other device access, or an access to an unmapped address, gives a load or store access fault.
- **Program start**: the VM starts with no stack. The program runtime (`sver-rt`) sets the stack, clears `.bss`, then calls `sver_main`. Kernel apps use the `sver-sdk` `entry!` startup instead: it sets the stack, clears `.bss` and calls `sver_main`. For an app, the kernel starts at the ELF entry with `sp` at the top of the 128 KiB user area. The VM starts with RAM zeroed.
- **One source of truth**: the memory map constants live in the `sver-abi` crate. Both the VM and programs use it.

## Numbers that fit together

- 632x320 = 79 x 20 Unifont cells (8x16). That is the safe zone.
- 640x360 = 80 x 22.5 cells. 640x333 = the viewport left by host decorations on 1080p at 3x.
- 1920x1080 = 640x360 x 3. 1920x1200 = 640x400 x 3 = 80 x 25 cells. 2560x1440 = 640x360 x 4.
- Screen memory at 640x360: gray (4-bit) 115,200 bytes; color (32-bit) 921,600 bytes.
- Screen memory at 1920x1200: gray 1,152,000 bytes; color 9,216,000 bytes.
- The old 1-bit buffer at 1920x1200 was 288 KB. Gray mode is 4x that; color mode is 32x.
- A Unifont row is 16px, so chrome in multiples of 16px keeps the text grid clean.

## Display model and safe zone

- By default the runner shows the framebuffer 1:1 with host physical pixels. An integer runner pixel scale N (`--scale N`, 1 to 8, default 1) shows each framebuffer pixel as an N×N block of host physical pixels. Guest-visible pixels and coordinates do not change.
- The runner uses SDL3. On a scaled display (for example 125% on Wayland), with pixel scale N, the runner sets the window's logical size to framebuffer size × N divided by the display scale and uses a high-pixel-density buffer. SDL3 uses `wp_fractional_scale_v1` and `wp_viewporter`, so the N×N blocks map to host physical pixels without blur. At 125% and N=2, a 640x360 framebuffer uses a 1024x576 logical window. The guest sees 640x360 pixels.
- Surfaces map 1:1 to the framebuffer. One surface pixel is one framebuffer pixel. There is no UI scale and no logical pixel inside seVer. Runner pixel scaling applies to the whole framebuffer. A draw list can still scale text and images by an integer factor.
- 640x360 is the minimum target. Bigger screens give more room; they do not make the UI bigger. A 1920x1200 screen gives 1920x1200 pixels (240x75 cells). A 1920x1080 screen gives 1920x1080 pixels (240x67.5 cells).
- Host decorations shrink the viewport. Example: a maximized window on a 1080p screen. Host task bar ~40-48px, title bar ~32px, borders ~8px. The client area is about 1920x1000.
- The safe zone (632x320) sits inside the 640x360 nominal canvas with 4px sides and 20px top and bottom. It also fits a 640x333 viewport with about 13px to spare.
- Design rule: keep critical UI inside the safe zone. Do not pin anything to the outer 4px sides or outer 20px top and bottom.
- Inside the safe zone: 16px task bar + 16px window title row. Smallest guaranteed app content: 632x288 (79x18 cells).

## Window and event model

- A window server owns the screen. Apps talk to it by syscalls: create window, submit draw lists, present, get events (key, mouse, resize, close), set title.
- Each app draws into its own surface through the draw engine. The server composites surfaces into the screen at 1:1 with a clip list, using the same engine.
- Each app has one event loop. A blocking "next event" call yields the CPU when no events are ready. Timers also deliver events.
- Global shortcuts (e.g. cycle windows) are handled by the server. All other keys go to the focused window.
- The mouse cursor is a small sprite drawn by the server on top. No hover effects unless an app wants them.

## Networking details

- Simple socket API first: `net_open(host, port)`, `net_send`, `net_recv`, `net_close`. UDP later, if needed.
- Network on/off switch in settings.
- The host bridge can carry higher-level calls later, e.g. `http_get(url)` returning bytes.

## Sound details

- One global mixer in the system. Volume and mute in settings.
- The runner can write output to a WAV file for tests instead of a device.
- **Later: a sampler.** An app loads PCM samples into its own audio memory area, and seVer resamples them on playback, like classic sampler chips.
  - Each app has its own audio memory area. Process isolation keeps one app out of another app's samples.
  - A sample has a rate, a base pitch and a loop flag. Voices play samples at a chosen note, with volume and optional looping.
  - Resampling is done by the system mixer, so the app's sample rate does not need to match the output rate.
  - The same memory area can later carry a PCM push stream.

## Lua API surface

Window (create, title, size), drawing (text, rect, line, bitmap), events (key, mouse, resize, close), files, time and timers, clipboard, sound, network. Keep it small and stable.

Event model: a loop or callbacks, e.g. `while true do local ev = win:wait_event() ... end`. Drawing calls are batched by the library.

## Proposed (tentative)

- **Machine**: 16 MB RAM default, configurable. A text console for debug, a framebuffer in the active screen mode, keyboard and mouse, one or more disks. A host bridge for sound, clipboard, network and files.
- **Kernel**: Rust, `no_std`, runs inside the VM. System calls by `ecall`.
- **Font**: GNU Unifont 8x16 as the only font at first. A tiny 5x7/6x8 font can be added for 8px chrome.
- **Chrome details**: an 8px icon-only bar is an optional later layout for 1x.
- **Window details**: 1px border, resize by corner, close box. No shadows, no transparency.
- **Built-in apps for v0**: text editor, file manager, shell/terminal, settings.
- **Later host integration**: drag and drop from the host, "open with seVer". Dropped files become a host event; the system copies them to a temp folder and tells the app.
- **Not first**: bare-metal boot, POSIX compatibility, multi-user, multiple monitors, hardware acceleration for the draw engine, 3D.

## Open topics to brainstorm

Window manager details (focus order, resize rules, close button behavior), the app permission prompt, manifest fields for icons and minimum window size, the shell/terminal, and the first-run experience.

Draw engine follow-ups: surface resizing. Later: hardware acceleration.
