//! Small JSON reader and string escaper for the LLM client.
//!
//! The reader handles the whole JSON grammar with a depth limit. Numbers with
//! a fraction or exponent become 0, because the app only reads integer fields
//! (model ids, context lengths and token counts).

use alloc::string::String;
use alloc::vec::Vec;

pub enum Value {
    Null,
    Bool(bool),
    Num(i64),
    Str(String),
    Arr(Vec<Value>),
    Obj(Vec<(String, Value)>),
}

impl Value {
    pub fn get(&self, key: &str) -> Option<&Value> {
        if let Value::Obj(items) = self {
            for (name, value) in items {
                if name == key {
                    return Some(value);
                }
            }
        }
        None
    }

    pub fn index(&self, index: usize) -> Option<&Value> {
        if let Value::Arr(items) = self {
            items.get(index)
        } else {
            None
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        if let Value::Str(text) = self {
            Some(text)
        } else {
            None
        }
    }

    pub fn as_arr(&self) -> Option<&[Value]> {
        if let Value::Arr(items) = self {
            Some(items)
        } else {
            None
        }
    }

    /// A positive integer that fits in `u32`.
    pub fn as_u32(&self) -> Option<u32> {
        if let Value::Num(n) = self {
            if *n > 0 && *n <= u32::MAX as i64 {
                return Some(*n as u32);
            }
        }
        None
    }
}

const MAX_DEPTH: usize = 32;

struct Parser<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Parser<'a> {
    fn ws(&mut self) {
        while self.at < self.bytes.len()
            && matches!(self.bytes[self.at], b' ' | b'\t' | b'\n' | b'\r')
        {
            self.at += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn value(&mut self, depth: usize) -> Result<Value, &'static str> {
        if depth > MAX_DEPTH {
            return Err("JSON too deep");
        }
        self.ws();
        match self.peek() {
            Some(b'n') => {
                self.word(b"null")?;
                Ok(Value::Null)
            }
            Some(b't') => {
                self.word(b"true")?;
                Ok(Value::Bool(true))
            }
            Some(b'f') => {
                self.word(b"false")?;
                Ok(Value::Bool(false))
            }
            Some(b'"') => Ok(Value::Str(self.string()?)),
            Some(b'[') => self.array(depth),
            Some(b'{') => self.object(depth),
            Some(b'-') | Some(b'0'..=b'9') => self.number(),
            _ => Err("bad JSON"),
        }
    }

    fn word(&mut self, word: &[u8]) -> Result<(), &'static str> {
        if self.bytes[self.at..].starts_with(word) {
            self.at += word.len();
            Ok(())
        } else {
            Err("bad JSON")
        }
    }

