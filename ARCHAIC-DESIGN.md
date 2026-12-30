# Archaic browser for seVer: design and port routes

Status: decided 2026-12-29. Route A and the first-port scope are agreed. The
first port is in `programs/c/archaic/` and `scripts/build-all-image.sh`
installs it when the C cross compiler is present.

## What Archaic is

Archaic is a small web browser for old computers. It is a client of WRP, the
Web Rendering Proxy (`tenox7/wrp`). WRP runs on a modern machine and does the
hard work: HTTPS, JavaScript, CSS, page layout and fonts. WRP sends each page
as a picture with a click map, plus a small HTML form with the address box and
buttons. Archaic shows the picture and form, decodes the pictures, and sends
clicks, keys and form data back to WRP over plain HTTP.

The upstream source is in `archaic-original-source/archaic/` (untracked
reference copy). The portable C core is `main.c`, `page.c`, `html.c`, `http.c`,
`gif.c`, `pic.c` and `update.c`; `archaic.h` has the shared types, limits and
the display and network interfaces. Each system adds one display file (`g_`
functions) and one network file (`n_` functions). The core has its own tiny C
rules, needs only `malloc` and a few libc calls, and does not use a GUI toolkit.

What the current Archaic shows:

- WRP's form: address box, Go, back, stop, reload, live-update button, zoom,
  colors and dither, keys.
- Page text, links, line breaks, text fields, buttons and drop-down menus.
- GIF, ABM, ABM3 and AB8 pictures, with ISMAP clicks. It asks WRP for these
  types; PNG and JPEG stay on WRP.
- A tall page in slices: WRP keeps the whole page and sends frame-height
  slices. Archaic keeps 4 slices, scrolls locally and fetches slices ahead.
- Live updates from WRP when the page changes, and drag on the picture.
- Its own GEM-style scroll bar when the display has no scroll bar, and its own
  status line and spinner.
- Optional self-update through WRP (`update.c`).

Current limits that stay: one page at a time, no local history (use WRP's back
button), 30 KB HTML page limit, 2048 pixel picture width limit, no wheel on
seVer, and no HTTPS inside the guest.

## seVer facts that shape the port

- **Memory.** User space has a 16 MiB image area at `0x4000_0000` for the ELF,
  data, BSS and 256 KiB lazy stack, and a 1008 MiB heap at `0x4100_0000`.
  `mem_set_size` grows the heap only with real pages; there is no overcommit.
  The C runtime has `malloc`, `calloc`, `realloc` and `free`; Rust apps have a
  global allocator over the same syscalls. Minimum guest RAM is 16 MiB and
  minimum host RAM is 512 MB. The default guest screen is 640x360.
- **Pictures.** Apps never touch the framebuffer. A picture goes through
  `draw_submit` as an `IMAGE_BLIT` or `MASK_BLIT` draw list. The kernel stages
  each list in 32 KiB; Archaic keeps its own 16 KiB draw list. A 640x360 RGB32
  frame is 921,600 bytes, so a whole frame cannot go in one list. Draw it in strips or tiles, each with about 12 KiB or
  less of pixel data. `IMAGE_BLIT` takes format 0 (4-bit gray, two pixels per
  byte, low nibble first) or format 1 (32-bit `0x00RRGGBB`). There is no
  transparency. `COPY` can copy rectangles within one window surface, so
  scrolling can move old pixels instead of redrawing all of them.
- **Window and input.** Apps use a window through syscalls (`window_create`,
  `window_present`, events and draw lists). Windows can be resizable. Events
  cover key, mouse press and release, mouse move, resize and close. There is
  no wheel event.
- **Text.** The draw engine `TEXT` op uses the 8x16 Unifont JP glyphs. Archaic
  uses the 6x13 X11 font for layout and small text. Draw Archaic text with
  `MASK_BLIT` from `font6x13.h`, or use `TEXT` and change the layout metrics.
  The first gives the same layout as upstream.
- **Network.** Apps use plain TCP through the host network bridge (`net_open`,
  `net_state`, `net_send`, `net_recv`, `net_close`). The host resolves names.
  Each send or receive is at most 4096 bytes, and each process has up to 8
  sockets open. The app needs `perm=network` in its
  manifest and the user must allow it on the first open. WRP needs no TLS.
- **Files.** A volume holds files; apps read files through the file syscalls.
  The WRP address can be kept in a small file, or only in the window and in
  memory until the user changes it. An app cannot replace its running ELF
  image in place, so upstream self-update is not a good fit.
- **Speed.** The VM runs RV32 code fast enough for the task; WRP does the heavy
  rendering. Measure GIF/ABM decoding and strip blits on the target before
  choosing any host-side offload. Do not use the 4 MB USTM-1 run for timing.

## Route options

