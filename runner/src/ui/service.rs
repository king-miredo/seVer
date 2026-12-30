use super::*;

impl UiService {
    pub fn new() -> Self {
        Self {
            windows: vec![Window::empty(); MAX_WINDOWS],
            lists: Vec::new(),
            scrolls: Vec::new(),
            text_areas: Vec::new(),
            terminals: Vec::new(),
            dialogs: Vec::new(),
            file_dialogs: Vec::new(),
            file_dialog_paths: Vec::new(),
            scroll_drag: 0,
            scroll_drag_control: 0,
            scroll_drag_offset: 0,
            slider_drag: 0,
            slider_drag_control: 0,
            dialog_drag: 0,
            dialog_drag_channel: 0,
            settings_loaded: false,
            text_drag: 0,
            text_drag_control: 0,
            clipboard: None,
            permissions: Rc::new(RefCell::new(Permissions::new())),
            pending_perm: None,
            perm_answered: None,
            next_z: 0,
            cascade_x: CASCADE_X,
            cascade_y: CASCADE_Y,
            cascade_start_x: CASCADE_X,
            focused: 0,
            drag_handle: 0,
            drag_dx: 0,
            drag_dy: 0,
            theme: Theme::new(),
            theme_art: ThemeArt::default(),
            resize_handle: 0,
            resize_edges: 0,
            resize_start_mx: 0,
            resize_start_my: 0,
            resize_start_x: 0,
            resize_start_y: 0,
            resize_start_cw: 0,
            resize_start_ch: 0,
            prev_left: false,
            prev_x: 0,
            prev_y: 0,
            prev_buttons: 0,
            mouse_capture: 0,
            dirty: false,
            unshown: false,
            content_revision: 0,
            present_requested: false,
            frames: FramePace::new(Duration::from_nanos(1_000_000_000 / 60)),
            clock_minute: u32::MAX,
            created: 0,
            screen_width: 0,
            screen_height: 0,
            active: false,
            apps: Vec::new(),
            app_table_addr: 0,
            apps_loaded: false,
            pending_runs: Vec::new(),
            menu: None,
            recent: Vec::new(),
            launcher: None,
            notice: None,
            quit_deadline: None,
            exit_requested: false,
            fullscreen_request: None,
        }
    }

    /// Ask the runner to set the host window fullscreen state on its next
    /// poll. Called from the `SET_FULLSCREEN` request.
    pub fn request_fullscreen(&mut self, fullscreen: bool) {
        self.fullscreen_request = Some(fullscreen);
    }

    /// True once with the fullscreen state requested since the last call.
    pub fn take_fullscreen_request(&mut self) -> Option<bool> {
        self.fullscreen_request.take()
    }

    /// Set app names or ids to start when the kernel app table becomes ready.
    pub fn set_start_apps(&mut self, apps: Vec<String>) {
        self.pending_runs = apps;
    }

    /// Set the frame interval of the display clock and restart its grid.
    pub fn set_frame_interval(&mut self, interval: Duration) {
        self.frames = FramePace::new(interval);
    }

    /// Mark that the screen changed and a frame should be shown at the next
    /// deadline.
    pub fn request_frame(&mut self) {
        self.frames.request();
    }

    /// Time until a due frame should be shown, or `None` when no frame is due.
    pub fn frame_wait(&self, now: Instant) -> Option<Duration> {
        self.frames.wait(now)
    }

    /// True once when a due frame should be shown now.
    pub fn frame_due(&mut self, now: Instant) -> bool {
        self.frames.due_now(now)
    }

    /// Composite the screen when its content changed since the last composite.
    /// Call this before a frame is shown, or before the host waits for one, so
    /// the work happens once per frame and not once per app present.
    pub fn render_if_dirty(&mut self, bus: &mut Bus, clock_minute: u32) {
        if self.dirty {
            self.composite(bus, clock_minute);
            self.dirty = false;
        }
    }

