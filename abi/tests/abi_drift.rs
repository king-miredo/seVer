//! ABI drift check: `abi/` constants, the C headers and the kernel syscall
//! table must agree. The test reads the source files and evaluates the C
//! number macros with a small expression parser.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

use sver_abi::{self as abi};

fn repo_file(path: &str) -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    fs::read_to_string(root.join(path)).unwrap_or_else(|err| panic!("cannot read {path}: {err}"))
}

fn strip_comment(value: &str) -> &str {
    let mut value = value;
    if let Some(index) = value.find("/*") {
        value = &value[..index];
    }
    if let Some(index) = value.find("//") {
        value = &value[..index];
    }
    value.trim()
}

/// Parse object-like `#define NAME value` lines into a name -> value map.
fn c_defines(text: &str) -> BTreeMap<String, String> {
    let mut defines = BTreeMap::new();
    for raw in text.lines() {
        let line = raw.trim();
        let Some(rest) = line.strip_prefix("#define") else {
            continue;
        };
        let rest = rest.trim_start();
        let mut end = 0;
        for (index, ch) in rest.char_indices() {
            if !(ch.is_ascii_alphanumeric() || ch == '_') {
                break;
            }
            end = index + ch.len_utf8();
        }
        if end == 0 {
            continue;
        }
        let name = &rest[..end];
        let after = &rest[end..];
        if after.starts_with('(') {
            // Function-like macro.
            continue;
        }
        let value = strip_comment(after);
        if !value.is_empty() {
            defines.insert(name.to_string(), value.to_string());
        }
    }
    defines
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(u32),
    Ident(String),
    Op(char),
    Shl,
    Shr,
}

fn tokenize(expr: &str) -> Vec<Tok> {
    let bytes = expr.as_bytes();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if matches!(ch, '(' | ')' | '~' | '|' | '&' | '+' | '-' | '*' | '/') {
            toks.push(Tok::Op(ch));
            i += 1;
            continue;
        }
        if ch == '<' || ch == '>' {
            assert_eq!(bytes.get(i + 1), Some(&(ch as u8)), "bad op in {expr}");
            toks.push(if ch == '<' { Tok::Shl } else { Tok::Shr });
            i += 2;
            continue;
        }
        if ch.is_ascii_digit() {
            let start = i;
            while i < bytes.len() && (bytes[i] as char).is_ascii_alphanumeric() {
                i += 1;
            }
            let text = &expr[start..i];
            let text = text.trim_end_matches(['u', 'U', 'l', 'L']);
            let value =
                if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
                    u32::from_str_radix(hex, 16).unwrap_or_else(|_| panic!("bad hex {text}"))
                } else {
                    text.parse::<u32>()
                        .unwrap_or_else(|_| panic!("bad number {text}"))
                };
            toks.push(Tok::Num(value));
            continue;
        }
        if ch.is_ascii_alphabetic() || ch == '_' {
            let start = i;
            while i < bytes.len()
                && ((bytes[i] as char).is_ascii_alphanumeric() || bytes[i] == b'_')
            {
                i += 1;
            }
            toks.push(Tok::Ident(expr[start..i].to_string()));
            continue;
        }
        panic!("bad character {ch:?} in {expr}");
    }
    toks
}

struct Expr<'a> {
    defs: &'a BTreeMap<String, String>,
    toks: Vec<Tok>,
    pos: usize,
}

