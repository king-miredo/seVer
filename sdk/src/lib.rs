//! Rust SDK for seVer apps.
//!
//! Call `sver_sdk::entry!();` in the app crate and define:
//!
//! ```ignore
//! #[unsafe(no_mangle)]
//! pub extern "C" fn sver_main() -> ! { ... }
//! ```
//!
//! The SDK provides startup, panic handling, a window wrapper, decoded window
//! events and a draw list helper. The raw `sver_abi` crate is re-exported as
//! [`abi`] for file syscalls, input keys and drawing constants.

#![no_std]

extern crate alloc;

pub use sver_abi as abi;
pub mod paint;

/// Pull the SDK startup into the link. The linker script sets `ENTRY(_start)`.
#[macro_export]
macro_rules! entry {
    () => {
        const _: extern "C" fn() -> ! = $crate::_start;
    };
}

#[cfg(target_arch = "riscv32")]
mod imp {
    use core::arch::naked_asm;
    use core::cell::UnsafeCell;

    use sver_abi::draw::{LIST_MAGIC, LIST_VERSION, op};
    use sver_abi::syscall::{
        self, DIALOG_ALERT, DIALOG_CONFIRM, WINDOW_EVENT_CHANGE, WINDOW_EVENT_CLOSE,
        WINDOW_EVENT_DIALOG, WINDOW_EVENT_FILE_DIALOG, WINDOW_EVENT_INPUT, WINDOW_EVENT_KEY,
        WINDOW_EVENT_MENU, WINDOW_EVENT_MOUSE, WINDOW_EVENT_PAGE, WINDOW_EVENT_PRESS,
        WINDOW_EVENT_RESIZE, WINDOW_EVENT_SCROLL, WINDOW_EVENT_SELECT, WINDOW_EVENT_WHEEL,
        is_error,
    };

    /// Single-threaded mutable static cell. Apps have one thread, so one cell
    /// is safe to mutate from the main loop.
    pub struct StaticCell<T>(UnsafeCell<T>);

    // SAFETY: each app has one thread and one event loop.
    unsafe impl<T> Sync for StaticCell<T> {}

    impl<T> StaticCell<T> {
        pub const fn new(value: T) -> Self {
            Self(UnsafeCell::new(value))
        }

        pub fn get(&self) -> *mut T {
            self.0.get()
        }
    }

    /// Size of the app stack in bytes: 256 KiB. Pages stay lazy until use.
    pub const STACK_SIZE: usize = 256 * 1024;

    /// Draw list buffer: 8 KiB of words. The first 4 KiB hold the header and ops,
    /// the rest holds text data referenced by byte offset.
    pub const LIST_WORDS: usize = 2048;
    const DATA_BASE: usize = 1024 * 4;

    #[unsafe(link_section = ".bss.stack")]
    static STACK: [u8; STACK_SIZE] = [0; STACK_SIZE];

    /// Set `sp` to the top of the stack, clear `.bss`, call `sver_main`, then
    /// exit with code 0 if it returns. A panic prints a message and exits 1.
    #[unsafe(naked)]
    #[unsafe(no_mangle)]
    #[unsafe(link_section = ".text.entry")]
    pub extern "C" fn _start() -> ! {
        naked_asm!(
            "la sp, {stack}",
            "li t0, {stack_size}",
            "add sp, sp, t0",
            "la t0, __bss_start",
            "la t1, __bss_end",
            // Clear 32 bytes per loop. The linker aligns __bss_start to 16 and
            // __bss_end to 4, so only whole words are left for the tail.
            "2:",
            "addi t2, t0, 32",
            "bgtu t2, t1, 5f",
            "sw zero, 0(t0)",
            "sw zero, 4(t0)",
            "sw zero, 8(t0)",
            "sw zero, 12(t0)",
            "sw zero, 16(t0)",
            "sw zero, 20(t0)",
            "sw zero, 24(t0)",
            "sw zero, 28(t0)",
            "mv t0, t2",
            "j 2b",
            "5:",
            "bgeu t0, t1, 3f",
            "sw zero, 0(t0)",
            "addi t0, t0, 4",
            "j 5b",
            "3:",
            "call {main}",
            "li a7, 1",
            "li a0, 0",
            "ecall",
            "4:",
            "j 4b",
            stack = sym STACK,
            stack_size = const STACK_SIZE,
            main = sym sver_main,
        );
    }