    /// Read the desktop and theme keys of the settings file from the volume,
    /// then load the active theme art.
    pub(super) fn  load_theme(&mut self, bus: &mut Bus) {
        // A missing or bad settings file uses the default `classic` theme and
        // leaves the theme table at its defaults. A missing theme folder
        // still falls back to the flat look in `load_theme_art`.
        let mut theme_id = sver_vm::settings::Settings::default()
            .theme_name()
            .to_vec();
        if let Ok(bytes) = bus.ui_read(
            std::str::from_utf8(sver_vm::settings::SETTINGS_PATH).unwrap_or("settings"),
            sver_vm::settings::SETTINGS_MAX,
        ) {
            if let Some(settings) = sver_vm::settings::parse(&bytes) {
                self.theme.apply_abi(&settings.theme);
                theme_id = settings.theme_name().to_vec();
            }
        }
        self.load_theme_art(bus, &theme_id);
    }

    /// Read one theme image file. A missing, oversized or bad file gives
    /// `None`.
    pub(super) fn  read_theme_image(bus: &mut Bus, id: &str, file: &str) -> Option<SviImage> {
        let path = format!("themes/{id}/{file}");
        let bytes = bus.ui_read(&path, MAX_IMAGE_BYTES).ok()?;
        SviImage::parse(&bytes)
    }

    /// Load the art of theme `id` into host memory and update the frame
    /// geometry and close cell sizes in the theme table. An empty, missing or
    /// bad theme gives the flat fallback.
    pub(super) fn  load_theme_art(&mut self, bus: &mut Bus, id: &[u8]) {
        let mut art = ThemeArt {
            id: id.to_vec(),
            ..ThemeArt::default()
        };
        if !id.is_empty() && sver_vm::settings::valid_theme_name(id) {
            if let Ok(id_text) = std::str::from_utf8(id) {
                let manifest_path = format!("themes/{id_text}/manifest");
                let manifest = bus
                    .ui_read(&manifest_path, MANIFEST_MAX)
                    .ok()
                    .and_then(|bytes| parse_manifest(&bytes));
                if let Some(manifest) = manifest {
                    let focus = Self::read_theme_image(bus, id_text, &manifest.frame_focus.file);
                    let unfocused =
                        Self::read_theme_image(bus, id_text, &manifest.frame_unfocused.file);
                    if let (Some(focus), Some(unfocused)) = (focus, unfocused) {
                        art.frames = FrameArt::new(
                            focus,
                            unfocused,
                            manifest.frame_focus.inner,
                            manifest.frame_unfocused.inner,
                        );
                    }
                    art.close_focus = Self::read_theme_image(bus, id_text, &manifest.close_focus)
                        .and_then(CloseArt::new);
                    art.close_unfocused =
                        Self::read_theme_image(bus, id_text, &manifest.close_unfocused)
                            .and_then(CloseArt::new);
                }
            }
        }
        self.theme.frame = art.frames.as_ref().map(|frames| FrameGeom {
            left: frames.inner_x,
            top: frames.inner_y,
            right: frames.right(),
            bottom: frames.bottom(),
        });
        self.theme.close_focus_cell = art.close_focus.as_ref().map_or(0, |close| close.cell);
        self.theme.close_unfocused_cell =
            art.close_unfocused.as_ref().map_or(0, |close| close.cell);
        self.theme_art = art;
    }

    /// Give the UI service the host clipboard for text controls and the
    /// `CLIP_SET` and `CLIP_GET` requests.
    pub fn set_clipboard(&mut self, clipboard: Box<dyn HostClipboard>) {
        self.clipboard = Some(clipboard);
    }

    /// Permission table shared with the VM file bridge.
    pub fn permissions(&self) -> Rc<RefCell<Permissions>> {
        Rc::clone(&self.permissions)
    }

    /// True while the modal permission prompt is open.
    pub fn has_perm_prompt(&self) -> bool {
        self.pending_perm.is_some()
    }

    /// Take the answer of the last finished permission prompt, if any.
    pub fn take_perm_answer(&mut self) -> Option<bool> {
        self.perm_answered.take()
    }

