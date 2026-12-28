# IDEAS.md - open ideas

Append-only list of ideas for the user to decide. At the end of each turn,
agents add short ideas on what to do next based on what they did or thought in
that turn, if any. Add new entries at the end; do not ask first. Do not check
whether an idea is already in the plan; add it if you even vaguely feel it is
worth keeping. Duplicates have no cost. Do not remove, reword or reorder
entries. A decision goes in `DESIGN.md`; this file only holds candidates. It is
read on request, not as primary design documentation, so it can grow without
limit.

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
