//! LLM Chat: an OpenAI-compatible chat client for seVer.
//!
//! One terminal control shows the transcript and takes input. A bottom strip
//! shows the model, the server host and the context use. Commands change the
//! server URL, model and API key; the config file is
//! `apps/llm/files/config`.

#![no_std]
#![no_main]

extern crate alloc;

mod http;
mod json;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use http::{ModelInfo, Url};
use sver_sdk::abi::draw::gray;
use sver_sdk::abi::input::{event_code, event_flags, key_code, key_flag};
use sver_sdk::abi::net::state;
use sver_sdk::abi::syscall::{self, ERR_DENIED, is_error};
use sver_sdk::abi::ui::anchor;
use sver_sdk::abi::ui::control_kind::TERMINAL;
use sver_sdk::abi::ui::{TERMINAL_LINE_MAX, terminal_mode};
use sver_sdk::{ControlDesc, DrawList, Event, LIST_WORDS, StaticCell, Window, entry};

entry!();

const WIN_W: u16 = 480;
const WIN_H: u16 = 320;
const MIN_W: u16 = 380;
const MIN_H: u16 = 200;
const TERM_ID: u32 = 1;
const STATUS_H: u16 = 38;
const CONFIG_PATH: &[u8] = b"apps/llm/files/config";
const CONFIG_DIR: &[u8] = b"apps/llm/files";
const CONFIG_MAX: usize = 512;
const DEFAULT_URL: &str = "http://127.0.0.1:9931/v1";

const IO_BUF: usize = 4096;
const MAX_JSON_BODY: usize = 1024 * 1024;
const MAX_REPLY: usize = 64 * 1024;
const MAX_NONSTREAM_BODY: usize = 128 * 1024;
const MAX_HISTORY_MSGS: usize = 512;
const MAX_HISTORY_BYTES: usize = 1024 * 1024;
const MAX_REQUEST: usize = 3 * 1024 * 1024;
const PROBE_TIMEOUT_MS: u32 = 5000;
const CTX_WARN_PCT: u32 = 85;

#[derive(Clone, Copy, PartialEq)]
enum Role {
    User,
    Assistant,
}

impl Role {
    fn name(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
        }
    }
}

struct Message {
    role: Role,
    content: String,
}

enum Stop {
    Cancelled,
    Error(String),
}

impl Stop {
    fn text(self) -> String {
        match self {
            Stop::Cancelled => String::from("stopped"),
            Stop::Error(message) => message,
        }
    }
}

struct Collected {
    body: Vec<u8>,
}

struct ChatResult {
    content: String,
    prompt_tokens: u32,
    completion_tokens: u32,
    finish_reason: Option<String>,
}

struct App {
    window: Option<Window>,
    list: Option<DrawList>,
    win_w: u32,
    win_h: u32,
    url_text: String,
    url: Option<Url>,
    key: String,
    model: String,
    history: Vec<Message>,
    last_user: Option<String>,
    last_turn_in_history: bool,
    models: Vec<ModelInfo>,
    pending_input: bool,
    busy: bool,
    ctx_manual: u32,
    ctx_server: u32,
    ctx_key: String,
    ctx_prompt_tokens: u32,
    ctx_prompt_msgs: usize,
    stream_options: bool,
    show_reasoning: bool,
    config_ok: bool,
}

impl App {
    const fn new() -> Self {
        Self {
            window: None,
            list: None,
            win_w: WIN_W as u32,
            win_h: WIN_H as u32,
            url_text: String::new(),
            url: None,
            key: String::new(),
            model: String::new(),
            history: Vec::new(),
            last_user: None,
            last_turn_in_history: false,
            models: Vec::new(),
            pending_input: false,
            busy: false,
            ctx_manual: 0,
            ctx_server: 0,
            ctx_key: String::new(),
            ctx_prompt_tokens: 0,
            ctx_prompt_msgs: 0,
            stream_options: true,
            show_reasoning: true,
            config_ok: false,
        }
    }

    fn win(&self) -> Window {
        self.window.expect("window")
    }

    fn write(&self, text: &str) {
        let bytes = text.as_bytes();
        let mut start = 0usize;
        while start < bytes.len() {
            let mut end = (start + 28000).min(bytes.len());
            while end > start && !text.is_char_boundary(end) {
                end -= 1;
            }
            if end == start {
                break;
            }
            let _ = syscall::terminal_write(self.win().handle(), TERM_ID, &bytes[start..end], 0);
            start = end;
        }
        // Terminal text stays hidden until the app presents the window.
        // Present here so streamed output shows without other input.
        if !bytes.is_empty() {
            let _ = self.win().present();
        }
    }

    fn line(&self, text: &str) {
        self.write(text);
        self.write("\n");
    }

    fn show_status(&mut self) {
        let handle = self.win().handle();
        let width = self.win_w;
        let height = self.win_h;
        let status_y = height as i32 - STATUS_H as i32;
        let cells = (width / 8) as usize;
        let model = if self.model.is_empty() {
            "(no model)"
        } else {
            self.model.as_str()
        };
        let title = if self.busy {
            format!("Waiting - Esc stops  {}", model)
        } else {
            format!("Ready  {}", model)
        };
        let title = truncate_cells(&title, cells);
        let host = match &self.url {
            Some(url) => format!("{}:{}", url.host, url.port),
            None => String::from("bad URL"),
        };
        let second = format!("{}  {}", host, self.context_text());
        let second = truncate_cells(&second, cells);
        let Some(list) = self.list.as_mut() else {
            return;
        };
        list.begin(handle);
        list.fill(0, 0, width, height, gray(15));
        list.fill(0, status_y, width, STATUS_H as u32, gray(14));
        list.text(8, status_y + 3, gray(2), title.as_bytes(), 1);
        list.text(8, status_y + 19, gray(2), second.as_bytes(), 1);
        if list.submit().is_err() || self.win().present().is_err() {
            syscall::exit(1);
        }
    }

