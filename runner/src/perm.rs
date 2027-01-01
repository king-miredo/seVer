//! App capability checks in the host bridge.
//!
//! The host maps the guest app table index to an app id and checks the
//! capabilities the app holds. Trusted stock app ids hold every capability.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use sver_vm::app::{APP_ID_MAX, PERMISSIONS_FILE, PERMISSIONS_MAX, perm};
use sver_vm::settings::network_enabled;
use sver_vm::syscall::ERR_DENIED;
use sver_vm::{FileDecision, FileGuard, NetDecision, NetGuard};

/// Stock app ids that hold every capability with no answer needed.
pub const TRUSTED: [&[u8]; 10] = [
    b"balls",
    b"breakout",
    b"controls",
    b"draw",
    b"editor",
    b"files",
    b"monitor",
    b"settings",
    b"shell",
    b"theme-edit",
];

/// True when `app_id` is a trusted stock app id.
pub fn is_trusted(app_id: &[u8]) -> bool {
    TRUSTED.iter().any(|&id| id == app_id)
}

/// Root files that only trusted stock apps may read or write. Add future
/// host-owned root files to this list.
pub const SYSTEM_FILES: [&[u8]; 1] = [PERMISSIONS_FILE.as_bytes()];

/// True when `path` names a system file at the volume root.
pub fn is_system_file(path: &str) -> bool {
    SYSTEM_FILES.iter().any(|&name| path.as_bytes() == name)
}

/// Capability names of `bits` for messages, joined with `, `.
pub fn names(bits: u32) -> String {
    let mut out = String::new();
    for (index, &name) in perm::NAMES.iter().enumerate() {
        if bits & (1 << index) != 0 {
            if !out.is_empty() {
                out.push_str(", ");
            }
            out.push_str(&String::from_utf8_lossy(name));
        }
    }
    out
}

/// Capability names of `bits` in `permissions` file format (no spaces).
pub fn file_names(bits: u32) -> String {
    names(bits).replace(", ", ",")
}

/// Capabilities a host file operation needs for `app_id`.
///
/// Volume paths need `files`. The shared `host` folder needs `share`, and
/// `host/apps` needs `share` and `install`. A write under `apps/` outside the
/// app's own `apps/<id>/files/` folder needs `install` too. System files are
/// not handled here: only trusted apps may touch them.
pub fn file_required(app_id: &[u8], write: bool, path: &str) -> u32 {
    let bytes = path.as_bytes();
    if bytes == b"host" || bytes.starts_with(b"host/") {
        let mut required = perm::SHARE;
        if bytes == b"host/apps" || bytes.starts_with(b"host/apps/") {
            required |= perm::INSTALL;
        }
        return required;
    }
    let mut required = perm::FILES;
    if write && (bytes == b"apps" || bytes.starts_with(b"apps/")) {
        let mut own = Vec::with_capacity(app_id.len() + 12);
        own.extend_from_slice(b"apps/");
        own.extend_from_slice(app_id);
        own.extend_from_slice(b"/files");
        let own_files = bytes == own.as_slice()
            || (bytes.starts_with(&own) && bytes.get(own.len()) == Some(&b'/'));
        if !own_files {
            required |= perm::INSTALL;
        }
    }
    required
}

/// Parse the `permissions` answers file. One line per app:
/// `<app-id>=<comma list>`. Blank lines are ignored. A bad file gives no
/// answers.
pub fn parse_answers(bytes: &[u8]) -> HashMap<Vec<u8>, u32> {
    let mut answers = HashMap::new();
    if bytes.len() > PERMISSIONS_MAX {
        return answers;
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return answers;
    };
    for raw in text.split('\n') {
        let line = raw.trim_matches(|c| c == ' ' || c == '\t' || c == '\r');
        if line.is_empty() {
            continue;
        }
        let Some((id, value)) = line.split_once('=') else {
            return HashMap::new();
        };
        let id = id.trim_matches(|c| c == ' ' || c == '\t');
        let value = value.trim_matches(|c| c == ' ' || c == '\t');
        let id_bytes = id.as_bytes();
        if id_bytes.is_empty()
            || id_bytes.len() > APP_ID_MAX
            || id_bytes == b"."
            || id_bytes == b".."
            || id_bytes.contains(&b'/')
            || id_bytes.contains(&0)
        {
            return HashMap::new();
        }
        let Some(bits) = perm::parse(value.as_bytes()) else {
            return HashMap::new();
        };
        if answers.contains_key(id_bytes) {
            return HashMap::new();
        }
        answers.insert(id_bytes.to_vec(), bits);
    }
    answers
}

