# IDEAS.md - open ideas

Append-only list of ideas for the user to decide. Agents add new entries at the
end. Do not remove, reword or reorder entries. A decision goes in `DESIGN.md`;
this file only holds candidates.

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
