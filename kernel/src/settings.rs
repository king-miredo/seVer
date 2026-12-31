//! Boot settings and display syscalls.
//!
//! The kernel reads the volume file `settings` at boot and sets the screen
//! mode and color ramp before apps start. Apps change the same state through
//! the display syscalls. A ramp preview is temporary: the timer interrupt
//! restores the saved ramp after `settings::PREVIEW_SECONDS` seconds.

use core::cell::UnsafeCell;

use sver_abi::settings::{
    self as abi_settings, SETTINGS_MAX, THEME_NAME_MAX, THEME_WORDS, valid_theme_name,
};
use sver_abi::syscall::{ERR_BAD_BUFFER, ERR_BAD_COMMAND, ERR_NO_FIT, is_error};
use sver_abi::{
    DISPLAY_HEIGHT, DISPLAY_MODE, DISPLAY_MODE_COLOR, DISPLAY_MODE_GRAY, DISPLAY_PRESENT,
    DISPLAY_RAMP, DISPLAY_RAMP_ENTRIES, DISPLAY_SCALE, DISPLAY_SIZE_SET, DISPLAY_WIDTH,
    HOST_BOOT_HEIGHT, HOST_BOOT_MODE, HOST_BOOT_MODE_COLOR, HOST_BOOT_MODE_GRAY, HOST_BOOT_SCALE,
    HOST_BOOT_WIDTH, HOST_DISPLAY_HEIGHT, HOST_DISPLAY_WIDTH,
    WALL_CLOCK_MILLIS_HI, WALL_CLOCK_MILLIS_LO,
};

use crate::{STATE, State, copy_bytes_to_user, copy_user_bytes, read32, write32};

struct Buf(UnsafeCell<[u8; SETTINGS_MAX]>);

// SAFETY: the kernel has one core. Boot reads run before interrupts are
// enabled, and syscalls run with supervisor interrupts disabled.
unsafe impl Sync for Buf {}

static SETTINGS_BUF: Buf = Buf(UnsafeCell::new([0; SETTINGS_MAX]));

/// The geometry the fit was asked for, and the host display area seen last.
struct Geometry {
    requested: Option<(u32, u32, u32)>,
    host_width: u32,
    host_height: u32,
}

struct GeometryCell(UnsafeCell<Geometry>);

// SAFETY: the kernel has one core. Boot runs before interrupts are enabled;
// syscalls and the timer interrupt do not nest.
unsafe impl Sync for GeometryCell {}

static GEOMETRY: GeometryCell = GeometryCell(UnsafeCell::new(Geometry {
    requested: None,
    host_width: 0,
    host_height: 0,
}));

/// The display state a preview restores on a timeout or app exit.
#[derive(Clone, Copy)]
struct SavedDisplay {
    ramp: [u32; DISPLAY_RAMP_ENTRIES],
    mode: u32,
    fullscreen: bool,
    requested: Option<(u32, u32, u32)>,
}

/// An active display preview waiting to be reverted.
#[derive(Clone, Copy)]
pub(crate) struct Preview {
    saved: SavedDisplay,
    until: u64,
}

/// The current theme descriptor and theme folder id, and an optional preview
/// waiting to revert.
struct ThemeState {
    current: [u32; THEME_WORDS],
    current_id: [u8; THEME_NAME_MAX],
    current_id_len: usize,
    preview: Option<ThemePreview>,
}

#[derive(Clone, Copy)]
struct ThemePreview {
    saved: [u32; THEME_WORDS],
    saved_id: [u8; THEME_NAME_MAX],
    saved_id_len: usize,
    until: u64,
}

struct ThemeCell(UnsafeCell<ThemeState>);

// SAFETY: the kernel has one core. Syscalls and timer interrupts do not nest.
unsafe impl Sync for ThemeCell {}

static THEME: ThemeCell = ThemeCell(UnsafeCell::new(ThemeState {
    current: abi_settings::Theme::default().to_words(),
    current_id: [0; THEME_NAME_MAX],
    current_id_len: 0,
    preview: None,
}));

fn theme_state() -> &'static mut ThemeState {
    unsafe { &mut *THEME.0.get() }
}

