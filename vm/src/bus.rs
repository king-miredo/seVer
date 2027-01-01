use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fmt;

use sver_abi::app::{PERMISSIONS_FILE, PERMISSIONS_MAX};
use sver_abi::display::{color_byte_offset, color_stride, gray_byte_offset, gray_stride};
use sver_abi::draw::{
    DRAW_GO, DRAW_LIST_ADDR, DRAW_LIST_LEN, DRAW_REGS_END, DRAW_STATUS, MAX_LIST_LEN, NO_SURFACE,
    SURFACE_CMD, SURFACE_CREATE, SURFACE_DESTROY, SURFACE_H, SURFACE_HANDLE, SURFACE_W,
    status as draw_status,
};
use sver_abi::file::{
    self, FILE_APP, FILE_ARG0, FILE_ARG1, FILE_ARG2, FILE_ARG3, FILE_AVAILABLE, FILE_GO, FILE_OP,
    FILE_REGS_END, FILE_RESULT,
};
use sver_abi::input::{INPUT_REGS_END, KEY_EVENT, MOUSE_BUTTONS, MOUSE_X, MOUSE_Y};
use sver_abi::net::{
    self as net, NET_APP, NET_ARG0, NET_ARG1, NET_ARG2, NET_ARG3, NET_GO, NET_OP, NET_REGS_END,
    NET_RESULT,
};
use sver_abi::syscall::{
    ERR_BAD_BUFFER, ERR_BAD_COMMAND, ERR_BAD_FD, ERR_BAD_PATH, ERR_IO, ERR_NOT_FOUND, ERR_TOO_SMALL,
};
use sver_abi::ui::{
    APP_ENTRY_ID_MAX, APP_ENTRY_ID_OFFSET, APP_ENTRY_PERM_OFFSET, APP_TABLE_MAX, NO_APP,
    UI_APP_TABLE, UI_DOORBELL, UI_EVENT_RING, UI_REGS_END, UI_REQUEST_RING, UI_WAKE_MILLIS_HI,
    UI_WAKE_MILLIS_LO, app_table_entry_offset,
};
use sver_abi::{
    CONSOLE_ADDR, DISPLAY_BASE, DISPLAY_HEIGHT, DISPLAY_MAX_SCALE, DISPLAY_MAX_SIDE, DISPLAY_MODE,
    DISPLAY_MODE_COLOR, DISPLAY_MODE_GRAY, DISPLAY_PRESENT, DISPLAY_RAMP, DISPLAY_RAMP_ENTRIES,
    DISPLAY_REGS_END, DISPLAY_SCALE, DISPLAY_SIZE_SET, DISPLAY_WIDTH, FRAMEBUFFER_BASE, HALT_ADDR,
    HOST_BOOT_HEIGHT, HOST_BOOT_MODE, HOST_BOOT_SCALE, HOST_BOOT_WIDTH, HOST_DISPLAY_HEIGHT,
    HOST_DISPLAY_WIDTH, HOST_REGS_END, MAX_RAM_SIZE, RAM_BASE, RAM_SIZE_ADDR, TIMER_BASE,
    TIMER_MTIME_HI, TIMER_MTIME_LO, TIMER_MTIMECMP_HI, TIMER_MTIMECMP_LO, WALL_CLOCK_MILLIS_HI,
    WALL_CLOCK_MILLIS_LO, WALL_CLOCK_OFFSET_MIN, WALL_CLOCK_REGS_END, WALL_CLOCK_SECONDS_HI,
    WALL_CLOCK_SECONDS_LO,
};

use crate::engine::DrawEngine;
use crate::files::{DirEntry, FileDecision, FileError, FileGuard, FileKind, FileStat, HostFiles};
use crate::hostnet::{HostNet, NetDecision, NetError, NetGuard};

/// Default framebuffer width in pixels.
pub const DEFAULT_DISPLAY_WIDTH: usize = 640;
/// Default framebuffer height in pixels.
pub const DEFAULT_DISPLAY_HEIGHT: usize = 360;

/// End of the color ramp register block.
const DISPLAY_RAMP_END: u32 = DISPLAY_RAMP + (DISPLAY_RAMP_ENTRIES as u32) * 4;
/// End of the timer register block.
const TIMER_REGS_END: u32 = TIMER_BASE + 16;

/// Size of one RAM page in bytes. RAM is allocated page by page on first write.
const RAM_PAGE_SIZE: usize = 4096;
/// Keyboard event queue capacity. New events are dropped when the queue is full.
const KEY_QUEUE_CAP: usize = 256;

/// Where console bytes go. The runner prints them to stdout.
pub trait Console {
    fn put_byte(&mut self, byte: u8);
}

impl Console for Vec<u8> {
    fn put_byte(&mut self, byte: u8) {
        self.push(byte);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusError {
    /// No device or RAM is mapped at this address.
    OutOfRange { addr: u32 },
    /// A device is mapped at this address, but not with this access width.
    BadAccess { addr: u32 },
}

impl fmt::Display for BusError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BusError::OutOfRange { addr } => write!(f, "address 0x{addr:08x} is not mapped"),
            BusError::BadAccess { addr } => write!(f, "invalid access to 0x{addr:08x}"),
        }
    }
}

impl std::error::Error for BusError {}

/// Sparse RAM: pages are allocated on first write. Unallocated pages read as 0.
/// The page table has one pointer-sized slot per 4 KiB page, so a 2 GiB RAM
/// machine reserves only a few MiB of host metadata.
struct Ram {
    size: usize,
    pages: Vec<Option<Box<[u8; RAM_PAGE_SIZE]>>>,
}

impl Ram {
    fn new(size: usize) -> Self {
        assert!(
            size <= MAX_RAM_SIZE,
            "RAM size must be at most {MAX_RAM_SIZE} bytes"
        );
        let page_count = size.div_ceil(RAM_PAGE_SIZE);
        Self {
            size,
            pages: vec![None; page_count],
        }
    }

    fn len(&self) -> usize {
        self.size
    }

    #[inline]
    fn read8(&self, offset: usize) -> u8 {
        let page = offset / RAM_PAGE_SIZE;
        match &self.pages[page] {
            Some(data) => data[offset % RAM_PAGE_SIZE],
            None => 0,
        }
    }

    #[inline]
    fn write8(&mut self, offset: usize, value: u8) {
        let page = offset / RAM_PAGE_SIZE;
        let data = self.pages[page].get_or_insert_with(|| Box::new([0; RAM_PAGE_SIZE]));
        data[offset % RAM_PAGE_SIZE] = value;
    }

    #[inline]
    fn read(&self, offset: usize, len: usize) -> u32 {
        let page = offset / RAM_PAGE_SIZE;
        let in_page = offset % RAM_PAGE_SIZE;
        if in_page + len <= RAM_PAGE_SIZE {
            let Some(data) = &self.pages[page] else {
                return 0;
            };
            let bytes = &data[in_page..];
            return match len {
                1 => u32::from(bytes[0]),
                2 => u32::from(u16::from_le_bytes([bytes[0], bytes[1]])),
                4 => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
                _ => {
                    let mut value = 0u32;
                    for (i, byte) in bytes[..len].iter().enumerate() {
                        value |= u32::from(*byte) << (8 * i);
                    }
                    value
                }
            };
        }
        let mut value = 0u32;
        for i in 0..len {
            value |= u32::from(self.read8(offset + i)) << (8 * i);
        }
        value
    }

    #[inline]
    fn write(&mut self, offset: usize, bytes: &[u8]) {
        let page = offset / RAM_PAGE_SIZE;
        let in_page = offset % RAM_PAGE_SIZE;
        if in_page + bytes.len() <= RAM_PAGE_SIZE {
            let data = self.pages[page].get_or_insert_with(|| Box::new([0; RAM_PAGE_SIZE]));
            data[in_page..in_page + bytes.len()].copy_from_slice(bytes);
            return;
        }
        for (i, byte) in bytes.iter().enumerate() {
            self.write8(offset + i, *byte);
        }
    }

    /// Copy a byte range out of RAM. Unallocated pages read as zero.
    fn read_bytes(&self, offset: usize, out: &mut [u8]) {
        let mut written = 0;
        while written < out.len() {
            let position = offset + written;
            let page = position / RAM_PAGE_SIZE;
            let in_page = position % RAM_PAGE_SIZE;
            let take = (out.len() - written).min(RAM_PAGE_SIZE - in_page);
            match &self.pages[page] {
                Some(data) => {
                    out[written..written + take].copy_from_slice(&data[in_page..in_page + take]);
                }
                None => out[written..written + take].fill(0),
            }
            written += take;
        }
    }
}

