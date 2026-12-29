# IDEAS.md - open ideas

Append-only list of ideas for the user to decide. At the end of each turn,
agents add short ideas based on what they did or thought in that turn, if any.
An idea can be anything interesting, relevant or worth keeping, including
out-of-scope ideas and ideas not being implemented now. It need not be a next
step. Add new entries at the end; do not ask first. Do not check whether an
idea is already in the plan; add it if you even vaguely feel it is worth
keeping. Duplicates have no cost. Do not remove, reword or reorder entries. A
decision goes in `DESIGN.md`; this file only holds candidates. It is read on
request, not as primary design documentation, so it can grow without limit.
Adding an idea on a question-only turn is allowed and needs no commit that
turn.

## Ideas

- (2026-12-24) Bare programs (`programs/`) still use the guest framebuffer and
  input devices directly. Decide later whether to keep them as a low-level
  tool or move them to the host UI.
- (2026-12-26) Host-level PNG encode/decode for apps: the host architecture does
  the work and apps pass image data through a future system call. Theme art
  uses the small seVer image format for now. Not decided yet.
- (2026-12-27) App ideas (moved from `ROADMAP.md`): Notes or To-do (list, text
  field, buttons, file save); Calculator; Text viewer (scroll area); Image
  viewer; Timer/stopwatch; Hex viewer.
- (2026-12-28) Dynarec fast path: after plan step 19, try a user-mode x86_64
  dynamic recompiler (translate guest RISC-V blocks to host machine code)
  behind a flag, with the interpreter as reference and fallback. It helps
  USTM-1, emulators and heavy ports; other hosts keep the interpreter.
- (2026-12-28) Interpreter fast path: predecode blocks, cache address
  translations and add a plain-RAM shortcut for loads and stores. This
  overlaps plan step 19, but is worth trying before any dynarec work.
- (2026-12-28) Temporary ELF check until step 18: reject ELF files with
  compressed or A-extension instructions at app build or install time with a
  clear message, so a toolchain mismatch does not become a guest trap.
- (2026-12-28) Split capabilities (plan step 9) into smaller verified units:
  app identity and checks first, then the permissions file and Allow/Deny
  dialog, then the Settings Apps page.
- (2026-12-28) Give sll its own first step (design notes and one hello-window
  program) or make the BASIC app independent of sll; plan step 11 depends on
  an sll program that has no step.
- (2026-12-28) Decide whether the host file dialog needs the `files`
  capability or hides volume files for apps without it. Today an app without
  `files` could still list names in the dialog before `file_open` is denied.
- (2026-12-28) Run a quick Pi Zero smoke test before RVC, the shared C runtime
  or dynarec work, so host CPU and SDL3 limits are known before choosing
  optimizations.
- (2026-12-28) Rust RVC target: switch the kernel and apps from
  `riscv32i-unknown-none-elf` to `riscv32imc-unknown-none-elf` after RVC lands,
  and centralize the hardcoded target path in scripts and docs. `imac` exists
  but needs A atomics, which are not planned.
- (2026-12-28) Run performance measurements on a Pi 4 as the easier slower host
  (instead of waiting for a Pi Zero hookup) before tuning or choosing between
  interpreter and dynarec work.
- (2026-12-28) Step 14 covers the normal run loop; the debug monitor
  (`runner/src/debug.rs`) has its own `run_chunks` loop that also shows frames
  only on `service_ui` changes. Give it the same due-frame rule in the same
  change or in a follow-up.
- (2026-12-28) Step 14 regression check: test the due-frame decision with a
  fake clock in runner unit tests, and add an Xvfb drag check with a spinning
  test app so window drags are seen to update while the app is busy.
- (2026-12-28) Precomposite the screen in the busy path when a guest chunk ends
  inside the frame draw window (`FRAME_MARGIN_MS` before the deadline), as the
  idle path does, so the show at the deadline is only a present.
