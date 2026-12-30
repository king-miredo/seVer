//! App project tools: `sver app new`, `build` and `install`.
//!
//! Source folders keep a `manifest` in the app root. The folder name is the
//! app id. Build output goes to `<app>/dist/apps/<id>/`, which is a valid
//! folder volume.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use sver_vm::app::{APP_ID_MAX, APP_NAME_MAX, CATEGORY_MAX, ICON_BYTES, MANIFEST_MAX, valid_icon};
use sver_vm::file::FILE_PATH_MAX;

use crate::image::ImageFiles;

const APP_LD: &str = include_str!("../../apps/app.ld");
const TEMPLATE_MAIN: &str = include_str!("../../sdk/template/main.rs");
const CARGO_CONFIG: &str = "[build]\ntarget = \"riscv32i-unknown-none-elf\"\n\n[target.riscv32i-unknown-none-elf]\nrustflags = [\n    \"-C\", \"relocation-model=static\",\n    \"-C\", \"link-arg=-Tapp.ld\",\n    \"-C\", \"link-arg=--gc-sections\",\n]\n";

struct SourceApp {
    root: PathBuf,
    id: String,
    manifest: Vec<u8>,
    entry: String,
    icon: Option<String>,
}

fn trim_line(raw: &str) -> &str {
    raw.trim_matches(|c| c == ' ' || c == '\t' || c == '\r')
}

fn valid_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= APP_ID_MAX
        && id != "."
        && id != ".."
        && !bytes.iter().any(|&byte| byte == b'/' || byte == 0)
}

fn valid_entry(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= FILE_PATH_MAX
        && name != "."
        && name != ".."
        && !bytes.iter().any(|&byte| byte == b'/' || byte == 0)
}

fn valid_category(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= CATEGORY_MAX
        && bytes
            .iter()
            .all(|&byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn parse_manifest(bytes: &[u8]) -> Result<(Vec<u8>, String, Option<String>), String> {
    if bytes.len() > MANIFEST_MAX {
        return Err(format!("manifest is larger than {MANIFEST_MAX} bytes"));
    }
    let text = core::str::from_utf8(bytes).map_err(|_| "manifest is not UTF-8".to_string())?;
    let mut have_name = false;
    let mut have_category = false;
    let mut have_perm = false;
    let mut entry = None;
    let mut icon = None;
    for raw in text.split('\n') {
        let line = trim_line(raw);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(format!("manifest line needs key=value: {line}"));
        };
        let key = trim_line(key);
        let value = trim_line(value);
        match key {
            "name" => {
                if have_name || value.is_empty() || value.len() > APP_NAME_MAX {
                    return Err("manifest name must be 1 to 31 bytes and used once".to_string());
                }
                have_name = true;
            }
            "entry" => {
                if entry.is_some() || !valid_entry(value) {
                    return Err("manifest entry is missing, invalid or repeated".to_string());
                }
                entry = Some(value.to_string());
            }
            "category" => {
                if have_category || !valid_category(value) {
                    return Err("manifest category is invalid or repeated".to_string());
                }
                have_category = true;
            }
            "icon" => {
                if icon.is_some() || !valid_entry(value) {
                    return Err("manifest icon is invalid or repeated".to_string());
                }
                icon = Some(value.to_string());
            }
            "perm" => {
                if have_perm || sver_vm::app::perm::parse(value.as_bytes()).is_none() {
                    return Err("manifest perm is invalid or repeated".to_string());
                }
                have_perm = true;
            }
            _ => return Err(format!("unknown manifest key: {key}")),
        }
    }
    if !have_name {
        return Err("manifest needs name and entry".to_string());
    }
    let entry = entry.ok_or_else(|| "manifest needs name and entry".to_string())?;
    Ok((bytes.to_vec(), entry, icon))
}

fn resolve_app(dir: &str) -> Result<SourceApp, String> {
    let root = fs::canonicalize(dir).map_err(|e| format!("cannot open app folder {dir}: {e}"))?;
    if !root.is_dir() {
        return Err(format!("not a folder: {dir}"));
    }
    let id = root
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("app folder needs a UTF-8 name: {dir}"))?
        .to_string();
    if !valid_id(&id) {
        return Err(format!("bad app id (folder name): {id}"));
    }
    let manifest_path = root.join("manifest");
    let manifest_bytes = fs::read(&manifest_path)
        .map_err(|e| format!("cannot read manifest in {}: {e}", root.display()))?;
    let (manifest, entry, icon) = parse_manifest(&manifest_bytes)?;
    Ok(SourceApp {
        root,
        id,
        manifest,
        entry,
        icon,
    })
}

