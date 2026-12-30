# HYGENE-CHECK.md - seVer health check plan

This file records the full check plan agreed on 2026-12-30. It is a work
list and a log of findings. Design decisions stay in `DESIGN.md`. Status
stays in `ROADMAP.md`.

## Why this check

Two recent bugs were in seams that tests did not cover:

1. Network receive ring (`fc8b052`): the worker read more bytes than the ring
   had room for and dropped the rest.
2. Kernel boot stack overflow (`73b97dc`): `window::init` put a 17 KB table
   on a 16 KiB stack.

New software (Archaic, USTM-1, network, memory on demand) adds these kinds of
seams: buffers with two sides, threads, parsers of untrusted bytes and tight
memory. So the check goes by bug class, not by file.

## Rules

- Each real bug is its own fix plus a regression test, like `fc8b052`.
- Do not change the ABI, memory map or ISA without a yes.
- Test tools need no new crates. Use a fixed seed for pseudo-random input.
- Record each finding under its class with date, file and result.
- Mark a class done only when every item is checked.

## Classes and order

- [x] 1. Capacity and ring buffers. Audit every ring and fixed buffer: host
  net tx/rx, UI request ring, kernel event ring, terminal state, draw list
  staging, socket slots, file handles. Check the rule "write only as much as
  there is room, never drop".
- [x] 2. Stack use. Check the kernel boot stack (16 KiB) and runner threads
  for large locals or arrays. Add a cheap size check or debug guard if
  practical. (Guard added 2026-12-30; see findings.)
- [x] 3. Parsers of untrusted bytes. Manifests, ELF, draw lists, UI channel
  words from apps, theme/SVI1 files, folder/image paths, and Archaic's HTML
  and image decoders. Goal: bad input kills an app or returns an error. It
  must never panic the runner or halt the kernel. (Checked 2026-12-30; see
  findings.)
- [x] 4. Concurrency and lifetimes in the runner. Background threads in
  `TcpNet`, frame clock, SDL events, shared buffers. Check races, shutdown,
  join and lock order. (Two `TcpNet` lifetime bugs fixed 2026-12-30; see
  findings.)
- [x] 5. Memory lifetime. Shared image cache refcounts, page free on exit,
  rollback on out-of-memory, both heap allocators (Rust SDK and C).
  (Checked 2026-12-30; new exit test added; see findings.)
- [x] 6. ABI drift. Add one test that compares the `abi/` constants with the
  C headers and the kernel syscall table. (Checked 2026-12-30; no drift found;
  test added; see findings.)
- [x] 7. Hygiene greps. `unwrap`/`expect`/`panic` in runner paths that handle
  app or host input; ignored `Result`; `as` casts that truncate lengths or
  addresses. (Checked 2026-12-30; no defect found; two unwraps removed; see
  findings.)
- [x] 8. `ui.rs` refactor. Split the 18,461-line file into smaller modules
  with no behavior change, in units that each build and pass tests. This is
  a refactor agreed by the user on 2026-12-30. Do it after the audit classes
  so the audit is not confused by moved code (or earlier if the user asks).
  (Done 2026-12-30; see findings.)

## Findings

### 1. Capacity and ring buffers (checked 2026-12-30)

No new defect found. The items checked:

- Host net (`runner/src/net.rs`): the worker reads at most the room in the
  rx ring (fix `fc8b052`); `send` accepts bytes only up to the tx room and
  returns the count, so the app sees a partial write and can retry.
- Kernel net (`kernel/src/net.rs`): socket slots are 8 per process; `lookup`
  rejects fd 0 and fd above the limit; `send`/`recv` clamp to `NET_IO_MAX`.
- UI request ring: the kernel posts only when `write - read < REQUEST_SLOTS`
  and rings the doorbell while full. The host drains slots in order, writes
  the reply value before the reply token and before `read`. `post_and_wait`
  waits for `read`, so it never sees an older reply.
- Event ring: the host drops a whole event when the ring is full (comment
  says so); the kernel queue drops a whole event when 32 events wait for one
  window (comment says so). Key releases are not sent to apps, so a drop does
  not leave a stuck key state. Noted as a known limit, not a defect.
- Terminal state: output trimmed to `TERMINAL_TEXT_MAX` on write and on
  commit; input capped at `TERMINAL_LINE_MAX` by `terminal_insert`; history
  capped at `TERMINAL_HISTORY_MAX`.