- (2026-12-28) Extend `scripts/spin-check.sh` with a busy app that keeps
  drawing new content, to check frames advance and not only that a host drag
  is shown.
- (2026-12-28) Hung-app handler: seVer notices when an app does not answer a
  close event in time and asks the user whether to kill it. For example, a
  guest that stays busy for a long time should not block the close action.
- (2026-12-28) Decide how a hung app gets killed. A stuck app cannot read its
  close event, so the kernel needs a way to stop the process and free its
  pages and windows. Also decide what counts as hung: a slow token step in
  USTM-1 is not the same as a loop that never yields.
- (2026-12-28) USTM-1 Chat cancel key for plan step 15: pick one key (Esc is
  the easy choice) to stop the current reply, keep the part already shown,
  and let the user type a new message. Closing the window or `/quit` should
  still exit.
- (2026-12-28) Terminal output only appends, so USTM-1 Chat draws its busy mark
  in a strip at the bottom of the window. If more apps need a working mark,
  decide whether the terminal control gets a busy flag or a replace-last-line
  call.
- (2026-12-28) Esc during prompt processing leaves the model state with part
  of the user message. Decide whether that cancel point should clear the
  conversation, or keep it and accept the partial prompt.
- (2026-12-28) Pi 4 performance baseline: keep the Pi 4 numbers (fps at 4M,
  USTM-1 tokens/s, display size results) in one dated note or file, so later
  speed changes can be compared against the same host and settings.
- (2026-12-28) A small script to copy the tracked tree to the Pi 4 and build
  `sver` there (or cross-build for the Pi), so performance runs need one
  command and no manual copy step.
- (2026-12-28) Record the Pi 4 test-host setup in `MEMORY.md`: SSH target,
  needed apt packages (`libsdl3-dev`), `~/.cargo/bin` on PATH, and that the
  Xorg desktop belongs to user `pi` while tests connect as `llmagent`.
- (2026-12-28) Pi 4 after `libsdl3-dev` install: SDL3 3.2.10 headers and library
  work with `cc` and the dummy video driver. `xdotool` is present now too.
  The Xorg display on `:10` still needs auth for user `pi`, so headless runs
  on the Pi should use a separate `Xvfb` display (or use SDL dummy driver).
  The C cross compiler `riscv32-linux-gnu-gcc` is still missing on the Pi, so
  `scripts/build-all-image.sh` skips the USTM-1 Chat C app there.
- (2026-12-28) Build guest apps on mikuru and copy the image to the Pi 4, since
  Debian has no riscv32 GCC package. The Pi 4 runs are headless only (SDL
  dummy or a separate Xvfb), because the desktop belongs to the user.
- (2026-12-28) Pi 4 baseline (headless, Pi OS 13): stock apps hold 60 fps at 4M;
  USTM-1 takes about 5.2 s per token (12-token greedy reply in 63 s); display
  scales fit as expected. Keep these numbers in `MEMORY.md` for step 19.
- (2026-12-28) Plan step 9 (capabilities) first unit: make `perm` a real
  manifest key and let the app table carry each app's requested capabilities,
  before any check refuses a call. This keeps the ABI and example changes small
  and testable.