    /// Open the modal Allow/Deny prompt for an app. Does nothing when another
    /// notice is open or the app asks for no capability.
    pub fn open_perm_prompt(&mut self, app_id: &[u8], requested: u32, replay_key: u32) {
        if self.notice.is_some() || self.pending_perm.is_some() || requested & perm::ALL == 0 {
            return;
        }
        let app_name = self
            .apps
            .iter()
            .find(|app| app.id == app_id)
            .map(|app| String::from_utf8_lossy(&app.name).into_owned())
            .unwrap_or_else(|| String::from_utf8_lossy(app_id).into_owned());
        self.pending_perm = Some(PendingPerm {
            app_id: app_id.to_vec(),
            app_name,
            requested: requested & perm::ALL,
            replay_key,
        });
        self.perm_answered = None;
        self.notice = Some(Notice {
            kind: NoticeKind::Permission,
            focus: 1,
        });
        self.dirty = true;
        self.request_frame();
    }

    /// True when the open notice is a permission prompt.
    pub(super) fn  perm_prompt_open(&self) -> bool {
        self.pending_perm.is_some()
            && matches!(
                self.notice,
                Some(Notice {
                    kind: NoticeKind::Permission,
                    ..
                })
            )
    }

    /// Open the prompt for app table index `app_index` when the app has no
    /// answer yet and its manifest asks for `needed`. Returns true when it
    /// opened.
    pub(super) fn  prompt_for_app(&mut self, app_index: u32, needed: u32, replay_key: u32) -> bool {
        if self.notice.is_some() || self.pending_perm.is_some() || app_index == NO_APP {
            return false;
        }
        let Some(app) = self.apps.get(app_index as usize) else {
            return false;
        };
        if app.perm & needed == 0 || !self.permissions.borrow().needs_prompt(&app.id, app.perm) {
            return false;
        }
        let id = app.id.clone();
        self.open_perm_prompt(&id, app.perm, replay_key);
        self.pending_perm.is_some()
    }

    /// True when the app that owns window `handle` holds the clipboard
    /// capability. Otherwise, when the app has no answer yet, open the prompt
    /// and replay `key_event` after Allow. Returns false when the clipboard
    /// action must not run now.
    pub(super) fn  clipboard_allowed_for(&mut self, handle: u32, key_event: u32) -> bool {
        if self.window_allows(handle, perm::CLIPBOARD) {
            return true;
        }
        let Some(index) = self.find_window(handle) else {
            return false;
        };
        let app_index = self.windows[index].app_index;
        self.prompt_for_app(app_index, perm::CLIPBOARD, key_event);
        false
    }

    /// Answer the open permission prompt: store the answer in memory and in
    /// the `permissions` file, replay the saved key after Allow and close the
    /// prompt.
    pub(super) fn  resolve_perm_prompt(&mut self, bus: &mut Bus, allow: bool) {
        if !self.perm_prompt_open() {
            return;
        }
        let Some(pending) = self.pending_perm.take() else {
            return;
        };
        let bits = if allow {
            pending.requested & perm::ALL
        } else {
            0
        };
        self.permissions
            .borrow_mut()
            .set_answer(&pending.app_id, bits);
        let text = self.permissions.borrow().file_text();
        let _ = bus.ui_write(PERMISSIONS_FILE, &text);
        if allow && pending.replay_key != 0 {
            bus.push_key_event(pending.replay_key);
        }
        self.notice = None;
        self.perm_answered = Some(allow);
        self.dirty = true;
        self.request_frame();
    }

    /// Take the current `permissions` file bytes into the shared answers.
    pub(super) fn  sync_permissions(&mut self, bus: &mut Bus) {
        let bytes = bus
            .ui_read(PERMISSIONS_FILE, PERMISSIONS_MAX)
            .unwrap_or_default();
        self.permissions.borrow_mut().load(&bytes);
    }