    fn set_url_text(&mut self, text: &str) {
        let text = text.trim();
        self.url_text = String::from(text);
        self.url = http::parse_url(text).ok();
    }

    fn load_config(&mut self) {
        let fd = loop {
            let fd = syscall::file_open(CONFIG_PATH, false);
            if fd == syscall::ERR_IO {
                // The host shows the Allow/Deny prompt; wait and try again.
                let _ = self.win().wait_event_timeout(50);
                loop {
                    match self.win().next_event() {
                        Ok(Some(Event::Close)) => syscall::exit(0),
                        Ok(Some(Event::Resize { width, height })) => {
                            self.win_w = width.max(MIN_W as u32);
                            self.win_h = height.max(MIN_H as u32);
                        }
                        Ok(None) => break,
                        Ok(Some(_)) => {}
                        Err(_) => syscall::exit(1),
                    }
                }
                continue;
            }
            break fd;
        };
        if is_error(fd) {
            // A missing file is a new install; defaults apply and saving works.
            // A denied read keeps the defaults and turns saving off.
            self.config_ok = fd == syscall::ERR_NOT_FOUND;
            return;
        }
        self.config_ok = true;
        let mut buf = vec![0u8; CONFIG_MAX + 1];
        let mut total = 0usize;
        loop {
            let count = syscall::file_read(fd, &mut buf[total..]);
            if is_error(count) || count == 0 {
                break;
            }
            total += count as usize;
            if total >= CONFIG_MAX + 1 {
                break;
            }
        }
        let _ = syscall::file_close(fd);
        let end = total.min(CONFIG_MAX);
        let text = String::from_utf8_lossy(&buf[..end]).into_owned();
        for line in text.split('\n') {
            let line = line.trim_end_matches('\r');
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            match key.trim() {
                "url" => {
                    let value = value.trim();
                    if !value.is_empty() {
                        self.set_url_text(value);
                    }
                }
                "model" => self.model = String::from(value.trim()),
                "key" => self.key = String::from(value.trim()),
                "reasoning" => {
                    let value = value.trim().to_ascii_lowercase();
                    self.show_reasoning = !matches!(value.as_str(), "off" | "0" | "false" | "no");
                }
                _ => {}
            }
        }
    }

    fn save_config(&self) -> Result<(), String> {
        let mut text = String::new();
        text.push_str("url=");
        text.push_str(&self.url_text);
        text.push('\n');
        text.push_str("model=");
        text.push_str(&self.model);
        text.push('\n');
        text.push_str("key=");
        text.push_str(&self.key);
        text.push('\n');
        text.push_str("reasoning=");
        text.push_str(if self.show_reasoning { "on" } else { "off" });
        text.push('\n');
        if text.len() > CONFIG_MAX {
            return Err(String::from("config too long"));
        }
        let _ = syscall::file_mkdir(CONFIG_DIR);
        let result = syscall::file_create(CONFIG_PATH);
        if is_error(result) {
            return Err(file_error(result));
        }
        let fd = syscall::file_open(CONFIG_PATH, true);
        if is_error(fd) {
            return Err(file_error(fd));
        }
        let bytes = text.as_bytes();
        let mut written = 0usize;
        while written < bytes.len() {
            let count = syscall::file_write(fd, &bytes[written..]);
            if is_error(count) || count == 0 {
                let _ = syscall::file_close(fd);
                return Err(file_error(count));
            }
            written += count as usize;
        }
        let closed = syscall::file_close(fd);
        if is_error(closed) {
            return Err(file_error(closed));
        }
        Ok(())
    }

    fn report_save(&self, result: Result<(), String>) {
        if let Err(error) = result {
            self.line(&format!("[not saved: {}]", error));
        }
    }

    // ---- context estimate and window -----------------------------------

    fn context_limit(&self) -> u32 {
        if self.ctx_manual > 0 {
            self.ctx_manual
        } else {
            self.ctx_server
        }
    }

    fn history_bytes(&self) -> usize {
        let mut total = 0usize;
        for message in &self.history {
            total += message.content.len();
        }
        total
    }

    fn context_used(&self) -> (u32, bool) {
        if self.ctx_prompt_tokens > 0 && self.ctx_prompt_msgs <= self.history.len() {
            let mut total = self.ctx_prompt_tokens;
            for message in &self.history[self.ctx_prompt_msgs..] {
                total = total.saturating_add(estimate_message(message.role, &message.content));
            }
            (total, false)
        } else {
            let mut total = 0u32;
            for message in &self.history {
                total = total.saturating_add(estimate_message(message.role, &message.content));
            }
            (total, true)
        }
    }

    fn context_text(&self) -> String {
        let (used, estimated) = self.context_used();
        let tilde = if estimated { "~" } else { "" };
        let limit = self.context_limit();
        if limit > 0 {
            let pct = used.saturating_mul(100) / limit;
            format!(
                "ctx {}{}/{} {}%",
                tilde,
                fmt_tokens(used),
                fmt_tokens(limit),
                pct
            )
        } else {
            format!("ctx {}{}", tilde, fmt_tokens(used))
        }
    }