- (2026-12-28) Settings Apps page: add a "Revoke all" button or a trusted-app toggle, and let a denied app ask again after a settings change instead of keeping the stored Deny forever.
- (2026-12-28) Host list controls send `WINDOW_EVENT_SELECT` only when the selected row changes. Decide whether a click on the already selected row should send `SELECT` too, or add a `control_list_select` call so apps can set the first selection themselves.
- (2026-12-28) Kernel "app killed" message: show a small notice in the task bar or a system dialog with the app name and cause, not only the console line.
- (2026-12-28) Put the fault exit code (`0xFFFF_FF00`) in `sver-abi` and the C headers as `EXIT_FAULT`, so C apps can test for it without hardcoding the number.
- (2026-12-28) Reuse the handcrafted RV32I assembler and ELF builder from `runner/tests/bad_input.rs` for a small fuzz pass over draw lists, syscall arguments and ELF headers.
- (2026-12-28) Draw `COPY` allows screen handle 0 as a source; decide whether apps may copy the visible screen or only their own windows.
- (2026-12-28) Share identical read-only pages across different apps by content hash, not only between copies of one app, so apps with common runtimes or assets share pages.
- (2026-12-28) Page cache eviction or reclaim for clean read-only pages and idle app memory, for when many apps run on a small RAM machine.
- (2026-12-28) Show the shared-page count and lazy-page count in Resource Monitor and `info_text`, so users can see the memory saved.
- (2026-12-28) Grow the user area past 256 KiB with page tables allocated on demand, after the fixed 256 KiB model is proven.
- (2026-12-28) Turn the test assembler and ELF builder in `runner/tests/common/` into a small dev crate or tool for crafting guest test apps.
- (2026-12-29) Dynarec host scope: a dynarec needs three code generators to cover x86_64, aarch64 (Pi 4) and ARMv6 (Pi Zero). Cranelift covers x86_64 and aarch64 only; DynASM covers x86_64, aarch64 and arm32. Decide the host scope (for example x86_64 only at first, interpreter on ARM) before any backend work, and keep the memory-access checks and traps in shared Rust helpers.
- (2026-12-28) Speed pass measurement base: add a tiny set of guest microbenchmarks (ALU loop, load/store loop, branch loop, soft-float, syscall loop) that print instructions/s with `--stats`, so each interpreter change can be compared on a fixed workload, plus the USTM-1 tokens/s check on the dev host and Pi 4.
- (2026-12-28) Try a workspace release profile for the host binary (`lto = "thin"`, `codegen-units = 1`) and measure the change on the microbenchmarks and USTM-1 before deeper interpreter or JIT work; it costs no guest behavior change.
- (2026-12-28) Decoded instruction cache: the PC cache stores raw instruction words. A cache of decoded fields or whole basic blocks could cut decode cost further, especially after RVC adds 16-bit instructions and more decode cases.
- (2026-12-28) Fast inner run loop: move the halted, frame, UI and timer checks off the per-step path with a step countdown to `mtimecmp` and flags set only by the cold device path, so a normal step does only fetch, execute, tick and step-limit check.
- (2026-12-28) RVC and the caches: the PC instruction cache and TLB must handle 2-byte instructions, 2-byte pc alignment and fetch of a 32-bit instruction across a page boundary; fence.i and the page-crossing case need tests in the same unit.
- (2026-12-28) USTM-1 fixed-point pass: the upstream calculator port says about
  85% of its time is software float (expf, sqrtf, rmsnorm, KDA state, GQA
  softmax). seVer's RV32IM guest also has no FPU and uses `softfloat.c`, so
  the same applies here and may gain more. Replace `expf` with an integer LUT
  or Q15 approximation, replace `sqrtf` Newton steps with an integer inverse
  sqrt, and keep `kda_s` and the KDA updates in Q15 fixed point. Check the
  48-token greedy output against the current build after the change.
- (2026-12-28) USTM-1 FP variant: make `cs_sample` fixed-point too. The
  current default-temperature path still uses float ops and `expf`; it costs
  about 7 ms extra per token against greedy.
- (2026-12-28) USTM-1 FP variant: pre-convert `cs_fp16_params` to a Q15 table
  in ROM (or a generated source) instead of calling `fp16_to_q15` per weight;
  the user said ROM space is not a concern.
- (2026-12-28) Keep a host build of the guest probe in `tmp/` (or a small
  script) so engine math changes can be checked in milliseconds before the
  slower guest build.
- (2026-12-29) USTM-1 Chat FP at 4M runs at about 1 token/s, and it slows as
  the conversation grows because the GQA attention loop reads the whole KV
  cache every token. Decide whether to reset earlier, cap the context, or tune
  the attention loop before longer chats.