    /// True when the app at table index `app_index` holds capability `bit`.
    /// Requests without an app table entry (`NO_APP` or an unknown index)
    /// pass; the kernel and bare programs have no app identity.
    pub(super) fn  app_allows(&self, app_index: u32, bit: u32) -> bool {
        if app_index == NO_APP {
            return true;
        }
        match self.apps.get(app_index as usize) {
            Some(app) => self.permissions.borrow().allows(&app.id, bit),
            None => true,
        }
    }

    /// True when the app that owns window `handle` holds capability `bit`.
    pub(super) fn  window_allows(&self, handle: u32, bit: u32) -> bool {
        match self.find_window(handle) {
            Some(index) => self.app_allows(self.windows[index].app_index, bit),
            None => true,
        }
    }

    /// True when the app that owns window `handle` may write volume path
    /// `path`.
    pub(super) fn  window_allows_write(&self, handle: u32, path: &str) -> bool {
        let Some(index) = self.find_window(handle) else {
            return true;
        };
        let app_index = self.windows[index].app_index;
        if app_index == NO_APP {
            return true;
        }
        match self.apps.get(app_index as usize) {
            Some(app) => self.permissions.borrow().check_file(&app.id, true, path) == 0,
            None => true,
        }
    }

    pub(super) fn  clipboard_get(&mut self) -> Result<String, ()> {
        match self.clipboard.as_mut() {
            Some(clipboard) => clipboard.get_text(),
            None => Err(()),
        }
    }

    pub(super) fn  clipboard_set(&mut self, text: &str) -> bool {
        match self.clipboard.as_mut() {
            Some(clipboard) => clipboard.set_text(text).is_ok(),
            None => false,
        }
    }

    /// Handle guest requests, poll input when active, and mark the screen dirty
    /// if it changed. Returns true when the host should show the new frame. A
    /// true result also requests a frame at the next display deadline, so a
    /// busy guest never delays a host redraw. Guest window and control changes
    /// stay hidden until a present request or a host change. The screen is
    /// drawn later with `render_if_dirty`, so several presents in one frame
    /// share one composite.
    pub fn service(&mut self, bus: &mut Bus, clock_minute: u32) -> bool {
        let screen_width = bus.display().width() as i32;
        let screen_height = bus.display().height() as i32;
        let mut resized = false;
        if screen_width != self.screen_width || screen_height != self.screen_height {
            if self.active {
                self.clamp_windows(screen_width, screen_height);
                self.dirty = true;
                resized = true;
            }
            self.screen_width = screen_width;
            self.screen_height = screen_height;
        }
        let request_addr = match bus.read32(UI_REQUEST_RING) {
            Ok(addr) if addr != 0 => addr,
            _ => return false,
        };
        let event_addr = match bus.read32(UI_EVENT_RING) {
            Ok(addr) if addr != 0 => addr,
            _ => return false,
        };
        let mut show = false;
        if self.clock_minute != clock_minute {
            self.clock_minute = clock_minute;
            if self.active {
                self.dirty = true;
                show = true;
            }
        }
        if !self.active {
            self.active = true;
            self.dirty = true;
            show = true;
        }
        if !self.settings_loaded {
            self.settings_loaded = true;
            self.load_theme(bus);
            self.dirty = true;
            show = true;
        }
        self.sync_permissions(bus);
        self.drain_requests(bus, request_addr, event_addr);
        self.poll_quit(Instant::now());
        self.refresh_app_table(bus);
        self.launch_pending_runs(bus, event_addr);
        if self.present_requested {
            self.present_requested = false;
            if self.unshown || self.dirty {
                show = true;
            }
        }
        if self.active {
            let guest_dirty = self.dirty;
            self.dirty = false;
            self.poll_input(bus, event_addr);
            let host_dirty = self.dirty;
            self.dirty = guest_dirty || host_dirty;
            if host_dirty {
                show = true;
            }
        }
        if resized {
            show = true;
        }
        if show {
            self.unshown = false;
            self.frames.request();
        }
        show
    }
}