| Route | What it is | Good points | Costs and risks |
| --- | --- | --- | --- |
| **A. Port the C core (recommended)** | Compile upstream `main.c`, `page.c`, `html.c`, `http.c`, `gif.c`, `pic.c` and `font6x13.h` with the seVer C desktop runtime. Add one display file (`g_` functions over windows and draw lists) and one network file (`n_` functions over net syscalls). Drop `update.c` for the first port. Keep `LIVE`; keep `DRAG` if release and move events work. | Reuses the tested HTML, form, HTTP and picture code and upstream test data. Stock WRP works. Small C code fits the 16 MiB image. C `malloc` is ready. Future WRP changes can come from upstream. | Old K&R-style C needs a careful compile and test pass. The display adapter must split pictures into strips and redraw scrolling through draw lists. No direct framebuffer or `select()`; timers use `wait_event_timeout` and `clock_millis`. |
| **B. Rewrite in Rust** | A new `no_std` Rust app on `sver-sdk` with the global allocator. Rewrite HTML parsing, form handling, HTTP, GIF/ABM/ABM3/AB8 decoders, layout, WRP slicing and live updates. | Memory-safe, one toolchain, clean SDK use, direct control of windows and events. | Largest amount of new code and bugs; must re-create the upstream behaviour, form rules and picture tests. Delays a working browser and drifts from upstream. |
| **C. Host-assisted WRP changes** | Extend WRP so it sends decoded tiles, seVer draw data, or changed rectangles over a long poll. The guest client does less decoding and redraws only changed parts. | Less guest CPU; live changes and small updates are cheap; the client gets simpler. | Needs changes in WRP and a matching client, so stock WRP no longer works. WRP already runs on the host and the guest CPU is expected to be fast enough. Treat this as an optional later step, not the first port. |

**Decision: route A** (agreed 2026-12-29). Archaic was designed for small
systems with one display file and one network file. The seVer C runtime and
heap allocator cover its needs, and stock WRP is the compatibility target.
The user chose route A so that updating stays simple: copy the new
upstream core files and rebuild, instead of moving changes into a Rust
rewrite by hand. Partial updates over HTTP (the "Changed tiles over HTTP"
idea in upstream `PARTIAL-UPDATES.md`) are a separate WRP feature and stay
out of the first port.

## First port shape (route A)

- **App folder and id.** `programs/c/archaic/`, manifest id `archaic`,
  `perm=network`, entry `archaic.elf`. Keep the upstream license and source
  headers. Do not add it to the stock image build list until it is stable.
- **Core files.** Use the upstream portable C core unchanged where possible.
  Set build defines in `archaic.h` or the Makefile: no `SYSID` (no updates),
  `LIVE` on, `DRAG` on if the window events support press, release and move,
  `REMOTE` off, own scroll bar (`g_bar = 1`), colors from the active screen
  mode (16-tone gray in gray mode, RGB32 in color mode). Keep upstream limits
  for the first test; raise them later only after measuring.
- **Display adapter (`g_` functions).** Create a resizable window (start at
  632x320 client pixels; this fits the 640x360 screen with window chrome and
  the task bar; set minimum size 300x180). Map `g_open`, `g_close`, `g_title`, `g_flush` to window
  syscalls, and `g_ms` to `clock_millis`. `g_event` reads window events:
  press, release and move become `E_DOWN`, `E_UP`, `E_MOVE`; keys become
  `E_KEY`; resize becomes `E_SIZE`; close becomes `E_QUIT`. There is no
  `E_SCROLL` from the system; Archaic draws its own scroll bar and gets
  `E_UP`/`E_MOVE`. `g_fill`, `g_invert`, `g_text`, `g_bits`, `g_pix` and
  `g_copy` build draw lists for the window:
  - `g_fill` uses `FILL` and `g_invert` uses `INVERT` (the draw engine flips
    gray levels 0..15 and XORs RGB colors with `0x00FFFFFF`).
  - `g_text` uses `MASK_BLIT` with 1-bit rows from `font6x13.h`; keep the
    6x13 metrics so page layout matches upstream.
  - `g_bits` (1-bit picture rows) uses `IMAGE_BLIT` format 0 or `MASK_BLIT`
    strips. `g_pix` (8-bit palette rows) converts each palette index to RGB32
    in color mode, or to a 16-tone ramp level in gray mode, then uses
    `IMAGE_BLIT` format 1 or 0. Split every picture into strips or tiles with
    at most about 12 KiB of pixel data per `draw_submit` list.
  - `g_copy` uses `COPY` on the window surface for the moved rectangle, then
    draws only the rows that come in. If the host cannot copy that rectangle
    for any reason, return 0 and let the core redraw the frame.
  - After a batch of ops, call `window_present` once. Let the event loop wait
    with `window_wait_event` and a timeout for the spinner and scroll-bar
    repeat, then present again.
- **Network adapter (`n_` functions).** `n_open` calls `net_open` and waits
  while the host connects or while the permission prompt is open, polling
  window events so the UI stays alive; map allow/deny and timeouts to the
  error string. `n_read` uses `net_state` plus `net_recv` with a short wait
  (the bridge has no `select` or wake fd; sleep with a short timer wait and
  poll events between reads). `n_write` sends at most 4096 bytes per call and
  loops for the rest. `n_close` closes the socket. One HTTP connection at a
  time, as upstream. No TLS in the guest. A connection error shows in
  Archaic's status line, not a crash.
