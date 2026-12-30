use super::*;

impl UiService {
    /// Title under a screen point in a window menu bar. Dialogs block it.
    pub(super) fn  menubar_hit(&self, mx: i32, my: i32) -> Option<(usize, usize)> {
        let index = self.top_window_at(mx, my)?;
        let window = &self.windows[index];
        if self.has_open_dialog(window.handle) {
            return None;
        }
        let menu = window.menubar_title_at(&self.theme, mx, my)?;
        Some((index, menu))
    }

    /// Open the popup for window menu bar title `menu_index`.
    pub(super) fn  open_window_menu(&mut self, index: usize, menu_index: usize) {
        let theme = self.theme;
        let window = &self.windows[index];
        let Some(menu) = window.menubar.menus.get(menu_index) else {
            return;
        };
        if menu_index >= window.menubar.count as usize {
            return;
        }
        let Some((title_x, _, _)) = window.menubar_title_rect(&theme, menu_index) else {
            return;
        };
        let handle = window.handle;
        let window_top = window.y;
        let menu_y = window.client_top(&theme);
        let item_count = menu.item_count as usize;
        let mut items = Vec::with_capacity(item_count);
        let mut max_label = 0usize;
        for item_index in 0..item_count {
            let item = menu.items[item_index];
            let label = item.label[..item.label_len as usize].to_vec();
            max_label = max_label.max(text_cells(&label));
            items.push(MenuItem {
                label,
                action: Some(MenuAction::WindowItem {
                    window: handle,
                    id: item.id,
                }),
                submenu: Vec::new(),
            });
        }
        if items.is_empty() {
            return;
        }
        let w = (max_label as u32 * 8 + 2 * MENU_PAD_X + 2).max(MENU_MIN_W);
        let x = title_x.min((self.screen_width - w as i32).max(0)).max(0);
        let taskbar_y = self.screen_height - theme.taskbar_h as i32;
        let max_rows = ((taskbar_y - menu_y).max(0) as u32 / MENU_ROW_H).max(1) as usize;
        if items.len() > max_rows {
            items.truncate(max_rows);
        }
        let h = items.len() as u32 * MENU_ROW_H + 2;
        let y = if menu_y + h as i32 <= taskbar_y {
            menu_y
        } else {
            (window_top - h as i32).max(0)
        };
        self.focus_window(index);
        self.menu = Some(Menu {
            x,
            y,
            w,
            h,
            items,
            hover: None,
            source: MenuSource::Window {
                window: handle,
                menu: menu_index,
            },
            submenu: None,
            submenu_parent: None,
        });
        self.dirty = true;
    }

    /// App entry display name, or its id when the name is empty.
    pub(super) fn  app_label(&self, index: usize) -> Vec<u8> {
        let app = &self.apps[index];
        if app.name.is_empty() {
            app.id.clone()
        } else {
            app.name.clone()
        }
    }

    /// Icon pixel bytes of a menu item that launches an app.
    pub(super) fn  menu_item_icon(&self, action: Option<MenuAction>) -> Option<&[u8]> {
        match action {
            Some(MenuAction::LaunchApp(index)) => {
                self.apps.get(index).and_then(|app| app.icon.as_deref())
            }
            _ => None,
        }
    }

    /// Width of one menu item box, including an icon and a submenu arrow.
    pub(super) fn  menu_item_width(&self, item: &MenuItem) -> u32 {
        let mut w = text_cells(&item.label) as u32 * 8 + 2 * MENU_PAD_X + 2;
        if self.menu_item_icon(item.action).is_some() {
            w += MENU_ICON_W;
        }
        if !item.submenu.is_empty() {
            w += MENU_ARROW_W;
        }
        w
    }

    pub(super) fn  menu_width(&self, items: &[MenuItem]) -> u32 {
        items
            .iter()
            .map(|item| self.menu_item_width(item))
            .max()
            .unwrap_or(0)
            .max(MENU_MIN_W)
    }