impl<'a> Expr<'a> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn eat_op(&mut self, op: char) -> bool {
        if self.peek() == Some(&Tok::Op(op)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn parse_or(&mut self) -> u32 {
        let mut value = self.parse_shift();
        while self.eat_op('|') {
            value |= self.parse_shift();
        }
        value
    }

    fn parse_shift(&mut self) -> u32 {
        let mut value = self.parse_add();
        loop {
            match self.peek() {
                Some(Tok::Shl) => {
                    self.pos += 1;
                    let amount = self.parse_add();
                    value = value.wrapping_shl(amount);
                }
                Some(Tok::Shr) => {
                    self.pos += 1;
                    let amount = self.parse_add();
                    value = value.wrapping_shr(amount);
                }
                _ => return value,
            }
        }
    }

    fn parse_add(&mut self) -> u32 {
        let mut value = self.parse_mul();
        loop {
            if self.eat_op('+') {
                value = value.wrapping_add(self.parse_mul());
            } else if self.eat_op('-') {
                value = value.wrapping_sub(self.parse_mul());
            } else {
                return value;
            }
        }
    }

    fn parse_mul(&mut self) -> u32 {
        let mut value = self.parse_unary();
        loop {
            if self.eat_op('*') {
                value = value.wrapping_mul(self.parse_unary());
            } else if self.eat_op('/') {
                let divisor = self.parse_unary();
                value /= divisor;
            } else {
                return value;
            }
        }
    }

    fn parse_unary(&mut self) -> u32 {
        if self.eat_op('~') {
            return !self.parse_unary();
        }
        if self.eat_op('-') {
            return self.parse_unary().wrapping_neg();
        }
        if self.eat_op('+') {
            return self.parse_unary();
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> u32 {
        let tok = self.toks.get(self.pos).cloned();
        self.pos += 1;
        match tok {
            Some(Tok::Num(value)) => value,
            Some(Tok::Ident(name)) => c_value(&name, self.defs),
            Some(Tok::Op('(')) => {
                let value = self.parse_or();
                assert!(self.eat_op(')'), "missing )");
                value
            }
            other => panic!(
                "unexpected token {other:?} at {} of {:?}",
                self.pos, self.toks
            ),
        }
    }
}

fn c_value(name: &str, defs: &BTreeMap<String, String>) -> u32 {
    let expr = defs
        .get(name)
        .unwrap_or_else(|| panic!("C macro {name} is not defined"));
    let toks = tokenize(expr);
    assert!(!toks.is_empty(), "C macro {name} has an empty value");
    let mut parser = Expr { defs, toks, pos: 0 };
    let value = parser.parse_or();
    assert_eq!(parser.pos, parser.toks.len(), "trailing tokens in {name}");
    value
}

struct Checks {
    problems: Vec<String>,
}

impl Checks {
    fn new() -> Self {
        Self {
            problems: Vec::new(),
        }
    }

    fn eq(&mut self, label: &str, c_header: u32, abi_value: u32) {
        if c_header != abi_value {
            self.problems.push(format!(
                "{label}: C header {c_header:#x} != abi {abi_value:#x}"
            ));
        }
    }

    fn c_const(&mut self, defs: &BTreeMap<String, String>, define: &str, abi_value: u32) {
        self.eq(define, c_value(define, defs), abi_value);
    }
}

fn is_non_syscall_constant(name: &str) -> bool {
    const OTHERS: [&str; 10] = [
        "DIALOG_ALERT",
        "DIALOG_CONFIRM",
        "DIALOG_GRAY_PICKER",
        "DIALOG_RGB_PICKER",
        "DIALOG_BUTTON_OK",
        "DIALOG_BUTTON_YES",
        "DIALOG_BUTTON_NO",
        "DIALOG_BUTTON_CANCEL",
        "FILE_DIALOG_OPEN",
        "FILE_DIALOG_SAVE",
    ];
    ["ERR_", "WINDOW_EVENT_", "WINDOW_TITLE_"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
        || OTHERS.contains(&name)
}

fn abi_syscall_numbers() -> BTreeMap<String, u32> {
    let source = repo_file("abi/src/syscall.rs");
    let mut numbers = BTreeMap::new();
    for line in source.lines() {
        let Some(rest) = line.trim().strip_prefix("pub const ") else {
            continue;
        };
        let Some((name, rest)) = rest.split_once(':') else {
            continue;
        };
        if !name
            .chars()
            .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
        {
            continue;
        }
        let Some(rest) = rest.trim_start().strip_prefix("u32 =") else {
            continue;
        };
        let value = rest.trim().trim_end_matches(';');
        if value.is_empty() || !value.chars().all(|ch| ch.is_ascii_digit()) {
            continue;
        }
        if is_non_syscall_constant(name) {
            continue;
        }
        numbers.insert(name.to_string(), value.parse().unwrap());
    }
    numbers
}

fn kernel_syscall_arms() -> BTreeSet<String> {
    let source = repo_file("kernel/src/main.rs");
    let start = source
        .find("let result = match number {")
        .expect("kernel syscall match not found");
    let end = source[start..]
        .find("_ => ERR_BAD_NUMBER")
        .map(|offset| start + offset)
        .expect("kernel syscall default arm not found");
    let body = &source[start..end];
    let mut arms = BTreeSet::new();
    for line in body.lines() {
        let Some((name, _)) = line.trim().split_once(" =>") else {
            continue;
        };
        let name = name.trim();
        if !name.is_empty()
            && name
                .chars()
                .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
        {
            arms.insert(name.to_string());
        }
    }
    arms
}

#[test]
fn abi_constants_match_c_headers_and_kernel_syscall_table() {
    use abi::draw;
    use abi::file;
    use abi::input;
    use abi::net;
    use abi::syscall;
    use abi::ui;

    let mut checks = Checks::new();
    let mut checked: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();

    fn expect(
        checks: &mut Checks,
        checked: &mut BTreeMap<&'static str, BTreeSet<String>>,
        defs: &BTreeMap<String, String>,
        header: &'static str,
        define: &str,
        abi_value: u32,
    ) {
        checks.c_const(defs, define, abi_value);
        checked
            .entry(header)
            .or_default()
            .insert(define.to_string());
    }

    // Syscall numbers: abi source, C header and kernel dispatch must agree.
    let abi_numbers = abi_syscall_numbers();
    assert_eq!(
        abi_numbers.len(),
        71,
        "expected syscalls 0 to 70 in abi/src/syscall.rs"
    );
    let unique: BTreeSet<u32> = abi_numbers.values().copied().collect();
    assert_eq!(unique.len(), abi_numbers.len(), "duplicate syscall number");
    let syscall_header = c_defines(&repo_file("programs/c/app/include/sver_syscall.h"));
    let mut c_numbers = BTreeMap::new();
    for (name, _) in &syscall_header {
        if let Some(short) = name.strip_prefix("SVER_SYSCALL_") {
            c_numbers.insert(short.to_string(), c_value(name, &syscall_header));
        }
    }
    for (name, &abi_number) in &abi_numbers {
        match c_numbers.get(name) {
            Some(&c_number) => checks.eq(&format!("SVER_SYSCALL_{name}"), c_number, abi_number),
            None => checks
                .problems
                .push(format!("C header is missing SVER_SYSCALL_{name}")),
        }
    }
    for name in c_numbers.keys() {
        if !abi_numbers.contains_key(name) {
            checks
                .problems
                .push(format!("C header has extra SVER_SYSCALL_{name}"));
        }
    }
    let kernel_arms = kernel_syscall_arms();
    let abi_names: BTreeSet<String> = abi_numbers.keys().cloned().collect();
    for name in abi_names.difference(&kernel_arms) {
        checks
            .problems
            .push(format!("kernel dispatch is missing {name}"));
    }
    for name in kernel_arms.difference(&abi_names) {
        checks
            .problems
            .push(format!("kernel dispatch has extra arm {name}"));
    }

    // Errors and events.
    let syscall_defs = &syscall_header;
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_ERR_BAD_BUFFER",
        syscall::ERR_BAD_BUFFER,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_ERR_BAD_NUMBER",
        syscall::ERR_BAD_NUMBER,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_ERR_BAD_WINDOW",
        syscall::ERR_BAD_WINDOW,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_ERR_BAD_COMMAND",
        syscall::ERR_BAD_COMMAND,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_ERR_BAD_FD",
        syscall::ERR_BAD_FD,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_ERR_BAD_PATH",
        syscall::ERR_BAD_PATH,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_ERR_NOT_FOUND",
        syscall::ERR_NOT_FOUND,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_ERR_TOO_SMALL",
        syscall::ERR_TOO_SMALL,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_ERR_IO",
        syscall::ERR_IO,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_ERR_NO_SPACE",
        syscall::ERR_NO_SPACE,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_ERR_NO_FIT",
        syscall::ERR_NO_FIT,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_ERR_DENIED",
        syscall::ERR_DENIED,
    );

    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_EVENT_NONE",
        syscall::WINDOW_EVENT_NONE,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_EVENT_CLOSE",
        syscall::WINDOW_EVENT_CLOSE,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_EVENT_KEY",
        syscall::WINDOW_EVENT_KEY,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_EVENT_MOUSE",
        syscall::WINDOW_EVENT_MOUSE,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_EVENT_PRESS",
        syscall::WINDOW_EVENT_PRESS,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_EVENT_CHANGE",
        syscall::WINDOW_EVENT_CHANGE,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_EVENT_SELECT",
        syscall::WINDOW_EVENT_SELECT,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_EVENT_SCROLL",
        syscall::WINDOW_EVENT_SCROLL,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_EVENT_DIALOG",
        syscall::WINDOW_EVENT_DIALOG,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_EVENT_MENU",
        syscall::WINDOW_EVENT_MENU,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_EVENT_FILE_DIALOG",
        syscall::WINDOW_EVENT_FILE_DIALOG,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_EVENT_RESIZE",
        syscall::WINDOW_EVENT_RESIZE,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_EVENT_INPUT",
        syscall::WINDOW_EVENT_INPUT,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_EVENT_WHEEL",
        syscall::WINDOW_EVENT_WHEEL,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_EVENT_PAGE",
        syscall::WINDOW_EVENT_PAGE,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_EVENT_BYTES",
        syscall::WINDOW_EVENT_BYTES,
    );

    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_DIALOG_ALERT",
        syscall::DIALOG_ALERT,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_DIALOG_CONFIRM",
        syscall::DIALOG_CONFIRM,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_DIALOG_GRAY_PICKER",
        syscall::DIALOG_GRAY_PICKER,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_DIALOG_RGB_PICKER",
        syscall::DIALOG_RGB_PICKER,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_DIALOG_BUTTON_OK",
        syscall::DIALOG_BUTTON_OK,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_DIALOG_BUTTON_YES",
        syscall::DIALOG_BUTTON_YES,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_DIALOG_BUTTON_NO",
        syscall::DIALOG_BUTTON_NO,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_DIALOG_BUTTON_CANCEL",
        syscall::DIALOG_BUTTON_CANCEL,
    );

    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_CLIP_TEXT_MAX",
        abi::clip::TEXT_MAX as u32,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_INFO_NAME_MAX",
        abi::info::NAME_MAX as u32,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_INFO_TEXT_MAX",
        abi::info::TEXT_MAX as u32,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_THEME_WORDS",
        abi::settings::THEME_WORDS as u32,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_FILE_DIALOG_OPEN",
        syscall::FILE_DIALOG_OPEN,
    );
    expect(
        &mut checks,
        &mut checked,
        syscall_defs,
        "sver_syscall.h",
        "SVER_FILE_DIALOG_SAVE",
        syscall::FILE_DIALOG_SAVE,
    );