    unsafe extern "C" {
        fn sver_main() -> !;
    }

    struct ConsoleWriter;

    impl core::fmt::Write for ConsoleWriter {
        fn write_str(&mut self, text: &str) -> core::fmt::Result {
            let _ = syscall::console_write(text.as_bytes());
            Ok(())
        }
    }

    #[panic_handler]
    fn panic(info: &core::panic::PanicInfo) -> ! {
        use core::fmt::Write;
        let mut out = ConsoleWriter;
        let _ = out.write_str("app panic: ");
        let _ = out.write_fmt(format_args!("{info}\n"));
        syscall::exit(1)
    }

    /// A draw list buffer for one window surface.
    pub struct DrawList {
        base: *mut u8,
        words: usize,
        total_bytes: usize,
        data_base: usize,
        data: usize,
    }

    impl DrawList {
        pub fn new(buffer: &'static mut [u32; LIST_WORDS]) -> Self {
            Self {
                base: buffer.as_mut_ptr().cast::<u8>(),
                words: 0,
                total_bytes: LIST_WORDS * 4,
                data_base: DATA_BASE,
                data: 0,
            }
        }

        /// Use a larger static word buffer. The first 4 KiB hold the header,
        /// clips and ops; the rest holds text and image data. The whole list
        /// must stay within the 32 KiB kernel staging limit.
        pub fn with_buffer(buffer: &'static mut [u32]) -> Self {
            let total_bytes = buffer.len() * 4;
            Self {
                base: buffer.as_mut_ptr().cast::<u8>(),
                words: 0,
                total_bytes,
                data_base: DATA_BASE.min(total_bytes / 2),
                data: 0,
            }
        }

        fn push_word(&mut self, word: u32) {
            unsafe {
                core::ptr::write_volatile((self.base as *mut u32).add(self.words), word);
            }
            self.words += 1;
        }

        fn push_op(&mut self, opcode: u32, fields: &[u32]) {
            self.push_word(opcode);
            self.push_word(fields.len() as u32 + 2);
            for &field in fields {
                self.push_word(field);
            }
        }

        /// Start a new list for the target window surface.
        pub fn begin(&mut self, target: u32) {
            self.words = 0;
            self.data = 0;
            self.push_word(LIST_MAGIC);
            self.push_word(LIST_VERSION);
            self.push_word(target);
            self.push_word(0);
        }

        /// Add one clip rectangle to the current list. Call it right after
        /// `begin` and before any draw op. Up to 64 clips. Every op in the list
        /// draws only inside the clip rectangles.
        pub fn clip(&mut self, x: i32, y: i32, w: u32, h: u32) {
            let count = unsafe { core::ptr::read_volatile((self.base as *const u32).add(3)) };
            if count >= 64 || self.words != 4 + 4 * count as usize {
                return;
            }
            self.push_word(x as u32);
            self.push_word(y as u32);
            self.push_word(w);
            self.push_word(h);
            unsafe {
                core::ptr::write_volatile((self.base as *mut u32).add(3), count + 1);
            }
        }

        pub fn fill(&mut self, x: i32, y: i32, w: u32, h: u32, color: u32) {
            self.push_op(op::FILL, &[x as u32, y as u32, w, h, color]);
        }

        /// Draw a 1-pixel line with both endpoints included.
        pub fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, color: u32) {
            self.push_op(
                op::LINE,
                &[x0 as u32, y0 as u32, x1 as u32, y1 as u32, color],
            );
        }

        /// Invert each pixel in the rectangle. Gray levels flip 0..15;
        /// colors XOR 0x00FFFFFF. Clips and surface bounds apply.
        pub fn invert(&mut self, x: i32, y: i32, w: u32, h: u32) {
            self.push_op(op::INVERT, &[x as u32, y as u32, w, h]);
        }

        fn push_data(&mut self, bytes: &[u8]) -> u32 {
            self.data = (self.data + 3) & !3;
            let offset = self.data_base + self.data;
            for (index, &byte) in bytes.iter().enumerate() {
                unsafe {
                    core::ptr::write_volatile(self.base.add(offset + index), byte);
                }
            }
            self.data += bytes.len();
            offset as u32
        }

        pub fn text(&mut self, x: i32, y: i32, color: u32, bytes: &[u8], scale: u32) {
            if bytes.is_empty() {
                return;
            }
            let offset = self.push_data(bytes);
            self.push_op(
                op::TEXT,
                &[x as u32, y as u32, color, offset, bytes.len() as u32, scale],
            );
        }