- Draw list staging: `submit_draw` checks non-zero, word multiple and
  `STAGE_BYTES` (16 KiB) before the copy; the engine validates the list.
- Clipboard and info: both sides cap at `clip::TEXT_MAX` (8192) and
  `info::TEXT_MAX` (255).
- File handles: 8 per process; `lookup` uses `.get`, so 0 and out-of-range
  give `ERR_BAD_FD`.
- Text controls: length and append length checked against the control limit
  before any copy; list items capped at `LIST_ITEMS_MAX` (256).
- Cleanup: process exit closes file, socket and window handles for that
  process only.

Small notes (not bugs through the kernel, because the kernel checks first):

- Host `CONTROL_LIST_ADD` clamps `len` to `CONTROL_TEXT_MAX` instead of
  rejecting a larger value. A raw ring request would get a cut item.
- Host `CONTROL_GET_TEXT`, `FILEDIALOG_PATH` and `TERMINAL_READ` write into
  the shared kernel staging buffer. That is safe only because the kernel
  waits for the reply in `post_and_wait`.

### 2. Stack use (checked 2026-12-30)

No stack bug found. The items checked:

- Kernel stacks: boot stack and trap stack are 16 KiB each. They are static
  in `.bss.stack` (`kernel/src/main.rs`).
- Large kernel data is all static: `STATE`, window `TABLE`, request and
  event rings, `STAGE` (16 KiB), staging buffers in `files.rs` and `net.rs`,
  page table roots and image caches. No large value is built on the stack.
- I built the kernel as an ELF into `tmp/kelf/` and read the frames from
  `riscv32-linux-gnu-objdump`. The largest single frame is 1472 bytes
  (`apps::launch_app`, which holds a `Process` temporary). Next: 960 bytes
  (`kernel_main`), 832 (`info_text`), 704 (`load_elf`), 672
  (`preview_theme`), 480 (`trap_handler`). The old 17 KB `Table` frame is
  gone.
- A rough call-depth scan stops at about 1.4 KiB because many calls are
  tail calls or inlined. A hand sum for the deepest path (trap handler, a
  launch syscall, ELF load, manifest parse) is under 4 KiB. That leaves
  over 12 KiB of the 16 KiB stack.
- Runner threads use the default stack (2 MiB). The only big local is the
  8 KiB worker buffer in `runner/src/net.rs` on its own thread.

What came out of this check:

- There was no guard that catches a stack overflow. A new large local would
  corrupt the other stack or `.bss` again, like `73b97dc`. The user agreed
  to a canary guard. It is in `kernel/src/main.rs`: `STACK_CANARY` sits at
  the low end of the boot stack and the trap stack; `kernel_main` paints it
  at boot and `handle_timer` checks it each tick. A changed canary prints
  `kernel: stack overflow` and halts (1).
- Limit: the guard runs from the first timer tick on. A stack overflow in
  early boot, before the timer is on, is not caught.
- Check: a temporary test build that zeroed the canary after painting it
  printed `kernel: stack overflow` and exited with code 1 on a volume with
  apps. The normal build boots with only `kernel: boot` and exit code 0.

### 3. Parsers of untrusted bytes (checked 2026-12-30)

No new defect found. The items checked:

- Kernel manifests and ELF (`kernel/src/apps.rs`): `read_manifest` checks
  the file size, UTF-8 and keys; `load_elf_stream` checks the header, class,
  byte order, machine, program-header table and each segment before a copy.
  Bad values return an error and the app starts no process.
- Draw lists (`vm/src/engine.rs`, `vm/src/bus.rs`, `kernel/src/window.rs`):
  the kernel checks size and word count before staging; the engine
  validates every opcode, count, rectangle and list offset, clamps blits to
  the surface, and returns an error on a bad list.
- UI channel (`kernel/src/window.rs`, `runner/src/ui.rs`): every request
  checks the handle, lengths and stage bounds; text and titles are cut to
  their fixed buffers; bad control ids, parents and types are rejected.
  `ram_read_bytes`/`ram_write_bytes` zero or drop words outside RAM instead
  of indexing out of bounds.
- Theme and SVI1 (`runner/src/theme.rs`): header magic, format, dimensions
  and exact byte length are checked; rectangles must fit the image;
  manifest keys, duplicates and file names are checked.
