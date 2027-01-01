# LLM Chat: menu bar, pages, files and saved conversations - design note

Status: design only (2026-12-31). No code yet. Builds on step 12
(`LLM-CLIENT-DESIGN.md`) and uses window pages and the tab control from
`WINDOW-PAGES-DESIGN.md` (new control kind 13, already used by Settings). No
other ABI, limit, capability or runner change.

## Goal

Make LLM Chat easier to use in its one window:

1. A menu bar with actions.
2. A model picker that needs one click, not a retyped name.
3. A system prompt.
4. File attachments for the next message.
5. Save and load conversations.

The terminal still works, and every action also has a slash command.

## One window, three pages, one tab strip

seVer apps have one window and cannot open a second one. The window uses
window pages, so controls are created once and keep their state:

- **Shared (page 0):** the tab strip `Chat | System | Model` at the top of
  the client area (20 px high, full width, anchored left, right and top).
- **Page 1, Chat:** the terminal, as today. This is the active page.
- **Page 2, System:** the system prompt editor.
- **Page 3, Model:** the model picker.

The status strip stays at the bottom on all pages. It is drawn by the app on
the window surface, so the app redraws it when the page changes. Page
controls leave room for it.

The app creates all controls once at startup. A page change hides one
page's controls and shows another's; nothing is removed or rebuilt. The
terminal keeps its output, scroll position and line recall across page
changes. The system prompt text area keeps unsaved edits when the user
looks at another page and comes back. The model list keeps its items.

- Resizing works as today: the tab strip follows the width, each page's
  controls follow the edges down to the status strip, including hidden
  pages.
- The X button always exits the app, also on the System or Model page.
  Unsaved text on the System page is then lost.
- Menu actions do nothing while a reply is running or while a file dialog is
  open, except File > Quit, which always exits.

**Focus on a page change.** The host clears focus when the focused control
becomes hidden. After its own `page_set` and on `WINDOW_EVENT_PAGE`, the app
focuses the main control of the page: the terminal on Chat, the text area
on System, the list on Model. A click on a tab leaves focus on the tab
strip; the app moves it to the page control so typing works at once.

## Menu bar

One bar, 4 menus (limit is 8 menus and 16 items each):

- **File**: New conversation, Open conversation..., Save conversation,
  Save as..., Quit.
- **Chat**: System prompt..., Attach file..., Clear attachments, Retry last,
  Reasoning on / Reasoning off (the label shows the current state and is
  rebuilt when the state changes).
- **Model**: Choose model..., Refresh models.
- **Help**: Commands (prints the `/help` list in the terminal and shows
  the Chat page).

"System prompt..." shows the System page. "Choose model..." shows the Model
page. "Refresh models" fetches `/models` again, refills the list and shows
the Model page. "Retry last", "Clear attachments" and the reasoning toggle
run in place and show the Chat page.

The host draws the bar and adds 16 px to the window height. The app draw
area and the control coordinates do not move.

## Model page

- A `LIST` control with the ids from `GET {base}/models`, up to the 256 item
  limit. The current model is marked `* ` in its row. Embedding models are
  listed like the others; the user picks.
- One click on a row (or Enter on the focused row) picks that model: same
  path as `/model <id>` (save config, probe the context window, update the
  status strip), then the app shows the Chat page.
- A Refresh button fetches `/models` again and refills the list. The tab
  strip switches pages, so there is no Cancel button.
- With an empty list the list shows the placeholder `No models - press
  Refresh`.
- Terminal commands: `/model` and `/models` with no argument fetch or
  refill the list and show the Model page. `/model <id>` still sets a model
  by name without changing the page. `/model <N>` (a pure number, 1-based)
  sets the model shown in row N of the last fetched list; `/model 0`
  cancels. This is the terminal fallback when the server list is known.

## System page

- A `TEXT_AREA` control (up to the 8 KiB text area limit) with the current
  text, plus Save and Clear buttons.
- Save writes `apps/llm/files/system` (UTF-8, up to 8 KiB, plain text). An
  empty text area writes an empty file and turns the system prompt off.
  Clear empties the text area; Save still writes it.
- A missing file means no system prompt.
- The prompt is sent as the first message:
  `{"role":"system","content":"..."}` before the history. It is not part of
  the history and not saved in conversation files.
- When the saved prompt changes, the app drops the saved prompt token count
  (`ctx_prompt_tokens`) so the next estimate starts from the text again.
  The context estimate counts the system prompt as one message.
- Terminal commands: `/system` shows the System page; `/system clear`
  removes the prompt; `/system <text>` sets a one-line prompt.

## Attachments

- Chat > Attach file... uses the host file dialog in Open mode. Start folder
  is `apps/llm`; the user can move to any folder. The dialog returns the
  path and the app reads it. The action shows the Chat page.