    fn refresh_ctx_limit(&mut self, force: bool) {
        if self.model.is_empty() {
            return;
        }
        let Some(url) = self.url.clone() else {
            return;
        };
        let key = format!("{}|{}", self.url_text, self.model);
        if !force && self.ctx_key == key {
            return;
        }
        self.ctx_key = key;
        self.ctx_server = 0;
        let root = url.root_path();
        let props = format!("{}/props", root);
        if let Some(count) = self.probe_props(&props) {
            self.ctx_server = count;
            return;
        }
        let model_props = format!("{}/props?model={}", root, http::encode_query(&self.model));
        if let Some(count) = self.probe_props(&model_props) {
            self.ctx_server = count;
            return;
        }
        if let Some(info) = self.models.iter().find(|item| item.id == self.model) {
            // Router launch args are the running window. `context_length` is
            // the model's maximum, which can be much larger.
            let count = if info.ctx_args > 0 {
                info.ctx_args
            } else {
                info.context_length
            };
            if count > 0 {
                self.ctx_server = count;
                return;
            }
        }
        let other = format!("{}/api/v0/models/{}", root, http::encode_path(&self.model));
        if let Ok(collected) =
            self.http_collect("GET", &other, None, MAX_JSON_BODY, PROBE_TIMEOUT_MS)
        {
            if let Some(count) = http::lmstudio_ctx(&collected.body) {
                self.ctx_server = count;
            }
        }
    }

    fn probe_props(&mut self, path: &str) -> Option<u32> {
        let collected = self
            .http_collect("GET", path, None, MAX_JSON_BODY, PROBE_TIMEOUT_MS)
            .ok()?;
        http::props_n_ctx(&collected.body)
    }

    // ---- network helpers ------------------------------------------------