/// Read the monotonic host millisecond count.
pub(crate) fn now_millis() -> u64 {
    u64::from(read32(WALL_CLOCK_MILLIS_LO)) | (u64::from(read32(WALL_CLOCK_MILLIS_HI)) << 32)
}

/// Write the monotonic host millisecond count to `ptr`. The buffer is 8 bytes.
pub(crate) fn clock_millis(root_pa: u32, ptr: u32) -> u32 {
    let millis = now_millis();
    let bytes = millis.to_le_bytes();
    if !copy_bytes_to_user(root_pa, bytes.as_ptr(), ptr, 8) {
        return ERR_BAD_BUFFER;
    }
    0
}

fn read_ramp() -> [u32; DISPLAY_RAMP_ENTRIES] {
    let mut ramp = [0u32; DISPLAY_RAMP_ENTRIES];
    for (index, entry) in ramp.iter_mut().enumerate() {
        *entry = read32(DISPLAY_RAMP + index as u32 * 4) & 0x00ff_ffff;
    }
    ramp
}

fn write_ramp(ramp: &[u32; DISPLAY_RAMP_ENTRIES]) {
    for (index, &rgb) in ramp.iter().enumerate() {
        write32(DISPLAY_RAMP + index as u32 * 4, rgb & 0x00ff_ffff);
    }
}

fn apply(settings: &abi_settings::Settings) {
    write32(DISPLAY_MODE, settings.mode);
    write_ramp(&settings.ramp());
}

/// Read and parse `settings` from the volume. A missing or bad file gives
/// `None`.
fn read_settings() -> Option<abi_settings::Settings> {
    if !crate::files::available() {
        return None;
    }
    let mut kind = 0u32;
    let mut size = 0u32;
    if crate::files::kernel_stat(abi_settings::SETTINGS_PATH, &mut kind, &mut size) != 0 {
        return None;
    }
    if kind != sver_abi::file::kind::FILE || size as usize > SETTINGS_MAX {
        return None;
    }
    let handle = crate::files::kernel_open(abi_settings::SETTINGS_PATH);
    if is_error(handle) {
        return None;
    }
    let buf = unsafe { core::slice::from_raw_parts_mut(SETTINGS_BUF.0.get().cast::<u8>(), SETTINGS_MAX) };
    let mut total = 0usize;
    while total < size as usize {
        let count = crate::files::kernel_read(handle, &mut buf[total..size as usize]);
        if is_error(count) || count == 0 {
            let _ = crate::files::kernel_close(handle);
            return None;
        }
        total += count as usize;
    }
    let _ = crate::files::kernel_close(handle);
    abi_settings::parse(&buf[..total])
}

fn host_area() -> (u32, u32) {
    (read32(HOST_DISPLAY_WIDTH), read32(HOST_DISPLAY_HEIGHT))
}

/// Resize the screen and set the scale. Asks the runner to present when
/// anything changed.
fn apply_geometry(width: u32, height: u32, scale: u32) {
    let old_scale = read32(DISPLAY_SCALE);
    let resized = width != read32(DISPLAY_WIDTH) || height != read32(DISPLAY_HEIGHT);
    if resized {
        write32(DISPLAY_SIZE_SET, (height << 16) | width);
    }
    if resized || scale != old_scale {
        write32(DISPLAY_SCALE, scale);
        write32(DISPLAY_PRESENT, 1);
    }
}