fn default_sdk_path() -> Result<PathBuf, String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../sdk");
    fs::canonicalize(&path).map_err(|e| format!("cannot find SDK at {}: {e}", path.display()))
}

fn resolve_sdk_path(value: Option<&str>) -> Result<PathBuf, String> {
    match value {
        Some(path) => fs::canonicalize(path).map_err(|e| format!("cannot find SDK at {path}: {e}")),
        None => default_sdk_path(),
    }
}

fn new_id(id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err(format!("bad app folder name: {id}"));
    }
    if id.len() > APP_NAME_MAX {
        return Err(format!(
            "app folder name must be at most {APP_NAME_MAX} bytes: {id}"
        ));
    }
    if !id
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return Err(format!(
            "app folder name may use only ASCII letters, digits, - and _: {id}"
        ));
    }
    Ok(())
}

fn cargo_name(id: &str) -> String {
    let mut name: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if name.is_empty() {
        name.push_str("app");
    }
    if name.as_bytes()[0].is_ascii_digit() {
        name.insert_str(0, "app_");
    }
    name
}

fn replace_dir(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(format!("refusing to replace symlink: {}", path.display()));
            }
            if meta.is_dir() {
                fs::remove_dir_all(path)
                    .map_err(|e| format!("cannot remove {}: {e}", path.display()))?;
            } else {
                fs::remove_file(path)
                    .map_err(|e| format!("cannot remove {}: {e}", path.display()))?;
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("cannot inspect {}: {error}", path.display())),
    }
    Ok(())
}

fn write_new_app(dir: &str, sdk: &Path) -> Result<PathBuf, String> {
    let path = Path::new(dir);
    if fs::symlink_metadata(path).is_ok() {
        return Err(format!("already exists: {dir}"));
    }
    let id = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("app folder needs a name: {dir}"))?;
    new_id(id)?;
    let cargo = cargo_name(id);
    let title = &id[..id.len().min(APP_NAME_MAX)];
    let sdk_text = sdk
        .to_str()
        .ok_or_else(|| format!("SDK path is not UTF-8: {}", sdk.display()))?
        .replace('\\', "\\\\")
        .replace('"', "\\\"");

    fs::create_dir_all(path.join("src"))
        .and_then(|_| fs::create_dir_all(path.join(".cargo")))
        .map_err(|e| format!("cannot create {dir}: {e}"))?;
    let cargo_toml = format!(
        "[package]\nname = \"{cargo}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n\n[dependencies]\nsver-sdk = {{ path = \"{sdk_text}\" }}\n\n[profile.release]\nopt-level = \"s\"\nlto = true\npanic = \"abort\"\n"
    );
    fs::write(path.join("Cargo.toml"), cargo_toml)
        .map_err(|e| format!("cannot write Cargo.toml: {e}"))?;
    fs::write(path.join(".cargo/config.toml"), CARGO_CONFIG)
        .map_err(|e| format!("cannot write .cargo/config.toml: {e}"))?;
    fs::write(path.join("app.ld"), APP_LD).map_err(|e| format!("cannot write app.ld: {e}"))?;
    fs::write(
        path.join("manifest"),
        format!("name={title}\nentry={cargo}.elf\n"),
    )
    .map_err(|e| format!("cannot write manifest: {e}"))?;
    fs::write(
        path.join("src/main.rs"),
        TEMPLATE_MAIN.replace("__TITLE__", title),
    )
    .map_err(|e| format!("cannot write src/main.rs: {e}"))?;
    fs::canonicalize(path).map_err(|e| format!("cannot resolve {dir}: {e}"))
}

fn run_new(args: &[String]) -> Result<String, String> {
    let mut dir: Option<String> = None;
    let mut sdk_value: Option<String> = None;
    let mut index = 0usize;
    while index < args.len() {
        match args[index].as_str() {
            "--sdk" => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| "--sdk needs a path".to_string())?;
                if sdk_value.is_some() {
                    return Err("--sdk given more than once".to_string());
                }
                sdk_value = Some(value.clone());
            }
            arg if arg.starts_with('-') => return Err(format!("unknown app new option: {arg}")),
            arg => {
                if dir.is_some() {
                    return Err("usage: sver app new <dir> [--sdk <path>]".to_string());
                }
                dir = Some(arg.to_string());
            }
        }
        index += 1;
    }
    let dir = dir.ok_or_else(|| "usage: sver app new <dir> [--sdk <path>]".to_string())?;
    let sdk = resolve_sdk_path(sdk_value.as_deref())?;
    let root = write_new_app(&dir, &sdk)?;
    Ok(format!("created {}", root.display()))
}