    fn wait_tick(&mut self, timeout: u32, cancel_on_esc: bool) -> Result<(), Stop> {
        let _ = self.win().wait_event_timeout(timeout);
        loop {
            match self.win().next_event() {
                Ok(Some(Event::Close)) => syscall::exit(0),
                Ok(Some(Event::Resize { width, height })) => {
                    self.win_w = width.max(MIN_W as u32);
                    self.win_h = height.max(MIN_H as u32);
                    self.show_status();
                }
                Ok(Some(Event::Input { control })) if control == TERM_ID => {
                    self.pending_input = true;
                }
                Ok(Some(Event::Key(word))) => {
                    if cancel_on_esc
                        && event_flags(word) & key_flag::RELEASED == 0
                        && event_code(word) == key_code::ESCAPE
                    {
                        return Err(Stop::Cancelled);
                    }
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => syscall::exit(1),
            }
        }
        Ok(())
    }

    fn open_socket(&mut self, url: &Url) -> Result<u32, Stop> {
        let host = url.host.as_bytes();
        loop {
            let result = if url.tls {
                syscall::tls_open(host, url.port)
            } else {
                syscall::net_open(host, url.port)
            };
            if result == 0 {
                self.wait_tick(50, false)?;
                continue;
            }
            if is_error(result) {
                return Err(Stop::Error(String::from(net_error(result))));
            }
            let fd = result;
            loop {
                let flags = syscall::net_state(fd);
                if is_error(flags) {
                    let _ = syscall::net_close(fd);
                    return Err(Stop::Error(String::from("socket failed")));
                }
                if flags & state::ERROR != 0 {
                    let _ = syscall::net_close(fd);
                    return Err(Stop::Error(String::from(if url.tls {
                        "TLS connection failed"
                    } else {
                        "connection failed"
                    })));
                }
                if flags & state::OPEN != 0 {
                    return Ok(fd);
                }
                if let Err(stop) = self.wait_tick(20, true) {
                    let _ = syscall::net_close(fd);
                    return Err(stop);
                }
            }
        }
    }

    fn close_socket(&self, fd: u32) {
        let _ = syscall::net_close(fd);
    }

    fn send_all(&mut self, fd: u32, data: &[u8]) -> Result<(), Stop> {
        let mut sent = 0usize;
        while sent < data.len() {
            let end = (sent + IO_BUF).min(data.len());
            let count = syscall::net_send(fd, &data[sent..end]);
            if is_error(count) {
                return Err(Stop::Error(String::from("send failed")));
            }
            if count == 0 {
                let flags = syscall::net_state(fd);
                if is_error(flags) || flags & state::ERROR != 0 {
                    return Err(Stop::Error(String::from("connection failed")));
                }
                self.wait_tick(10, true)?;
                continue;
            }
            sent += count as usize;
        }
        Ok(())
    }

    fn build_request(&self, url: &Url, method: &str, path: &str, body: Option<&str>) -> String {
        let mut out = String::new();
        out.push_str(method);
        out.push(' ');
        out.push_str(path);
        out.push_str(" HTTP/1.1\r\nHost: ");
        out.push_str(&url.host_header());
        out.push_str("\r\nConnection: close\r\n");
        if !self.key.is_empty() {
            out.push_str("Authorization: Bearer ");
            out.push_str(&self.key);
            out.push_str("\r\n");
        }
        if let Some(body) = body {
            out.push_str("Content-Type: application/json\r\nContent-Length: ");
            out.push_str(&body.len().to_string());
            out.push_str("\r\n\r\n");
            out.push_str(body);
        } else {
            out.push_str("\r\n");
        }
        out
    }

    /// Send a request and collect the whole 200 reply body.
    fn http_collect(
        &mut self,
        method: &str,
        path: &str,
        body: Option<&str>,
        max_body: usize,
        timeout_ms: u32,
    ) -> Result<Collected, Stop> {
        let Some(url) = self.url.clone() else {
            return Err(Stop::Error(String::from("bad URL; use /url <base>")));
        };
        let request = self.build_request(&url, method, path, body);
        let fd = self.open_socket(&url)?;
        if let Err(stop) = self.send_all(fd, request.as_bytes()) {
            self.close_socket(fd);
            return Err(stop);
        }
        let mut reader = http::Reader::new();
        let mut rx = vec![0u8; IO_BUF];
        let mut collected = Vec::new();
        let mut status = 0u16;
        let mut saw_head = false;
        let mut bad_encoding = false;
        let started = now_ms();
        let outcome = loop {
            let flags = syscall::net_state(fd);
            if is_error(flags) {
                break Err(Stop::Error(String::from("socket failed")));
            }
            if flags & state::ERROR != 0 {
                break Err(Stop::Error(String::from("connection failed")));
            }
            let mut got_any = false;
            let mut failed = None;
            loop {
                let count = syscall::net_recv(fd, &mut rx);
                if is_error(count) {
                    failed = Some(Stop::Error(String::from("receive failed")));
                    break;
                }
                if count == 0 {
                    break;
                }
                got_any = true;
                if let Err(error) = reader.feed(&rx[..count as usize], &mut collected) {
                    failed = Some(Stop::Error(String::from(error)));
                    break;
                }
                if !saw_head {
                    if let Some(head) = reader.head() {
                        saw_head = true;
                        status = head.status;
                        bad_encoding = !head.encoding.is_empty() && head.encoding != "identity";
                    }
                }
                if bad_encoding {
                    failed = Some(Stop::Error(String::from("gzip not supported")));
                    break;
                }
                let cap = if status == 200 { max_body } else { 2048 };
                if collected.len() > cap {
                    failed = Some(Stop::Error(String::from(if status == 200 {
                        "response too large"
                    } else {
                        "server error"
                    })));
                    break;
                }
                if reader.done() {
                    break;
                }
            }
            if let Some(stop) = failed {
                break Err(stop);
            }
            if reader.done() {
                break Ok(());
            }
            if !got_any {
                if flags & state::EOF != 0 {
                    break Ok(());
                }
                if timeout_ms > 0 && now_ms().saturating_sub(started) > timeout_ms as u64 {
                    break Err(Stop::Error(String::from("timeout")));
                }
                if let Err(stop) = self.wait_tick(20, true) {
                    break Err(stop);
                }
            }
        };
        self.close_socket(fd);
        outcome?;
        if !saw_head {
            return Err(Stop::Error(String::from("no reply")));
        }
        if status != 200 {
            return Err(Stop::Error(status_error(status, &collected)));
        }
        Ok(Collected { body: collected })
    }

    fn fetch_models(&mut self) -> Result<(), String> {
        let Some(url) = self.url.clone() else {
            return Err(String::from("bad URL; use /url <base>"));
        };
        let path = format!("{}/models", url.base);
        let collected = self
            .http_collect("GET", &path, None, MAX_JSON_BODY, 0)
            .map_err(Stop::text)?;
        self.models = http::parse_models(&collected.body).map_err(|e| String::from(e))?;
        Ok(())
    }

    // ---- chat -----------------------------------------------------------

    fn estimate_with(&self, user_text: &str) -> u32 {
        let (used, _) = self.context_used();
        used.saturating_add(estimate_message(Role::User, user_text))
    }

    fn build_chat_body(&self, user_text: &str) -> Result<String, String> {
        let mut out = String::new();
        out.push_str("{\"model\":\"");
        json::escape_into(&self.model, &mut out);
        out.push_str("\",\"messages\":[");
        let mut first = true;
        for message in &self.history {
            if !first {
                out.push(',');
            }
            first = false;
            out.push_str("{\"role\":\"");
            out.push_str(message.role.name());
            out.push_str("\",\"content\":\"");
            json::escape_into(&message.content, &mut out);
            out.push_str("\"}");
        }
        if !first {
            out.push(',');
        }
        out.push_str("{\"role\":\"user\",\"content\":\"");
        json::escape_into(user_text, &mut out);
        out.push_str("\"}],\"stream\":true");
        if self.stream_options {
            out.push_str(",\"stream_options\":{\"include_usage\":true}");
        }
        out.push('}');
        if out.len() > MAX_REQUEST {
            return Err(String::from("request too large"));
        }
        Ok(out)
    }

    fn trim_history(&mut self) -> bool {
        let mut dropped = false;
        while self.history.len() > MAX_HISTORY_MSGS || self.history_bytes() > MAX_HISTORY_BYTES {
            let remove = if self.history.len() >= 2 { 2 } else { 1 };
            for _ in 0..remove {
                if !self.history.is_empty() {
                    self.history.remove(0);
                }
            }
            dropped = true;
        }
        dropped
    }

    fn chat_stream(&mut self, url: &Url, body: &str) -> Result<ChatResult, Stop> {
        let path = format!("{}/chat/completions", url.base);
        let request = self.build_request(url, "POST", &path, Some(body));
        let fd = self.open_socket(url)?;
        if let Err(stop) = self.send_all(fd, request.as_bytes()) {
            self.close_socket(fd);
            return Err(stop);
        }
        let mut reader = http::Reader::new();
        let mut rx = vec![0u8; IO_BUF];
        let mut decoded: Vec<u8> = Vec::new();
        let mut err_body: Vec<u8> = Vec::new();
        let mut json_body: Vec<u8> = Vec::new();
        let mut lines = http::SseLines::new();
        let mut content = String::new();
        let mut reasoning = String::new();
        let mut reasoning_started = false;
        let mut answer_started = false;
        let mut prompt_tokens = 0u32;
        let mut completion_tokens = 0u32;
        let mut finish_reason: Option<String> = None;
        let mut status = 0u16;
        let mut saw_head = false;
        let mut bad_encoding = false;
        let mut sse = false;
        let mut failed: Option<Stop> = None;

        'read: loop {
            let flags = syscall::net_state(fd);
            if is_error(flags) {
                failed = Some(Stop::Error(String::from("socket failed")));
                break;
            }
            if flags & state::ERROR != 0 {
                failed = Some(Stop::Error(String::from("connection failed")));
                break;
            }
            let mut got_any = false;
            loop {
                let count = syscall::net_recv(fd, &mut rx);
                if is_error(count) {
                    failed = Some(Stop::Error(String::from("receive failed")));
                    break 'read;
                }
                if count == 0 {
                    break;
                }
                got_any = true;
                decoded.clear();
                if let Err(error) = reader.feed(&rx[..count as usize], &mut decoded) {
                    failed = Some(Stop::Error(String::from(error)));
                    break 'read;
                }
                if !saw_head {
                    if let Some(head) = reader.head() {
                        saw_head = true;
                        status = head.status;
                        sse = head.content_type.contains("text/event-stream");
                        bad_encoding = !head.encoding.is_empty() && head.encoding != "identity";
                    }
                }
                if bad_encoding {
                    failed = Some(Stop::Error(String::from("gzip not supported")));
                    break 'read;
                }
                if status != 200 {
                    if err_body.len() < 2048 && !decoded.is_empty() {
                        let take = (2048 - err_body.len()).min(decoded.len());
                        err_body.extend_from_slice(&decoded[..take]);
                    }
                } else if sse {
                    let result = lines.feed(&decoded, &mut |payload| {
                        let value = json::parse(payload)?;
                        let chunk = http::extract_chunk(&value, true);
                        if chunk.prompt_tokens > 0 {
                            prompt_tokens = chunk.prompt_tokens;
                        }
                        if chunk.completion_tokens > 0 {
                            completion_tokens = chunk.completion_tokens;
                        }
                        if let Some(reason) = chunk.finish_reason {
                            finish_reason = Some(reason);
                        }
                        if let Some(text) = chunk.reasoning {
                            if !text.is_empty() {
                                if content.len() + reasoning.len() + text.len() > MAX_REPLY {
                                    return Err("reply too long");
                                }
                                reasoning.push_str(&text);
                                if self.show_reasoning {
                                    if !reasoning_started {
                                        if answer_started {
                                            self.write("\n[reasoning]\n");
                                        } else {
                                            self.write("[reasoning]\n");
                                        }
                                        reasoning_started = true;
                                    }
                                    let clean = sanitize(&text);
                                    if !clean.is_empty() {
                                        self.write(&clean);
                                    }
                                }
                            }
                        }
                        if let Some(text) = chunk.content {
                            if !text.is_empty() {
                                if content.len() + reasoning.len() + text.len() > MAX_REPLY {
                                    return Err("reply too long");
                                }
                                content.push_str(&text);
                                let clean = sanitize(&text);
                                if !clean.is_empty() {
                                    if !answer_started {
                                        if reasoning_started {
                                            self.write("\n\nAssistant: ");
                                        } else {
                                            self.write("Assistant: ");
                                        }
                                        answer_started = true;
                                    }
                                    self.write(&clean);
                                }
                            }
                        }
                        Ok(())
                    });
                    if let Err(error) = result {
                        failed = Some(Stop::Error(String::from(error)));
                        break 'read;
                    }
                    if lines.saw_done() {
                        break 'read;
                    }
                } else {
                    if json_body.len() + decoded.len() > MAX_NONSTREAM_BODY {
                        failed = Some(Stop::Error(String::from("reply body too large")));
                        break 'read;
                    }
                    json_body.extend_from_slice(&decoded);
                }
                if reader.done() {
                    break 'read;
                }
            }
            if !got_any {
                if flags & state::EOF != 0 {
                    break;
                }
                if let Err(stop) = self.wait_tick(20, true) {
                    failed = Some(stop);
                    break;
                }
            }
        }
        self.close_socket(fd);
        if let Some(stop) = failed {
            return Err(stop);
        }
        if !saw_head {
            return Err(Stop::Error(String::from("no reply")));
        }
        if status != 200 {
            return Err(Stop::Error(status_error(status, &err_body)));
        }
        if sse {
            if content.is_empty() {
                return Err(Stop::Error(String::from("empty reply")));
            }
            Ok(ChatResult {
                content,
                prompt_tokens,
                completion_tokens,
                finish_reason,
            })
        } else {
            let value = json::parse(&json_body).map_err(|e| Stop::Error(String::from(e)))?;
            let chunk = http::extract_chunk(&value, false);
            let text = chunk.content.unwrap_or_default();
            let thought = chunk.reasoning.unwrap_or_default();
            if text.is_empty() {
                return Err(Stop::Error(String::from("empty reply")));
            }
            if text.len() + thought.len() > MAX_REPLY {
                return Err(Stop::Error(String::from("reply too long")));
            }
            if self.show_reasoning && !thought.is_empty() {
                let clean = sanitize(&thought);
                if !clean.is_empty() {
                    self.write("[reasoning]\n");
                    self.write(&clean);
                    self.write("\n\n");
                }
            }
            self.write("Assistant: ");
            let clean = sanitize(&text);
            self.write(&clean);
            Ok(ChatResult {
                content: text,
                prompt_tokens: chunk.prompt_tokens,
                completion_tokens: chunk.completion_tokens,
                finish_reason: chunk.finish_reason,
            })
        }
    }

