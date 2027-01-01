# Window pages and the tab control - design note

Status: design only (2026-12-31). No code yet. Proposed as a new plan item
(step 40), done before the LLM Chat UI work. Needs your yes: it is an ABI
change.

## Why

Apps that show more than one page in one window (Settings today, LLM Chat
next, a browser later) remove and create their controls, or hide them by
hand, and must keep and restore their own state. That pattern has come up
more than once. Move it into the host:

- A window has **pages**. Each control belongs to a page.
- Only the active page is shown. Hidden pages keep all their controls and
  their state: text, list items, selection, scroll position, terminal
  output and history.
- A **tab control** is a small strip that selects the window page. It owns
  no controls of its own. Clicking a tab sets the window page.
- An app can also set the page itself (page buttons, commands) without a
  tab control.

The app creates its controls once and does not rebuild them when the view
changes. **Settings is the first app to use pages and tabs in this step.**
LLM Chat uses them next.

## Pages

- **Page ids** are handles chosen by the app: 1 to `PAGE_MAX` (32) per
  window. Pages appear in creation order. Page 0 is shared controls: they
  are visible on every page and are never added or removed by page calls.
- A window starts with no pages. Only shared controls are visible. The
  first page created becomes the active page.
- **One active page per window.** It is 0 (only shared controls) or an
  existing page id. `page_set` accepts both.
- **A control belongs to a page** through a new `page` word in the control
  descriptor (0 = shared). A control with a page id that does not exist is
  rejected with `ERR_BAD_COMMAND`. A child of a row or column container
  takes the container's page; a different page word on the child is
  rejected. A shared container has shared children.
- Updating an existing control can change its page word.
- **Visibility:** a control is visible when its page is 0 or the active
  page. Hidden controls are not drawn, get no mouse or wheel input, and
  cannot take focus.
- **Focus:** Tab and Shift+Tab move only through visible controls in
  creation order. `control_focus` on a hidden control returns
  `ERR_BAD_COMMAND`. If the focused control becomes hidden (page change,
  control page change, page removal), focus becomes 0. The host does not
  pick a new focus target; the app calls `control_focus` when it wants one.
- **Layout:** anchors and row/column layout still apply to hidden controls
  on resize, so a page is laid out correctly when it comes back.
- **Shared controls are a visibility rule, not a layout rule.** Shared and
  page controls use the same window coordinates and the same rectangle
  rules as today. The host does not reserve an area for shared controls,
  does not clip pages around them, and does not check overlap. The app
  gives the tab strip a rectangle at the top (for example y 8, height 20),
  places the page controls below it, and gives a shared action bar a
  rectangle at the bottom. This is what Settings already does with its page
  buttons, heading and bottom bar. Controls on different pages may overlap
  freely because they are never visible together. Draw order is creation
  order, so a shared control that overlaps a page control covers it when it
  is created later.
- **State:** hiding a page keeps every control and its state. Removing a
  page removes its controls and their state for good.
- Dialogs, the window menu bar and the app draw surface are window-level and
  do not change with the page.

## New syscalls

Next free numbers after `TLS_OPEN` (66):

- `PAGE_CREATE` (67): `page_create(window, page, title)`. Creates page
  `page` (1 to 32, not already used) with a title of 1 to 31 UTF-8 bytes
  (`PAGE_TITLE_MAX`, the same as menu titles). At most 32 pages a window.
  Returns 0, `ERR_BAD_WINDOW`, `ERR_BAD_COMMAND` or `ERR_BAD_BUFFER`.
- `PAGE_REMOVE` (68): `page_remove(window, page)`. Removes the page and its
  controls. If it was the active page, the next page in creation order
  becomes active; if there is none, the previous one; if there is none, 0.
  Shared controls stay. Returns 0, `ERR_BAD_WINDOW` or `ERR_BAD_COMMAND`.