/// Apply the boot screen size and scale. `--size` and `--scale` overrides
/// from the runner win over the settings file. A size that does not fit the
/// host screen falls back to 640x360 at scale 1 for this run. The kernel
/// remembers the requested geometry for refits when the host area changes.
pub(crate) fn apply_boot_geometry(settings: &abi_settings::Settings) {
    let boot_width = read32(HOST_BOOT_WIDTH);
    let boot_height = read32(HOST_BOOT_HEIGHT);
    let boot_scale = read32(HOST_BOOT_SCALE);
    let width = if boot_width != 0 { boot_width } else { settings.width };
    let height = if boot_height != 0 { boot_height } else { settings.height };
    let scale = if boot_scale != 0 { boot_scale } else { settings.scale };
    let (host_width, host_height) = host_area();
    let fallback = (
        abi_settings::DEFAULT_WIDTH,
        abi_settings::DEFAULT_HEIGHT,
        abi_settings::DEFAULT_SCALE,
    );
    let ((fit_width, fit_height, fit_scale), requested) =
        match abi_settings::fit_geometry(width, height, scale, host_width, host_height) {
            Some(fit) => (fit, (width, height, scale)),
            None => (fallback, fallback),
        };
    let state = unsafe { &mut *GEOMETRY.0.get() };
    state.requested = Some(requested);
    state.host_width = host_width;
    state.host_height = host_height;
    if fit_width != read32(DISPLAY_WIDTH) || fit_height != read32(DISPLAY_HEIGHT) {
        write32(DISPLAY_SIZE_SET, (fit_height << 16) | fit_width);
    }
    write32(DISPLAY_SCALE, fit_scale);
}

/// Refit the remembered request when the host display area changes (for
/// example on fullscreen). Called on the timer interrupt. If the request no
/// longer fits at scale 1, the screen keeps its current geometry.
pub(crate) fn check_host_area() {
    let (host_width, host_height) = host_area();
    let state = unsafe { &mut *GEOMETRY.0.get() };
    if state.host_width == host_width && state.host_height == host_height {
        return;
    }
    state.host_width = host_width;
    state.host_height = host_height;
    let Some((width, height, scale)) = state.requested else {
        return;
    };
    if let Some((fit_width, fit_height, fit_scale)) =
        abi_settings::fit_geometry(width, height, scale, host_width, host_height)
    {
        apply_geometry(fit_width, fit_height, fit_scale);
    }
}

/// Read `settings` from the volume and apply it. A missing or bad file leaves
/// the defaults in place: gray mode and the black-to-white ramp. The screen
/// size and scale also use the host fit rule and command-line overrides.
/// `--color` and `--gray` from the runner override the mode for one run.
pub(crate) fn load_at_boot() {
    let parsed = read_settings();
    let mut settings = parsed.unwrap_or(abi_settings::Settings::default());
    let boot_mode = read32(HOST_BOOT_MODE);
    let override_mode = if boot_mode == HOST_BOOT_MODE_GRAY {
        Some(DISPLAY_MODE_GRAY)
    } else if boot_mode == HOST_BOOT_MODE_COLOR {
        Some(DISPLAY_MODE_COLOR)
    } else {
        None
    };
    if let Some(mode) = override_mode {
        settings.mode = mode;
    }
    if parsed.is_some() || override_mode.is_some() {
        apply(&settings);
    }
    let state = theme_state();
    state.current = settings.theme.to_words();
    state.current_id = settings.theme_name;
    state.current_id_len = settings.theme_name_len;
    state.preview = None;
    apply_boot_geometry(&settings);
}

/// A validated theme call: the 16-word descriptor and the theme folder id.
struct ThemeRequest {
    words: [u32; THEME_WORDS],
    id: [u8; THEME_NAME_MAX],
    id_len: usize,
}

/// Copy and validate a 16-word theme descriptor and theme id from user memory.
/// A length of 0 means no theme art.
fn copy_theme_request(root_pa: u32, ptr: u32, id_ptr: u32, id_len: u32) -> Result<ThemeRequest, u32> {
    let mut bytes = [0u8; THEME_WORDS * 4];
    if !copy_user_bytes(root_pa, ptr, bytes.len() as u32, bytes.as_mut_ptr()) {
        return Err(ERR_BAD_BUFFER);
    }
    let mut words = [0u32; THEME_WORDS];
    for (index, word) in words.iter_mut().enumerate() {
        let offset = index * 4;
        *word = u32::from_le_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ]);
    }
    if abi_settings::Theme::from_words(&words).is_none() {
        return Err(ERR_BAD_COMMAND);
    }
    if id_len as usize > THEME_NAME_MAX {
        return Err(ERR_BAD_COMMAND);
    }
    let mut id = [0u8; THEME_NAME_MAX];
    if id_len > 0 {
        if !copy_user_bytes(root_pa, id_ptr, id_len, id.as_mut_ptr()) {
            return Err(ERR_BAD_BUFFER);
        }
        if !valid_theme_name(&id[..id_len as usize]) {
            return Err(ERR_BAD_COMMAND);
        }
    }
    Ok(ThemeRequest {
        words,
        id,
        id_len: id_len as usize,
    })
}