    fn run_turn(&mut self, url: &Url, user_text: &str) -> Result<ChatResult, Stop> {
        let body = self.build_chat_body(user_text).map_err(Stop::Error)?;
        self.chat_stream(url, &body)
    }

    fn send_chat(&mut self, user_text: &str) {
        let Some(url) = self.url.clone() else {
            self.line("[error: bad URL; use /url <base>]");
            return;
        };
        if self.model.is_empty() {
            self.line("[error: no model; use /models and /model <id>]");
            return;
        }
        let limit = self.context_limit();
        if limit > 0 {
            let total = self.estimate_with(user_text);
            if total >= limit {
                self.line(&format!(
                    "[context full: ~{} of {} tokens. /reset clears it]",
                    fmt_tokens(total),
                    fmt_tokens(limit)
                ));
                return;
            }
        }
        self.busy = true;
        self.show_status();
        let mut result = self.run_turn(&url, user_text);
        if let Err(Stop::Error(error)) = &result {
            if self.stream_options && error.contains("stream_options") {
                self.stream_options = false;
                result = self.run_turn(&url, user_text);
            }
        }
        match result {
            Ok(chat) => {
                self.write("\n\n");
                self.history.push(Message {
                    role: Role::User,
                    content: String::from(user_text),
                });
                self.history.push(Message {
                    role: Role::Assistant,
                    content: chat.content,
                });
                if chat.prompt_tokens > 0 {
                    self.ctx_prompt_tokens = chat.prompt_tokens;
                    self.ctx_prompt_msgs = self.history.len();
                }
                if self.trim_history() {
                    self.line("[old turns dropped]");
                }
                self.last_user = Some(String::from(user_text));
                self.last_turn_in_history = true;
                if let Some(reason) = &chat.finish_reason {
                    if reason == "length" {
                        self.line("[the reply hit the server's token limit and was cut off]");
                    }
                }
                let limit = self.context_limit();
                if limit > 0 {
                    let (used, _) = self.context_used();
                    let pct = used.saturating_mul(100) / limit;
                    if pct >= CTX_WARN_PCT {
                        self.line(&format!(
                            "[context {}% full: {} of {} tokens. /reset frees space]",
                            pct,
                            fmt_tokens(used),
                            fmt_tokens(limit)
                        ));
                    }
                }
            }
            Err(Stop::Cancelled) => {
                self.write("\n[stopped]\n\n");
                self.last_user = Some(String::from(user_text));
                self.last_turn_in_history = false;
            }
            Err(Stop::Error(error)) => {
                let clean = sanitize(&error);
                self.write(&format!("\n[error: {}]\n\n", clean));
                self.last_user = Some(String::from(user_text));
                self.last_turn_in_history = false;
            }
        }
        self.busy = false;
        self.show_status();
    }

