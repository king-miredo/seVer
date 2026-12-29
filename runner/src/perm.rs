//! App capability checks in the host bridge.
//!
//! The host maps the guest app table index to an app id and checks the
//! capabilities the app holds. Trusted stock app ids hold every capability.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use sver_vm::FileGuard;
use sver_vm::app::perm;
use sver_vm::syscall::ERR_DENIED;

/// Stock app ids that hold every capability with no answer needed.
pub const TRUSTED: [&[u8]; 8] = [
    b"balls",
    b"breakout",
    b"controls",
    b"editor",
    b"files",
    b"monitor",
    b"settings",
    b"shell",
];

/// True when `app_id` is a trusted stock app id.
pub fn is_trusted(app_id: &[u8]) -> bool {
    TRUSTED.iter().any(|&id| id == app_id)
}

/// Capabilities a host file operation needs for `app_id`.
///
/// Volume paths need `files`. The shared `host` folder needs `share`, and
/// `host/apps` needs `share` and `install`. A write under `apps/` outside the
/// app's own `apps/<id>/files/` folder needs `install` too.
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
        let mut prefix = Vec::with_capacity(app_id.len() + 12);
        prefix.extend_from_slice(b"apps/");
        prefix.extend_from_slice(app_id);
        prefix.extend_from_slice(b"/files/");
        if !bytes.starts_with(&prefix) {
            required |= perm::INSTALL;
        }
    }
    required
}

/// Capability answers for apps and the checks built on them.
pub struct Permissions {
    /// Stored answers from the `permissions` file: app id -> granted bits.
    answers: HashMap<Vec<u8>, u32>,
}

impl Permissions {
    pub fn new() -> Self {
        Self {
            answers: HashMap::new(),
        }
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
    /// `ERR_DENIED`.
    pub fn check_file(&self, app_id: &[u8], write: bool, path: &str) -> u32 {
        let required = file_required(app_id, write, path);
        self.check(app_id, required)
    }
}

/// Shared handle to the permission table for the VM file bridge.
pub struct SharedPermissions(pub Rc<RefCell<Permissions>>);

impl FileGuard for SharedPermissions {
    fn check_file(&mut self, app_id: &[u8], _requested: u32, write: bool, path: &str) -> u32 {
        self.0.borrow().check_file(app_id, write, path)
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
        permissions.set_answer(b"demo", 0);
        assert_eq!(permissions.granted(b"demo"), 0);
    }

    #[test]
    fn file_rule_checks_areas_and_own_files_folder() {
        assert_eq!(file_required(b"demo", false, "notes.txt"), perm::FILES);
        assert_eq!(file_required(b"demo", true, "notes.txt"), perm::FILES);
        assert_eq!(
            file_required(b"demo", false, "apps/demo/manifest"),
            perm::FILES
        );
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