- Folder, image and paths (`runner/src/folder.rs`, `runner/src/image.rs`,
  `runner/src/perm.rs`): path parts reject `..`, absolute paths, separators
  and symlinks; image reads check the superblock and node bounds.
- Archaic decoders (`programs/c/archaic/{html,http,gif,pic,n_sver}.c`):
  HTML tags, attributes, entities and form/option/title buffers clamp to
  their limits; the GIF LZW decoders keep their prefix, suffix and stack
  indexes in range; the ABM, ABM3 and AB8 readers check each byte; HTTP
  request building stays inside its buffer.

Checks run:

- A host harness (`tmp/decoder_fuzz.c`, untracked) built `html.c`, `gif.c`
  and `pic.c` with AddressSanitizer and fed 240,000 structured hostile
  inputs (HTML tag soup, GIF with random LZW blocks, ABM/ABM3/AB8 with
  random bodies). No sanitizer report and no crash.
- New test `hostile_raw_requests_are_rejected_without_panic` in
  `runner/src/ui.rs`: sends every request opcode (1 to 31) with random
  words, bad handles and stage pointers at and above the RAM top.
- New test `hostile_svi_and_manifest_bytes_never_panic` in
  `runner/src/theme.rs`: random/truncated/mutated SVI1 images and
  manifests, plus random `crop` and `pixel` calls.

Small notes (not bugs through the kernel, because the kernel checks first):

- Host `ram_read_bytes`/`ram_write_bytes` add the offset with plain `+`. A
  bad raw `stage_pa` would panic in a debug build on overflow; release
  wraps and the word read returns `Err`, which becomes zero. The kernel
  never sends such a pointer.
- The host `CONTROL_SET_TEXT` path does not check UTF-8; the kernel
  `stage_text_valid` does before it stages the text.
- Archaic's `num()` has unchecked signed overflow and the page layout can
  overflow with huge HTML sizes. This touches only the app's own memory
  and stays inside the app's sandbox.

### 4. Concurrency and lifetimes in the runner (checked 2026-12-30)

Two real bugs found and fixed in `runner/src/net.rs` (`TcpNet`):

- A failed worker thread start kept the connection handle in the map. The
  app got an error, but the slot stayed taken with `connecting` set forever.
  After 8 failed starts, every new network open returned `NoSpace`. Fix:
  `TcpNet::register` inserts the connection only after a good spawn. Test:
  `failed_worker_start_does_not_keep_the_handle_slot`.
- Dropping `TcpNet` did not tell the workers to stop. Each worker kept its
  socket open until the remote side closed it. Fix: `Drop for TcpNet` sets
  `closed` on every connection, so each worker shuts its socket down at the
  next loop step. Test: `drop_closes_worker_sockets`.

The other items checked, no defect found:

- `TcpNet` worker: one `Arc<Mutex<Conn>>` per connection. The mutex covers
  only short buffer work; no blocking socket call holds the lock. There is
  no nested lock, so no lock-order problem. A poisoned mutex is recovered.
- A read uses only the room left in `rx`; `rx` only shrinks while the read
  runs. The main thread removes a handle from the map before it sets
  `closed`, and a reused handle gets a new `Conn`, so old and new workers
  share no state.
- Kernel process exit closes the app's sockets (`net::close_owned_by`), so
  a normal app exit stops its workers.
- Frame clock (`FramePace` in `ui.rs`): plain `Instant` data on the main
  loop; no thread. `grid_after` skips late slots with bounds; waits are
  clamped by the run loop.
- SDL events and clipboard: all called on the main thread. The `Sdl`
  handles used by the window and the clipboard share one reference count.
- `SharedPermissions` is `Rc<RefCell<..>>` and stays on the main thread.
  `TcpNet` threads touch only their own `Conn`.
- `debug.rs` has no thread besides `TcpNet`; the monitor uses the same
  main-loop calls.

Known limits (not fixed, need a design choice):

- Workers are detached. `close` and `Drop` set `closed` but do not join.
  A worker in name lookup or `connect_timeout` (up to 20 s) lives until the
  lookup or connect ends. A guest that opens and closes many unreachable
  hosts can make that many short-lived threads.
- The permission prompt wait in `main.rs` does not include `quit_wait`.
  Quit cannot start while the prompt is open, so this has no effect today.

### 5. Memory lifetime (checked 2026-12-30)

No new defect found. The items checked:

- Shared image cache (`kernel/src/apps.rs`): read-only pages get one
  cache page per app table entry; the load loop maps every read-only page
  in every copy, so each cached page has the same reference count (the
  number of live copies). An exit drops one reference per mapped shared
  page and frees the page at zero; the slot resets when all references are
  zero. A failed load runs the same free walk on its page table, so a new
  cache page or a new slot returns to the free list. A copy that fails
  while another copy lives only lowers the count back.
- Page free on exit (`free_user_memory`): walks all 256 user root entries
  (image and heap), frees private pages, frees each leaf table, clears the
  root entry, and flushes the TLB. Heap pages and empty heap tables from
  `mem_set_size` are cleared from the page table when they are freed, so
  the exit walk does not free them twice.
- Out-of-memory rollback (`load_app`, `load_elf_stream`, `copy_file_chunk`,
  `mem_set_size`): a failed load frees the pages and leaf tables it mapped
  and clears the slot. A failed heap growth frees the new pages and empty
  leaf tables, keeps the old size and data, and flushes the TLB. A failed
  lazy page fault kills only that app and then frees its memory.
- Rust heap (`sdk/src/heap.rs`): split and merge keep the block list in
  address order; sizes are rounded with a check; growth checks the limit
  and returns null on error; alignment padding keeps 16-byte headers
  aligned; zero-size and double free are no-ops.
- C heap (`programs/c/app/app_support.c`): same split/merge design; size
  overflow guards in `malloc`, `calloc` and `realloc`; `realloc` keeps the
  old block on failure; `memcpy` length is below the new block size.
- Host UI state (`runner/src/ui.rs`): window close drops its controls and
  removes list, scroll, text-area, terminal, dialog and path state for
  that window; destroying a control removes the same state.

New test: `shared_image_pages_are_freed_when_the_last_copy_exits` in
`runner/tests/user_memory.rs`. It launches two copies of an app, shows the
second copy shares the text page, waits for both exits, and checks that
`ram.free` returns to its value before the launches.

Existing tests checked as part of this class: `runner/tests/heap.rs`
(growth, rounding, shrink, limit, and full rollback with exact `ram.free`)
and the other `runner/tests/user_memory.rs` tests (lazy pages and shared
read-only pages).

Note (not a bug): calling `mem_set_size` directly while allocator blocks
are live is documented as unsupported. The kernel frees the pages at
once; the allocator's block list still points into that area and the app
can fault on its next block walk. The app hurts only itself.

Verification: `cargo test --release --test user_memory` (3 tests) and
`cargo test --release --test heap` (2 tests) pass.

### 6. ABI drift (checked 2026-12-30)

No drift found. New test
`abi_constants_match_c_headers_and_kernel_syscall_table` in
`abi/tests/abi_drift.rs`. It reads the C headers and `kernel/src/main.rs`,
evaluates the C number macros and checks:

- Syscall numbers 0 to 62: `abi/src/syscall.rs`, `SVER_SYSCALL_*` in
  `programs/c/app/include/sver_syscall.h`, and every arm of `handle_syscall`
  in `kernel/src/main.rs`. The test checks missing and extra names and
  duplicate numbers.
- Error codes, window events, dialog kinds, dialog buttons and the clip,
  info, theme and file-dialog limits in `sver_syscall.h`.
- Draw list magic, version, opcodes and image formats in `sver_draw.h`.
- File open modes, entry kinds and record sizes in `sver_file.h`.
- Input masks, shifts, flags, key codes and mouse bits in `sver_input.h`.
- Heap map constants in `sver_mem.h`, net flags and limits in `sver_net.h`.
- Control kinds, flags, anchors, text modes and terminal limits in
  `sver_window.h`.
- Device map and display/timer addresses in `programs/c/include/sver.h`.
- Every define with an ABI prefix in these headers has a check. An unknown
  one fails the test.

Not covered: constants that exist only in `abi/` and in no C header (for
  example draw opcodes 3 and 6, or the host bridge register maps). Archaic
  uses the shared app headers, so it is covered through them.

Verification: `cargo test --manifest-path abi/Cargo.toml` passes (34 unit
  tests and 1 drift test).

### 7. Hygiene greps (checked 2026-12-30)

No new defect found. Scans covered `runner/src`, `vm/src`, `kernel/src` and
`sdk/src`, with test modules left out.

`unwrap`, `expect`, `panic!`, `unreachable!`:

- Runner input paths: removed two `find_control(...).unwrap()` calls in
  `TERMINAL_WRITE` in `runner/src/ui.rs`. The arm now uses the control slot
  from its filtered lookup. Behavior is unchanged.
- Other hits are guarded invariants: `share.rs` checks `base` is `Some`;
  `app.rs` checks the install target; `debug.rs` and `main.rs` expect a
  window that `show_frame` just opened, and the step call sends no
  breakpoints; `vm/src/bus.rs` checks `files` and `net` at the start of the
  operation; `vm/src/engine.rs` resolves a surface before use and does not
  remove it during the draw; `vm/src/machine.rs` checks the image size
  before load; `vm/src/cpu.rs` `unreachable!` arms are fixed by the
  instruction match (CSR `funct3`, load and store lengths).
- Kernel and SDK have no hits.

Ignored `Result` and `let _ =`:

- `runner/src/image.rs`: free, close and temp-file removal in error and
  drop paths are best effort. A failed metadata flush during cleanup can
  leave a block marked used on disk; the image is already in error state.
- `runner/src/net.rs`: socket timeout and `shutdown` calls are best effort.
- `runner/src/main.rs`: SDL `sync` and `set_size` calls are ignored. The
  `ui.service` result is a `bool` that says "show the frame" and the caller
  always renders and presents on its own schedule.
- Kernel closes in cleanup and the settings preview revert are best effort.
  `files::close` clears the process slot before it looks at the result.
  In `apps::child_exited`, `write_pid` follows the `wait_user` buffer check;
  no other actor can change the sleeping parent's memory.
- Known limits (not fixed): `ui.rs` ignores a failed save of the
  `permissions` file after a permission answer, so the answer is used but
  not kept on disk. The SDL errors from `sync`/`set_size` are not shown;
  SDL reports them again at the next event poll.

`as` casts that could cut a length or address:

- `vm/src/bus.rs` `args[2] as u16` for the net port runs after
  `net::valid_port` (1 to 65535); the kernel checks the port too.
- `runner/src/ui.rs` menu counts and lengths (`title_len`, `item_count`,
  `label_len`, `menu_count`) are checked against 31, 16 and 8 before the
  `as u8` casts. UI request lengths and stage offsets are checked against
  control, title and file-path limits first.
- `runner/src/image.rs` `name.len() as u16` is bounded by `PATH_MAX` (255)
  through `valid_name`; node sizes and offsets are bounded by the image
  block count and file limits.
- Kernel casts are bounded by page counts, table sizes, `FILE_IO_MAX`,
  `NET_IO_MAX`, `RAM_SIZE` (2 GiB) and the ABI limits.
- `runner/src/theme.rs` width and height `as u8` casts are in the test
  helper `gray_image` only.

Verification: `cd runner && cargo test --release terminal` (2 tests) and
`cargo check --release` pass.

### 8. `ui.rs` refactor (checked 2026-12-30)

The file is now a set of modules under `runner/src/ui/`. No behavior change:
code moved between modules and private items got `pub(super)` so sibling
modules can use them.

- `ui.rs` keeps the shared types, constants and `UiService` state (1,189
  lines, was 18,492).
- Helper modules: `ui/text.rs` (text cells, carets, paste filter),
  `ui/controls.rs` (list, scroll and control tree helpers), `ui/terminal.rs`,
  `ui/textarea.rs`, `ui/bus.rs` (RAM, events, clock), and `ui/paint.rs` (draw
  list and all drawing code, 1,519 lines).
- `UiService` methods are split by area: `ui/actions.rs`, `ui/service.rs`,
  `ui/requests.rs` (requests, apps, windows), `ui/editing.rs` (key and text
  edit paths), `ui/input.rs` (mouse, drag, resize, polling), `ui/dialogs.rs`,
  `ui/menu.rs`, and `ui/desktop.rs` (notice, launcher, task bar, composite).
- Tests moved to `ui/tests.rs` and split into `ui/tests/` submodules by area
  (`basics`, `widgets`, `controls`, `apps`, `clipboard`, `input_layout`,
  `theme_dialogs`). Shared test helpers stay in `ui/tests.rs`.

Units committed one at a time, each with a compile and test check. Final
checks: `cd runner && cargo test --release --bin sver` passes (144 tests) and
`cargo check --release` passes with only the two pre-existing dead-code
warnings (`perm.rs::has_answer` and `ui.rs::caret_at_cells`).