- Limits: text files only, 32 KiB per file, up to 4 files and 64 KiB in
  total per message. A file is rejected with a short line when it is larger,
  not valid UTF-8, or contains a NUL byte. The message is shown in the
  terminal; other attachments stay.
- Pending attachments show in the terminal as
  `[attached: <path> (N bytes)]` and the status strip second line starts
  with `+2 files` while any are pending.
- On send, the app builds the user content as, for each file:

  ```
  [Attached file: <path>]
  <file text>
  [End of attached file]
  ```

  followed by the typed text. This combined text is what the server gets,
  what goes into the history, and what a saved conversation stores. It
  counts in the context estimate like any other message text.
- The pending list is cleared only after a successful reply. On stop or
  error the pending files stay. `/retry` re-sends the stored combined text.
- An empty typed line does not send; the user types a message to send the
  attachments with it.
- Commands: `/attach <path>`, `/attachments` (list pending),
  `/detach [N]` (drop one or all).

## Conversations

- **File format:** JSON, UTF-8:
  `{"version":1,"messages":[{"role":"user","content":"..."},{"role":"assistant","content":"..."}]}`.
  Written with the existing JSON escaper and read with the existing JSON
  reader. Only `user` and `assistant` roles are valid; a bad file is
  rejected with a short line and the current conversation stays.
- **Limits:** the file is read up to 8 MiB. A loaded conversation must fit
  the history limits (512 messages, 1 MiB of text); if not, the load is
  refused instead of trimming. Reasoning text is not stored.
- **Save conversation / Save as...:** the host Save dialog, start folder
  `apps/llm/files/chats` (the app creates it with `file_mkdir` before the dialog;
  if that fails the dialog falls back to the app folder). Save conversation
  uses the current path and asks the same way when there is none. Saving
  with an empty history prints `[nothing to save]`.
- **Open conversation...:** the host Open dialog, same start folder. On
  success the app replaces the history, clears the terminal, prints the
  transcript again (`User: ...` and `Assistant: ...` lines) and resets the
  prompt token count. The system prompt, model and config do not change.
- **New conversation:** same as `/reset`: clears history, screen and the
  current file path. **Open conversation...** and **New conversation** ask
  for a confirm (Yes/No) first when the history is not empty; on Open the
  confirm comes before the file dialog.
- The window title shows the conversation file name after a save or load
  (`LLM Chat - chat1.json`); it returns to `LLM Chat` on New conversation.
- Commands: `/save [path]`, `/load <path>`.

## Config and files

- `apps/llm/files/config` is unchanged: `url`, `model`, `key`, `reasoning`.
- New: `apps/llm/files/system` (system prompt), `apps/llm/files/chats/` (default
  conversation folder).
- Still `perm=files,network` and the normal first-launch prompt. Plain-text
  key storage is unchanged.

## Changed help text

`/help` and Help > Commands add the new commands: `/system`, `/attach`,
`/attachments`, `/detach`, `/save`, `/load`; `/models` and `/model` (no
argument) show the Model page.

## Verification plan

- `rustfmt --edition 2024 --check` on the changed app files; `sver app build
  apps/llm`.
- Under Xvfb with `tmp/mock_llm.py`: tab strip clicks and arrow keys; menu
  bar clicks for each menu item; model page pick and Refresh; system page
  save and clear, and unsaved edits kept across page changes; attach a text
  file, reject a big or binary file, send with the file and check the
  request body; save, New, load and check the transcript and the next
  request body; `/model N`, `/save <path>`, `/load <path>`; terminal output
  and line recall kept across page changes; the status strip `+N files`.
- No workspace test change expected from this app work. The pages and tab
  control have their own tests as listed in `WINDOW-PAGES-DESIGN.md`.

## Points that need your yes

1. Window pages and the tab control from `WINDOW-PAGES-DESIGN.md` (kind 13
   and syscalls 67 to 70), done first.
2. LLM Chat pages: shared tab strip, Chat (terminal), System (prompt
   editor), Model (picker). Controls are created once and keep state.
3. Menu bar with File, Chat, Model and Help as listed above.
4. System prompt in `apps/llm/files/system`, up to 8 KiB, sent as the first
   message and not saved in conversations.
5. Attachments: text files only, 32 KiB each, 4 files / 64 KiB pending; file
   text is copied into the user message, the history and saved conversations.
6. Conversations: JSON files through the host Open/Save dialogs, default
   folder `apps/llm/files/chats`, load refused (not trimmed) when too large.
7. `/model` and `/models` with no argument show the Model page; `/model N`
   (1-based) picks a row number and `/model 0` cancels; `/model <id>` sets a
   name.
8. The conversation read cap is 8 MiB (it was 2 MiB).
9. New conversation and Open ask for a confirm when the history is not
   empty. Pending attachments clear only after a successful reply.
   File > Quit works while a reply is running.