- (2026-12-29) Decide whether USTM-1 Chat FP becomes the main Chat app in the
  image, and whether the original stays only as the reference build for
  output comparisons.
- (2026-12-29) Treat RVC as a code-size and toolchain step, not a large speed
  step. RVC keeps about the same instruction count. In the interpreter, speed
  can come only from smaller code, fewer fetch misses, and packing two 16-bit
  instructions per fetch. Measure before and after; do not claim a big speedup
  from RVC alone. USTM-1 fixed-point work is deferred for now.
- (2026-12-29) Network bridge first unit: add a host-side HTTP request call
  (method, URL, headers, body; returns status, headers, body) guarded by the
  existing `network` capability and a global on/off switch in Settings. Build
  the OpenAI-compatible LLM client on it first, then use the same bridge for
  the Archaic browser proxy. Keep general sockets out of the first version.
- (2026-12-29) Step 11 (BASIC app) still says "after the first sll hello-window
  program", but sll has no plan step. Either add a first sll unit (settle
  memory model, errors, control flow, API namespace, compiler host; build one
  hello-window program) or make BASIC independent and do sll later.
- (2026-12-29) sll: reference-counted `str` and arrays with no user records in
  v1 avoids reference cycles. Skip a cycle collector until user records exist.
- (2026-12-29) sll compiler risk: prove the 256 KiB user-area limit early with
  a skeleton in-guest compiler that emits one tiny hello-window app ELF. Stock
  Rust apps are about 22-30 KiB today.
- (2026-12-29) sll runtime faults: show a modal alert on the app's own window
  when one exists, else print one line to the guest console and exit. The
  runtime can remember the window handle passed to `sv::window`.
- (2026-12-29) sll API: make `sv::` a built-in language namespace of friendly
  wrappers over the syscall ABI. Keep names and order close to `sver-sdk` and
  `programs/c/app/include/` so the three surfaces stay easy to compare.
- (2026-12-29) sll: `new` is only for arrays, so the element type can come
  from the target type (`i32[] a = new[10];`). No other type inference in v1.
- (2026-12-29) sll error handling: fallible calls return `T?` or `void?`; `?`
  propagates, `if (v)` and `v.error` handle, and `fail(e)` makes an error.
  Errors that reach `void? main()` use the same alert path as runtime faults.
- (2026-12-29) sll: drop `sv::last_error()` when errors become explicit `T?`
  results. Classify each `sv::` call as plain or fallible when the API list is
  written.
- (2026-12-29) Keep the planned BASIC app as the easy path for users who do
  not want explicit error handling in sll.
- (2026-12-29) sll error handling choice: Go-style `(value, Error)` returns
  check every call and need multiple returns, multi-assignment and a value on
  error paths; `T?` with `fail(e)` avoids dummy values. Compare both before
  recording the error design.
- (2026-12-29) sll `T?`: keep `!` as plain `bool` not and give `T?` built-in
  `.ok` and `.error` fields instead of letting `T?` act as a condition. This
  avoids a second meaning for `!` and the fault on reading `.error` early.
- (2026-12-29) SLL-DESIGN.md holds the sll design now. Decide whether
  `AGENTS.md` and `DESIGN.md` should link it, and replace the old sll note in
  `ROADMAP.md` when the sll plan step is added.
- (2026-12-29) sll compiler tests: decide whether the lexer, parser, type check
  and code generation can run as host tests (a shared crate or `cfg(test)`
  split), because the compiler itself is a guest app.
- (2026-12-29) sll output writer: stream the generated ELF to its file instead
  of holding a full 256 KiB image in the compiler's 256 KiB user area.
- (2026-12-29) sll generated apps: decide which manifest `perm` bits the
  compiler writes for `sv::` file calls; plan step 24 tracks this.