- `PAGE_SET` (69): `page_set(window, page)`. Sets the active page to 0 or
  an existing page id. No event (the app made the call). Returns 0,
  `ERR_BAD_WINDOW` or `ERR_BAD_COMMAND`.
- `PAGE_SET_TITLE` (70): `page_set_title(window, page, title)`. Changes the
  title (tab label) of an existing page. 1 to 31 UTF-8 bytes.

The kernel forwards these to the host UI service like the other control
calls; the page table lives in the host.

## Tab control (kind 13)

- **New control kind `TAB` = 13**, next after `TERMINAL` (12). It uses the
  normal control rectangle, anchors, container layout, theme colors and
  Unifont cell layout. Recommended height 20 px.
- **It selects the window pages.** The host draws one tab per page, in
  creation order, with the page title. Left to right inside the rectangle;
  the active page's tab uses the control background color with a 2 px
  accent line at the bottom edge, the other tabs use the window background
  color and normal control text. When the strip has focus, a 1 px outline
  in the control text color is drawn around the active tab only (left, top
  and right edges; the bottom edge is the accent line). Tabs that do not
  fit the rectangle are clipped. There is no scrolling, no close button and no per-tab image.
- **No own state, no list calls.** The tab control has no labels of its
  own and the active tab is just the window active page. If the active page
  is 0, no tab is shown active. `control_list_add`, `control_get_text` and
  the slider calls on a `TAB` return `ERR_BAD_COMMAND`. The control label
  argument is unused.
- **Input.**
  - A left click on a tab makes that page active, focuses the control
    (unless it has `NO_FOCUS`), and queues `WINDOW_EVENT_PAGE` with the new
    page id in word 1 and the control id in word 2.
  - With focus, Left/Right move to the previous/next page and Home/End to
    the first/last page; each change queues the same event. There is no
    wrap-around. Enter and Space do nothing.
  - A click on the active tab does nothing. With no pages the strip draws
    nothing and ignores input.
  - Tab and Shift+Tab reach the strip in creation order as usual. It is
    focusable unless it has `NO_FOCUS`; `READ_ONLY` is rejected.
- **Placement.** A tab strip usually belongs to page 0 (shared) so it stays
  visible on every page. An app can put it on one page if it wants.
- **Page change event.** `WINDOW_EVENT_PAGE` (14): word 1 is the new page
  id, word 2 is the control id that caused it. The host sends it only for
  changes it made (tab click or key). An app call to `page_set` sends no
  event.

## Control descriptor change

The control descriptor grows from 8 to 9 words:

`[kind, id, (y << 16) | x, (h << 16) | w, parent, padding, spacing, anchors, page]`

- Kernel `control_set` copies 36 bytes, checks the page word is 0 to
  `PAGE_MAX`, accepts kind 13, and passes the page word to the host in
  `CONTROL_SET_PAGE_WORD` (request slot word `REQUEST_HEADER_WORDS + 5`).
  There is room in the request slot.
- `abi::syscall::control_set_desc` takes `[u32; 9]`. The SDK
  `ControlDesc` gains a `page` field; the `fixed`, `anchored`, `child` and
  `container` helpers set it to 0. Existing core apps compile with their
  page word 0, so nothing changes for them.
- C header: the descriptor struct and its helper macro get the page word;
  the C apps are rebuilt.

## Limits

- `PAGE_MAX = 32` pages per window, ids 1 to 32.
- `PAGE_TITLE_MAX = 31` bytes.
- `CONTROL_MAX` (64 controls per window) now covers all pages together.
- No change to other limits.

## First user: Settings

Settings has 4 pages today: Display, Desktop & Theme, Apps and About. It
switches by removing one page's controls and creating the next page's
controls. That code goes away:

- Create a shared tab strip (page 0) with the titles Display, Desktop &
  Theme, Apps and About at the old page button position (y 8, height 20,
  anchored left, right and top). The 4 page buttons are removed.