- **WRP address and settings.** Default `127.0.0.1:8080` over the host network
  bridge (the host runs WRP; adjust if WRP listens elsewhere). The user can
  type another address in the address box. Save it in a file in the volume
  only if file writes are wanted; otherwise keep it in memory for the run.
  The app shows a clear empty-window state while WRP is not reachable, like
  upstream's connect/wait/fail box.
- **Dropped for the first port.** `update.c` (in-place self-update), the
  `REMOTE` display (DMD 5620), all non-seVer display and network files, and
  the `n_` select integration. Keep the candle logo and WRP form drawing.
- **Memory.** The process image holds the C runtime, core, font and static
  tables. The built `archaic.elf` is about 122 KB. Picture pixels and slices
  use `malloc` from the heap. For a 632x320 frame: an 8-bit slice is about
  202 KB, 4 slices about 808 KB, and an RGB32 screen copy about 808 KB; about
  2 MB of heap covers the common case, with more needed for wider slices
  (`MAXW` 2048). A 640x360 RGB32 buffer is 922 KB. Measure real use with the
  debugger; raise guest RAM to 32 MiB for large windows if needed.

## Test plan

1. Host checks of the upstream core logic with its saved GIF/HTML fixtures
   where possible (no guest changes).
2. Build the app and boot it in seVer under Xvfb. Test:
   - empty state and WRP address entry; allow prompt on first network open;
   - WRP form, buttons, address box, keys and clicks;
   - 2-color GIF/ABM and 8-bit color GIF/ABM/AB8/ABM3 pictures, both gray and
     color screen modes;
   - tall pages: slices, local scroll, scroll bar, slice-ahead fetch,
     resize and redraw;
   - live updates and drag if enabled;
   - WRP unreachable, stop, back and reload;
   - window close and process exit free the heap and sockets.
3. Use a local stub HTTP server that sends saved WRP responses for repeatable
   tests, plus a real WRP on the host for end-to-end checks.
4. Measure decode time, strip blit time and memory use on the target. Only
   then decide whether host-assisted changes or partial updates are needed.

## Agreed decisions (2026-12-29)

1. **Route:** A. Port the upstream C core and keep updating by copying the
   non-platform files from upstream and rebuilding. Do not rewrite in Rust.
2. **Scope:** stock WRP with its form, slices, live updates and drag. Drop
   self-update (seVer does not distribute builds through upstream). No
   RFB/VNC and no partial-update WRP changes in the first port.
3. **App id and folder:** `archaic` in `programs/c/archaic/`.
4. **Default WRP address:** `127.0.0.1:8080` over the host bridge, with the
   address box for changes. Keep the address in memory for the run; do not
   save it in a volume file for now.
5. **Font:** keep upstream 6x13 by mask blits so the layout matches upstream.
6. **Start size:** 632x320 client pixels. An earlier 632x351 start did not
   fit the 640x360 screen with the window frame and task bar.

## Current status

The first port is in `programs/c/archaic/`. It builds with
`make -C programs/c/archaic`. Verified under Xvfb against WRP 4.16.0 on
`127.0.0.1:8080` with a Brave backend:

- the WRP form draws in gray and color modes; the inverted Live button
  shows its `Lv` label in white on black with the draw engine `INVERT` op;
- typing `https://example.com` and pressing Return loads the page picture;
- tall pages load slices; Page Down scrolls with `COPY` and fetches the
  new slice;
- live updates work: a tall local page whose JavaScript changes a block
  every second updates the block without a key or click, and the status
  line shows `Live 0.6 KB/s`;
- the first-launch Allow/Deny prompt appears, Allow stores
  `archaic=network` in the volume `permissions` file and loads the page;
- an unreachable WRP (`127.0.0.1:9999`) shows the upstream failure box, and
  typing `127.0.0.1:8080` in that box and pressing Return connects;
- resizing the window with the host right edge redraws the page at the new
  width and sends WRP a new picture request. During live resize the page
  redraws once, 120 ms after the size stops changing; the old pixels stay
  until then;
- closing the window ends the app and leaves the desktop running.
- Drag works: WRP 4.16.0 sends an `lv=2` hidden form field when the form
  is requested with `sl=1` (slice mode), and the black rectangle after
  Reload in the form is Archaic's inverted Live button, not a missing
  control. A drag on a local test page moved a black box with the pointer,
  and live updates redrew it.

Known limits of this first unit:

- The WRP address is not saved to a volume file.
- The network adapter polls with a short `window_wait_event_timeout` wait;
  there is no `select()` wake file.
- The app is installed by `scripts/build-all-image.sh` when the C cross
  compiler is present.

Next: test back/stop/reload and more picture types.