/// Capability answers for apps and the checks built on them.
pub struct Permissions {
    /// Stored answers: app id -> granted bits. An entry with 0 bits is a
    /// stored Deny.
    answers: HashMap<Vec<u8>, u32>,
    /// Last `permissions` file bytes passed to `load`.
    last_file: Option<Vec<u8>>,
}

impl Permissions {
    pub fn new() -> Self {
        Self {
            answers: HashMap::new(),
            last_file: None,
        }
    }

    /// Take the current `permissions` file bytes. When they differ from the
    /// last bytes, replace the answers with the parsed file. A missing or bad
    /// file gives no answers. Equal bytes keep in-memory answers, so a prompt
    /// answer still works when the volume cannot be written.
    pub fn load(&mut self, bytes: &[u8]) {
        if self.last_file.as_deref() == Some(bytes) {
            return;
        }
        self.last_file = Some(bytes.to_vec());
        self.answers = parse_answers(bytes);
    }

    /// Capabilities an app holds: trusted ids hold all, others their answer.
    pub fn granted(&self, app_id: &[u8]) -> u32 {
        if is_trusted(app_id) {
            perm::ALL
        } else {
            self.answers.get(app_id).copied().unwrap_or(0)
        }
    }

    /// Store an answer for `app_id`. Bits above the known capabilities are
    /// dropped.
    pub fn set_answer(&mut self, app_id: &[u8], bits: u32) {
        self.answers.insert(app_id.to_vec(), bits & perm::ALL);
    }

    /// True when the app has a stored Allow or Deny answer.
    pub fn has_answer(&self, app_id: &[u8]) -> bool {
        self.answers.contains_key(app_id)
    }

    /// True when a protected call by an untrusted app must ask the user
    /// first: the app has no answer yet and asks for at least one capability.
    pub fn needs_prompt(&self, app_id: &[u8], requested: u32) -> bool {
        !is_trusted(app_id) && requested != 0 && !self.answers.contains_key(app_id)
    }

    /// File contents with every stored answer, sorted by app id. A stored
    /// empty list writes `id=` and means denied.
    pub fn file_text(&self) -> Vec<u8> {
        let mut ids: Vec<&Vec<u8>> = self.answers.keys().collect();
        ids.sort();
        let mut out = String::new();
        for id in ids {
            out.push_str(&String::from_utf8_lossy(id));
            out.push('=');
            out.push_str(&file_names(self.answers[id]));
            out.push('\n');
        }
        out.into_bytes()
    }

    /// True when the app holds every bit in `required`.
    pub fn allows(&self, app_id: &[u8], required: u32) -> bool {
        self.granted(app_id) & required == required
    }

    /// Check a capability bit for an app. Returns 0 or `ERR_DENIED`.
    pub fn check(&self, app_id: &[u8], bit: u32) -> u32 {
        if self.allows(app_id, bit) {
            0
        } else {
            ERR_DENIED
        }
    }

    /// Check a path-based host file operation for an app. Returns 0 or
    /// `ERR_DENIED`. A system file is denied for every untrusted app.
    pub fn check_file(&self, app_id: &[u8], write: bool, path: &str) -> u32 {
        if is_system_file(path) && !is_trusted(app_id) {
            return ERR_DENIED;
        }
        let required = file_required(app_id, write, path);
        self.check(app_id, required)
    }
}

/// Shared handle to the permission table for the VM file bridge.
pub struct SharedPermissions(pub Rc<RefCell<Permissions>>);