fn json_string_after(line: &str, key: &str) -> Option<String> {
    let start = line.find(key)? + key.len();
    let mut chars = line[start..].chars();
    let mut value = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(value),
            '\\' => match chars.next()? {
                '"' => value.push('"'),
                '\\' => value.push('\\'),
                '/' => value.push('/'),
                'b' => value.push('\u{8}'),
                'f' => value.push('\u{c}'),
                'n' => value.push('\n'),
                'r' => value.push('\r'),
                't' => value.push('\t'),
                'u' => {
                    let mut code = 0u32;
                    for _ in 0..4 {
                        code = (code << 4) | chars.next()?.to_digit(16)?;
                    }
                    if (0xd800..=0xdbff).contains(&code) {
                        if chars.next()? != '\\' || chars.next()? != 'u' {
                            return None;
                        }
                        let mut low = 0u32;
                        for _ in 0..4 {
                            low = (low << 4) | chars.next()?.to_digit(16)?;
                        }
                        if !(0xdc00..=0xdfff).contains(&low) {
                            return None;
                        }
                        code = 0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00);
                    } else if (0xdc00..=0xdfff).contains(&code) {
                        return None;
                    }
                    value.push(char::from_u32(code)?);
                }
                _ => return None,
            },
            _ => value.push(c),
        }
    }
    None
}

fn find_executable(stdout: &str) -> Option<PathBuf> {
    let mut executable = None;
    for line in stdout.lines() {
        if !line.contains("\"reason\":\"compiler-artifact\"") {
            continue;
        }
        if let Some(path) = json_string_after(line, "\"executable\":\"") {
            executable = Some(PathBuf::from(path));
        }
    }
    executable
}

fn run_build(args: &[String]) -> Result<String, String> {
    let dir = match args {
        [] => ".".to_string(),
        [arg] if !arg.starts_with('-') => arg.clone(),
        [arg] if arg == "-h" || arg == "--help" => {
            return Ok("usage: sver app build [dir]".to_string());
        }
        _ => return Err("usage: sver app build [dir]".to_string()),
    };
    let app = resolve_app(&dir)?;
    let output = Command::new("cargo")
        .args([
            "build",
            "--release",
            "--target",
            "riscv32i-unknown-none-elf",
            "--message-format=json-render-diagnostics",
        ])
        .current_dir(&app.root)
        .output()
        .map_err(|e| format!("cannot run cargo: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        return Err(if detail.is_empty() {
            format!("cargo build failed with {}", output.status)
        } else {
            format!("cargo build failed:\n{detail}")
        });
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let executable =
        find_executable(&stdout).ok_or_else(|| "cargo did not report an executable".to_string())?;
    let executable = if executable.is_absolute() {
        executable
    } else {
        app.root.join(executable)
    };
    if !executable.is_file() {
        return Err(format!("built ELF not found: {}", executable.display()));
    }
    let dest = app.root.join("dist").join("apps").join(&app.id);
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    replace_dir(&dest)?;
    fs::create_dir_all(&dest).map_err(|e| format!("cannot create {}: {e}", dest.display()))?;
    fs::copy(&executable, dest.join(&app.entry))
        .map_err(|e| format!("cannot copy ELF to {}: {e}", dest.display()))?;
    fs::write(dest.join("manifest"), &app.manifest)
        .map_err(|e| format!("cannot write manifest to {}: {e}", dest.display()))?;
    if let Some(icon) = &app.icon {
        let icon_path = app.root.join(icon);
        let icon_bytes = fs::read(&icon_path)
            .map_err(|e| format!("cannot read icon {}: {e}", icon_path.display()))?;
        if !valid_icon(&icon_bytes) {
            return Err(format!(
                "icon {} is not a 16x16 SVI1 icon file of {ICON_BYTES} bytes",
                icon_path.display()
            ));
        }
        fs::write(dest.join(icon), &icon_bytes)
            .map_err(|e| format!("cannot copy icon to {}: {e}", dest.display()))?;
    }
    Ok(format!("built {} at {}", app.id, dest.display()))
}