    // App and display header.
    let app_header = c_defines(&repo_file("programs/c/app/include/sver_app.h"));
    expect(
        &mut checks,
        &mut checked,
        &app_header,
        "sver_app.h",
        "SVER_DISPLAY_MODE_GRAY",
        abi::DISPLAY_MODE_GRAY,
    );
    expect(
        &mut checks,
        &mut checked,
        &app_header,
        "sver_app.h",
        "SVER_DISPLAY_MODE_COLOR",
        abi::DISPLAY_MODE_COLOR,
    );

    // Draw header.
    let draw_header = c_defines(&repo_file("programs/c/app/include/sver_draw.h"));
    expect(
        &mut checks,
        &mut checked,
        &draw_header,
        "sver_draw.h",
        "SVER_DRAW_MAGIC",
        draw::LIST_MAGIC,
    );
    expect(
        &mut checks,
        &mut checked,
        &draw_header,
        "sver_draw.h",
        "SVER_DRAW_VERSION",
        draw::LIST_VERSION,
    );
    expect(
        &mut checks,
        &mut checked,
        &draw_header,
        "sver_draw.h",
        "SVER_DRAW_OP_FILL",
        draw::op::FILL,
    );
    expect(
        &mut checks,
        &mut checked,
        &draw_header,
        "sver_draw.h",
        "SVER_DRAW_OP_COPY",
        draw::op::COPY,
    );
    expect(
        &mut checks,
        &mut checked,
        &draw_header,
        "sver_draw.h",
        "SVER_DRAW_OP_TEXT",
        draw::op::TEXT,
    );
    expect(
        &mut checks,
        &mut checked,
        &draw_header,
        "sver_draw.h",
        "SVER_DRAW_OP_LINE",
        draw::op::LINE,
    );
    expect(
        &mut checks,
        &mut checked,
        &draw_header,
        "sver_draw.h",
        "SVER_DRAW_OP_END",
        draw::op::END,
    );
    expect(
        &mut checks,
        &mut checked,
        &draw_header,
        "sver_draw.h",
        "SVER_DRAW_OP_INVERT",
        draw::op::INVERT,
    );
    expect(
        &mut checks,
        &mut checked,
        &draw_header,
        "sver_draw.h",
        "SVER_IMAGE_GRAY4",
        draw::image_format::GRAY4,
    );
    expect(
        &mut checks,
        &mut checked,
        &draw_header,
        "sver_draw.h",
        "SVER_IMAGE_RGB32",
        draw::image_format::RGB32,
    );