    // ---- commands -------------------------------------------------------

    fn show_help(&self) {
        let lines = [
            "Commands:",
            "  /help                  show this list",
            "  /models                list server models",
            "  /model [id]            show or set the model",
            "  /url [base]            show or set the server URL",
            "  /key [key]             set or clear the API key",
            "  /ctx [N|auto|refresh]  show or set the context window",
            "  /reasoning [on|off]    show or hide model reasoning",
            "  /reset                 clear the conversation",
            "  /retry                 send the last message again",
            "  /quit                  exit",
            "",
            "Esc stops a reply. Config: apps/llm/files/config.",
            "The API key is stored in plain text in that file.",
            "",
        ];
        for line in lines {
            self.line(line);
        }
    }

    fn pick_default_model(&self) -> Option<String> {
        for item in &self.models {
            if !item.embedding {
                return Some(item.id.clone());
            }
        }
        self.models.first().map(|item| item.id.clone())
    }

    fn fetch_and_report_models(&mut self) -> bool {
        match self.fetch_models() {
            Ok(()) => {
                if self.model.is_empty() {
                    if let Some(first) = self.pick_default_model() {
                        self.model = first;
                        if self.config_ok {
                            let saved = self.save_config();
                            self.report_save(saved);
                        }
                    }
                }
                true
            }
            Err(error) => {
                self.line(&format!("[models: {}]", sanitize(&error)));
                false
            }
        }
    }

    fn cmd_models(&mut self) {
        if self.fetch_and_report_models() {
            let count = self.models.len();
            self.line(&format!("Models ({}):", count));
            for item in self.models.iter().take(64) {
                let marker = if item.id == self.model { "* " } else { "  " };
                self.line(&format!("{}{}", marker, sanitize(&item.id)));
            }
            if count > 64 {
                self.line(&format!("  ... and {} more", count - 64));
            }
            self.refresh_ctx_limit(false);
            self.show_status();
        }
    }

    fn cmd_model(&mut self, rest: &str) {
        if rest.is_empty() {
            let name = if self.model.is_empty() {
                "(none)"
            } else {
                self.model.as_str()
            };
            self.line(&format!("[model: {}]", name));
            return;
        }
        self.model = String::from(rest);
        let saved = self.save_config();
        self.line(&format!("[model set to {}]", sanitize(&self.model)));
        self.report_save(saved);
        self.refresh_ctx_limit(true);
        self.show_status();
    }