        /// Copy a bitmap rectangle to the target surface with `IMAGE_BLIT`.
        /// `format` is 0 for 4-bit gray (low nibble first) or 1 for RGB32;
        /// `scale` is 1 to 16.
        pub fn image_blit(
            &mut self,
            x: i32,
            y: i32,
            w: u32,
            h: u32,
            data: &[u8],
            format: u32,
            scale: u32,
        ) {
            let offset = self.push_data(data);
            self.push_op(
                op::IMAGE_BLIT,
                &[x as u32, y as u32, w, h, offset, format, scale],
            );
        }

        /// Finish the list and submit it to the kernel. Returns the draw status
        /// code on error.
        pub fn submit(&mut self) -> Result<(), u32> {
            self.push_op(op::END, &[]);
            // Data sits at data_base, so with no data the list ends right
            // after END and the padding is not sent.
            let length = if self.data == 0 {
                self.words * 4
            } else {
                self.data_base + ((self.data + 3) & !3)
            };
            if length > self.total_bytes {
                return Err(sver_abi::draw::status::BAD_BUFFER);
            }
            let list = unsafe { core::slice::from_raw_parts(self.base as *const u32, length / 4) };
            let status = syscall::draw_submit(list);
            if status == 0 { Ok(()) } else { Err(status) }
        }
    }

    /// Read the monotonic host millisecond count.
    pub fn clock_millis() -> Result<u64, u32> {
        syscall::clock_millis()
    }

    /// Read the whole milliseconds until the next frame draw window opens,
    /// or 0 when it opens within the next millisecond.
    pub fn frame_ms() -> Result<u32, u32> {
        syscall::frame_ms()
    }

    /// A window event decoded from the kernel record.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Event {
        Close,
        /// Raw keyboard event word. Use `abi::input` helpers to decode it.
        Key(u32),
        Mouse {
            x: i32,
            y: i32,
            buttons: u32,
        },
        /// A control was pressed. `data` is 1. A button or text area sends it
        /// on click and a button on Enter/Space; a text field or list sends it
        /// on Enter (a click on a text field only focuses it).
        Press {
            control: u32,
            data: u32,
        },
        /// A control value changed. `data` is the new text byte length for a
        /// text field or text area, or 1 (on) / 0 (off) for a check box or
        /// radio.
        Change {
            control: u32,
            data: u32,
        },
        /// A list item was selected. `data` is the item index.
        Select {
            control: u32,
            data: u32,
        },
        /// A scroll area was scrolled. `data` is the new scroll position in
        /// pixels.
        Scroll {
            control: u32,
            data: u32,
        },
        /// A dialog was answered. `button` is one of `DIALOG_BUTTON_OK`,
        /// `DIALOG_BUTTON_YES`, `DIALOG_BUTTON_NO` or `DIALOG_BUTTON_CANCEL`.
        /// `color` is the chosen value for a picker (`0` on cancel and for
        /// other dialogs): a gray level 0 to 15, or `0x00RRGGBB`.
        Dialog {
            button: u32,
            color: u32,
        },
        /// A menu bar item was chosen. `id` is the item ID from the menu bar
        /// definition.
        Menu {
            id: u32,
        },
        /// A file dialog finished. `chosen` is true when a path was chosen;
        /// read it with `file_dialog_path`.
        FileDialog {
            chosen: bool,
        },
        /// The user resized the window. `width` and `height` are the new
        /// client size in pixels. Control anchors and stack layout are
        /// already applied and the client surface is cleared; redraw it.
        Resize {
            width: u32,
            height: u32,
        },
        /// A terminal input line was submitted. `control` is the terminal
        /// control id; read the line with `terminal_read`.
        Input {
            control: u32,
        },
        /// The mouse wheel turned over the client area with no control under
        /// the pointer. `x` and `y` are client coordinates and `delta` is the
        /// signed number of whole notches, positive up.
        Wheel {
            x: i32,
            y: i32,
            delta: i32,
        },
        /// A tab control changed the active page. `page` is the new page id
        /// and `control` is the control id that caused it.
        Page {
            page: u32,
            control: u32,
        },
    }

    /// Full descriptor for `Window::control_set_desc`.
    ///
    /// A control with `parent` 0 uses its own `x`, `y`, `w` and `h`. A control
    /// with a non-zero `parent` is a child of that row or column; the stack
    /// layout ignores its `x` and `y`. `padding` and `spacing` apply to a row
    /// or column container. `anchors` uses the bits in `abi::ui::anchor`.
    /// `kind` is a `abi::ui::control_kind` value, optionally with
    /// `abi::ui::control_flag` bits. `page` is 0 for a shared control
    /// (visible on every page) or an existing page id; a child of a
    /// container takes the container's page.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ControlDesc {
        pub kind: u32,
        pub id: u32,
        pub x: u16,
        pub y: u16,
        pub w: u16,
        pub h: u16,
        pub parent: u32,
        pub padding: u16,
        pub spacing: u16,
        pub anchors: u32,
        pub page: u32,
    }

    impl ControlDesc {
        /// A fixed control with no parent, padding, spacing or anchors.
        pub const fn fixed(kind: u32, id: u32, x: u16, y: u16, w: u16, h: u16) -> Self {
            Self {
                kind,
                id,
                x,
                y,
                w,
                h,
                parent: 0,
                padding: 0,
                spacing: 0,
                anchors: 0,
                page: 0,
            }
        }

        /// A child of row or column `parent`. The stack places it; x and y
        /// are ignored.
        pub const fn child(kind: u32, id: u32, w: u16, h: u16, parent: u32) -> Self {
            Self {
                kind,
                id,
                x: 0,
                y: 0,
                w,
                h,
                parent,
                padding: 0,
                spacing: 0,
                anchors: 0,
                page: 0,
            }
        }

        /// A fixed control with anchors from `abi::ui::anchor`.
        pub const fn anchored(
            kind: u32,
            id: u32,
            x: u16,
            y: u16,
            w: u16,
            h: u16,
            anchors: u32,
        ) -> Self {
            Self {
                kind,
                id,
                x,
                y,
                w,
                h,
                parent: 0,
                padding: 0,
                spacing: 0,
                anchors,
                page: 0,
            }
        }

        /// A row or column container with its own rectangle, edge padding
        /// and spacing between children.
        pub const fn container(
            kind: u32,
            id: u32,
            x: u16,
            y: u16,
            w: u16,
            h: u16,
            padding: u16,
            spacing: u16,
        ) -> Self {
            Self {
                kind,
                id,
                x,
                y,
                w,
                h,
                parent: 0,
                padding,
                spacing,
                anchors: 0,
                page: 0,
            }
        }

        /// Put the control on page `page` (0 = shared, visible on all pages).
        pub const fn on_page(mut self, page: u32) -> Self {
            self.page = page;
            self
        }
    }

    /// A handle to one app window.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Window {
        handle: u32,
    }

    impl Window {
        pub fn create(width: u16, height: u16, title: &[u8]) -> Result<Self, u32> {
            let handle = syscall::window_create(width, height, title);
            if is_error(handle) {
                Err(handle)
            } else {
                Ok(Self { handle })
            }
        }

        /// Create a resizable window. The user can resize it down to
        /// `min_w` by `min_h` client pixels.
        pub fn create_resizable(
            width: u16,
            height: u16,
            min_w: u16,
            min_h: u16,
            title: &[u8],
        ) -> Result<Self, u32> {
            let handle = syscall::window_create_resizable(width, height, min_w, min_h, title);
            if is_error(handle) {
                Err(handle)
            } else {
                Ok(Self { handle })
            }
        }

        /// Read the client size of the window as `(width, height)`.
        pub fn size(&self) -> Result<(u16, u16), u32> {
            let packed = syscall::window_get_size(self.handle);
            if is_error(packed) {
                Err(packed)
            } else {
                Ok((packed as u16, (packed >> 16) as u16))
            }
        }

        pub fn handle(self) -> u32 {
            self.handle
        }

        pub fn set_title(&self, title: &[u8]) -> Result<(), u32> {
            let result = syscall::window_set_title(self.handle, title);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        pub fn present(&self) -> Result<(), u32> {
            let result = syscall::window_present(self.handle);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Set the window menu bar from a packed definition block. An empty
        /// slice clears the menu bar. The host adds a 16px bar under the title
        /// bar; the app draw surface and control coordinates do not move.
        pub fn set_menubar(&self, definition: &[u8]) -> Result<(), u32> {
            let result = syscall::menubar_set(self.handle, definition);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Create or update a fixed control. `kind` is a
        /// `abi::ui::control_kind` value, optionally with
        /// `abi::ui::control_flag` bits; `id` is 1 to 65535. The rectangle is
        /// in client coordinates.
        #[allow(clippy::too_many_arguments)]
        pub fn control_set(
            &self,
            kind: u32,
            id: u32,
            x: u16,
            y: u16,
            w: u16,
            h: u16,
            label: &[u8],
        ) -> Result<(), u32> {
            let result = syscall::control_set(self.handle, kind, id, x, y, w, h, label);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Create or update a control from a full descriptor. Use this for a
        /// row or column container, or for a child of one.
        pub fn control_set_desc(&self, desc: ControlDesc, label: &[u8]) -> Result<(), u32> {
            let words = [
                desc.kind,
                desc.id,
                ((desc.y as u32) << 16) | desc.x as u32,
                ((desc.h as u32) << 16) | desc.w as u32,
                desc.parent,
                desc.padding as u32,
                desc.spacing as u32,
                desc.anchors,
                desc.page,
            ];
            let result = syscall::control_set_desc(self.handle, words, label);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Remove the control with `id`.
        pub fn control_remove(&self, id: u32) -> Result<(), u32> {
            let result = syscall::control_remove(self.handle, id);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Create page `page` (1 to `abi::ui::PAGE_MAX`) with a title (1 to 31
        /// bytes). The first page created becomes the active page. Pages are
        /// in creation order for the tab strip.
        pub fn page_create(&self, page: u32, title: &[u8]) -> Result<(), u32> {
            let result = syscall::page_create(self.handle, page, title);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Remove page `page` and every control on it.
        pub fn page_remove(&self, page: u32) -> Result<(), u32> {
            let result = syscall::page_remove(self.handle, page);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Set the active page to `page` (0 or an existing page id). No event
        /// is sent.
        pub fn page_set(&self, page: u32) -> Result<(), u32> {
            let result = syscall::page_set(self.handle, page);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Set the title (tab label) of page `page`.
        pub fn page_set_title(&self, page: u32, title: &[u8]) -> Result<(), u32> {
            let result = syscall::page_set_title(self.handle, page, title);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Read the text of control `id` into `buf`. Returns the byte count.
        /// A text area can hold up to `abi::ui::TEXT_AREA_TEXT_MAX` bytes.
        pub fn control_get_text(&self, id: u32, buf: &mut [u8]) -> Result<usize, u32> {
            let result = syscall::control_get_text(self.handle, id, buf);
            if is_error(result) {
                Err(result)
            } else {
                Ok(result as usize)
            }
        }

        /// Set the text of control `id`, replacing the old text. For a list
        /// control this fails with `ERR_BAD_COMMAND`; use `control_list_clear`
        /// and `control_list_add`. For a text area, setting the text moves
        /// the caret to the start.
        pub fn control_set_text(&self, id: u32, text: &[u8]) -> Result<(), u32> {
            self.control_set_text_mode(id, text, sver_abi::ui::text_mode::REPLACE)
        }

        /// Set the text of control `id` with mode flags from
        /// `abi::ui::text_mode` (`APPEND`, `KEEP_CARET`, `KEEP_SCROLL`).
        pub fn control_set_text_mode(&self, id: u32, text: &[u8], mode: u32) -> Result<(), u32> {
            let result = syscall::control_set_text_mode(self.handle, id, text, mode);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Remove all items from list control `id`.
        pub fn control_list_clear(&self, id: u32) -> Result<(), u32> {
            let result = syscall::control_list_clear(self.handle, id);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Append an item to list control `id`.
        pub fn control_list_add(&self, id: u32, text: &[u8]) -> Result<(), u32> {
            let result = syscall::control_list_add(self.handle, id, text);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Set the content height in pixels of scroll area `id`.
        pub fn control_scroll_set(&self, id: u32, content_h: u32) -> Result<(), u32> {
            let result = syscall::control_scroll_set(self.handle, id, content_h);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Read the scroll position in pixels of scroll area `id`.
        pub fn control_scroll_get(&self, id: u32) -> Result<u32, u32> {
            let result = syscall::control_scroll_get(self.handle, id);
            if is_error(result) {
                Err(result)
            } else {
                Ok(result)
            }
        }

        /// Set check box or radio `id` on or off. Turning a radio on turns off
        /// the other radios in its group. No event is sent.
        pub fn control_set_checked(&self, id: u32, on: bool) -> Result<(), u32> {
            let result = syscall::control_set_checked(self.handle, id, on);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Read the state of check box or radio `id`.
        pub fn control_get_checked(&self, id: u32) -> Result<bool, u32> {
            let result = syscall::control_get_checked(self.handle, id);
            if is_error(result) {
                Err(result)
            } else {
                Ok(result != 0)
            }
        }

        /// Set the radio group of radio `id`. Radios in one window with the
        /// same group number form one group; the default group is 0.
        pub fn control_set_group(&self, id: u32, group: u32) -> Result<(), u32> {
            let result = syscall::control_set_group(self.handle, id, group);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Set the range of slider `id`. The step is 1 and the current value
        /// clamps into the new range.
        pub fn control_set_slider(&self, id: u32, min: u32, max: u32) -> Result<(), u32> {
            let result = syscall::control_set_slider(self.handle, id, min, max);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Read the value of slider `id`.
        pub fn control_get_slider(&self, id: u32) -> Result<u32, u32> {
            let result = syscall::control_get_slider(self.handle, id);
            if is_error(result) {
                Err(result)
            } else {
                Ok(result)
            }
        }

        /// Set the value of slider `id`. The value clamps into the range and
        /// no event is sent.
        pub fn control_set_slider_value(&self, id: u32, value: u32) -> Result<(), u32> {
            let result = syscall::control_set_slider_value(self.handle, id, value);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Set the keyboard focus control of the window to `id`. Labels,
        /// containers, unknown ids and controls with `NO_FOCUS` are rejected.
        pub fn control_focus(&self, id: u32) -> Result<(), u32> {
            let result = syscall::control_focus(self.handle, id);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Write output to terminal control `id` before its input line. `mode`
        /// uses `abi::ui::terminal_mode`. The text is valid UTF-8 with no NUL
        /// and no control characters other than newline and tab.
        pub fn terminal_write(&self, id: u32, text: &[u8], mode: u32) -> Result<(), u32> {
            let result = syscall::terminal_write(self.handle, id, text, mode);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Read the pending line of terminal control `id` into `buf`. Returns
        /// the byte count. The line has no trailing newline.
        pub fn terminal_read(&self, id: u32, buf: &mut [u8]) -> Result<usize, u32> {
            let result = syscall::terminal_read(self.handle, id, buf);
            if is_error(result) {
                Err(result)
            } else {
                Ok(result as usize)
            }
        }

        /// Open a host file dialog. `kind` is `abi::syscall::FILE_DIALOG_OPEN`
        /// or `abi::syscall::FILE_DIALOG_SAVE`. `start` is the start folder;
        /// empty uses the app folder `apps/<id>`. A missing or bad start
        /// folder falls back to the app folder, then the root. The result
        /// arrives as an `Event::FileDialog` event.
        pub fn file_dialog(&self, kind: u32, title: &[u8], start: &[u8]) -> Result<(), u32> {
            let result = syscall::file_dialog(self.handle, kind, title, start);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Read the path chosen in the last finished file dialog into `buf`.
        /// Returns the byte count.
        pub fn file_dialog_path(&self, buf: &mut [u8]) -> Result<usize, u32> {
            let result = syscall::file_dialog_path(self.handle, buf);
            if is_error(result) {
                Err(result)
            } else {
                Ok(result as usize)
            }
        }

        /// Show a modal alert dialog with one OK button.
        pub fn alert(&self, title: &[u8], message: &[u8]) -> Result<(), u32> {
            let result = syscall::dialog_request(self.handle, DIALOG_ALERT, 0, title, message);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Show the gray color picker. `initial_color` is a draw-list color
        /// word. The answer arrives as `Event::Dialog` with a level 0 to 15.
        pub fn gray_picker(
            &self,
            title: &[u8],
            message: &[u8],
            initial_color: u32,
        ) -> Result<(), u32> {
            let result = syscall::dialog_request_color(
                self.handle,
                sver_abi::syscall::DIALOG_GRAY_PICKER,
                0,
                title,
                message,
                initial_color,
            );
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Show the RGB color picker. `initial_color` is a draw-list color
        /// word. The answer arrives as `Event::Dialog` with `0x00RRGGBB`.
        pub fn rgb_picker(
            &self,
            title: &[u8],
            message: &[u8],
            initial_color: u32,
        ) -> Result<(), u32> {
            let result = syscall::dialog_request_color(
                self.handle,
                sver_abi::syscall::DIALOG_RGB_PICKER,
                0,
                title,
                message,
                initial_color,
            );
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Apply a 16-word theme descriptor and a theme folder id live and
        /// cancel any preview. An empty id means no theme art.
        pub fn theme_set(
            &self,
            theme: &[u32; sver_abi::settings::THEME_WORDS],
            id: &[u8],
        ) -> Result<(), u32> {
            let result = syscall::theme_set(theme, id);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Show a 16-word theme descriptor and a theme folder id as a
        /// preview. The kernel restores the saved theme and id after 10
        /// seconds or when the app exits. An empty id means no theme art.
        pub fn theme_preview(
            &self,
            theme: &[u32; sver_abi::settings::THEME_WORDS],
            id: &[u8],
        ) -> Result<(), u32> {
            let result = syscall::theme_preview(theme, id);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Show a modal confirm dialog. `buttons` is a mask of
        /// `abi::syscall::DIALOG_BUTTON_YES`, `DIALOG_BUTTON_NO` and
        /// `DIALOG_BUTTON_CANCEL`; at least one bit must be set.
        pub fn confirm(&self, title: &[u8], message: &[u8], buttons: u32) -> Result<(), u32> {
            let result =
                syscall::dialog_request(self.handle, DIALOG_CONFIRM, buttons, title, message);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Sleep until the window has at least one event. After this returns
        /// `Ok(())`, `next_event` reads an event without returning `Ok(None)`.
        pub fn wait_event(&self) -> Result<(), u32> {
            let result = syscall::window_wait_event(self.handle);
            if result == 0 { Ok(()) } else { Err(result) }
        }

        /// Sleep until the window has at least one event, or until `timeout_ms`
        /// milliseconds pass. Returns `Ok(true)` when an event is ready and
        /// `Ok(false)` on timeout. A timeout of 0 waits with no time limit.
        pub fn wait_event_timeout(&self, timeout_ms: u32) -> Result<bool, u32> {
            let result = syscall::window_wait_event_timeout(self.handle, timeout_ms);
            if is_error(result) {
                Err(result)
            } else {
                Ok(result == 0)
            }
        }

        /// Pop the next event. Returns `Ok(None)` when no event is ready.
        pub fn next_event(&self) -> Result<Option<Event>, u32> {
            let mut record = [0u32; 4];
            let result = syscall::window_get_event(self.handle, &mut record);
            if is_error(result) {
                return Err(result);
            }
            if result == 0 {
                return Ok(None);
            }
            let event = match record[0] {
                WINDOW_EVENT_CLOSE => Event::Close,
                WINDOW_EVENT_KEY => Event::Key(record[1]),
                WINDOW_EVENT_MOUSE => Event::Mouse {
                    x: record[1] as i32,
                    y: record[2] as i32,
                    buttons: record[3],
                },
                WINDOW_EVENT_PRESS => Event::Press {
                    control: record[1],
                    data: record[2],
                },
                WINDOW_EVENT_CHANGE => Event::Change {
                    control: record[1],
                    data: record[2],
                },
                WINDOW_EVENT_SELECT => Event::Select {
                    control: record[1],
                    data: record[2],
                },
                WINDOW_EVENT_SCROLL => Event::Scroll {
                    control: record[1],
                    data: record[2],
                },
                WINDOW_EVENT_DIALOG => Event::Dialog {
                    button: record[1],
                    color: record[2],
                },
                WINDOW_EVENT_MENU => Event::Menu { id: record[1] },
                WINDOW_EVENT_FILE_DIALOG => Event::FileDialog {
                    chosen: record[1] == 1,
                },
                WINDOW_EVENT_RESIZE => Event::Resize {
                    width: record[1],
                    height: record[2],
                },
                WINDOW_EVENT_INPUT => Event::Input { control: record[1] },
                WINDOW_EVENT_WHEEL => Event::Wheel {
                    x: record[1] as i32,
                    y: record[2] as i32,
                    delta: record[3] as i32,
                },
                WINDOW_EVENT_PAGE => Event::Page {
                    page: record[1],
                    control: record[2],
                },
                _ => return Ok(None),
            };
            Ok(Some(event))
        }
    }
}

#[cfg(target_arch = "riscv32")]
pub mod heap;

#[cfg(target_arch = "riscv32")]
#[global_allocator]
static ALLOCATOR: heap::HeapAllocator = heap::HeapAllocator;

#[cfg(target_arch = "riscv32")]
pub use imp::*;