/// Apply a theme descriptor and id on the host. Returns 0 or an error.
fn apply_host_theme(words: &[u32; THEME_WORDS], id: &[u8]) -> u32 {
    crate::window::set_theme(words, id)
}

/// `theme_set` syscall. Applies the theme descriptor and id and cancels any
/// preview.
pub(crate) fn set_theme(root_pa: u32, ptr: u32, id_ptr: u32, id_len: u32) -> u32 {
    let request = match copy_theme_request(root_pa, ptr, id_ptr, id_len) {
        Ok(request) => request,
        Err(error) => return error,
    };
    let result = apply_host_theme(&request.words, &request.id[..request.id_len]);
    if result == 0 {
        let state = theme_state();
        state.current = request.words;
        state.current_id = request.id;
        state.current_id_len = request.id_len;
        state.preview = None;
    }
    result
}

/// `theme_preview` syscall. The first preview saves the current theme
/// descriptor and id; later previews keep that saved theme and move the
/// deadline.
pub(crate) fn preview_theme(root_pa: u32, ptr: u32, id_ptr: u32, id_len: u32) -> u32 {
    let request = match copy_theme_request(root_pa, ptr, id_ptr, id_len) {
        Ok(request) => request,
        Err(error) => return error,
    };
    let result = crate::window::preview_theme(&request.words, &request.id[..request.id_len]);
    if result == 0 {
        let state = theme_state();
        let (saved, saved_id, saved_id_len) = match state.preview {
            Some(preview) => (preview.saved, preview.saved_id, preview.saved_id_len),
            None => (state.current, state.current_id, state.current_id_len),
        };
        state.current = request.words;
        state.current_id = request.id;
        state.current_id_len = request.id_len;
        state.preview = Some(ThemePreview {
            saved,
            saved_id,
            saved_id_len,
            until: now_millis() + abi_settings::PREVIEW_SECONDS * 1000,
        });
    }
    result
}

/// Earliest active preview deadline in monotonic milliseconds, or 0. The
/// kernel publishes this with the idle wake deadline so the runner wakes the
/// guest in time for `check_preview` to restore the preview.
pub(crate) fn preview_wake_millis() -> u64 {
    let state = unsafe { &*STATE.0.get() };
    let ramp = state.preview.map(|preview| preview.until).unwrap_or(0);
    let theme = theme_state()
        .preview
        .map(|preview| preview.until)
        .unwrap_or(0);
    match (ramp, theme) {
        (0, theme) => theme,
        (ramp, 0) => ramp,
        (ramp, theme) => ramp.min(theme),
    }
}

fn check_theme_preview() {
    let state = theme_state();
    let Some(preview) = state.preview else {
        return;
    };
    if now_millis() >= preview.until {
        crate::window::set_theme_nowait(
            &preview.saved,
            &preview.saved_id[..preview.saved_id_len],
        );
        state.current = preview.saved;
        state.current_id = preview.saved_id;
        state.current_id_len = preview.saved_id_len;
        state.preview = None;
    }
}

fn cancel_theme_preview() {
    let state = theme_state();
    if let Some(preview) = state.preview.take() {
        let _ = apply_host_theme(&preview.saved, &preview.saved_id[..preview.saved_id_len]);
        state.current = preview.saved;
        state.current_id = preview.saved_id;
        state.current_id_len = preview.saved_id_len;
    }
}

fn copy_ramp(root_pa: u32, ptr: u32) -> Option<[u32; DISPLAY_RAMP_ENTRIES]> {
    let mut bytes = [0u8; DISPLAY_RAMP_ENTRIES * 4];
    if !copy_user_bytes(root_pa, ptr, bytes.len() as u32, bytes.as_mut_ptr()) {
        return None;
    }
    let mut ramp = [0u32; DISPLAY_RAMP_ENTRIES];
    for (index, entry) in ramp.iter_mut().enumerate() {
        let offset = index * 4;
        *entry = u32::from_le_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ]) & 0x00ff_ffff;
    }
    Some(ramp)
}