    fn string(&mut self) -> Result<String, &'static str> {
        if self.peek() != Some(b'"') {
            return Err("bad JSON");
        }
        self.at += 1;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let byte = self.peek().ok_or("bad JSON")?;
            self.at += 1;
            match byte {
                b'"' => break,
                b'\\' => {
                    let escape = self.peek().ok_or("bad JSON")?;
                    self.at += 1;
                    match escape {
                        b'"' => out.push(b'"'),
                        b'\\' => out.push(b'\\'),
                        b'/' => out.push(b'/'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0c),
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'u' => {
                            let high = self.hex4()?;
                            let ch = if (0xD800..=0xDBFF).contains(&high)
                                && self.bytes[self.at..].starts_with(b"\\u")
                            {
                                self.at += 2;
                                let low = self.hex4()?;
                                if (0xDC00..=0xDFFF).contains(&low) {
                                    let full = 0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00);
                                    char::from_u32(full).unwrap_or('\u{FFFD}')
                                } else {
                                    '\u{FFFD}'
                                }
                            } else if (0xD800..=0xDFFF).contains(&high) {
                                '\u{FFFD}'
                            } else {
                                char::from_u32(high).unwrap_or('\u{FFFD}')
                            };
                            let mut temp = [0u8; 4];
                            out.extend_from_slice(ch.encode_utf8(&mut temp).as_bytes());
                        }
                        _ => return Err("bad JSON"),
                    }
                }
                0x00..=0x1f => return Err("bad JSON"),
                _ => out.push(byte),
            }
        }
        String::from_utf8(out).map_err(|_| "bad JSON")
    }

    fn hex4(&mut self) -> Result<u32, &'static str> {
        let mut value = 0u32;
        for _ in 0..4 {
            let byte = self.peek().ok_or("bad JSON")?;
            self.at += 1;
            let digit = match byte {
                b'0'..=b'9' => byte - b'0',
                b'a'..=b'f' => byte - b'a' + 10,
                b'A'..=b'F' => byte - b'A' + 10,
                _ => return Err("bad JSON"),
            };
            value = value * 16 + digit as u32;
        }
        Ok(value)
    }

    fn number(&mut self) -> Result<Value, &'static str> {
        let mut negative = false;
        if self.peek() == Some(b'-') {
            negative = true;
            self.at += 1;
        }
        let digits_start = self.at;
        while let Some(b'0'..=b'9') = self.peek() {
            self.at += 1;
        }
        if self.at == digits_start {
            return Err("bad JSON");
        }
        let mut integer: i64 = 0;
        let mut small = true;
        for &digit in &self.bytes[digits_start..self.at] {
            if integer > (i64::MAX - 9) / 10 {
                small = false;
                break;
            }
            integer = integer * 10 + (digit - b'0') as i64;
        }
        let mut fractional = false;
        if self.peek() == Some(b'.') {
            fractional = true;
            self.at += 1;
            let start = self.at;
            while let Some(b'0'..=b'9') = self.peek() {
                self.at += 1;
            }
            if self.at == start {
                return Err("bad JSON");
            }
        }
        if matches!(self.peek(), Some(b'e') | Some(b'E')) {
            fractional = true;
            self.at += 1;
            if matches!(self.peek(), Some(b'+') | Some(b'-')) {
                self.at += 1;
            }
            let start = self.at;
            while let Some(b'0'..=b'9') = self.peek() {
                self.at += 1;
            }
            if self.at == start {
                return Err("bad JSON");
            }
        }
        if !small || fractional {
            Ok(Value::Num(0))
        } else if negative {
            Ok(Value::Num(-integer))
        } else {
            Ok(Value::Num(integer))
        }
    }

    fn array(&mut self, depth: usize) -> Result<Value, &'static str> {
        self.at += 1;
        let mut items = Vec::new();
        self.ws();
        if self.peek() == Some(b']') {
            self.at += 1;
            return Ok(Value::Arr(items));
        }
        loop {
            items.push(self.value(depth + 1)?);
            self.ws();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b']') => {
                    self.at += 1;
                    break;
                }
                _ => return Err("bad JSON"),
            }
        }
        Ok(Value::Arr(items))
    }

    fn object(&mut self, depth: usize) -> Result<Value, &'static str> {
        self.at += 1;
        let mut items = Vec::new();
        self.ws();
        if self.peek() == Some(b'}') {
            self.at += 1;
            return Ok(Value::Obj(items));
        }
        loop {
            self.ws();
            let key = self.string()?;
            self.ws();
            if self.peek() != Some(b':') {
                return Err("bad JSON");
            }
            self.at += 1;
            let value = self.value(depth + 1)?;
            items.push((key, value));
            self.ws();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b'}') => {
                    self.at += 1;
                    break;
                }
                _ => return Err("bad JSON"),
            }
        }
        Ok(Value::Obj(items))
    }
}

pub fn parse(bytes: &[u8]) -> Result<Value, &'static str> {
    let mut parser = Parser { bytes, at: 0 };
    let value = parser.value(0)?;
    parser.ws();
    if parser.at != bytes.len() {
        return Err("bad JSON");
    }
    Ok(value)
}

/// Append `text` as a JSON string body (without the outer quotes).
pub fn escape_into(text: &str, out: &mut String) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let code = c as u32;
                out.push_str("\\u00");
                out.push(HEX[((code >> 4) & 0xf) as usize] as char);
                out.push(HEX[(code & 0xf) as usize] as char);
            }
            c => out.push(c),
        }
    }
}