- Create the 4 pages and all controls of all pages once at startup, each
  control on its page: Display on page 1, Desktop & Theme on page 2, Apps
  on page 3, About on page 4. The heading label and the bottom action bar
  stay on page 0. `DISPLAY_IDS`, `THEME_IDS`, `APPS_IDS` and `ABOUT_IDS`
  stay as the lists for refreshing and for the About special case below.
  `remove_page_controls` and the page button handling are removed.
- On a `WINDOW_EVENT_PAGE` the app sets the heading text to the new page
  title, runs the page refresh (the Display page reads the host fullscreen
  state again; the status line resets), and draws its own surface as it
  does today. The palette strip and swatches are drawn only when the
  Display page is active, so the app redraws on a page change.
- Page controls keep their state. After Apply, Revert or Reset the app
  writes the new values into the fields of the hidden pages with the
  normal `control_set_text`, `control_set_checked`, slider and list calls;
  hidden controls accept updates.
- **About is the one special case:** it does not show the bottom action
  bar. Shared controls are always visible, so About still removes and
  recreates the 5 bar controls when it is entered and left. That is the
  only remove/create left in Settings. (Alternative: keep the bar on
  About. Tell me if you prefer that.)
- Settings keeps its page buttons logic only in so far as the page list and
  the titles are unchanged. Switching tabs and arrow keys work through the
  tab control.

## Files and checks

- `abi/src/ui.rs`: `PAGE_MAX`, `PAGE_TITLE_MAX`, `control_kind::TAB`,
  `CONTROL_SET_PAGE_WORD`, request opcodes; `abi/src/syscall.rs`: syscalls
  67 to 70, `WINDOW_EVENT_PAGE`, 9-word descriptor, page call wrappers.
- `kernel/src/window.rs`, `kernel/src/main.rs`: dispatch, valid kind, page
  word copy and forward.
- `runner/src/ui/`: page table and active page per window, control page
  word, visibility checks in drawing, hit testing, focus order and scroll
  handling, tab strip drawing and input, page requests, page events, remove
  page controls on page removal.
- `sdk/src/lib.rs`: `ControlDesc.page`, page calls on `Window`,
  `Event::Page`.
- `programs/c/app/include/`: kind, limits, descriptor, syscall numbers,
  event number.
- `DESIGN.md`, `MEMORY.md`, `ROADMAP.md` (new item 40).
- Tests: ABI value asserts; kernel build; runner tests for page create,
  remove, set and title, unknown page rejected, shared controls always
  visible, hidden controls not drawn and not clickable, Tab order skips
  hidden controls, focus clears when hidden, state kept across page
  changes (text, list selection, terminal output), removing a page removes
  its controls, active page rule on remove, tab click and Left/Right/Home/
  End send one event each, click on the active tab sends none, 33rd page and
  32-byte title rejected, tab calls rejected on a non-tab control, resize
  relayout of hidden pages.
- Verified by runner and ABI tests, kernel, runner and C builds, the image
  build, and an Xvfb run of Settings tabs (click and arrow keys, every
  page, keep values across pages, About without the action bar).
- Out of scope now: close buttons on tabs (the browser will need them
  later), tab overflow scrolling, a per-control show/hide call.

## Points that need your yes

1. Window pages: page ids 1 to 32 per window, page 0 for shared controls,
   one active page per window, controls keep state while hidden.
2. Shared controls share the window coordinates with page controls; the
   host does not reserve an area for them.
3. Four new syscalls `page_create` (67), `page_remove` (68), `page_set` (69)
   and `page_set_title` (70), and `WINDOW_EVENT_PAGE` (14).
4. Control descriptor grows to 9 words with a page word; kernel, SDK and C
   headers updated; existing apps pass 0 and do not change.
5. Tab control kind 13: a strip that lists the window pages and selects the
   active page, with no labels or state of its own.
6. New plan item (step 40): window pages, tab control and the Settings move
   to tabs; LLM Chat UI work after it.