/// `display_get_mode` syscall.
pub(crate) fn get_mode() -> u32 {
    read32(DISPLAY_MODE)
}

/// `display_get_size` syscall. Returns `(height << 16) | width`.
pub(crate) fn get_size() -> u32 {
    let width = read32(DISPLAY_WIDTH);
    let height = read32(DISPLAY_HEIGHT);
    (height << 16) | width
}

/// `display_get_scale` syscall.
pub(crate) fn get_scale() -> u32 {
    read32(DISPLAY_SCALE)
}

/// `display_set_geometry` syscall. Lowers the scale to fit the host screen.
/// Returns `ERR_NO_FIT` and changes nothing when the size does not fit the
/// host screen at scale 1. On success the requested geometry is remembered
/// for refits when the host display area changes. Cancels any active display
/// preview.
pub(crate) fn set_geometry(width: u32, height: u32, scale: u32) -> u32 {
    if width == 0
        || height == 0
        || width > abi_settings::MAX_WIDTH
        || height > abi_settings::MAX_HEIGHT
        || scale == 0
        || scale > abi_settings::MAX_SCALE
    {
        return ERR_BAD_COMMAND;
    }
    let (host_width, host_height) = host_area();
    let Some((fit_width, fit_height, fit_scale)) =
        abi_settings::fit_geometry(width, height, scale, host_width, host_height)
    else {
        return ERR_NO_FIT;
    };
    unsafe {
        (*STATE.0.get()).preview = None;
    }
    let state = unsafe { &mut *GEOMETRY.0.get() };
    state.requested = Some((width, height, scale));
    state.host_width = host_width;
    state.host_height = host_height;
    apply_geometry(fit_width, fit_height, fit_scale);
    0
}

/// `display_set_mode` syscall. Cancels any active display preview.
pub(crate) fn set_mode(mode: u32) -> u32 {
    if mode != DISPLAY_MODE_GRAY && mode != DISPLAY_MODE_COLOR {
        return ERR_BAD_COMMAND;
    }
    unsafe {
        (*STATE.0.get()).preview = None;
    }
    write32(DISPLAY_MODE, mode);
    write32(DISPLAY_PRESENT, 1);
    0
}

/// `display_set_ramp` syscall. This also cancels an active preview.
pub(crate) fn set_ramp(root_pa: u32, ptr: u32) -> u32 {
    let ramp = match copy_ramp(root_pa, ptr) {
        Some(ramp) => ramp,
        None => return ERR_BAD_BUFFER,
    };
    let state = unsafe { &mut *STATE.0.get() };
    state.preview = None;
    write_ramp(&ramp);
    write32(DISPLAY_PRESENT, 1);
    0
}

/// True when the host says the window is fullscreen.
fn host_fullscreen() -> bool {
    let mut text = [0u8; 8];
    let len = crate::window::host_info_text(b"host.fullscreen", &mut text);
    len == 1 && text[0] == b'1'
}

/// The display state a new preview must restore.
fn saved_display() -> SavedDisplay {
    SavedDisplay {
        ramp: read_ramp(),
        mode: read32(DISPLAY_MODE),
        fullscreen: host_fullscreen(),
        requested: unsafe { (*GEOMETRY.0.get()).requested },
    }
}

/// Restore a saved display state: fullscreen state, mode, ramp, size and
/// scale. The host request does not wait, so the timer interrupt can call it.
fn apply_saved(saved: &SavedDisplay) {
    crate::window::set_fullscreen_nowait(saved.fullscreen);
    write32(DISPLAY_MODE, saved.mode);
    write_ramp(&saved.ramp);
    let (host_width, host_height) = host_area();
    let geometry = unsafe { &mut *GEOMETRY.0.get() };
    geometry.requested = saved.requested;
    geometry.host_width = host_width;
    geometry.host_height = host_height;
    if let Some((width, height, scale)) = saved.requested {
        if let Some((fit_width, fit_height, fit_scale)) =
            abi_settings::fit_geometry(width, height, scale, host_width, host_height)
        {
            apply_geometry(fit_width, fit_height, fit_scale);
        }
    }
    write32(DISPLAY_PRESENT, 1);
}

