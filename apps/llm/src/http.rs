//! URL parsing and a small HTTP/1.1 reader for the LLM client.
//!
//! The reader takes socket bytes and returns the reply body for
//! `Content-Length`, chunked or close-delimited replies. SSE lines and chat
//! chunks are decoded from the returned body bytes.

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::json::{self, Value};

const MAX_HEADER: usize = 8192;
const MAX_SSE_LINE: usize = 8192;

#[derive(Clone)]
pub struct Url {
    pub tls: bool,
    pub host: String,
    pub port: u16,
    /// Base path without a trailing slash, for example `/v1`.
    pub base: String,
}

impl Url {
    pub fn default_port(&self) -> u16 {
        if self.tls { 443 } else { 80 }
    }

    /// The server root path, without a trailing `/v1` path. Probes use paths
    /// under this root. It is empty when the base path is `/v1` or empty.
    pub fn root_path(&self) -> String {
        let root = match self.base.strip_suffix("/v1") {
            Some(stripped) => stripped,
            None => self.base.as_str(),
        };
        String::from(root)
    }

    pub fn host_header(&self) -> String {
        let mut out = String::new();
        out.push_str(&self.host);
        if self.port != self.default_port() {
            out.push(':');
            out.push_str(&self.port.to_string());
        }
        out
    }
}

pub fn parse_url(input: &str) -> Result<Url, &'static str> {
    let text = input.trim();
    let (tls, rest) = if let Some(rest) = text.strip_prefix("http://") {
        (false, rest)
    } else if let Some(rest) = text.strip_prefix("https://") {
        (true, rest)
    } else {
        return Err("URL must start with http:// or https://");
    };
    if rest.is_empty() {
        return Err("bad URL");
    }
    if rest.contains('?') || rest.contains('#') {
        return Err("no query or fragment in URL");
    }
    if rest.contains('@') {
        return Err("no user info in URL");
    }
    let (authority, path) = match rest.find('/') {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, ""),
    };
    if authority.is_empty() {
        return Err("bad URL");
    }
    let (host, port) = if authority.starts_with('[') {
        return Err("IPv6 not supported");
    } else if let Some(at) = authority.rfind(':') {
        let digits = &authority[at + 1..];
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err("bad port");
        }
        let port: u32 = digits.parse().map_err(|_| "bad port")?;
        if !(1..=65535).contains(&port) {
            return Err("bad port");
        }
        (&authority[..at], port as u16)
    } else {
        (authority, if tls { 443 } else { 80 })
    };
    if host.is_empty() {
        return Err("bad URL");
    }
    if host.len() > 255 {
        return Err("host too long");
    }
    if host.contains(':') || host.contains('[') || host.contains(']') {
        return Err("bad host");
    }
    if host
        .bytes()
        .any(|b| b <= 0x20 || b == 0x7f || b == b'/' || b == b'@')
    {
        return Err("bad host");
    }
    let mut base = String::from(path);
    while base.ends_with('/') {
        base.pop();
    }
    Ok(Url {
        tls,
        host: String::from(host),
        port,
        base,
    })
}

/// Percent-encode a value for a query string.
pub fn encode_query(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::new();
    for &byte in text.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0xf) as usize] as char);
        }
    }
    out
}

/// Percent-encode a value for a path, keeping `/`.
pub fn encode_path(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::new();
    for &byte in text.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'/') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0xf) as usize] as char);
        }
    }
    out
}

pub struct ResponseHead {
    pub status: u16,
    pub content_type: String,
    pub encoding: String,
    pub chunked: bool,
    pub content_length: Option<u64>,
}

#[derive(PartialEq)]
enum Mode {
    Header,
    Chunked,
    Length,
    Close,
    Done,
}

struct Chunked {
    state: u8,
    left: usize,
    line: Vec<u8>,
    done: bool,
}

impl Chunked {
    fn new() -> Self {
        Self {
            state: 0,
            left: 0,
            line: Vec::new(),
            done: false,
        }
    }