const APP_EXTRA_FILES: [&str; 2] = ["LICENSE", "NOTICE"];

fn read_extra_files(root: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut extras = Vec::new();
    for name in APP_EXTRA_FILES {
        let path = root.join(name);
        match fs::read(&path) {
            Ok(bytes) => extras.push((name.to_string(), bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!("cannot read {name} in {}: {error}", root.display()));
            }
        }
    }
    Ok(extras)
}

fn run_install(args: &[String]) -> Result<String, String> {
    let mut folder: Option<String> = None;
    let mut image: Option<String> = None;
    let mut app_dir: Option<String> = None;
    let mut index = 0usize;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--folder" | "--image" => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| format!("{arg} needs a path"))?
                    .clone();
                if arg == "--folder" {
                    if image.is_some() || folder.is_some() {
                        return Err("use exactly one of --folder or --image".to_string());
                    }
                    folder = Some(value);
                } else {
                    if folder.is_some() || image.is_some() {
                        return Err("use exactly one of --folder or --image".to_string());
                    }
                    image = Some(value);
                }
            }
            "-h" | "--help" => {
                return Ok("usage: sver app install --folder <dir> [app-dir]\n       sver app install --image <file> [app-dir]".to_string());
            }
            option if option.starts_with('-') => {
                return Err(format!("unknown app install option: {option}"));
            }
            value => {
                if app_dir.is_some() {
                    return Err(
                        "usage: sver app install --folder <dir>|--image <file> [app-dir]"
                            .to_string(),
                    );
                }
                app_dir = Some(value.to_string());
            }
        }
        index += 1;
    }
    if folder.is_some() == image.is_some() {
        return Err("use one of --folder <dir> or --image <file>".to_string());
    }
    let app = resolve_app(app_dir.as_deref().unwrap_or("."))?;
    let built = app.root.join("dist").join("apps").join(&app.id);
    let elf_path = built.join(&app.entry);
    let elf = fs::read(&elf_path).map_err(|e| {
        format!(
            "cannot read built app {}: {e} (run sver app build first)",
            elf_path.display()
        )
    })?;
    let icon = match &app.icon {
        Some(name) => {
            let path = built.join(name);
            let bytes = fs::read(&path).map_err(|e| {
                format!(
                    "cannot read built icon {}: {e} (run sver app build first)",
                    path.display()
                )
            })?;
            Some((name.clone(), bytes))
        }
        None => None,
    };
    let extras = read_extra_files(&app.root)?;

    if let Some(volume) = folder {
        let volume_path = Path::new(&volume);
        let meta = fs::metadata(volume_path)
            .map_err(|e| format!("cannot open volume folder {volume}: {e}"))?;
        if !meta.is_dir() {
            return Err(format!("not a folder: {volume}"));
        }
        let dest = volume_path.join("apps").join(&app.id);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        replace_dir(&dest)?;
        fs::create_dir_all(&dest).map_err(|e| format!("cannot create {}: {e}", dest.display()))?;
        fs::write(dest.join("manifest"), &app.manifest)
            .map_err(|e| format!("cannot write manifest: {e}"))?;
        fs::write(dest.join(&app.entry), &elf)
            .map_err(|e| format!("cannot write {}: {e}", app.entry))?;
        if let Some((name, bytes)) = &icon {
            fs::write(dest.join(name), bytes)
                .map_err(|e| format!("cannot write icon {name}: {e}"))?;
        }
        for (name, bytes) in &extras {
            fs::write(dest.join(name), bytes)
                .map_err(|e| format!("cannot write {name}: {e}"))?;
        }
        return Ok(format!("installed {} into {}", app.id, volume));
    }

    let image_path = image.expect("checked one install target");
    let mut image = ImageFiles::open_or_create(&image_path)?;
    let icon_ref = icon
        .as_ref()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()));
    let extra_refs: Vec<(&str, &[u8])> = extras
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    image.install_app(&app.id, &app.entry, &app.manifest, &elf, icon_ref, &extra_refs)?;
    Ok(format!("installed {} into {}", app.id, image_path))
}