    fn cmd_url(&mut self, rest: &str) {
        if rest.is_empty() {
            self.line(&format!("[url: {}]", self.url_text));
            return;
        }
        match http::parse_url(rest) {
            Ok(_) => {
                self.set_url_text(rest);
                let saved = self.save_config();
                self.line(&format!("[url set to {}]", self.url_text));
                self.report_save(saved);
                self.models.clear();
                self.ctx_server = 0;
                self.ctx_key.clear();
                if self.fetch_and_report_models() {
                    self.line(&format!("[models: {} found]", self.models.len()));
                    self.refresh_ctx_limit(true);
                }
                self.show_status();
            }
            Err(error) => {
                self.line(&format!("[bad URL: {}]", error));
            }
        }
    }

    fn cmd_key(&mut self, rest: &str) {
        if rest.is_empty() {
            self.key.clear();
            let saved = self.save_config();
            self.line("[key cleared]");
            self.report_save(saved);
        } else {
            self.key = String::from(rest);
            let saved = self.save_config();
            self.line("[key set]");
            self.report_save(saved);
        }
    }

    fn cmd_reasoning(&mut self, rest: &str) {
        let arg = rest.trim().to_ascii_lowercase();
        if arg.is_empty() {
            self.line(&format!(
                "[reasoning: {}]",
                if self.show_reasoning { "on" } else { "off" }
            ));
            return;
        }
        match arg.as_str() {
            "on" | "yes" | "1" | "true" => {
                self.show_reasoning = true;
                let saved = self.save_config();
                self.line("[reasoning on]");
                self.report_save(saved);
            }
            "off" | "no" | "0" | "false" => {
                self.show_reasoning = false;
                let saved = self.save_config();
                self.line("[reasoning off]");
                self.report_save(saved);
            }
            _ => self.line("[usage: /reasoning [on|off]]"),
        }
    }

    fn cmd_ctx(&mut self, rest: &str) {
        let arg = rest.trim();
        if arg.is_empty() {
            let (used, estimated) = self.context_used();
            let how = if estimated {
                "estimated from the text"
            } else {
                "server's count for the last request plus an estimate for newer messages"
            };
            self.line(&format!(
                "[context used: {}{} tokens, {}]",
                if estimated { "~" } else { "" },
                used,
                how
            ));
            let limit = self.context_limit();
            if limit > 0 {
                let source = if self.ctx_manual > 0 {
                    "set by you"
                } else {
                    "reported by the server"
                };
                self.line(&format!(
                    "[window: {} tokens ({}% used), {}]",
                    limit,
                    used.saturating_mul(100) / limit,
                    source
                ));
            } else {
                self.line("[window: unknown; use /ctx N or /ctx refresh]");
            }
            return;
        }
        if arg == "refresh" {
            self.refresh_ctx_limit(true);
            self.line(&format!(
                "[window: {}]",
                match self.context_limit() {
                    0 => String::from("unknown"),
                    value => format!("{} tokens", value),
                }
            ));
            self.show_status();
            return;
        }
        if arg == "auto" || arg == "none" || arg == "clear" {
            self.ctx_manual = 0;
            self.ctx_key.clear();
            self.refresh_ctx_limit(true);
            self.line("[window: auto]");
            self.show_status();
            return;
        }
        match parse_token_count(arg) {
            Some(count) => {
                self.ctx_manual = count;
                self.line(&format!("[context window set to {} tokens]", count));
                self.show_status();
            }
            None => self.line("[usage: /ctx [N|auto|refresh], for example /ctx 16k]"),
        }
    }

    fn handle_line(&mut self, raw: &str) -> bool {
        let line = raw.trim();
        if line.is_empty() {
            return true;
        }
        if line.starts_with('/') {
            let (command, rest) = match line.find(' ') {
                Some(at) => (&line[..at], line[at + 1..].trim()),
                None => (line, ""),
            };
            match command {
                "/quit" | "/exit" => syscall::exit(0),
                "/help" => self.show_help(),
                "/models" => self.cmd_models(),
                "/model" => self.cmd_model(rest),
                "/url" => self.cmd_url(rest),
                "/key" => self.cmd_key(rest),
                "/ctx" => self.cmd_ctx(rest),
                "/reasoning" => self.cmd_reasoning(rest),
                "/reset" => {
                    self.history.clear();
                    self.last_turn_in_history = false;
                    self.ctx_prompt_tokens = 0;
                    self.ctx_prompt_msgs = 0;
                    let _ = syscall::terminal_write(
                        self.win().handle(),
                        TERM_ID,
                        b"",
                        terminal_mode::CLEAR,
                    );
                    self.line("[conversation cleared]");
                    self.show_status();
                }
                "/retry" => {
                    let Some(text) = self.last_user.clone() else {
                        self.line("[no message to retry]");
                        return true;
                    };
                    if self.last_turn_in_history && self.history.len() >= 2 {
                        self.history.pop();
                        self.history.pop();
                        self.last_turn_in_history = false;
                    }
                    if self.ctx_prompt_tokens > 0 && self.ctx_prompt_msgs > self.history.len() {
                        self.ctx_prompt_tokens = 0;
                        self.ctx_prompt_msgs = 0;
                    }
                    self.line("[retry]");
                    self.send_chat(&text);
                }
                _ => {
                    self.line(&format!(
                        "[unknown command: {}; /help lists commands]",
                        command
                    ));
                }
            }
            return true;
        }
        self.last_turn_in_history = false;
        self.send_chat(line);
        true
    }

    fn handle_input(&mut self) {
        let mut buf = vec![0u8; TERMINAL_LINE_MAX];
        let count = match self.win().terminal_read(TERM_ID, &mut buf) {
            Ok(count) => count,
            Err(_) => return,
        };
        let text = String::from_utf8_lossy(&buf[..count]).into_owned();
        if self.handle_line(&text) {
            self.write("User: ");
        }
        self.show_status();
    }