    fn feed(&mut self, data: &[u8], out: &mut Vec<u8>) -> Result<(), &'static str> {
        let mut at = 0usize;
        while at < data.len() && !self.done {
            match self.state {
                0 => {
                    let byte = data[at];
                    at += 1;
                    if byte == b'\n' {
                        let mut line = &self.line[..];
                        if line.last() == Some(&b'\r') {
                            line = &line[..line.len() - 1];
                        }
                        let end = line.iter().position(|&b| b == b';').unwrap_or(line.len());
                        let mut text = &line[..end];
                        while let Some((&first, rest)) = text.split_first() {
                            if first == b' ' || first == b'\t' {
                                text = rest;
                            } else {
                                break;
                            }
                        }
                        while let Some((&last, rest)) = text.split_last() {
                            if last == b' ' || last == b'\t' {
                                text = rest;
                            } else {
                                break;
                            }
                        }
                        if text.is_empty() || text.len() > 16 {
                            return Err("bad chunked body");
                        }
                        let mut size = 0usize;
                        for &c in text {
                            let digit = match c {
                                b'0'..=b'9' => c - b'0',
                                b'a'..=b'f' => c - b'a' + 10,
                                b'A'..=b'F' => c - b'A' + 10,
                                _ => return Err("bad chunked body"),
                            };
                            size = size
                                .checked_mul(16)
                                .and_then(|v| v.checked_add(digit as usize))
                                .ok_or("bad chunked body")?;
                        }
                        self.line.clear();
                        if size == 0 {
                            self.state = 3;
                        } else {
                            self.left = size;
                            self.state = 1;
                        }
                    } else {
                        if self.line.len() >= 64 {
                            return Err("bad chunked body");
                        }
                        self.line.push(byte);
                    }
                }
                1 => {
                    let take = (data.len() - at).min(self.left);
                    out.extend_from_slice(&data[at..at + take]);
                    at += take;
                    self.left -= take;
                    if self.left == 0 {
                        self.state = 2;
                        self.line.clear();
                    }
                }
                2 => {
                    let byte = data[at];
                    at += 1;
                    self.line.push(byte);
                    if self.line.len() >= 2 {
                        if &self.line[..2] != b"\r\n" {
                            return Err("bad chunked body");
                        }
                        self.line.clear();
                        self.state = 0;
                    }
                }
                3 => {
                    let byte = data[at];
                    at += 1;
                    if byte == b'\n' {
                        let blank =
                            self.line.is_empty() || (self.line.len() == 1 && self.line[0] == b'\r');
                        self.line.clear();
                        if blank {
                            self.done = true;
                            self.state = 4;
                        }
                    } else {
                        if self.line.len() >= 2048 {
                            return Err("bad chunked body");
                        }
                        self.line.push(byte);
                    }
                }
                _ => self.done = true,
            }
        }
        Ok(())
    }
}

/// Stateful HTTP/1.1 reply reader.
pub struct Reader {
    header: Vec<u8>,
    mode: Mode,
    chunked: Chunked,
    length_left: u64,
    head: Option<ResponseHead>,
}

impl Reader {
    pub fn new() -> Self {
        Self {
            header: Vec::new(),
            mode: Mode::Header,
            chunked: Chunked::new(),
            length_left: 0,
            head: None,
        }
    }

    pub fn head(&self) -> Option<&ResponseHead> {
        self.head.as_ref()
    }

    pub fn done(&self) -> bool {
        self.mode == Mode::Done
    }