    /// Top items of the `seVer` menu: one submenu per category that has apps,
    /// then Settings, About and Quit.
    pub(super) fn  sever_menu_items(&self) -> Vec<MenuItem> {
        let mut items = Vec::new();
        for category in 0..CATEGORY_COUNT as u8 {
            let submenu: Vec<MenuItem> = self
                .apps
                .iter()
                .enumerate()
                .filter(|(_, app)| app.category == category)
                .map(|(index, _)| MenuItem {
                    label: self.app_label(index),
                    action: Some(MenuAction::LaunchApp(index)),
                    submenu: Vec::new(),
                })
                .collect();
            if !submenu.is_empty() {
                items.push(MenuItem {
                    label: CATEGORY_NAMES[category as usize].to_vec(),
                    action: None,
                    submenu,
                });
            }
        }
        if self.apps.is_empty() {
            items.push(MenuItem {
                label: b"(no apps)".to_vec(),
                action: None,
                submenu: Vec::new(),
            });
        }
        let settings_index = self.apps.iter().position(|app| app.id == b"settings");
        items.push(MenuItem {
            label: b"Settings".to_vec(),
            action: settings_index.map(MenuAction::LaunchApp),
            submenu: Vec::new(),
        });
        items.push(MenuItem {
            label: b"About".to_vec(),
            action: Some(MenuAction::About),
            submenu: Vec::new(),
        });
        items.push(MenuItem {
            label: b"Quit".to_vec(),
            action: Some(MenuAction::Quit),
            submenu: Vec::new(),
        });
        items
    }

    /// Open the `seVer` menu above the `seVer` task bar button.
    pub(super) fn  open_sever_menu(&mut self) {
        let items = self.sever_menu_items();
        let w = self.menu_width(&items);
        let bar_y = self.screen_height - self.theme.taskbar_h as i32;
        let max_rows = ((bar_y.max(0) as u32) / MENU_ROW_H).max(1) as usize;
        let items = if items.len() > max_rows {
            items.into_iter().take(max_rows).collect()
        } else {
            items
        };
        let h = items.len() as u32 * MENU_ROW_H + 2;
        let x = TASKBAR_PAD;
        let y = (bar_y - h as i32).max(0);
        self.menu = Some(Menu {
            x,
            y,
            w,
            h,
            items,
            hover: None,
            source: MenuSource::Apps,
            submenu: None,
            submenu_parent: None,
        });
        self.dirty = true;
    }

    /// Open the submenu of main item `parent_index`, or keep the open one.
    pub(super) fn  open_submenu(&mut self, parent_index: usize) {
        let Some(menu) = &self.menu else {
            return;
        };
        let Some(item) = menu.items.get(parent_index) else {
            return;
        };
        if item.submenu.is_empty() {
            return;
        }
        if menu.submenu_parent == Some(parent_index) && menu.submenu.is_some() {
            return;
        }
        let items = item.submenu.clone();
        let w = self.menu_width(&items);
        let h = items.len() as u32 * MENU_ROW_H + 2;
        let bar_y = self.screen_height - self.theme.taskbar_h as i32;
        let mut x = menu.x + menu.w as i32;
        if x + w as i32 > self.screen_width {
            x = (menu.x - w as i32).max(0);
        }
        let mut y = menu.y + 1 + parent_index as i32 * MENU_ROW_H as i32;
        if y + h as i32 > bar_y {
            y = (bar_y - h as i32).max(menu.y);
        }
        let source = menu.source;
        let mut submenu = Menu {
            x,
            y,
            w,
            h,
            items,
            hover: None,
            source,
            submenu: None,
            submenu_parent: None,
        };
        submenu.hover = submenu.items.iter().position(|item| item.action.is_some());
        if let Some(menu) = self.menu.as_mut() {
            menu.hover = Some(parent_index);
            menu.submenu_parent = Some(parent_index);
            menu.submenu = Some(Box::new(submenu));
        }
        self.dirty = true;
    }

    pub(super) fn  close_submenu(&mut self) {
        if let Some(menu) = self.menu.as_mut() {
            if menu.submenu.take().is_some() {
                self.dirty = true;
            }
            menu.submenu_parent = None;
        }
    }

    /// Row under a screen point in menu `menu`, or `None`.
    pub(super) fn  menu_rect_item_at(menu: &Menu, mx: i32, my: i32) -> Option<usize> {
        if mx < menu.x
            || mx >= menu.x + menu.w as i32
            || my < menu.y
            || my >= menu.y + menu.h as i32
        {
            return None;
        }
        if my < menu.y + 1 || my >= menu.y + menu.h as i32 - 1 {
            return None;
        }
        let row = ((my - (menu.y + 1)) as u32 / MENU_ROW_H) as usize;
        if row < menu.items.len() {
            Some(row)
        } else {
            None
        }
    }

    pub(super) fn  submenu_item_at(&self, mx: i32, my: i32) -> Option<usize> {
        let menu = self.menu.as_ref()?;
        let submenu = menu.submenu.as_ref()?;
        Self::menu_rect_item_at(submenu, mx, my)
    }

    pub(super) fn  menu_item_at(&self, mx: i32, my: i32) -> Option<usize> {
        let menu = self.menu.as_ref()?;
        Self::menu_rect_item_at(menu, mx, my)
    }