/// `display_set_fullscreen` syscall. Cancels any active display preview.
pub(crate) fn set_fullscreen(on: u32) -> u32 {
    if on > 1 {
        return ERR_BAD_COMMAND;
    }
    let result = crate::window::set_fullscreen(on == 1);
    if result == 0 {
        unsafe {
            (*STATE.0.get()).preview = None;
        }
    }
    result
}

/// `display_preview` syscall. `packed_size` is `(height << 16) | width` and
/// `flags` holds the mode in bit 0 (0 gray, 1 color) and the fullscreen state
/// in bit 1. The first preview saves the current ramp, mode, fullscreen state
/// and remembered geometry; later previews keep those saved values and move
/// the deadline. Returns 0 or an error; on error nothing changes.
pub(crate) fn preview_display(
    root_pa: u32,
    ramp_ptr: u32,
    packed_size: u32,
    scale: u32,
    flags: u32,
) -> u32 {
    let width = packed_size & 0xffff;
    let height = packed_size >> 16;
    let mode = flags & 1;
    if flags & !3 != 0
        || (mode != DISPLAY_MODE_GRAY && mode != DISPLAY_MODE_COLOR)
        || width == 0
        || height == 0
        || width > abi_settings::MAX_WIDTH
        || height > abi_settings::MAX_HEIGHT
        || scale == 0
        || scale > abi_settings::MAX_SCALE
    {
        return ERR_BAD_COMMAND;
    }
    let Some(ramp) = copy_ramp(root_pa, ramp_ptr) else {
        return ERR_BAD_BUFFER;
    };
    let (host_width, host_height) = host_area();
    let Some((fit_width, fit_height, fit_scale)) =
        abi_settings::fit_geometry(width, height, scale, host_width, host_height)
    else {
        return ERR_NO_FIT;
    };
    let fullscreen = flags & 2 != 0;
    let saved = {
        let state = unsafe { &*STATE.0.get() };
        match state.preview {
            Some(preview) => preview.saved,
            None => saved_display(),
        }
    };
    if crate::window::set_fullscreen(fullscreen) != 0 {
        return ERR_BAD_COMMAND;
    }
    write32(DISPLAY_MODE, mode);
    write_ramp(&ramp);
    let geometry = unsafe { &mut *GEOMETRY.0.get() };
    geometry.requested = Some((width, height, scale));
    geometry.host_width = host_width;
    geometry.host_height = host_height;
    apply_geometry(fit_width, fit_height, fit_scale);
    let state = unsafe { &mut *STATE.0.get() };
    state.preview = Some(Preview {
        saved,
        until: now_millis() + abi_settings::PREVIEW_SECONDS * 1000,
    });
    0
}

/// `display_preview_ramp` syscall. The first preview saves the current display
/// state; later previews keep that saved state and move the deadline.
pub(crate) fn preview_ramp(root_pa: u32, ptr: u32) -> u32 {
    let ramp = match copy_ramp(root_pa, ptr) {
        Some(ramp) => ramp,
        None => return ERR_BAD_BUFFER,
    };
    let saved = {
        let state = unsafe { &*STATE.0.get() };
        match state.preview {
            Some(preview) => preview.saved,
            None => saved_display(),
        }
    };
    write_ramp(&ramp);
    write32(DISPLAY_PRESENT, 1);
    let state = unsafe { &mut *STATE.0.get() };
    state.preview = Some(Preview {
        saved,
        until: now_millis() + abi_settings::PREVIEW_SECONDS * 1000,
    });
    0
}

/// Revert a display preview whose time is up. Called on each timer interrupt.
pub(crate) fn check_preview(state: &mut State) {
    if let Some(preview) = state.preview {
        if now_millis() >= preview.until {
            apply_saved(&preview.saved);
            state.preview = None;
        }
    }
    check_theme_preview();
}

/// Revert an active preview at once, when its app exits.
pub(crate) fn cancel_preview(state: &mut State) {
    if let Some(preview) = state.preview.take() {
        apply_saved(&preview.saved);
    }
    cancel_theme_preview();
}