    /// Feed socket bytes and append decoded body bytes to `out`.
    pub fn feed(&mut self, mut data: &[u8], out: &mut Vec<u8>) -> Result<(), &'static str> {
        if self.mode == Mode::Header {
            while !data.is_empty() {
                let byte = data[0];
                data = &data[1..];
                self.header.push(byte);
                if self.header.len() > MAX_HEADER {
                    return Err("headers too long");
                }
                if self.header.len() >= 4 && &self.header[self.header.len() - 4..] == b"\r\n\r\n" {
                    let head = parse_head(&self.header)?;
                    self.mode = if head.chunked {
                        Mode::Chunked
                    } else if let Some(length) = head.content_length {
                        if length == 0 {
                            Mode::Done
                        } else {
                            self.length_left = length;
                            Mode::Length
                        }
                    } else {
                        Mode::Close
                    };
                    self.head = Some(head);
                    break;
                }
            }
            if self.head.is_none() || data.is_empty() {
                return Ok(());
            }
        }
        match self.mode {
            Mode::Header => {}
            Mode::Done => {}
            Mode::Length => {
                let take = (data.len() as u64).min(self.length_left) as usize;
                out.extend_from_slice(&data[..take]);
                self.length_left -= take as u64;
                if self.length_left == 0 {
                    self.mode = Mode::Done;
                }
            }
            Mode::Close => out.extend_from_slice(data),
            Mode::Chunked => {
                self.chunked.feed(data, out)?;
                if self.chunked.done {
                    self.mode = Mode::Done;
                }
            }
        }
        Ok(())
    }
}

fn parse_head(bytes: &[u8]) -> Result<ResponseHead, &'static str> {
    let text = core::str::from_utf8(bytes).map_err(|_| "bad headers")?;
    let mut lines = text.split("\r\n");
    let status_line = lines.next().ok_or("bad headers")?;
    let mut parts = status_line.split(' ');
    let protocol = parts.next().unwrap_or("");
    if !protocol.starts_with("HTTP/1.") {
        return Err("bad HTTP reply");
    }
    let code = parts.next().unwrap_or("");
    if code.len() != 3 {
        return Err("bad HTTP reply");
    }
    let status: u16 = code.parse().map_err(|_| "bad HTTP reply")?;
    let mut head = ResponseHead {
        status,
        content_type: String::new(),
        encoding: String::new(),
        chunked: false,
        content_length: None,
    };
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim();
        match name.as_str() {
            "content-type" => head.content_type = value.to_ascii_lowercase(),
            "content-encoding" => head.encoding = value.to_ascii_lowercase(),
            "transfer-encoding" => {
                if value.to_ascii_lowercase().contains("chunked") {
                    head.chunked = true;
                }
            }
            "content-length" => {
                if let Ok(length) = value.parse::<u64>() {
                    head.content_length = Some(length);
                }
            }
            _ => {}
        }
    }
    Ok(head)
}

/// Split SSE bytes into lines and hand each `data:` payload to `on_data`.
pub struct SseLines {
    line: Vec<u8>,
    done: bool,
}

impl SseLines {
    pub fn new() -> Self {
        Self {
            line: Vec::new(),
            done: false,
        }
    }

    pub fn saw_done(&self) -> bool {
        self.done
    }

    pub fn feed(
        &mut self,
        data: &[u8],
        on_data: &mut dyn FnMut(&[u8]) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        for &byte in data {
            if self.done {
                break;
            }
            if byte == b'\n' {
                let mut line = &self.line[..];
                if line.last() == Some(&b'\r') {
                    line = &line[..line.len() - 1];
                }
                if let Some(payload) = line.strip_prefix(b"data:") {
                    let payload = if payload.first() == Some(&b' ') {
                        &payload[1..]
                    } else {
                        payload
                    };
                    if payload == b"[DONE]" {
                        self.done = true;
                        self.line.clear();
                        break;
                    }
                    on_data(payload)?;
                }
                self.line.clear();
            } else {
                if self.line.len() >= MAX_SSE_LINE {
                    return Err("stream line too long");
                }
                self.line.push(byte);
            }
        }
        Ok(())
    }
}

pub struct TurnChunk {
    pub content: Option<String>,
    /// Model reasoning text: `reasoning_content` (llama-server, DeepSeek) or
    /// `reasoning` (OpenRouter).
    pub reasoning: Option<String>,
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub finish_reason: Option<String>,
}