    pub(super) fn  update_menu_hover(&mut self, mx: i32, my: i32) {
        let Some(menu) = &self.menu else {
            return;
        };
        if let Some(sub) = &menu.submenu {
            if let Some(row) = Self::menu_rect_item_at(sub, mx, my) {
                let changed = sub.hover != Some(row);
                if let Some(sub) = self.menu.as_mut().and_then(|menu| menu.submenu.as_mut()) {
                    sub.hover = Some(row);
                }
                if changed {
                    self.dirty = true;
                }
                return;
            }
        }
        let hover = self.menu_item_at(mx, my);
        let current_parent = self.menu.as_ref().and_then(|menu| menu.submenu_parent);
        let wants_submenu = hover
            .map(|index| {
                self.menu
                    .as_ref()
                    .map(|menu| !menu.items[index].submenu.is_empty())
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        if let Some(menu) = self.menu.as_mut() {
            if menu.hover != hover {
                menu.hover = hover;
                self.dirty = true;
            }
        }
        if wants_submenu {
            if current_parent != hover {
                if let Some(index) = hover {
                    self.open_submenu(index);
                }
            }
        } else if current_parent.is_some() {
            self.close_submenu();
        }
    }

    pub(super) fn  invoke_menu_action(&mut self, action: MenuAction, bus: &mut Bus, event_addr: u32) {
        match action {
            MenuAction::LaunchApp(index) => self.launch_app(index, bus, event_addr),
            MenuAction::WindowItem { window, id } => {
                push_event(bus, event_addr, window, [WINDOW_EVENT_MENU, id, 0, 0]);
            }
            MenuAction::About => {
                self.notice = Some(Notice {
                    kind: NoticeKind::About,
                    focus: 0,
                });
                self.dirty = true;
            }
            MenuAction::Quit => {
                self.notice = Some(Notice {
                    kind: NoticeKind::QuitConfirm,
                    focus: 1,
                });
                self.dirty = true;
            }
        }
    }

    /// Send an app launch to the kernel and remember it as recent.
    pub(super) fn  launch_app(&mut self, index: usize, bus: &mut Bus, event_addr: u32) {
        let Some(app) = self.apps.get(index) else {
            return;
        };
        let id = app.id.clone();
        self.recent.retain(|recent| recent != &id);
        self.recent.insert(0, id);
        self.recent.truncate(RECENT_MAX);
        push_event(
            bus,
            event_addr,
            0,
            [system_event::APP_LAUNCH, index as u32, 0, 0],
        );
        self.dirty = true;
    }

    /// Apply one key to the open menu. Returns true (all keys are consumed
    /// while a menu is open).
    pub(super) fn  handle_menu_key(&mut self, event: u32, bus: &mut Bus, event_addr: u32) -> bool {
        if self.menu.is_none() {
            return false;
        }
        if event_flags(event) & key_flag::RELEASED != 0 {
            return true;
        }
        let code = event_code(event);
        let character = event_character(event);
        if code == key_code::ESCAPE {
            if self
                .menu
                .as_ref()
                .is_some_and(|menu| menu.submenu.is_some())
            {
                self.close_submenu();
            } else {
                self.menu = None;
                self.dirty = true;
            }
            return true;
        }
        if code == key_code::RIGHT {
            if self
                .menu
                .as_ref()
                .is_some_and(|menu| menu.submenu.is_none())
            {
                if let Some(index) = self.menu.as_ref().and_then(|menu| menu.hover) {
                    self.open_submenu(index);
                }
            }
            return true;
        }
        if code == key_code::LEFT {
            if self
                .menu
                .as_ref()
                .is_some_and(|menu| menu.submenu.is_some())
            {
                self.close_submenu();
            }
            return true;
        }
        if code == key_code::DOWN || code == key_code::UP {
            let submenu_open = self
                .menu
                .as_ref()
                .is_some_and(|menu| menu.submenu.is_some());
            let items: &[MenuItem] = if submenu_open {
                self.menu
                    .as_ref()
                    .and_then(|menu| menu.submenu.as_ref())
                    .map(|sub| sub.items.as_slice())
                    .unwrap_or(&[])
            } else {
                self.menu
                    .as_ref()
                    .map(|menu| menu.items.as_slice())
                    .unwrap_or(&[])
            };
            let actionable: Vec<usize> = items
                .iter()
                .enumerate()
                .filter(|(_, item)| item.action.is_some() || !item.submenu.is_empty())
                .map(|(index, _)| index)
                .collect();
            if !actionable.is_empty() {
                if submenu_open {
                    if let Some(sub) = self.menu.as_mut().and_then(|menu| menu.submenu.as_mut()) {
                        let current = sub
                            .hover
                            .and_then(|hover| actionable.iter().position(|&index| index == hover));
                        let next = match (current, code) {
                            (Some(pos), key_code::DOWN) => (pos + 1) % actionable.len(),
                            (Some(pos), _) => (pos + actionable.len() - 1) % actionable.len(),
                            (None, key_code::DOWN) => 0,
                            (None, _) => actionable.len() - 1,
                        };
                        sub.hover = Some(actionable[next]);
                        self.dirty = true;
                    }
                } else if let Some(menu) = self.menu.as_mut() {
                    let current = menu
                        .hover
                        .and_then(|hover| actionable.iter().position(|&index| index == hover));
                    let next = match (current, code) {
                        (Some(pos), key_code::DOWN) => (pos + 1) % actionable.len(),
                        (Some(pos), _) => (pos + actionable.len() - 1) % actionable.len(),
                        (None, key_code::DOWN) => 0,
                        (None, _) => actionable.len() - 1,
                    };
                    menu.hover = Some(actionable[next]);
                    if menu.items[actionable[next]].submenu.is_empty() {
                        menu.submenu = None;
                        menu.submenu_parent = None;
                    }
                    self.dirty = true;
                }
            }
            return true;
        }
        if code == key_code::ENTER || character == b' ' as u32 {
            let action = match self.menu.as_ref() {
                Some(menu) => {
                    if let Some(sub) = menu.submenu.as_ref() {
                        sub.hover
                            .and_then(|hover| sub.items.get(hover))
                            .and_then(|item| item.action)
                    } else {
                        menu.hover
                            .and_then(|hover| menu.items.get(hover))
                            .and_then(|item| item.action)
                    }
                }
                None => None,
            };
            if let Some(action) = action {
                self.menu = None;
                self.dirty = true;
                self.invoke_menu_action(action, bus, event_addr);
            }
        }
        true
    }

    /// Toggle the launcher overlay. It starts with an empty filter.
    pub fn toggle_launcher(&mut self) {
        if self.pending_perm.is_some() {
            return;
        }
        if self.launcher.is_some() {
            self.launcher = None;
        } else {
            self.menu = None;
            self.notice = None;
            self.launcher = Some(Launcher {
                query: Vec::new(),
                selected: 0,
                scroll: 0,
            });
        }
        self.dirty = true;
    }

    /// True once after the host UI asked the runner to exit.
    pub fn take_exit_request(&mut self) -> bool {
        std::mem::take(&mut self.exit_requested)
    }

    /// Time left until the Quit grace period ends, or `None`.
    pub fn quit_wait(&self, now: Instant) -> Option<Duration> {
        self.quit_deadline
            .map(|deadline| deadline.saturating_duration_since(now))
    }

    /// Start graceful Quit: ask every open window to close, then exit at once
    /// when no window is open or after the grace period.
    pub(super) fn  start_quit(&mut self, bus: &mut Bus, event_addr: u32) {
        self.menu = None;
        self.launcher = None;
        if self.quit_deadline.is_some() {
            return;
        }
        let mut any = false;
        for index in 0..MAX_WINDOWS {
            if self.windows[index].open {
                any = true;
                let handle = self.windows[index].handle;
                push_event(bus, event_addr, handle, [WINDOW_EVENT_CLOSE, 0, 0, 0]);
            }
        }
        if !any {
            self.exit_requested = true;
        }
        self.quit_deadline = Some(Instant::now() + Duration::from_millis(QUIT_GRACE_MS));
        self.dirty = true;
    }

    /// Exit when all windows closed after Quit, or force-close them at the
    /// deadline.
    pub(super) fn  poll_quit(&mut self, now: Instant) {
        let Some(deadline) = self.quit_deadline else {
            return;
        };
        if self.exit_requested {
            self.quit_deadline = None;
            return;
        }
        let any_open = self.windows.iter().any(|window| window.open);
        if !any_open {
            self.exit_requested = true;
            self.quit_deadline = None;
            return;
        }
        if now < deadline {
            return;
        }
        for window in self.windows.iter_mut() {
            window.open = false;
        }
        self.dialogs.clear();
        self.file_dialogs.clear();
        self.file_dialog_paths.clear();
        self.lists.clear();
        self.scrolls.clear();
        self.text_areas.clear();
        self.focused = 0;
        self.menu = None;
        self.launcher = None;
        self.notice = None;
        self.pending_perm = None;
        self.perm_answered = None;
        self.exit_requested = true;
        self.quit_deadline = None;
        self.dirty = true;
    }
}