    // File header.
    let file_header = c_defines(&repo_file("programs/c/app/include/sver_file.h"));
    expect(
        &mut checks,
        &mut checked,
        &file_header,
        "sver_file.h",
        "SVER_FILE_READ",
        file::open_mode::READ,
    );
    expect(
        &mut checks,
        &mut checked,
        &file_header,
        "sver_file.h",
        "SVER_FILE_WRITE",
        file::open_mode::WRITE,
    );
    expect(
        &mut checks,
        &mut checked,
        &file_header,
        "sver_file.h",
        "SVER_FILE_KIND_FILE",
        file::kind::FILE,
    );
    expect(
        &mut checks,
        &mut checked,
        &file_header,
        "sver_file.h",
        "SVER_FILE_KIND_DIR",
        file::kind::DIR,
    );
    expect(
        &mut checks,
        &mut checked,
        &file_header,
        "sver_file.h",
        "SVER_FILE_STAT_BYTES",
        file::FILE_STAT_BYTES as u32,
    );
    expect(
        &mut checks,
        &mut checked,
        &file_header,
        "sver_file.h",
        "SVER_FILE_LIST_HEADER_BYTES",
        file::FILE_LIST_HEADER_BYTES as u32,
    );

    // Input header.
    let input_header = c_defines(&repo_file("programs/c/app/include/sver_input.h"));
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_CHAR_MASK",
        input::KEY_CHAR_MASK,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_CODE_MASK",
        input::KEY_CODE_MASK,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_CODE_SHIFT",
        input::KEY_CODE_SHIFT,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_FLAG_SHIFT",
        input::KEY_FLAG_SHIFT,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_RELEASED",
        input::key_flag::RELEASED,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_SHIFT",
        input::key_flag::SHIFT,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_CTRL",
        input::key_flag::CTRL,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_ALT",
        input::key_flag::ALT,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_UP",
        input::key_code::UP,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_DOWN",
        input::key_code::DOWN,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_LEFT",
        input::key_code::LEFT,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_RIGHT",
        input::key_code::RIGHT,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_ESCAPE",
        input::key_code::ESCAPE,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_ENTER",
        input::key_code::ENTER,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_BACKSPACE",
        input::key_code::BACKSPACE,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_TAB",
        input::key_code::TAB,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_DELETE",
        input::key_code::DELETE,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_HOME",
        input::key_code::HOME,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_END",
        input::key_code::END,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_PAGE_UP",
        input::key_code::PAGE_UP,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_PAGE_DOWN",
        input::key_code::PAGE_DOWN,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_INSERT",
        input::key_code::INSERT,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_F1",
        input::key_code::F1,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_F2",
        input::key_code::F2,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_F3",
        input::key_code::F3,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_F4",
        input::key_code::F4,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_F5",
        input::key_code::F5,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_F6",
        input::key_code::F6,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_F7",
        input::key_code::F7,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_F8",
        input::key_code::F8,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_F9",
        input::key_code::F9,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_F10",
        input::key_code::F10,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_F11",
        input::key_code::F11,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_KEY_F12",
        input::key_code::F12,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_MOUSE_LEFT",
        input::mouse_button::LEFT,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_MOUSE_RIGHT",
        input::mouse_button::RIGHT,
    );
    expect(
        &mut checks,
        &mut checked,
        &input_header,
        "sver_input.h",
        "SVER_MOUSE_MIDDLE",
        input::mouse_button::MIDDLE,
    );

    // Memory header.
    let mem_header = c_defines(&repo_file("programs/c/app/include/sver_mem.h"));
    expect(
        &mut checks,
        &mut checked,
        &mem_header,
        "sver_mem.h",
        "SVER_USER_IMAGE_SIZE",
        abi::USER_IMAGE_SIZE,
    );
    expect(
        &mut checks,
        &mut checked,
        &mem_header,
        "sver_mem.h",
        "SVER_USER_HEAP_BASE",
        abi::USER_HEAP_BASE,
    );
    expect(
        &mut checks,
        &mut checked,
        &mem_header,
        "sver_mem.h",
        "SVER_USER_HEAP_MAX",
        abi::USER_HEAP_MAX_SIZE,
    );

    // Network header.
    let net_header = c_defines(&repo_file("programs/c/app/include/sver_net.h"));
    expect(
        &mut checks,
        &mut checked,
        &net_header,
        "sver_net.h",
        "SVER_NET_HOST_MAX",
        net::NET_HOST_MAX as u32,
    );
    expect(
        &mut checks,
        &mut checked,
        &net_header,
        "sver_net.h",
        "SVER_NET_IO_MAX",
        net::NET_IO_MAX as u32,
    );
    expect(
        &mut checks,
        &mut checked,
        &net_header,
        "sver_net.h",
        "SVER_NET_CONNECTING",
        net::state::CONNECTING,
    );
    expect(
        &mut checks,
        &mut checked,
        &net_header,
        "sver_net.h",
        "SVER_NET_OPEN",
        net::state::OPEN,
    );
    expect(
        &mut checks,
        &mut checked,
        &net_header,
        "sver_net.h",
        "SVER_NET_EOF",
        net::state::EOF,
    );
    expect(
        &mut checks,
        &mut checked,
        &net_header,
        "sver_net.h",
        "SVER_NET_ERROR",
        net::state::ERROR,
    );
    expect(
        &mut checks,
        &mut checked,
        &net_header,
        "sver_net.h",
        "SVER_NET_READABLE",
        net::state::READABLE,
    );
    expect(
        &mut checks,
        &mut checked,
        &net_header,
        "sver_net.h",
        "SVER_NET_WRITABLE",
        net::state::WRITABLE,
    );

    // Window and control header.
    let window_header = c_defines(&repo_file("programs/c/app/include/sver_window.h"));
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_CONTROL_LABEL",
        ui::control_kind::LABEL,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_CONTROL_BUTTON",
        ui::control_kind::BUTTON,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_CONTROL_TEXT_FIELD",
        ui::control_kind::TEXT_FIELD,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_CONTROL_LIST",
        ui::control_kind::LIST,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_CONTROL_SCROLL_AREA",
        ui::control_kind::SCROLL_AREA,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_CONTROL_TEXT_AREA",
        ui::control_kind::TEXT_AREA,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_CONTROL_CHECKBOX",
        ui::control_kind::CHECKBOX,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_CONTROL_RADIO",
        ui::control_kind::RADIO,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_CONTROL_SLIDER",
        ui::control_kind::SLIDER,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_CONTROL_ROW",
        ui::control_kind::ROW,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_CONTROL_COLUMN",
        ui::control_kind::COLUMN,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_CONTROL_TERMINAL",
        ui::control_kind::TERMINAL,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_CONTROL_TAB",
        ui::control_kind::TAB,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_CONTROL_READ_ONLY",
        ui::control_flag::READ_ONLY,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_CONTROL_NO_FOCUS",
        ui::control_flag::NO_FOCUS,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_TERMINAL_CLEAR",
        ui::terminal_mode::CLEAR,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_ANCHOR_LEFT",
        ui::anchor::LEFT,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_ANCHOR_RIGHT",
        ui::anchor::RIGHT,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_ANCHOR_TOP",
        ui::anchor::TOP,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_ANCHOR_BOTTOM",
        ui::anchor::BOTTOM,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_TEXT_REPLACE",
        ui::text_mode::REPLACE,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_TEXT_APPEND",
        ui::text_mode::APPEND,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_TEXT_KEEP_CARET",
        ui::text_mode::KEEP_CARET,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_TEXT_KEEP_SCROLL",
        ui::text_mode::KEEP_SCROLL,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_CONTROL_TEXT_MAX",
        ui::CONTROL_TEXT_MAX as u32,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_TEXT_AREA_TEXT_MAX",
        ui::TEXT_AREA_TEXT_MAX as u32,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_TERMINAL_TEXT_MAX",
        ui::TERMINAL_TEXT_MAX as u32,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_TERMINAL_LINE_MAX",
        ui::TERMINAL_LINE_MAX as u32,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_WINDOW_TITLE_MAX",
        syscall::WINDOW_TITLE_MAX,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_PAGE_MAX",
        ui::PAGE_MAX as u32,
    );
    expect(
        &mut checks,
        &mut checked,
        &window_header,
        "sver_window.h",
        "SVER_PAGE_TITLE_MAX",
        ui::PAGE_TITLE_MAX as u32,
    );

    // Bare-metal device header.
    let device_header = c_defines(&repo_file("programs/c/include/sver.h"));
    expect(
        &mut checks,
        &mut checked,
        &device_header,
        "include/sver.h",
        "SVER_RAM_BASE",
        abi::RAM_BASE,
    );
    expect(
        &mut checks,
        &mut checked,
        &device_header,
        "include/sver.h",
        "SVER_CONSOLE_ADDR",
        abi::CONSOLE_ADDR,
    );
    expect(
        &mut checks,
        &mut checked,
        &device_header,
        "include/sver.h",
        "SVER_HALT_ADDR",
        abi::HALT_ADDR,
    );
    expect(
        &mut checks,
        &mut checked,
        &device_header,
        "include/sver.h",
        "SVER_DISPLAY_BASE",
        abi::DISPLAY_BASE,
    );
    expect(
        &mut checks,
        &mut checked,
        &device_header,
        "include/sver.h",
        "SVER_DISPLAY_WIDTH",
        abi::DISPLAY_WIDTH,
    );
    expect(
        &mut checks,
        &mut checked,
        &device_header,
        "include/sver.h",
        "SVER_DISPLAY_HEIGHT",
        abi::DISPLAY_HEIGHT,
    );
    expect(
        &mut checks,
        &mut checked,
        &device_header,
        "include/sver.h",
        "SVER_DISPLAY_PRESENT",
        abi::DISPLAY_PRESENT,
    );
    expect(
        &mut checks,
        &mut checked,
        &device_header,
        "include/sver.h",
        "SVER_DISPLAY_MODE",
        abi::DISPLAY_MODE,
    );
    expect(
        &mut checks,
        &mut checked,
        &device_header,
        "include/sver.h",
        "SVER_DISPLAY_RAMP",
        abi::DISPLAY_RAMP,
    );
    expect(
        &mut checks,
        &mut checked,
        &device_header,
        "include/sver.h",
        "SVER_DISPLAY_RAMP_ENTRIES",
        abi::DISPLAY_RAMP_ENTRIES as u32,
    );
    expect(
        &mut checks,
        &mut checked,
        &device_header,
        "include/sver.h",
        "SVER_DISPLAY_MODE_GRAY",
        abi::DISPLAY_MODE_GRAY,
    );
    expect(
        &mut checks,
        &mut checked,
        &device_header,
        "include/sver.h",
        "SVER_DISPLAY_MODE_COLOR",
        abi::DISPLAY_MODE_COLOR,
    );
    expect(
        &mut checks,
        &mut checked,
        &device_header,
        "include/sver.h",
        "SVER_FRAMEBUFFER_BASE",
        abi::FRAMEBUFFER_BASE,
    );
    expect(
        &mut checks,
        &mut checked,
        &device_header,
        "include/sver.h",
        "SVER_TIMER_BASE",
        abi::TIMER_BASE,
    );
    expect(
        &mut checks,
        &mut checked,
        &device_header,
        "include/sver.h",
        "SVER_TIMER_MTIME_LO",
        abi::TIMER_MTIME_LO,
    );
    expect(
        &mut checks,
        &mut checked,
        &device_header,
        "include/sver.h",
        "SVER_TIMER_MTIME_HI",
        abi::TIMER_MTIME_HI,
    );
    expect(
        &mut checks,
        &mut checked,
        &device_header,
        "include/sver.h",
        "SVER_TIMER_MTIMECMP_LO",
        abi::TIMER_MTIMECMP_LO,
    );
    expect(
        &mut checks,
        &mut checked,
        &device_header,
        "include/sver.h",
        "SVER_TIMER_MTIMECMP_HI",
        abi::TIMER_MTIMECMP_HI,
    );

    // Every define with an ABI prefix in the checked headers must be covered.
    let header_files: [(&str, &str, &[&str]); 9] = [
        (
            "sver_syscall.h",
            "programs/c/app/include/sver_syscall.h",
            &["SVER_SYSCALL_", "SVER_ERR_", "SVER_EVENT_", "SVER_DIALOG_"],
        ),
        (
            "sver_app.h",
            "programs/c/app/include/sver_app.h",
            &["SVER_DISPLAY_"],
        ),
        (
            "sver_draw.h",
            "programs/c/app/include/sver_draw.h",
            &["SVER_DRAW_", "SVER_IMAGE_"],
        ),
        (
            "sver_file.h",
            "programs/c/app/include/sver_file.h",
            &["SVER_FILE_"],
        ),
        (
            "sver_input.h",
            "programs/c/app/include/sver_input.h",
            &["SVER_KEY_", "SVER_MOUSE_"],
        ),
        (
            "sver_mem.h",
            "programs/c/app/include/sver_mem.h",
            &["SVER_USER_"],
        ),
        (
            "sver_net.h",
            "programs/c/app/include/sver_net.h",
            &["SVER_NET_"],
        ),
        (
            "sver_window.h",
            "programs/c/app/include/sver_window.h",
            &[
                "SVER_CONTROL_",
                "SVER_TERMINAL_",
                "SVER_ANCHOR_",
                "SVER_TEXT_",
                "SVER_WINDOW_",
                "SVER_PAGE_",
            ],
        ),
        ("include/sver.h", "programs/c/include/sver.h", &["SVER_"]),
    ];
    for (header, path, prefixes) in header_files {
        let defs = c_defines(&repo_file(path));
        let done = checked.entry(header).or_default();
        for name in defs.keys() {
            if !prefixes.iter().any(|prefix| name.starts_with(prefix)) {
                continue;
            }
            if header == "sver_syscall.h" && name.starts_with("SVER_SYSCALL_") {
                continue;
            }
            if !done.contains(name) {
                checks
                    .problems
                    .push(format!("{header}: ABI define {name} is not checked"));
            }
        }
    }

    if !checks.problems.is_empty() {
        panic!(
            "ABI drift ({} problem(s)):\n{}",
            checks.problems.len(),
            checks.problems.join("\n")
        );
    }
}