/// Read the text, finish reason and usage counts from one chat reply object.
/// `streaming` reads `choices[0].delta`; otherwise `choices[0].message`.
pub fn extract_chunk(value: &Value, streaming: bool) -> TurnChunk {
    let mut out = TurnChunk {
        content: None,
        reasoning: None,
        prompt_tokens: 0,
        completion_tokens: 0,
        finish_reason: None,
    };
    if let Some(choice) = value.get("choices").and_then(|choices| choices.index(0)) {
        if let Some(reason) = choice.get("finish_reason").and_then(|r| r.as_str()) {
            if !reason.is_empty() {
                out.finish_reason = Some(String::from(reason));
            }
        }
        let field = if streaming { "delta" } else { "message" };
        let part = choice.get(field);
        if let Some(content) = part
            .and_then(|part| part.get("content"))
            .and_then(|text| text.as_str())
        {
            out.content = Some(String::from(content));
        }
        for key in ["reasoning_content", "reasoning"] {
            if let Some(text) = part
                .and_then(|part| part.get(key))
                .and_then(|text| text.as_str())
            {
                out.reasoning = Some(String::from(text));
                break;
            }
        }
    }
    if let Some(usage) = value.get("usage") {
        if let Some(count) = usage.get("prompt_tokens").and_then(|v| v.as_u32()) {
            out.prompt_tokens = count;
        }
        if let Some(count) = usage.get("completion_tokens").and_then(|v| v.as_u32()) {
            out.completion_tokens = count;
        }
    }
    out
}

pub struct ModelInfo {
    pub id: String,
    pub context_length: u32,
    pub ctx_args: u32,
    /// True for embedding models: `--embeddings` in the launch args or
    /// `embed` in the id.
    pub embedding: bool,
}

/// Read model ids and context hints from a `/models` reply.
pub fn parse_models(body: &[u8]) -> Result<Vec<ModelInfo>, &'static str> {
    let value = json::parse(body)?;
    let data = value
        .get("data")
        .and_then(|items| items.as_arr())
        .ok_or("bad models reply")?;
    let mut models = Vec::new();
    for item in data {
        if models.len() >= 256 {
            break;
        }
        let Some(id) = item.get("id").and_then(|id| id.as_str()) else {
            continue;
        };
        let context_length = item
            .get("context_length")
            .and_then(|v| v.as_u32())
            .unwrap_or(0);
        let args = item
            .get("status")
            .and_then(|status| status.get("args"))
            .and_then(|args| args.as_arr());
        let ctx_args = args.map(ctx_from_args).unwrap_or(0);
        let embedding = args.map(has_embeddings_flag).unwrap_or(false)
            || id.to_ascii_lowercase().contains("embed");
        models.push(ModelInfo {
            id: String::from(id),
            context_length,
            ctx_args,
            embedding,
        });
    }
    Ok(models)
}

fn has_embeddings_flag(args: &[Value]) -> bool {
    args.iter().any(|arg| arg.as_str() == Some("--embeddings"))
}

/// Find `--ctx-size` in a router model row's launch args.
fn ctx_from_args(args: &[Value]) -> u32 {
    for (index, arg) in args.iter().enumerate() {
        let Some(text) = arg.as_str() else {
            continue;
        };
        if matches!(text, "-c" | "-ctx" | "--ctx-size" | "--ctx_size") {
            if let Some(value) = args.get(index + 1).and_then(|v| v.as_str()) {
                if let Ok(count) = value.parse::<u32>() {
                    if count > 0 {
                        return count;
                    }
                }
            }
        }
        if let Some(rest) = text.strip_prefix("--ctx-size=") {
            if let Ok(count) = rest.parse::<u32>() {
                if count > 0 {
                    return count;
                }
            }
        }
    }
    0
}

/// Find the context size in a llama-server `/props` reply.
pub fn props_n_ctx(body: &[u8]) -> Option<u32> {
    let value = json::parse(body).ok()?;
    if let Some(count) = value
        .get("default_generation_settings")
        .and_then(|settings| settings.get("n_ctx"))
        .and_then(|v| v.as_u32())
    {
        return Some(count);
    }
    value.get("n_ctx").and_then(|v| v.as_u32())
}

/// Find the loaded context size in an LM Studio `/api/v0/models/<id>` reply.
pub fn lmstudio_ctx(body: &[u8]) -> Option<u32> {
    let value = json::parse(body).ok()?;
    value.get("loaded_context_length").and_then(|v| v.as_u32())
}