/// Run one `sver app` command. `args` are the words after `sver app`.
pub fn run_tool(args: &[String]) -> Result<String, String> {
    let Some(command) = args.first().map(String::as_str) else {
        return Err("missing app command (new, build, install)".to_string());
    };
    match command {
        "new" => run_new(&args[1..]),
        "build" => run_build(&args[1..]),
        "install" => run_install(&args[1..]),
        _ => Err(format!(
            "unknown app command: {command} (want new, build, install)"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use sver_vm::{HostFiles, app, file};

    static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

    struct TempPath {
        path: PathBuf,
    }

    impl TempPath {
        fn new(name: &str) -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "sver-app-test-{}-{}-{}",
                std::process::id(),
                id,
                name
            ));
            let _ = fs::remove_dir_all(&path);
            let _ = fs::remove_file(&path);
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempPath {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
            let _ = fs::remove_file(&self.path);
        }
    }

    #[test]
    fn manifest_validation_matches_the_kernel_rules() {
        assert_eq!(
            parse_manifest(b"name=Demo\nentry=demo.elf\n").unwrap().1,
            "demo.elf"
        );
        assert_eq!(
            parse_manifest(b"# comment\n name = Demo \r\nentry = demo.elf\n")
                .unwrap()
                .1,
            "demo.elf"
        );
        assert!(parse_manifest(b"name=Demo\n").is_err());
        assert!(parse_manifest(b"name=Demo\nentry=demo.elf\nname=Other\n").is_err());
        assert!(parse_manifest(b"name=Demo\nentry=dir/demo.elf\n").is_err());
        assert!(parse_manifest(b"name=Demo\nentry=demo.elf\nextra=1\n").is_err());
        assert!(parse_manifest(b"name=\nentry=demo.elf\n").is_err());
        assert!(parse_manifest(b"name=Demo\nentry=..\n").is_err());
        let long_name = format!("name={}\nentry=a.elf\n", "x".repeat(app::APP_NAME_MAX + 1));
        assert!(parse_manifest(long_name.as_bytes()).is_err());
        let long_manifest = vec![b'#'; app::MANIFEST_MAX + 1];
        assert!(parse_manifest(&long_manifest).is_err());
    }

    #[test]
    fn manifest_accepts_one_category_and_one_icon() {
        let (_, entry, icon) =
            parse_manifest(b"name=Demo\nentry=demo.elf\ncategory=tool\nicon=icon.svi\n").unwrap();
        assert_eq!(entry, "demo.elf");
        assert_eq!(icon.as_deref(), Some("icon.svi"));
        let (_, _, icon) = parse_manifest(b"name=Demo\nentry=demo.elf\ncategory=bogus\n").unwrap();
        assert_eq!(icon, None);
        assert!(parse_manifest(b"name=Demo\nentry=demo.elf\ncategory=bad value\n").is_err());
        assert!(parse_manifest(b"name=Demo\nentry=demo.elf\ncategory=\n").is_err());
        assert!(
            parse_manifest(b"name=Demo\nentry=demo.elf\ncategory=tool\ncategory=game\n").is_err()
        );
        assert!(parse_manifest(b"name=Demo\nentry=demo.elf\nicon=dir/icon.svi\n").is_err());
        assert!(parse_manifest(b"name=Demo\nentry=demo.elf\nicon=..\n").is_err());
        assert!(parse_manifest(b"name=Demo\nentry=demo.elf\nicon=icon.svi\nicon=other\n").is_err());
    }

    #[test]
    fn manifest_accepts_one_perm_list() {
        assert!(parse_manifest(b"name=Demo\nentry=demo.elf\nperm=files,clipboard\n").is_ok());
        assert!(parse_manifest(b"name=Demo\nentry=demo.elf\nperm=\n").is_ok());
        assert!(parse_manifest(b"name=Demo\nentry=demo.elf\nperm=bogus\n").is_err());
        assert!(parse_manifest(b"name=Demo\nentry=demo.elf\nperm=files, share\n").is_err());
        assert!(parse_manifest(b"name=Demo\nentry=demo.elf\nperm=files\nperm=sound\n").is_err());
    }

    fn make_built_app_with_icon(
        parent: &TempPath,
        id: &str,
        icon_name: &str,
        icon: &[u8],
    ) -> PathBuf {
        let dir = parent.path().join(id);
        let built = dir.join("dist/apps").join(id);
        fs::create_dir_all(&built).unwrap();
        let manifest = format!("name=Demo\nentry=demo.elf\ncategory=tool\nicon={icon_name}\n");
        fs::write(dir.join("manifest"), &manifest).unwrap();
        fs::write(built.join("manifest"), &manifest).unwrap();
        fs::write(built.join("demo.elf"), b"\x7fELFdemo").unwrap();
        fs::write(built.join(icon_name), icon).unwrap();
        dir
    }

    #[test]
    fn install_copies_icon_into_folder_and_image() {
        let temp = TempPath::new("install-icon");
        let mut icon = vec![0u8; sver_vm::app::ICON_BYTES];
        icon[..8].copy_from_slice(&sver_vm::app::ICON_HEADER);
        icon[8] = 0x5a;
        let app_dir = make_built_app_with_icon(&temp, "demo", "icon.svi", &icon);
        let volume = temp.path().join("volume");
        fs::create_dir_all(&volume).unwrap();
        run_tool(&[
            "install".to_string(),
            "--folder".to_string(),
            volume.to_str().unwrap().to_string(),
            app_dir.to_str().unwrap().to_string(),
        ])
        .unwrap();
        assert_eq!(fs::read(volume.join("apps/demo/icon.svi")).unwrap(), icon);

        let image_path = temp.path().join("disk.img");
        let image_str = image_path.to_str().unwrap();
        ImageFiles::create_new(image_str).unwrap();
        run_tool(&[
            "install".to_string(),
            "--image".to_string(),
            image_str.to_string(),
            app_dir.to_str().unwrap().to_string(),
        ])
        .unwrap();
        let mut image = ImageFiles::open_existing(image_str).unwrap();
        let handle = image.open("apps/demo/icon.svi", false).unwrap();
        let mut buf = [0u8; 160];
        let n = image.read(handle, &mut buf).unwrap();
        image.close(handle).unwrap();
        assert_eq!(&buf[..n], &icon[..]);
    }

    #[test]
    fn install_copies_license_and_notice_into_folder_and_image() {
        let temp = TempPath::new("install-docs");
        let app_dir = make_built_app(&temp, "demo");
        let license = b"Apache License 2.0\n";
        let notice = b"Third-party notice\n";
        fs::write(app_dir.join("LICENSE"), license).unwrap();
        fs::write(app_dir.join("NOTICE"), notice).unwrap();

        let volume = temp.path().join("volume");
        fs::create_dir_all(&volume).unwrap();
        run_tool(&[
            "install".to_string(),
            "--folder".to_string(),
            volume.to_str().unwrap().to_string(),
            app_dir.to_str().unwrap().to_string(),
        ])
        .unwrap();
        assert_eq!(fs::read(volume.join("apps/demo/LICENSE")).unwrap(), license);
        assert_eq!(fs::read(volume.join("apps/demo/NOTICE")).unwrap(), notice);

        let image_path = temp.path().join("disk.img");
        let image_str = image_path.to_str().unwrap();
        ImageFiles::create_new(image_str).unwrap();
        run_tool(&[
            "install".to_string(),
            "--image".to_string(),
            image_str.to_string(),
            app_dir.to_str().unwrap().to_string(),
        ])
        .unwrap();
        let mut image = ImageFiles::open_existing(image_str).unwrap();
        for (name, expected) in [("LICENSE", license.as_slice()), ("NOTICE", notice.as_slice())] {
            let path = format!("apps/demo/{name}");
            let handle = image.open(&path, false).unwrap();
            let mut buf = [0u8; 64];
            let n = image.read(handle, &mut buf).unwrap();
            image.close(handle).unwrap();
            assert_eq!(&buf[..n], expected);
        }
    }

    #[test]
    fn executable_is_found_in_cargo_json() {
        let line = "{\"reason\":\"compiler-artifact\",\"executable\":null}";
        assert_eq!(find_executable(line), None);
        let line = "{\"reason\":\"compiler-artifact\",\"executable\":\"/tmp/my app/target/app\"}";
        assert_eq!(
            find_executable(line),
            Some(PathBuf::from("/tmp/my app/target/app"))
        );
        let line = "{\"reason\":\"compiler-artifact\",\"executable\":\"/tmp/a\\\\b/app\"}";
        assert_eq!(find_executable(line), Some(PathBuf::from("/tmp/a\\b/app")));
        let line = "{\"reason\":\"compiler-artifact\",\"executable\":\"/tmp/\\u65e5\\u672c/app\"}";
        assert_eq!(find_executable(line), Some(PathBuf::from("/tmp/日本/app")));
        let line = "{\"reason\":\"compiler-artifact\",\"executable\":\"/tmp/\\ud83d\\ude00/app\"}";
        assert_eq!(find_executable(line), Some(PathBuf::from("/tmp/😀/app")));
    }

    #[test]
    fn new_creates_a_buildable_template_tree() {
        let parent = TempPath::new("new-parent");
        fs::create_dir_all(parent.path()).unwrap();
        let dest = parent.path().join("hello");
        let sdk = default_sdk_path().unwrap();
        let root = write_new_app(dest.to_str().unwrap(), &sdk).unwrap();
        assert_eq!(root.file_name().unwrap(), "hello");
        assert!(root.join("Cargo.toml").is_file());
        assert!(root.join(".cargo/config.toml").is_file());
        assert!(root.join("app.ld").is_file());
        assert!(root.join("src/main.rs").is_file());
        let manifest = fs::read_to_string(root.join("manifest")).unwrap();
        assert_eq!(manifest, "name=hello\nentry=hello.elf\n");
        let toml = fs::read_to_string(root.join("Cargo.toml")).unwrap();
        assert!(toml.contains("sver-sdk = { path = \""));
        assert!(write_new_app(root.to_str().unwrap(), &sdk).is_err());
        assert!(write_new_app(parent.path().join("bad name").to_str().unwrap(), &sdk).is_err());
    }

    fn make_built_app(parent: &TempPath, id: &str) -> PathBuf {
        let dir = parent.path().join(id);
        let built = dir.join("dist/apps").join(id);
        fs::create_dir_all(&built).unwrap();
        fs::write(dir.join("manifest"), "name=Demo\nentry=demo.elf\n").unwrap();
        fs::write(built.join("manifest"), "name=Demo\nentry=demo.elf\n").unwrap();
        fs::write(built.join("demo.elf"), b"\x7fELFdemo").unwrap();
        dir
    }

    #[test]
    fn install_copies_into_a_folder_volume() {
        let temp = TempPath::new("install-folder");
        let app_dir = make_built_app(&temp, "demo");
        let volume = temp.path().join("volume");
        fs::create_dir_all(&volume).unwrap();
        let mut args = vec![
            "install".to_string(),
            "--folder".to_string(),
            volume.to_str().unwrap().to_string(),
            app_dir.to_str().unwrap().to_string(),
        ];
        run_tool(&args).unwrap();
        assert_eq!(
            fs::read(volume.join("apps/demo/manifest")).unwrap(),
            b"name=Demo\nentry=demo.elf\n"
        );
        assert_eq!(
            fs::read(volume.join("apps/demo/demo.elf")).unwrap(),
            b"\x7fELFdemo"
        );
        // A second install replaces the app folder.
        fs::write(volume.join("apps/demo/stale.txt"), b"old").unwrap();
        run_tool(&args).unwrap();
        assert!(!volume.join("apps/demo/stale.txt").exists());
        args.remove(0);
        assert!(run_tool(&args).is_err());
    }

    #[test]
    fn install_writes_into_an_image_volume() {
        let temp = TempPath::new("install-image");
        let app_dir = make_built_app(&temp, "demo");
        let image_path = temp.path().join("disk.img");
        let image_str = image_path.to_str().unwrap();
        ImageFiles::create_new(image_str).unwrap();
        run_tool(&[
            "install".to_string(),
            "--image".to_string(),
            image_str.to_string(),
            app_dir.to_str().unwrap().to_string(),
        ])
        .unwrap();
        let mut image = ImageFiles::open_existing(image_str).unwrap();
        let manifest_path = format!(
            "apps/demo/{}",
            core::str::from_utf8(app::MANIFEST_NAME).unwrap()
        );
        let handle = image.open(&manifest_path, false).unwrap();
        let mut buf = [0u8; 64];
        let n = image.read(handle, &mut buf).unwrap();
        image.close(handle).unwrap();
        assert_eq!(&buf[..n], b"name=Demo\nentry=demo.elf\n");
        let handle = image.open("apps/demo/demo.elf", false).unwrap();
        let n = image.read(handle, &mut buf).unwrap();
        image.close(handle).unwrap();
        assert_eq!(&buf[..n], b"\x7fELFdemo");
        assert_eq!(file::kind::DIR, 2);
    }
}