/// Screen mode. The machine boots in gray mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayMode {
    /// 16-level gray: 4 bits per pixel, 0 dark to 15 bright.
    Gray,
    /// 32-bit color: one `0x00RRGGBB` word per pixel.
    Color,
}

impl DisplayMode {
    fn from_register(value: u32) -> Option<Self> {
        match value {
            DISPLAY_MODE_GRAY => Some(Self::Gray),
            DISPLAY_MODE_COLOR => Some(Self::Color),
            _ => None,
        }
    }

    fn as_register(self) -> u32 {
        match self {
            Self::Gray => DISPLAY_MODE_GRAY,
            Self::Color => DISPLAY_MODE_COLOR,
        }
    }
}

/// The screen framebuffer, its color ramp and the draw engine surfaces.
#[derive(Debug, Clone)]
pub struct Display {
    width: u32,
    height: u32,
    mode: DisplayMode,
    scale: u32,
    presents: u64,
    content_revision: u64,
    ramp: [u32; DISPLAY_RAMP_ENTRIES],
    engine: DrawEngine,
}

impl Display {
    pub fn new(width: usize, height: usize) -> Self {
        let mut ramp = [0u32; DISPLAY_RAMP_ENTRIES];
        for (index, entry) in ramp.iter_mut().enumerate() {
            let gray = (index * 255 / (DISPLAY_RAMP_ENTRIES - 1)) as u32;
            *entry = gray | (gray << 8) | (gray << 16);
        }
        Self {
            width: width as u32,
            height: height as u32,
            mode: DisplayMode::Gray,
            scale: 1,
            presents: 0,
            content_revision: 0,
            ramp,
            engine: DrawEngine::new(width, height, DisplayMode::Gray),
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn mode(&self) -> DisplayMode {
        self.mode
    }

    /// Host pixel scale in use, 1 to 8.
    pub fn scale(&self) -> u32 {
        self.scale
    }

    /// Set the host pixel scale in use.
    pub fn set_scale(&mut self, scale: u32) {
        self.scale = scale.clamp(1, DISPLAY_MAX_SCALE);
    }

    /// Resize the screen and clear it. App surfaces and handles stay valid.
    pub fn resize(&mut self, width: usize, height: usize) {
        if width == self.width as usize && height == self.height as usize {
            return;
        }
        self.width = width as u32;
        self.height = height as u32;
        self.engine.resize_screen(width, height, self.mode);
        self.content_revision = self.content_revision.wrapping_add(1);
    }

    /// Switch screen mode. A change converts every surface and keeps its
    /// content.
    pub fn set_mode(&mut self, mode: DisplayMode) {
        if self.mode != mode {
            self.mode = mode;
            self.engine.reformat(mode, &self.ramp);
            self.content_revision = self.content_revision.wrapping_add(1);
        }
    }

    /// Bytes per row for the active mode.
    pub fn stride(&self) -> usize {
        let width = self.width as usize;
        match self.mode {
            DisplayMode::Gray => gray_stride(width),
            DisplayMode::Color => color_stride(width),
        }
    }

    /// The raw framebuffer bytes.
    pub fn frame(&self) -> &[u8] {
        self.engine.screen_pixels()
    }

    pub(crate) fn frame_mut(&mut self) -> &mut [u8] {
        self.engine.screen_pixels_mut()
    }

    pub(crate) fn create_surface(&mut self, width: u32, height: u32) -> u32 {
        self.engine
            .create_surface(width, height, self.mode)
            .unwrap_or(NO_SURFACE)
    }

    pub(crate) fn destroy_surface(&mut self, handle: u32) -> bool {
        self.engine.destroy_surface(handle)
    }

    pub(crate) fn resize_surface(&mut self, handle: u32, width: u32, height: u32) -> bool {
        if !self.engine.resize_surface(handle, width, height, self.mode) {
            return false;
        }
        self.content_revision = self.content_revision.wrapping_add(1);
        true
    }

    pub(crate) fn run_draw_list(&mut self, buffer: &[u8]) -> u32 {
        let target = if buffer.len() >= 12 {
            u32::from_le_bytes([buffer[8], buffer[9], buffer[10], buffer[11]])
        } else {
            0
        };
        let status = self.engine.run(buffer, self.mode, &self.ramp);
        if status == draw_status::OK && target != 0 {
            self.content_revision = self.content_revision.wrapping_add(1);
        }
        status
    }

    /// Number of present stores so far.
    pub fn presents(&self) -> u64 {
        self.presents
    }

    /// Revision of app surface content, screen mode and color ramp. The host
    /// UI service uses it to skip frames when nothing visible changed.
    pub fn content_revision(&self) -> u64 {
        self.content_revision
    }

    /// The 16-entry color ramp (`0x00RRGGBB` per entry).
    pub fn ramp(&self) -> &[u32; DISPLAY_RAMP_ENTRIES] {
        &self.ramp
    }

    /// Set one color ramp entry. The top 8 bits are ignored.
    pub fn set_ramp(&mut self, index: usize, rgb: u32) {
        let rgb = rgb & 0x00ff_ffff;
        if self.ramp[index] != rgb {
            self.ramp[index] = rgb;
            self.content_revision = self.content_revision.wrapping_add(1);
        }
    }

    /// Map a gray value (0–15) to its screen color through the ramp.
    pub fn color_for_gray(&self, level: u8) -> u32 {
        self.ramp[(level & 0x0f) as usize]
    }

    /// The gray value of pixel `(x, y)`. None in color mode or out of bounds.
    pub fn gray_pixel(&self, x: usize, y: usize) -> Option<u8> {
        if self.mode != DisplayMode::Gray || x >= self.width as usize || y >= self.height as usize {
            return None;
        }
        let offset = gray_byte_offset(self.stride(), x, y);
        let byte = self.frame()[offset];
        let value = if x % 2 == 0 { byte & 0x0f } else { byte >> 4 };
        Some(value)
    }

    /// The color of pixel `(x, y)` as `0x00RRGGBB`. None in gray mode or out
    /// of bounds.
    pub fn color_pixel(&self, x: usize, y: usize) -> Option<u32> {
        if self.mode != DisplayMode::Color || x >= self.width as usize || y >= self.height as usize
        {
            return None;
        }
        let offset = color_byte_offset(self.stride(), x, y);
        let frame = self.frame();
        let word = u32::from_le_bytes([
            frame[offset],
            frame[offset + 1],
            frame[offset + 2],
            frame[offset + 3],
        ]);
        Some(word & 0x00ff_ffff)
    }
}

/// A 64-bit step counter and compare value. The timer interrupt is pending
/// while `mtime >= mtimecmp`.
#[derive(Debug, Clone, Copy)]
struct Timer {
    mtime: u64,
    mtimecmp: u64,
}

impl Timer {
    fn new() -> Self {
        Self {
            mtime: 0,
            mtimecmp: u64::MAX,
        }
    }
}

/// Memory and memory-mapped devices. All accesses are little-endian.
///
/// Device rules:
/// - Console: 8-bit access at `CONSOLE_ADDR`.
/// - Halt and present: 32-bit access at their address.
/// - Display width, height and mode: 32-bit access at their address.
/// - Display ramp: 16 32-bit entries at their addresses.
/// - Timer registers: 32-bit access at their address. `mtime` is read-only.
/// - Framebuffer and RAM: 8, 16 or 32-bit access at any alignment.
/// - Any other access to a device register, or any access to an unmapped
///   address, is an error.
pub struct Bus {
    ram: Ram,
    console: Box<dyn Console>,
    halted: Option<u8>,
    display: Display,
    frame_pending: bool,
    ui_wake_pending: bool,
    timer: Timer,
    wall_clock: u64,
    utc_offset_minutes: i32,
    monotonic_millis: Cell<u64>,
    /// Optional host clock source in monotonic milliseconds. When set, a read
    /// of the millisecond clock registers refreshes the count first.
    clock_source: Option<fn() -> u64>,
    draw_list_addr: u32,
    draw_list_len: u32,
    draw_status: u32,
    surface_w: u32,
    surface_h: u32,
    surface_handle: u32,
    key_events: RefCell<VecDeque<u32>>,
    mouse_x: u32,
    mouse_y: u32,
    mouse_buttons: u32,
    /// Button transitions waiting for the host UI service.
    mouse_samples: VecDeque<(u32, u32, u32)>,
    /// Mouse wheel steps (positive is up) waiting for the host UI service.
    wheel_delta: i32,
    files: Option<Box<dyn HostFiles>>,
    file_guard: Option<Box<dyn FileGuard>>,
    file_app: u32,
    /// App id and requested bits of a path operation that waits for the
    /// user's permission answer.
    file_ask: Option<(Vec<u8>, u32)>,
    file_op: u32,
    file_args: [u32; 4],
    file_result: u32,
    net: Option<Box<dyn HostNet>>,
    net_guard: Option<Box<dyn NetGuard>>,
    net_app: u32,
    net_ask: Option<(Vec<u8>, u32)>,
    net_op: u32,
    net_args: [u32; 4],
    net_result: u32,
    ui_request_ring: u32,
    ui_event_ring: u32,
    ui_app_table: u32,
    ui_wake_millis: u64,
    host_display_width: u32,
    host_display_height: u32,
    host_fullscreen: bool,
    boot_width: u32,
    boot_height: u32,
    boot_scale: u32,
    boot_mode: u32,
}

impl Bus {
    pub fn new(ram_size: usize) -> Self {
        Self::with_console(ram_size, Box::new(Vec::new()))
    }

    pub fn with_console(ram_size: usize, console: Box<dyn Console>) -> Self {
        Self::with_display(
            ram_size,
            console,
            DEFAULT_DISPLAY_WIDTH,
            DEFAULT_DISPLAY_HEIGHT,
        )
    }

    pub fn with_display(
        ram_size: usize,
        console: Box<dyn Console>,
        width: usize,
        height: usize,
    ) -> Self {
        Self {
            ram: Ram::new(ram_size),
            console,
            halted: None,
            display: Display::new(width, height),
            frame_pending: false,
            ui_wake_pending: false,
            timer: Timer::new(),
            wall_clock: 0,
            utc_offset_minutes: 0,
            monotonic_millis: Cell::new(0),
            clock_source: None,
            draw_list_addr: 0,
            draw_list_len: 0,
            draw_status: draw_status::OK,
            surface_w: 0,
            surface_h: 0,
            surface_handle: NO_SURFACE,
            key_events: RefCell::new(VecDeque::new()),
            mouse_x: 0,
            mouse_y: 0,
            mouse_buttons: 0,
            mouse_samples: VecDeque::new(),
            wheel_delta: 0,
            files: None,
            file_guard: None,
            file_app: NO_APP,
            file_ask: None,
            file_op: 0,
            file_args: [0; 4],
            file_result: 0,
            net: None,
            net_guard: None,
            net_app: NO_APP,
            net_ask: None,
            net_op: 0,
            net_args: [0; 4],
            net_result: 0,
            ui_request_ring: 0,
            ui_event_ring: 0,
            ui_app_table: 0,
            ui_wake_millis: 0,
            host_display_width: 0,
            host_display_height: 0,
            host_fullscreen: false,
            boot_width: 0,
            boot_height: 0,
            boot_scale: 0,
            boot_mode: 0,
        }
    }

    /// The earliest guest wake deadline written by the kernel before `wfi`,
    /// in monotonic host milliseconds. 0 means no deadline.
    pub fn ui_wake_millis(&self) -> u64 {
        self.ui_wake_millis
    }

    /// Set the host screen size (the whole host display) in host physical
    /// pixels for the fit rule, the `info_text` host queries and the Settings
    /// size presets. 0 means unknown.
    pub fn set_host_display(&mut self, width: u32, height: u32) {
        self.host_display_width = width;
        self.host_display_height = height;
    }

    /// Set whether the host window is fullscreen. The host UI service answers
    /// the `host.fullscreen` info query from this value.
    pub fn set_host_fullscreen(&mut self, fullscreen: bool) {
        self.host_fullscreen = fullscreen;
    }

    /// True when the host window is fullscreen.
    pub fn host_fullscreen(&self) -> bool {
        self.host_fullscreen
    }

    /// Set the command-line screen overrides the kernel reads at boot. 0 means
    /// not given. `mode` uses `HOST_BOOT_MODE_*` values.
    pub fn set_boot_display(&mut self, width: u32, height: u32, scale: u32, mode: u32) {
        self.boot_width = width;
        self.boot_height = height;
        self.boot_scale = scale;
        self.boot_mode = mode;
    }

    /// Create a surface for the host UI service. Returns the handle or
    /// `NO_SURFACE`.
    pub fn ui_create_surface(&mut self, width: u32, height: u32) -> u32 {
        self.display.create_surface(width, height)
    }

    /// Destroy a surface for the host UI service.
    pub fn ui_destroy_surface(&mut self, handle: u32) -> bool {
        self.display.destroy_surface(handle)
    }

    /// Resize a surface for the host UI service and clear it. The handle stays
    /// the same.
    pub fn ui_resize_surface(&mut self, handle: u32, width: u32, height: u32) -> bool {
        self.display.resize_surface(handle, width, height)
    }

    /// Run a draw list from the host UI service directly on the draw engine.
    /// Returns a `draw::status` code.
    pub fn ui_submit_draw_list(&mut self, words: &[u32]) -> u32 {
        let mut bytes = Vec::with_capacity(words.len() * 4);
        for word in words {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        self.display.run_draw_list(&bytes)
    }

    /// Pop the next keyboard event for the host UI service. Returns 0 when
    /// the queue is empty.
    pub fn ui_take_key_event(&mut self) -> u32 {
        self.key_events.borrow_mut().pop_front().unwrap_or(0)
    }

    /// Mouse position and button bits for the host UI service.
    pub fn ui_mouse(&self) -> (u32, u32, u32) {
        (self.mouse_x, self.mouse_y, self.mouse_buttons)
    }

    /// Queue one mouse button sample for the host UI service. The position is
    /// clamped to the display and the button mask keeps the low three bits.
    /// The queue holds up to 64 samples; the oldest sample is dropped when it
    /// is full.
    pub fn push_mouse_sample(&mut self, x: u32, y: u32, buttons: u32) {
        if self.mouse_samples.len() >= 64 {
            self.mouse_samples.pop_front();
        }
        let x = x.min(self.display.width.saturating_sub(1));
        let y = y.min(self.display.height.saturating_sub(1));
        self.mouse_samples.push_back((x, y, buttons & 0x7));
    }

    /// Pop the next queued mouse sample for the host UI service.
    pub fn take_mouse_sample(&mut self) -> Option<(u32, u32, u32)> {
        self.mouse_samples.pop_front()
    }

    /// Queue a mouse wheel step for the host UI service. Positive steps
    /// scroll up. Steps add up until the host takes them.
    pub fn push_wheel(&mut self, delta: i32) {
        self.wheel_delta = self.wheel_delta.saturating_add(delta);
    }

    /// Take the queued mouse wheel steps for the host UI service.
    pub fn take_wheel_delta(&mut self) -> i32 {
        std::mem::take(&mut self.wheel_delta)
    }

    /// Attach the host file backend. The file bridge registers are always
    /// present; without a backend every file operation returns `ERR_IO`.
    pub fn set_host_files(&mut self, files: Box<dyn HostFiles>) {
        self.files = Some(files);
        self.file_result = 0;
    }

    /// Attach the permission guard that checks path-based host file
    /// operations for the app in `FILE_APP`. Without a guard every operation
    /// is allowed.
    pub fn set_file_guard(&mut self, guard: Box<dyn FileGuard>) {
        self.file_guard = Some(guard);
    }

    /// Attach the host network backend. Without a backend every network
    /// operation returns `ERR_IO`.
    pub fn set_host_net(&mut self, net: Box<dyn HostNet>) {
        self.net = Some(net);
        self.net_result = 0;
    }

    /// Attach the permission guard that checks new network connections for
    /// the app in `NET_APP`. Without a guard every operation is allowed.
    pub fn set_net_guard(&mut self, guard: Box<dyn NetGuard>) {
        self.net_guard = Some(guard);
    }

    /// True while a connection waits for a permission answer.
    pub fn net_ask(&self) -> Option<(Vec<u8>, u32)> {
        self.net_ask.clone()
    }

    /// Clear the pending permission wait after the user answered. The app
    /// retries `net_open`; the next check sees the stored answer.
    pub fn clear_net_ask(&mut self) {
        self.net_ask = None;
    }

    /// True when a host file backend is attached.
    pub fn has_host_files(&self) -> bool {
        self.files.is_some()
    }

    /// Stat a volume path for the host UI service (file dialogs).
    pub fn ui_stat(&mut self, path: &str) -> Result<FileStat, FileError> {
        match self.files.as_mut() {
            Some(files) => files.stat(path),
            None => Err(FileError::NotFound),
        }
    }

    /// List a volume folder for the host UI service (file dialogs).
    pub fn ui_list(&mut self, path: &str) -> Result<Vec<DirEntry>, FileError> {
        match self.files.as_mut() {
            Some(files) => files.list(path),
            None => Err(FileError::NotFound),
        }
    }

    /// Create a volume folder for the host UI service (file dialogs).
    pub fn ui_mkdir(&mut self, path: &str) -> Result<(), FileError> {
        match self.files.as_mut() {
            Some(files) => files.mkdir(path),
            None => Err(FileError::Io),
        }
    }

    /// Write a whole volume file for the host UI service, creating or
    /// truncating it first.
    pub fn ui_write(&mut self, path: &str, data: &[u8]) -> Result<(), FileError> {
        let files = self.files.as_mut().ok_or(FileError::Io)?;
        files.create(path)?;
        let handle = files.open(path, true)?;
        let mut offset = 0usize;
        while offset < data.len() {
            let end = (offset + 4096).min(data.len());
            match files.write(handle, &data[offset..end]) {
                Ok(count) if count > 0 => offset += count,
                Ok(_) => {
                    let _ = files.close(handle);
                    return Err(FileError::Io);
                }
                Err(error) => {
                    let _ = files.close(handle);
                    return Err(error);
                }
            }
        }
        files.close(handle)
    }

    /// True while a path operation waits for a permission answer.
    pub fn file_ask(&self) -> Option<(Vec<u8>, u32)> {
        self.file_ask.clone()
    }

    /// Run the pending path operation again after the user allowed it.
    pub fn retry_file_op(&mut self) {
        self.file_ask = None;
        self.run_file_op();
    }

    /// Refuse the pending path operation after the user denied it.
    pub fn deny_file_op(&mut self) {
        self.file_ask = None;
        self.file_result = sver_abi::syscall::ERR_DENIED;
    }

    /// Read a whole volume file for the host UI service, up to `max` bytes.
    pub fn ui_read(&mut self, path: &str, max: usize) -> Result<Vec<u8>, FileError> {
        let files = self.files.as_mut().ok_or(FileError::Io)?;
        let handle = files.open(path, false)?;
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let count = match files.read(handle, &mut buf) {
                Ok(count) => count,
                Err(error) => {
                    let _ = files.close(handle);
                    return Err(error);
                }
            };
            if count == 0 {
                break;
            }
            if out.len() + count > max {
                let _ = files.close(handle);
                return Err(FileError::TooSmall);
            }
            out.extend_from_slice(&buf[..count]);
        }
        let _ = files.close(handle);
        Ok(out)
    }

    pub fn ram_size(&self) -> usize {
        self.ram.len()
    }

    pub fn display(&self) -> &Display {
        &self.display
    }

    /// Exit code set by a store to `HALT_ADDR`, if the machine has halted.
    #[inline]
    pub fn halted(&self) -> Option<u8> {
        self.halted
    }

    /// True once after a store to `DISPLAY_PRESENT`.
    #[inline]
    pub fn take_frame(&mut self) -> bool {
        std::mem::take(&mut self.frame_pending)
    }

    /// True once after a store to `UI_DOORBELL`. The host must service the UI
    /// channel, but no frame is shown unless the UI service asks for one.
    #[inline]
    pub fn take_ui_wake(&mut self) -> bool {
        std::mem::take(&mut self.ui_wake_pending)
    }

    /// Advance the timer by one tick. The VM calls this after each instruction.
    #[inline]
    pub fn tick(&mut self) {
        self.timer.mtime = self.timer.mtime.wrapping_add(1);
    }

    /// True while the timer interrupt should be pending (`mtime >= mtimecmp`).
    #[inline]
    pub fn timer_pending(&self) -> bool {
        self.timer.mtime >= self.timer.mtimecmp
    }

    /// Make the timer interrupt pending now. The host calls this to wake a
    /// guest stopped in `wfi` so the kernel can handle host events. The
    /// kernel timer handler writes `mtimecmp` and clears it again.
    pub fn raise_timer_interrupt(&mut self) {
        if self.timer.mtimecmp > self.timer.mtime {
            self.timer.mtimecmp = self.timer.mtime;
        }
    }

    /// Set the host wall clock. `seconds` is Unix time; `offset_minutes` is the
    /// local UTC offset (for example -300 for UTC-5).
    pub fn set_wall_time(&mut self, seconds: u64, offset_minutes: i32) {
        self.wall_clock = seconds;
        self.utc_offset_minutes = offset_minutes.clamp(-1439, 1439);
    }

    /// Set the monotonic host millisecond count. The count does not follow
    /// the wall clock.
    pub fn set_monotonic_millis(&mut self, millis: u64) {
        self.monotonic_millis.set(millis);
    }

    /// Set the host clock source in monotonic milliseconds. When set, each
    /// read of the millisecond clock registers refreshes the count from the
    /// host clock. `None` keeps the stored value (used by tests and the
    /// debugger).
    pub fn set_clock_source(&mut self, source: Option<fn() -> u64>) {
        self.clock_source = source;
    }

    /// Add one keyboard event word to the input queue. Event 0 and events
    /// beyond the queue capacity are dropped.
    pub fn push_key_event(&mut self, event: u32) {
        let mut queue = self.key_events.borrow_mut();
        if event != 0 && queue.len() < KEY_QUEUE_CAP {
            queue.push_back(event);
        }
    }

    /// Set the mouse position and button bits. The position is clamped to the
    /// display and the button mask keeps the low three bits.
    pub fn set_mouse(&mut self, x: u32, y: u32, buttons: u32) {
        self.mouse_x = x.min(self.display.width.saturating_sub(1));
        self.mouse_y = y.min(self.display.height.saturating_sub(1));
        self.mouse_buttons = buttons & 0x7;
    }

    /// Copy `data` into RAM at `addr`.
    pub fn load(&mut self, addr: u32, data: &[u8]) -> Result<(), BusError> {
        let offset = self.ram_offset(addr, data.len())?;
        self.ram.write(offset, data);
        Ok(())
    }

    /// Read a 32-bit word from RAM only. Page table walks use this.
    #[inline]
    pub fn read_ram32(&self, addr: u32) -> Result<u32, BusError> {
        let offset = self.ram_offset(addr, 4)?;
        Ok(self.ram.read(offset, 4))
    }

    /// Write a 32-bit word to RAM only. Page table walks use this.
    #[inline]
    pub fn write_ram32(&mut self, addr: u32, value: u32) -> Result<(), BusError> {
        let offset = self.ram_offset(addr, 4)?;
        self.ram.write(offset, &value.to_le_bytes());
        Ok(())
    }

    /// RAM offset for an access, or `None` when the address is not RAM. The
    /// caller handles devices and errors on the cold path.
    #[inline]
    fn ram_fast(&self, addr: u32, len: usize) -> Option<usize> {
        if addr < RAM_BASE {
            return None;
        }
        let offset = (addr - RAM_BASE) as usize;
        (offset <= self.ram.len().saturating_sub(len)).then_some(offset)
    }

    #[inline]
    fn ram_offset(&self, addr: u32, len: usize) -> Result<usize, BusError> {
        match self.ram_fast(addr, len) {
            Some(offset) => Ok(offset),
            None => Err(BusError::OutOfRange { addr }),
        }
    }

    fn fb_offset(&self, addr: u32, len: usize) -> Option<usize> {
        if addr < FRAMEBUFFER_BASE {
            return None;
        }
        let offset = (addr - FRAMEBUFFER_BASE) as usize;
        match offset.checked_add(len) {
            Some(end) if end <= self.display.frame().len() => Some(offset),
            _ => None,
        }
    }

    fn in_display_regs(addr: u32) -> bool {
        (DISPLAY_BASE..DISPLAY_REGS_END).contains(&addr)
    }

    fn in_timer_regs(addr: u32) -> bool {
        (TIMER_BASE..TIMER_REGS_END).contains(&addr)
    }

    fn in_draw_regs(addr: u32) -> bool {
        (sver_abi::draw::DRAW_BASE..DRAW_REGS_END).contains(&addr)
    }

    fn in_input_regs(addr: u32) -> bool {
        (sver_abi::input::INPUT_BASE..INPUT_REGS_END).contains(&addr)
    }

    fn in_file_regs(addr: u32) -> bool {
        (file::FILE_BASE..FILE_REGS_END).contains(&addr)
    }

    fn in_net_regs(addr: u32) -> bool {
        (net::NET_BASE..NET_REGS_END).contains(&addr)
    }

    fn in_wall_clock_regs(addr: u32) -> bool {
        (sver_abi::WALL_CLOCK_BASE..WALL_CLOCK_REGS_END).contains(&addr)
    }

    fn in_ui_regs(addr: u32) -> bool {
        (UI_REQUEST_RING..UI_REGS_END).contains(&addr)
    }

    fn in_host_regs(addr: u32) -> bool {
        (sver_abi::HOST_BASE..HOST_REGS_END).contains(&addr)
    }

    fn in_any_device_regs(addr: u32) -> bool {
        addr == RAM_SIZE_ADDR
            || Self::in_display_regs(addr)
            || Self::in_timer_regs(addr)
            || Self::in_draw_regs(addr)
            || Self::in_input_regs(addr)
            || Self::in_file_regs(addr)
            || Self::in_net_regs(addr)
            || Self::in_wall_clock_regs(addr)
            || Self::in_ui_regs(addr)
            || Self::in_host_regs(addr)
    }

    fn ramp_index(addr: u32) -> Option<usize> {
        if !(DISPLAY_RAMP..DISPLAY_RAMP_END).contains(&addr) {
            return None;
        }
        let offset = addr - DISPLAY_RAMP;
        if offset % 4 != 0 {
            return None;
        }
        Some((offset / 4) as usize)
    }

    fn is_device(addr: u32) -> bool {
        addr == CONSOLE_ADDR || addr == HALT_ADDR || Self::in_any_device_regs(addr)
    }

    #[inline]
    pub fn read8(&self, addr: u32) -> Result<u8, BusError> {
        if let Some(offset) = self.ram_fast(addr, 1) {
            return Ok(self.ram.read8(offset));
        }
        self.read8_slow(addr)
    }

    #[cold]
    fn read8_slow(&self, addr: u32) -> Result<u8, BusError> {
        match addr {
            CONSOLE_ADDR => Ok(0),
            HALT_ADDR => Err(BusError::BadAccess { addr }),
            _ if Self::in_any_device_regs(addr) => Err(BusError::BadAccess { addr }),
            _ => match self.fb_offset(addr, 1) {
                Some(offset) => Ok(self.display.frame()[offset]),
                None => Err(BusError::OutOfRange { addr }),
            },
        }
    }

    #[inline]
    pub fn read16(&self, addr: u32) -> Result<u16, BusError> {
        if let Some(offset) = self.ram_fast(addr, 2) {
            return Ok(self.ram.read(offset, 2) as u16);
        }
        self.read16_slow(addr)
    }

    #[cold]
    fn read16_slow(&self, addr: u32) -> Result<u16, BusError> {
        if Self::is_device(addr) {
            return Err(BusError::BadAccess { addr });
        }
        match self.fb_offset(addr, 2) {
            Some(offset) => {
                let frame = self.display.frame();
                Ok(u16::from_le_bytes([frame[offset], frame[offset + 1]]))
            }
            None => Err(BusError::OutOfRange { addr }),
        }
    }

    #[inline]
    pub fn read32(&self, addr: u32) -> Result<u32, BusError> {
        if let Some(offset) = self.ram_fast(addr, 4) {
            return Ok(self.ram.read(offset, 4));
        }
        self.read32_slow(addr)
    }

    #[cold]
    fn read32_slow(&self, addr: u32) -> Result<u32, BusError> {
        match addr {
            CONSOLE_ADDR => Err(BusError::BadAccess { addr }),
            HALT_ADDR | DISPLAY_PRESENT | DRAW_GO | SURFACE_CMD => Ok(0),
            RAM_SIZE_ADDR => Ok(self.ram.len() as u32),
            DISPLAY_WIDTH => Ok(self.display.width),
            DISPLAY_HEIGHT => Ok(self.display.height),
            DISPLAY_MODE => Ok(self.display.mode.as_register()),
            DISPLAY_SIZE_SET => Ok(0),
            DISPLAY_SCALE => Ok(self.display.scale),
            _ if Self::in_display_regs(addr) => match Self::ramp_index(addr) {
                Some(index) => Ok(self.display.ramp[index]),
                None => Err(BusError::BadAccess { addr }),
            },
            TIMER_MTIME_LO => Ok(self.timer.mtime as u32),
            TIMER_MTIME_HI => Ok((self.timer.mtime >> 32) as u32),
            TIMER_MTIMECMP_LO => Ok(self.timer.mtimecmp as u32),
            TIMER_MTIMECMP_HI => Ok((self.timer.mtimecmp >> 32) as u32),
            _ if Self::in_timer_regs(addr) => Err(BusError::BadAccess { addr }),
            DRAW_LIST_ADDR => Ok(self.draw_list_addr),
            DRAW_LIST_LEN => Ok(self.draw_list_len),
            DRAW_STATUS => Ok(self.draw_status),
            SURFACE_W => Ok(self.surface_w),
            SURFACE_H => Ok(self.surface_h),
            SURFACE_HANDLE => Ok(self.surface_handle),
            _ if Self::in_draw_regs(addr) => Err(BusError::BadAccess { addr }),
            KEY_EVENT => Ok(self.key_events.borrow_mut().pop_front().unwrap_or(0)),
            MOUSE_X => Ok(self.mouse_x),
            MOUSE_Y => Ok(self.mouse_y),
            MOUSE_BUTTONS => Ok(self.mouse_buttons),
            _ if Self::in_input_regs(addr) => Err(BusError::BadAccess { addr }),
            FILE_RESULT => Ok(self.file_result),
            FILE_AVAILABLE => Ok(u32::from(self.files.is_some())),
            _ if Self::in_file_regs(addr) => Err(BusError::BadAccess { addr }),
            NET_RESULT => Ok(self.net_result),
            _ if Self::in_net_regs(addr) => Err(BusError::BadAccess { addr }),
            WALL_CLOCK_SECONDS_LO => Ok(self.wall_clock as u32),
            WALL_CLOCK_SECONDS_HI => Ok((self.wall_clock >> 32) as u32),
            WALL_CLOCK_OFFSET_MIN => Ok(self.utc_offset_minutes as u32),
            WALL_CLOCK_MILLIS_LO | WALL_CLOCK_MILLIS_HI => {
                if let Some(source) = self.clock_source {
                    self.monotonic_millis.set(source());
                }
                let millis = self.monotonic_millis.get();
                Ok(if addr == WALL_CLOCK_MILLIS_LO {
                    millis as u32
                } else {
                    (millis >> 32) as u32
                })
            }
            _ if Self::in_wall_clock_regs(addr) => Err(BusError::BadAccess { addr }),
            UI_REQUEST_RING => Ok(self.ui_request_ring),
            UI_EVENT_RING => Ok(self.ui_event_ring),
            UI_DOORBELL => Ok(0),
            UI_APP_TABLE => Ok(self.ui_app_table),
            UI_WAKE_MILLIS_LO => Ok(self.ui_wake_millis as u32),
            UI_WAKE_MILLIS_HI => Ok((self.ui_wake_millis >> 32) as u32),
            _ if Self::in_ui_regs(addr) => Err(BusError::BadAccess { addr }),
            HOST_DISPLAY_WIDTH => Ok(self.host_display_width),
            HOST_DISPLAY_HEIGHT => Ok(self.host_display_height),
            HOST_BOOT_WIDTH => Ok(self.boot_width),
            HOST_BOOT_HEIGHT => Ok(self.boot_height),
            HOST_BOOT_SCALE => Ok(self.boot_scale),
            HOST_BOOT_MODE => Ok(self.boot_mode),
            _ if Self::in_host_regs(addr) => Err(BusError::BadAccess { addr }),
            _ => {
                if let Some(offset) = self.fb_offset(addr, 4) {
                    let frame = self.display.frame();
                    return Ok(u32::from_le_bytes([
                        frame[offset],
                        frame[offset + 1],
                        frame[offset + 2],
                        frame[offset + 3],
                    ]));
                }
                Err(BusError::OutOfRange { addr })
            }
        }
    }

    #[inline]
    pub fn write8(&mut self, addr: u32, value: u8) -> Result<(), BusError> {
        if let Some(offset) = self.ram_fast(addr, 1) {
            self.ram.write8(offset, value);
            return Ok(());
        }
        self.write8_slow(addr, value)
    }

    #[cold]
    fn write8_slow(&mut self, addr: u32, value: u8) -> Result<(), BusError> {
        match addr {
            CONSOLE_ADDR => {
                self.console.put_byte(value);
                Ok(())
            }
            HALT_ADDR => Err(BusError::BadAccess { addr }),
            _ if Self::in_any_device_regs(addr) => Err(BusError::BadAccess { addr }),
            _ => match self.fb_offset(addr, 1) {
                Some(offset) => {
                    self.display.frame_mut()[offset] = value;
                    Ok(())
                }
                None => Err(BusError::OutOfRange { addr }),
            },
        }
    }

    #[inline]
    pub fn write16(&mut self, addr: u32, value: u16) -> Result<(), BusError> {
        if let Some(offset) = self.ram_fast(addr, 2) {
            self.ram.write(offset, &value.to_le_bytes());
            return Ok(());
        }
        self.write16_slow(addr, value)
    }

    #[cold]
    fn write16_slow(&mut self, addr: u32, value: u16) -> Result<(), BusError> {
        if Self::is_device(addr) {
            return Err(BusError::BadAccess { addr });
        }
        let bytes = value.to_le_bytes();
        match self.fb_offset(addr, 2) {
            Some(offset) => {
                self.display.frame_mut()[offset..offset + 2].copy_from_slice(&bytes);
                Ok(())
            }
            None => Err(BusError::OutOfRange { addr }),
        }
    }

    #[inline]
    pub fn write32(&mut self, addr: u32, value: u32) -> Result<(), BusError> {
        if let Some(offset) = self.ram_fast(addr, 4) {
            self.ram.write(offset, &value.to_le_bytes());
            return Ok(());
        }
        self.write32_slow(addr, value)
    }

    #[cold]
    fn write32_slow(&mut self, addr: u32, value: u32) -> Result<(), BusError> {
        match addr {
            CONSOLE_ADDR => Err(BusError::BadAccess { addr }),
            RAM_SIZE_ADDR => Err(BusError::BadAccess { addr }),
            HALT_ADDR => {
                self.halted = Some(value as u8);
                Ok(())
            }
            DISPLAY_PRESENT => {
                self.display.presents = self.display.presents.wrapping_add(1);
                self.frame_pending = true;
                Ok(())
            }
            DISPLAY_MODE => match DisplayMode::from_register(value) {
                Some(mode) => {
                    self.display.set_mode(mode);
                    Ok(())
                }
                None => Err(BusError::BadAccess { addr }),
            },
            DISPLAY_WIDTH | DISPLAY_HEIGHT => Err(BusError::BadAccess { addr }),
            DISPLAY_SIZE_SET => {
                let width = value & 0xffff;
                let height = value >> 16;
                if width == 0
                    || height == 0
                    || width > DISPLAY_MAX_SIDE
                    || height > DISPLAY_MAX_SIDE
                {
                    return Err(BusError::BadAccess { addr });
                }
                self.display.resize(width as usize, height as usize);
                Ok(())
            }
            DISPLAY_SCALE => {
                if !(1..=DISPLAY_MAX_SCALE).contains(&value) {
                    return Err(BusError::BadAccess { addr });
                }
                self.display.set_scale(value);
                Ok(())
            }
            _ if Self::in_display_regs(addr) => match Self::ramp_index(addr) {
                Some(index) => {
                    self.display.set_ramp(index, value);
                    Ok(())
                }
                None => Err(BusError::BadAccess { addr }),
            },
            TIMER_MTIME_LO | TIMER_MTIME_HI => Err(BusError::BadAccess { addr }),
            TIMER_MTIMECMP_LO => {
                self.timer.mtimecmp =
                    (self.timer.mtimecmp & 0xffff_ffff_0000_0000) | u64::from(value);
                Ok(())
            }
            TIMER_MTIMECMP_HI => {
                self.timer.mtimecmp =
                    (self.timer.mtimecmp & 0x0000_0000_ffff_ffff) | (u64::from(value) << 32);
                Ok(())
            }
            _ if Self::in_timer_regs(addr) => Err(BusError::BadAccess { addr }),
            DRAW_LIST_ADDR => {
                self.draw_list_addr = value;
                Ok(())
            }
            DRAW_LIST_LEN => {
                self.draw_list_len = value;
                Ok(())
            }
            DRAW_GO => {
                if value != 1 {
                    return Err(BusError::BadAccess { addr });
                }
                self.run_draw_list();
                Ok(())
            }
            DRAW_STATUS => Err(BusError::BadAccess { addr }),
            SURFACE_W => {
                self.surface_w = value;
                Ok(())
            }
            SURFACE_H => {
                self.surface_h = value;
                Ok(())
            }
            SURFACE_HANDLE => {
                self.surface_handle = value;
                Ok(())
            }
            SURFACE_CMD => match value {
                SURFACE_CREATE => {
                    self.surface_handle =
                        self.display.create_surface(self.surface_w, self.surface_h);
                    self.draw_status = if self.surface_handle == NO_SURFACE {
                        draw_status::BAD_COMMAND
                    } else {
                        draw_status::OK
                    };
                    Ok(())
                }
                SURFACE_DESTROY => {
                    let handle = self.surface_handle;
                    let destroyed = self.display.destroy_surface(handle);
                    self.surface_handle = NO_SURFACE;
                    self.draw_status = if destroyed {
                        draw_status::OK
                    } else {
                        draw_status::BAD_SURFACE
                    };
                    Ok(())
                }
                _ => Err(BusError::BadAccess { addr }),
            },
            _ if Self::in_draw_regs(addr) => Err(BusError::BadAccess { addr }),
            KEY_EVENT | MOUSE_X | MOUSE_Y | MOUSE_BUTTONS => Err(BusError::BadAccess { addr }),
            _ if Self::in_input_regs(addr) => Err(BusError::BadAccess { addr }),
            FILE_OP => {
                self.file_op = value;
                Ok(())
            }
            FILE_ARG0 => {
                self.file_args[0] = value;
                Ok(())
            }
            FILE_ARG1 => {
                self.file_args[1] = value;
                Ok(())
            }
            FILE_ARG2 => {
                self.file_args[2] = value;
                Ok(())
            }
            FILE_ARG3 => {
                self.file_args[3] = value;
                Ok(())
            }
            FILE_GO => {
                if value != 1 {
                    return Err(BusError::BadAccess { addr });
                }
                self.run_file_op();
                Ok(())
            }
            FILE_APP => {
                self.file_app = value;
                Ok(())
            }
            FILE_RESULT | FILE_AVAILABLE => Err(BusError::BadAccess { addr }),
            _ if Self::in_file_regs(addr) => Err(BusError::BadAccess { addr }),
            NET_OP => {
                self.net_op = value;
                Ok(())
            }
            NET_ARG0 => {
                self.net_args[0] = value;
                Ok(())
            }
            NET_ARG1 => {
                self.net_args[1] = value;
                Ok(())
            }
            NET_ARG2 => {
                self.net_args[2] = value;
                Ok(())
            }
            NET_ARG3 => {
                self.net_args[3] = value;
                Ok(())
            }
            NET_GO => {
                if value != 1 {
                    return Err(BusError::BadAccess { addr });
                }
                self.run_net_op();
                Ok(())
            }
            NET_APP => {
                self.net_app = value;
                Ok(())
            }
            NET_RESULT => Err(BusError::BadAccess { addr }),
            _ if Self::in_net_regs(addr) => Err(BusError::BadAccess { addr }),
            _ if Self::in_wall_clock_regs(addr) => Err(BusError::BadAccess { addr }),
            UI_REQUEST_RING => {
                self.ui_request_ring = value;
                Ok(())
            }
            UI_EVENT_RING => {
                self.ui_event_ring = value;
                Ok(())
            }
            UI_APP_TABLE => {
                self.ui_app_table = value;
                Ok(())
            }
            UI_WAKE_MILLIS_LO => {
                self.ui_wake_millis =
                    (self.ui_wake_millis & 0xffff_ffff_0000_0000) | u64::from(value);
                Ok(())
            }
            UI_WAKE_MILLIS_HI => {
                self.ui_wake_millis =
                    (self.ui_wake_millis & 0x0000_0000_ffff_ffff) | (u64::from(value) << 32);
                Ok(())
            }
            UI_DOORBELL => {
                if value != 1 {
                    return Err(BusError::BadAccess { addr });
                }
                self.ui_wake_pending = true;
                Ok(())
            }
            _ if Self::in_ui_regs(addr) => Err(BusError::BadAccess { addr }),
            _ if Self::in_host_regs(addr) => Err(BusError::BadAccess { addr }),
            _ => {
                let bytes = value.to_le_bytes();
                match self.fb_offset(addr, 4) {
                    Some(offset) => {
                        self.display.frame_mut()[offset..offset + 4].copy_from_slice(&bytes);
                        Ok(())
                    }
                    None => Err(BusError::OutOfRange { addr }),
                }
            }
        }
    }

    /// Run the pending host file operation and store its result.
    fn run_file_op(&mut self) {
        if self.files.is_none() {
            self.file_result = ERR_IO;
            return;
        }
        let op = self.file_op;
        let args = self.file_args;
        match op {
            file::op::OPEN => {
                let path = match self.guest_path(args[0], args[1]) {
                    Ok(path) => path,
                    Err(error) => {
                        self.file_result = error;
                        return;
                    }
                };
                let write = match args[2] {
                    file::open_mode::READ => false,
                    file::open_mode::WRITE => true,
                    _ => {
                        self.file_result = ERR_BAD_COMMAND;
                        return;
                    }
                };
                if !self.gate_file(&path, write) {
                    return;
                }
                self.file_result = match self.files.as_mut().unwrap().open(&path, write) {
                    Ok(handle) => handle,
                    Err(error) => file_error(error),
                };
            }
            file::op::READ => {
                let handle = args[0];
                let len = args[2] as usize;
                if len > file::FILE_IO_MAX {
                    self.file_result = ERR_BAD_COMMAND;
                    return;
                }
                if len > 0 && self.ram_offset(args[1], len).is_err() {
                    self.file_result = ERR_BAD_BUFFER;
                    return;
                }
                let mut buffer = vec![0u8; len];
                let result = self.files.as_mut().unwrap().read(handle, &mut buffer);
                self.file_result = match result {
                    Ok(count) => {
                        let count = count.min(len);
                        if count > 0 {
                            match self.put_guest_bytes(args[1], &buffer[..count]) {
                                Ok(()) => count as u32,
                                Err(error) => error,
                            }
                        } else {
                            0
                        }
                    }
                    Err(error) => file_error(error),
                };
            }
            file::op::WRITE => {
                let handle = args[0];
                let len = args[2] as usize;
                if len > file::FILE_IO_MAX {
                    self.file_result = ERR_BAD_COMMAND;
                    return;
                }
                let data = match self.guest_bytes(args[1], len) {
                    Ok(data) => data,
                    Err(error) => {
                        self.file_result = error;
                        return;
                    }
                };
                self.file_result = match self.files.as_mut().unwrap().write(handle, &data) {
                    Ok(count) => count as u32,
                    Err(error) => file_error(error),
                };
            }
            file::op::CLOSE => {
                self.file_result = match self.files.as_mut().unwrap().close(args[0]) {
                    Ok(()) => 0,
                    Err(error) => file_error(error),
                };
            }
            file::op::STAT => {
                let path = match self.guest_path(args[0], args[1]) {
                    Ok(path) => path,
                    Err(error) => {
                        self.file_result = error;
                        return;
                    }
                };
                if self.ram_offset(args[2], file::FILE_STAT_BYTES).is_err() {
                    self.file_result = ERR_BAD_BUFFER;
                    return;
                }
                if !self.gate_file(&path, false) {
                    return;
                }
                let stat = match self.files.as_mut().unwrap().stat(&path) {
                    Ok(stat) => stat,
                    Err(error) => {
                        self.file_result = file_error(error);
                        return;
                    }
                };
                let bytes = encode_stat(stat);
                self.file_result = match self.put_guest_bytes(args[2], &bytes) {
                    Ok(()) => file::FILE_STAT_BYTES as u32,
                    Err(error) => error,
                };
            }
            file::op::LIST => {
                let path = match self.guest_path(args[0], args[1]) {
                    Ok(path) => path,
                    Err(error) => {
                        self.file_result = error;
                        return;
                    }
                };
                let out_len = args[3] as usize;
                if out_len > file::FILE_IO_MAX {
                    self.file_result = ERR_BAD_COMMAND;
                    return;
                }
                if !self.gate_file(&path, false) {
                    return;
                }
                let mut entries = match self.files.as_mut().unwrap().list(&path) {
                    Ok(entries) => entries,
                    Err(error) => {
                        self.file_result = file_error(error);
                        return;
                    }
                };
                if self.file_app != NO_APP {
                    let identity = self.app_identity(self.file_app);
                    if let (Some((id, _)), Some(guard)) = (identity, self.file_guard.as_mut()) {
                        entries.retain(|entry| {
                            let full = if path.is_empty() {
                                entry.name.clone()
                            } else {
                                format!("{path}/{}", entry.name)
                            };
                            guard.visible(&id, &full)
                        });
                    }
                }
                let bytes = encode_list(&entries);
                if bytes.len() > out_len {
                    self.file_result = ERR_TOO_SMALL;
                    return;
                }
                self.file_result = match self.put_guest_bytes(args[2], &bytes) {
                    Ok(()) => bytes.len() as u32,
                    Err(error) => error,
                };
            }
            file::op::CREATE => {
                let path = match self.guest_path(args[0], args[1]) {
                    Ok(path) => path,
                    Err(error) => {
                        self.file_result = error;
                        return;
                    }
                };
                if !self.gate_file(&path, true) {
                    return;
                }
                self.file_result = match self.files.as_mut().unwrap().create(&path) {
                    Ok(()) => 0,
                    Err(error) => file_error(error),
                };
            }
            file::op::DELETE => {
                let path = match self.guest_path(args[0], args[1]) {
                    Ok(path) => path,
                    Err(error) => {
                        self.file_result = error;
                        return;
                    }
                };
                if !self.gate_file(&path, true) {
                    return;
                }
                self.file_result = match self.files.as_mut().unwrap().delete(&path) {
                    Ok(()) => 0,
                    Err(error) => file_error(error),
                };
            }
            file::op::MKDIR => {
                let path = match self.guest_path(args[0], args[1]) {
                    Ok(path) => path,
                    Err(error) => {
                        self.file_result = error;
                        return;
                    }
                };
                if !self.gate_file(&path, true) {
                    return;
                }
                self.file_result = match self.files.as_mut().unwrap().mkdir(&path) {
                    Ok(()) => 0,
                    Err(error) => file_error(error),
                };
            }
            _ => self.file_result = ERR_BAD_COMMAND,
        }
    }

    /// Run the pending host network operation and store its result.
    fn run_net_op(&mut self) {
        if self.net.is_none() {
            self.net_result = ERR_IO;
            return;
        }
        let op = self.net_op;
        let args = self.net_args;
        match op {
            net::op::OPEN | net::op::TLS_OPEN => {
                let host = match self.guest_net_host(args[0], args[1]) {
                    Ok(host) => host,
                    Err(error) => {
                        self.net_result = error;
                        return;
                    }
                };
                if !net::valid_port(args[2]) {
                    self.net_result = ERR_BAD_COMMAND;
                    return;
                }
                if !self.gate_net() {
                    return;
                }
                let result = if op == net::op::TLS_OPEN {
                    self.net.as_mut().unwrap().open_tls(&host, args[2] as u16)
                } else {
                    self.net.as_mut().unwrap().open(&host, args[2] as u16)
                };
                self.net_result = match result {
                    Ok(handle) => handle,
                    Err(error) => net_error(error),
                };
            }
            net::op::STATE => {
                let status = match self.net.as_mut().unwrap().state(args[0]) {
                    Ok(status) => status,
                    Err(error) => {
                        self.net_result = net_error(error);
                        return;
                    }
                };
                let mut flags = 0u32;
                if status.connecting {
                    flags |= net::state::CONNECTING;
                }
                if status.open {
                    flags |= net::state::OPEN;
                }
                if status.eof {
                    flags |= net::state::EOF;
                }
                if status.error {
                    flags |= net::state::ERROR;
                }
                if status.readable {
                    flags |= net::state::READABLE;
                }
                if status.writable {
                    flags |= net::state::WRITABLE;
                }
                self.net_result = flags;
            }
            net::op::SEND => {
                let len = args[2] as usize;
                if len > net::NET_IO_MAX {
                    self.net_result = ERR_BAD_COMMAND;
                    return;
                }
                let data = match self.guest_bytes(args[1], len) {
                    Ok(data) => data,
                    Err(error) => {
                        self.net_result = error;
                        return;
                    }
                };
                self.net_result = match self.net.as_mut().unwrap().send(args[0], &data) {
                    Ok(count) => count.min(len) as u32,
                    Err(error) => net_error(error),
                };
            }
            net::op::RECV => {
                let handle = args[0];
                let len = args[2] as usize;
                if len > net::NET_IO_MAX {
                    self.net_result = ERR_BAD_COMMAND;
                    return;
                }
                if len == 0 {
                    self.net_result = 0;
                    return;
                }
                if self.ram_offset(args[1], len).is_err() {
                    self.net_result = ERR_BAD_BUFFER;
                    return;
                }
                let mut buffer = vec![0u8; len];
                self.net_result = match self.net.as_mut().unwrap().recv(handle, &mut buffer) {
                    Ok(count) => {
                        let count = count.min(len);
                        if count > 0 {
                            match self.put_guest_bytes(args[1], &buffer[..count]) {
                                Ok(()) => count as u32,
                                Err(error) => error,
                            }
                        } else {
                            0
                        }
                    }
                    Err(error) => net_error(error),
                };
            }
            net::op::CLOSE => {
                self.net_result = match self.net.as_mut().unwrap().close(args[0]) {
                    Ok(()) => 0,
                    Err(error) => net_error(error),
                };
            }
            _ => self.net_result = ERR_BAD_COMMAND,
        }
    }

    /// Read a host name or address for a network open. The bytes must be
    /// UTF-8 with no NUL byte and 1 to `net::NET_HOST_MAX` bytes long.
    fn guest_net_host(&self, addr: u32, len: u32) -> Result<String, u32> {
        if len == 0 || len as usize > net::NET_HOST_MAX {
            return Err(ERR_BAD_COMMAND);
        }
        let bytes = self.guest_bytes(addr, len as usize)?;
        let text = core::str::from_utf8(&bytes).map_err(|_| ERR_BAD_COMMAND)?;
        if text.bytes().any(|byte| byte == 0) {
            return Err(ERR_BAD_COMMAND);
        }
        Ok(text.to_string())
    }

    /// Check a new network connection against the app in `NET_APP` with the
    /// current `permissions` and `settings` file bytes. Stores the app id and
    /// requested bits when the user must answer first; returns 0 in
    /// `net_result` so the app retries after the prompt.
    fn gate_net(&mut self) -> bool {
        if self.net_guard.is_none() {
            return true;
        }
        let app_index = self.net_app;
        let identity = if app_index == NO_APP {
            None
        } else {
            self.app_identity(app_index)
        };
        let Some((id, requested)) = identity else {
            return true;
        };
        let answers = self
            .ui_read(PERMISSIONS_FILE, PERMISSIONS_MAX)
            .unwrap_or_default();
        let settings_path =
            core::str::from_utf8(sver_abi::settings::SETTINGS_PATH).unwrap_or("settings");
        let settings = self
            .ui_read(settings_path, sver_abi::settings::SETTINGS_MAX)
            .unwrap_or_default();
        let decision = match self.net_guard.as_mut() {
            Some(guard) => guard.check_network(&id, requested, &answers, &settings),
            None => NetDecision::Allow,
        };
        match decision {
            NetDecision::Allow => true,
            NetDecision::Deny => {
                self.net_result = sver_abi::syscall::ERR_DENIED;
                false
            }
            NetDecision::Ask => {
                self.net_ask = Some((id, requested));
                self.net_result = 0;
                false
            }
        }
    }

    /// App id and requested capability bits from the app table entry at
    /// `app_index`, or `None` when the index has no entry.
    fn app_identity(&self, app_index: u32) -> Option<(Vec<u8>, u32)> {
        let table = self.ui_app_table;
        if table == 0 {
            return None;
        }
        let count = self.read32(table).ok()?.min(APP_TABLE_MAX as u32);
        if app_index >= count {
            return None;
        }
        let base = table + app_table_entry_offset(app_index);
        let id_len = (self.read32(base).ok()? as usize).min(APP_ENTRY_ID_MAX);
        let requested = self.read32(base + APP_ENTRY_PERM_OFFSET).ok()?;
        let mut id = vec![0u8; id_len];
        if id_len > 0 {
            let offset = self.ram_offset(base + APP_ENTRY_ID_OFFSET, id_len).ok()?;
            self.ram.read_bytes(offset, &mut id);
        }
        Some((id, requested))
    }

    /// Check a path-based file operation against the app in `FILE_APP` with
    /// the current `permissions` file bytes. Stores the app id and requested
    /// bits when the user must answer first.
    fn check_file_access(&mut self, path: &str, write: bool) -> FileDecision {
        let app_index = self.file_app;
        if app_index == NO_APP || self.file_guard.is_none() {
            return FileDecision::Allow;
        }
        let Some((id, requested)) = self.app_identity(app_index) else {
            return FileDecision::Allow;
        };
        let answers = self
            .ui_read(PERMISSIONS_FILE, PERMISSIONS_MAX)
            .unwrap_or_default();
        let decision = match self.file_guard.as_mut() {
            Some(guard) => guard.check_file(&id, requested, write, path, &answers),
            None => FileDecision::Allow,
        };
        if decision == FileDecision::Ask {
            self.file_ask = Some((id, requested));
        }
        decision
    }

    /// Check a path operation. On deny it sets `ERR_DENIED`; on ask it leaves
    /// `file_result` for the retry or deny call. Returns true to run the op.
    fn gate_file(&mut self, path: &str, write: bool) -> bool {
        match self.check_file_access(path, write) {
            FileDecision::Allow => true,
            FileDecision::Deny => {
                self.file_result = sver_abi::syscall::ERR_DENIED;
                false
            }
            FileDecision::Ask => false,
        }
    }

    fn guest_bytes(&self, addr: u32, len: usize) -> Result<Vec<u8>, u32> {
        if len == 0 {
            return Ok(Vec::new());
        }
        let offset = self.ram_offset(addr, len).map_err(|_| ERR_BAD_BUFFER)?;
        let mut bytes = vec![0u8; len];
        self.ram.read_bytes(offset, &mut bytes);
        Ok(bytes)
    }

    fn put_guest_bytes(&mut self, addr: u32, bytes: &[u8]) -> Result<(), u32> {
        if bytes.is_empty() {
            return Ok(());
        }
        let offset = self
            .ram_offset(addr, bytes.len())
            .map_err(|_| ERR_BAD_BUFFER)?;
        self.ram.write(offset, bytes);
        Ok(())
    }

    fn guest_path(&self, addr: u32, len: u32) -> Result<String, u32> {
        if len as usize > file::FILE_PATH_MAX {
            return Err(ERR_BAD_PATH);
        }
        let bytes = self.guest_bytes(addr, len as usize)?;
        core::str::from_utf8(&bytes)
            .map(|path| path.to_string())
            .map_err(|_| ERR_BAD_PATH)
    }

    /// Snapshot the list buffer from RAM and run it on the draw engine.
    fn run_draw_list(&mut self) {
        let length = self.draw_list_len as usize;
        let status = if self.draw_list_addr % 4 != 0
            || length == 0
            || length % 4 != 0
            || length > MAX_LIST_LEN
        {
            draw_status::BAD_BUFFER
        } else {
            let start = u64::from(self.draw_list_addr);
            let end = start + length as u64;
            let ram_start = u64::from(RAM_BASE);
            let ram_end = ram_start + self.ram.len() as u64;
            if start < ram_start || end > ram_end {
                draw_status::BAD_BUFFER
            } else {
                let offset = (self.draw_list_addr - RAM_BASE) as usize;
                let mut buffer = vec![0u8; length];
                self.ram.read_bytes(offset, &mut buffer);
                self.display.run_draw_list(&buffer)
            }
        };
        self.draw_status = status;
    }
}

fn file_error(error: FileError) -> u32 {
    match error {
        FileError::BadPath => ERR_BAD_PATH,
        FileError::NotFound => ERR_NOT_FOUND,
        FileError::TooSmall => ERR_TOO_SMALL,
        FileError::Io => ERR_IO,
        FileError::NoSpace => sver_abi::syscall::ERR_NO_SPACE,
        FileError::BadFd => ERR_BAD_FD,
    }
}

fn net_error(error: NetError) -> u32 {
    match error {
        NetError::BadHost | NetError::BadPort => ERR_BAD_COMMAND,
        NetError::Io => ERR_IO,
        NetError::NoSpace => sver_abi::syscall::ERR_NO_SPACE,
        NetError::BadHandle => ERR_BAD_FD,
    }
}

fn kind_value(kind: FileKind) -> u32 {
    match kind {
        FileKind::File => file::kind::FILE,
        FileKind::Dir => file::kind::DIR,
    }
}

fn encode_stat(stat: FileStat) -> [u8; file::FILE_STAT_BYTES] {
    let mut bytes = [0u8; file::FILE_STAT_BYTES];
    bytes[..4].copy_from_slice(&kind_value(stat.kind).to_le_bytes());
    bytes[4..8].copy_from_slice(&stat.size.to_le_bytes());
    bytes
}

fn encode_list(entries: &[DirEntry]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for entry in entries {
        let name = entry.name.as_bytes();
        bytes.extend_from_slice(&(name.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&kind_value(entry.kind).to_le_bytes());
        bytes.extend_from_slice(&entry.size.to_le_bytes());
        bytes.extend_from_slice(name);
        let padding =
            file::list_entry_bytes(name.len()) - file::FILE_LIST_HEADER_BYTES - name.len();
        bytes.resize(bytes.len() + padding, 0);
    }
    bytes
}