    fn startup(&mut self) {
        self.write("LLM Chat: an OpenAI-compatible chat client over HTTP or HTTPS.\n");
        self.write("Type a message and press Enter. Esc stops a reply.\n");
        self.write("/help lists the commands.\n\n");
        if self.fetch_and_report_models() {
            self.refresh_ctx_limit(true);
        }
        self.write("User: ");
        self.show_status();
    }
}

fn now_ms() -> u64 {
    syscall::clock_millis().unwrap_or(0)
}

fn net_error(code: u32) -> &'static str {
    if code == ERR_DENIED {
        "network denied or off"
    } else {
        match code {
            syscall::ERR_NO_SPACE => "no free socket",
            syscall::ERR_BAD_COMMAND => "bad host or port",
            syscall::ERR_BAD_BUFFER => "bad host buffer",
            _ => "network failed",
        }
    }
}

fn file_error(code: u32) -> String {
    if code == ERR_DENIED {
        String::from("denied (files capability)")
    } else {
        format!("write failed ({})", code)
    }
}

fn status_error(status: u16, body: &[u8]) -> String {
    let short = short_body(body);
    if short.is_empty() {
        format!("Status {}", status)
    } else {
        format!("Status {}: {}", status, short)
    }
}

fn short_body(body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    let mut out = String::new();
    let mut count = 0usize;
    for ch in text.chars() {
        let ch = if ch.is_control() { ' ' } else { ch };
        if ch == ' ' && (out.is_empty() || out.ends_with(' ')) {
            continue;
        }
        out.push(ch);
        count += 1;
        if count >= 160 {
            out.push_str("...");
            break;
        }
    }
    String::from(out.trim())
}

/// Drop control bytes that terminal text does not take, except newline and tab.
fn sanitize(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if ch == '\n' || ch == '\t' || (!ch.is_control() && ch != '\u{7f}') {
            out.push(ch);
        }
    }
    out
}

fn truncate_cells(text: &str, cells: usize) -> String {
    let mut out = String::new();
    let mut used = 0usize;
    for ch in text.chars() {
        let width = if ch.is_ascii() { 1 } else { 2 };
        if used + width > cells {
            break;
        }
        used += width;
        out.push(ch);
    }
    out
}

fn estimate_tokens(text: &str) -> u32 {
    if text.is_empty() {
        return 0;
    }
    let mut ascii = 0u32;
    let mut other = 0u32;
    for ch in text.chars() {
        if ch.is_ascii() {
            ascii += 1;
        } else {
            other += 1;
        }
    }
    (ascii * 2) / 7 + other + 1
}

fn estimate_message(role: Role, content: &str) -> u32 {
    let _ = role;
    estimate_tokens(content).saturating_add(12)
}

fn fmt_tokens(count: u32) -> String {
    if count < 1000 {
        format!("{}", count)
    } else if count < 10000 {
        format!("{}.{}k", count / 1000, (count % 1000) / 100)
    } else {
        format!("{}k", count / 1000)
    }
}

fn parse_token_count(text: &str) -> Option<u32> {
    let lower = text.trim().to_ascii_lowercase();
    if let Some(rest) = lower.strip_suffix('k') {
        let value: u32 = rest.trim().parse().ok()?;
        let scaled = value.checked_mul(1024)?;
        if scaled > 0 { Some(scaled) } else { None }
    } else {
        let value: u32 = lower.parse().ok()?;
        if value > 0 { Some(value) } else { None }
    }
}

static APP: StaticCell<App> = StaticCell::new(App::new());
static LIST_BUF: StaticCell<[u32; LIST_WORDS]> = StaticCell::new([0; LIST_WORDS]);

#[unsafe(no_mangle)]
pub extern "C" fn sver_main() -> ! {
    let app = unsafe { &mut *APP.get() };
    let buffer: &'static mut [u32; LIST_WORDS] = unsafe { &mut *LIST_BUF.get() };
    app.list = Some(DrawList::new(buffer));
    app.win_w = WIN_W as u32;
    app.win_h = WIN_H as u32;
    let window = match Window::create_resizable(WIN_W, WIN_H, MIN_W, MIN_H, b"LLM Chat") {
        Ok(window) => window,
        Err(_) => syscall::exit(1),
    };
    app.window = Some(window);
    app.set_url_text(DEFAULT_URL);
    let anchors = anchor::LEFT | anchor::RIGHT | anchor::TOP | anchor::BOTTOM;
    let term_h = WIN_H - 8 - STATUS_H - 4;
    let desc = ControlDesc::anchored(TERMINAL, TERM_ID, 8, 8, WIN_W - 16, term_h, anchors);
    if window
        .control_set_desc(desc, b"Type a message and press Enter")
        .is_err()
    {
        syscall::exit(1);
    }
    let _ = window.control_focus(TERM_ID);
    // Draw the window and status strip before blocking on config or network.
    app.show_status();
    app.load_config();
    app.startup();

    loop {
        if app.pending_input {
            app.pending_input = false;
            app.handle_input();
        }
        loop {
            match window.next_event() {
                Ok(Some(Event::Close)) => syscall::exit(0),
                Ok(Some(Event::Input { control })) if control == TERM_ID => {
                    app.handle_input();
                }
                Ok(Some(Event::Resize { width, height })) => {
                    app.win_w = width.max(MIN_W as u32);
                    app.win_h = height.max(MIN_H as u32);
                    app.show_status();
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => syscall::exit(1),
            }
        }
        if window.wait_event().is_err() {
            syscall::exit(1);
        }
    }
}