impl FileGuard for SharedPermissions {
    fn check_file(
        &mut self,
        app_id: &[u8],
        requested: u32,
        write: bool,
        path: &str,
        answers: &[u8],
    ) -> FileDecision {
        let mut permissions = self.0.borrow_mut();
        permissions.load(answers);
        if is_system_file(path) && !is_trusted(app_id) {
            return FileDecision::Deny;
        }
        let required = file_required(app_id, write, path);
        if permissions.allows(app_id, required) {
            FileDecision::Allow
        } else if permissions.needs_prompt(app_id, requested & required) {
            FileDecision::Ask
        } else {
            FileDecision::Deny
        }
    }

    fn visible(&mut self, app_id: &[u8], path: &str) -> bool {
        !is_system_file(path) || is_trusted(app_id)
    }
}

impl NetGuard for SharedPermissions {
    fn check_network(
        &mut self,
        app_id: &[u8],
        requested: u32,
        answers: &[u8],
        settings: &[u8],
    ) -> NetDecision {
        if !network_enabled(settings) {
            return NetDecision::Deny;
        }
        let mut permissions = self.0.borrow_mut();
        permissions.load(answers);
        if permissions.allows(app_id, perm::NETWORK) {
            NetDecision::Allow
        } else if permissions.needs_prompt(app_id, requested & perm::NETWORK) {
            NetDecision::Ask
        } else {
            NetDecision::Deny
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trusted_ids_hold_every_capability() {
        for id in TRUSTED {
            assert!(is_trusted(id));
            let permissions = Permissions::new();
            assert_eq!(permissions.granted(id), perm::ALL);
            assert_eq!(permissions.check(id, perm::CLIPBOARD), 0);
            assert_eq!(permissions.check(id, perm::INSTALL), 0);
            assert!(!permissions.needs_prompt(id, perm::CLIPBOARD));
        }
        assert!(!is_trusted(b"demo"));
    }

    #[test]
    fn untrusted_apps_start_with_nothing() {
        let mut permissions = Permissions::new();
        assert_eq!(permissions.granted(b"demo"), 0);
        assert_eq!(permissions.check(b"demo", perm::FILES), ERR_DENIED);
        assert_eq!(
            permissions.check_file(b"demo", false, "notes.txt"),
            ERR_DENIED
        );
        permissions.set_answer(b"demo", perm::FILES | perm::CLIPBOARD | 0x8000_0000);
        assert_eq!(permissions.granted(b"demo"), perm::FILES | perm::CLIPBOARD);
        assert_eq!(permissions.check(b"demo", perm::FILES), 0);
        assert_eq!(permissions.check(b"demo", perm::CLIPBOARD), 0);
        assert_eq!(permissions.check(b"demo", perm::SHARE), ERR_DENIED);
        assert!(permissions.has_answer(b"demo"));
        permissions.set_answer(b"demo", 0);
        assert_eq!(permissions.granted(b"demo"), 0);
        assert!(permissions.has_answer(b"demo"));
    }

    #[test]
    fn prompt_is_needed_only_for_untrusted_apps_without_answers() {
        let mut permissions = Permissions::new();
        assert!(permissions.needs_prompt(b"demo", perm::CLIPBOARD));
        assert!(!permissions.needs_prompt(b"demo", 0));
        assert!(permissions.needs_prompt(b"demo", perm::FILES | perm::SHARE));
        permissions.set_answer(b"demo", 0);
        assert!(!permissions.needs_prompt(b"demo", perm::CLIPBOARD));
        permissions.set_answer(b"other", perm::SHARE);
        assert!(permissions.needs_prompt(b"demo2", perm::FILES));
        assert!(!permissions.needs_prompt(b"other", perm::SHARE));
        assert!(permissions.needs_prompt(b"empty", 0) == false);
    }

    #[test]
    fn answers_file_parses_and_rejects_bad_input() {
        let answers = parse_answers(b"demo=files,clipboard\nother=\n\n");
        assert_eq!(answers.len(), 2);
        assert_eq!(
            answers.get(&b"demo".to_vec()),
            Some(&(perm::FILES | perm::CLIPBOARD))
        );
        assert_eq!(answers.get(&b"other".to_vec()), Some(&0));
        assert!(parse_answers(b"demo=bogus\n").is_empty());
        assert!(parse_answers(b"demo\n").is_empty());
        assert!(parse_answers(b"demo=files\ndemo=sound\n").is_empty());
        assert!(parse_answers(b"=files\n").is_empty());
        assert!(parse_answers(b"dir/demo=files\n").is_empty());
        assert!(parse_answers(b"..=files\n").is_empty());
        assert!(parse_answers(b"demo=files, share\n").is_empty());
        let long = format!("demo={}\n", "files,".repeat(PERMISSIONS_MAX / 6 + 1));
        assert!(parse_answers(long.as_bytes()).is_empty());
        assert_eq!(parse_answers(b"").len(), 0);
    }

    #[test]
    fn load_reads_each_file_version_once_and_formats_answers() {
        let mut permissions = Permissions::new();
        permissions.load(b"demo=files\n");
        assert!(permissions.allows(b"demo", perm::FILES));
        permissions.set_answer(b"demo", perm::FILES | perm::SHARE);
        // The same file bytes keep the in-memory answer.
        permissions.load(b"demo=files\n");
        assert!(permissions.allows(b"demo", perm::SHARE));
        // New bytes replace the answers.
        permissions.load(b"demo=files\nother=sound\n");
        assert!(!permissions.allows(b"demo", perm::SHARE));
        assert!(permissions.allows(b"other", perm::SOUND));
        permissions.set_answer(b"denied", 0);
        assert_eq!(
            String::from_utf8(permissions.file_text()).unwrap(),
            "demo=files\ndenied=\nother=sound\n"
        );
        permissions.load(b"bad\n");
        assert!(!permissions.allows(b"demo", perm::FILES));
        assert!(!permissions.has_answer(b"denied"));
    }

    #[test]
    fn names_join_and_round_trip_through_the_file_format() {
        assert_eq!(names(0), "");
        assert_eq!(names(perm::FILES | perm::CLIPBOARD), "files, clipboard");
        assert_eq!(file_names(perm::FILES | perm::CLIPBOARD), "files,clipboard");
        assert_eq!(
            perm::parse(file_names(perm::ALL).as_bytes()),
            Some(perm::ALL)
        );
    }

    #[test]
    fn file_rule_checks_areas_and_own_files_folder() {
        assert_eq!(file_required(b"demo", false, "notes.txt"), perm::FILES);
        assert_eq!(file_required(b"demo", true, "notes.txt"), perm::FILES);
        assert_eq!(
            file_required(b"demo", false, "apps/demo/manifest"),
            perm::FILES
        );
        assert_eq!(file_required(b"demo", true, "apps/demo/files"), perm::FILES);
        assert_eq!(
            file_required(b"demo", true, "apps/demo/files/note.txt"),
            perm::FILES
        );
        assert_eq!(
            file_required(b"demo", true, "apps/demo/filesx/note.txt"),
            perm::FILES | perm::INSTALL
        );
        assert_eq!(
            file_required(b"demo", true, "apps/demo/other/note.txt"),
            perm::FILES | perm::INSTALL
        );
        assert_eq!(
            file_required(b"demo", true, "apps/other/files/note.txt"),
            perm::FILES | perm::INSTALL
        );
        assert_eq!(
            file_required(b"demo", false, "apps/other/files/note.txt"),
            perm::FILES
        );
        assert_eq!(file_required(b"demo", false, "host"), perm::SHARE);
        assert_eq!(file_required(b"demo", true, "host/notes.txt"), perm::SHARE);
        assert_eq!(
            file_required(b"demo", false, "host/apps"),
            perm::SHARE | perm::INSTALL
        );
        assert_eq!(
            file_required(b"demo", true, "host/apps/demo/files/x"),
            perm::SHARE | perm::INSTALL
        );
        assert_eq!(file_required(b"demo", false, "hostapps"), perm::FILES);
    }

    #[test]
    fn system_files_are_for_trusted_apps_only() {
        assert!(is_system_file("permissions"));
        assert!(!is_system_file("permissions/notes.txt"));
        assert!(!is_system_file("apps/permissions"));
        assert!(!is_system_file("host/permissions"));
        assert!(!is_system_file("notes.txt"));
        let mut permissions = Permissions::new();
        permissions.set_answer(b"demo", perm::ALL);
        assert_eq!(
            permissions.check_file(b"demo", false, "permissions"),
            ERR_DENIED
        );
        assert_eq!(
            permissions.check_file(b"demo", true, "permissions"),
            ERR_DENIED
        );
        assert_eq!(permissions.check_file(b"settings", true, "permissions"), 0);
        assert_eq!(permissions.check_file(b"demo", false, "notes.txt"), 0);

        let mut guard = SharedPermissions(Rc::new(RefCell::new(Permissions::new())));
        let all = b"demo=files,share,clipboard,network,sound,install\n";
        // No prompt and no allow, even with every capability.
        assert_eq!(
            guard.check_file(b"demo", perm::FILES, false, "permissions", b""),
            FileDecision::Deny
        );
        assert_eq!(
            guard.check_file(b"demo", perm::ALL, true, "permissions", all),
            FileDecision::Deny
        );
        assert_eq!(
            guard.check_file(b"settings", perm::ALL, true, "permissions", b""),
            FileDecision::Allow
        );
        assert_eq!(
            guard.check_file(b"demo", perm::FILES, true, "notes.txt", b""),
            FileDecision::Ask
        );
        assert!(!guard.visible(b"demo", "permissions"));
        assert!(guard.visible(b"demo", "notes.txt"));
        assert!(guard.visible(b"settings", "permissions"));
    }

    #[test]
    fn network_guard_checks_the_switch_answers_and_trust() {
        let mut guard = SharedPermissions(Rc::new(RefCell::new(Permissions::new())));
        // Trusted apps pass with the default switch.
        assert_eq!(
            guard.check_network(b"settings", perm::NETWORK, b"", b""),
            NetDecision::Allow
        );
        // Untrusted apps with no answer must ask first.
        assert_eq!(
            guard.check_network(b"demo", perm::NETWORK, b"", b""),
            NetDecision::Ask
        );
        // An Allow answer passes; a Deny answer stays denied.
        assert_eq!(
            guard.check_network(b"demo", perm::NETWORK, b"demo=network\n", b""),
            NetDecision::Allow
        );
        assert_eq!(
            guard.check_network(b"demo", perm::NETWORK, b"demo=files\n", b""),
            NetDecision::Deny
        );
        assert_eq!(
            guard.check_network(b"demo", perm::NETWORK, b"demo=\n", b""),
            NetDecision::Deny
        );
        // An app that does not ask for network permission is denied.
        assert_eq!(
            guard.check_network(b"demo", perm::FILES, b"", b""),
            NetDecision::Deny
        );
        // The global switch denies even trusted apps and granted answers.
        assert_eq!(
            guard.check_network(b"settings", perm::NETWORK, b"", b"network=off\n"),
            NetDecision::Deny
        );
        assert_eq!(
            guard.check_network(b"demo", perm::NETWORK, b"demo=network\n", b"network=off\n"),
            NetDecision::Deny
        );
        // A bad switch value falls back to the default, which is on.
        assert_eq!(
            guard.check_network(b"settings", perm::NETWORK, b"", b"network=maybe\n"),
            NetDecision::Allow
        );
    }

    #[test]
    fn check_file_needs_every_required_bit() {
        let mut permissions = Permissions::new();
        permissions.set_answer(b"demo", perm::FILES);
        assert_eq!(
            permissions.check_file(b"demo", true, "apps/demo/a.txt"),
            ERR_DENIED
        );
        assert_eq!(
            permissions.check_file(b"demo", true, "apps/demo/files/a.txt"),
            0
        );
        assert_eq!(
            permissions.check_file(b"demo", true, "apps/demo/other.txt"),
            ERR_DENIED
        );
        assert_eq!(permissions.check_file(b"demo", false, "host/x"), ERR_DENIED);
        permissions.set_answer(b"demo", perm::SHARE);
        assert_eq!(permissions.check_file(b"demo", false, "host/x"), 0);
        assert_eq!(
            permissions.check_file(b"demo", false, "host/apps"),
            ERR_DENIED
        );
        permissions.set_answer(b"demo", perm::SHARE | perm::INSTALL);
        assert_eq!(permissions.check_file(b"demo", false, "host/apps"), 0);
        assert_eq!(permissions.check_file(b"demo", true, "host/apps/x"), 0);
        assert_eq!(
            permissions.check_file(b"demo", false, "notes.txt"),
            ERR_DENIED
        );
    }
}
