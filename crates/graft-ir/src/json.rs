//! Strict JSON loader front end (REQ-IR-01.2, .3): RFC 8259 syntax, duplicate
//! key rejection at every level, 16 KiB and depth-16 limits. Deterministic and
//! panic-free; recursion is bounded by `MAX_IR_DEPTH`.

use serde_json::{Map, Number, Value};

use crate::error::IrError;

/// Maximum IR size in bytes (16 KiB).
pub const MAX_IR_BYTES: usize = 16384;
/// Maximum container nesting depth. The root container is depth 1.
pub const MAX_IR_DEPTH: u16 = 16;

fn syntax(msg: &str) -> IrError {
    IrError::Syntax(msg.to_string())
}

/// Parse `bytes` as one strict JSON value.
///
/// Order of checks: size, UTF-8, syntax with depth and duplicate-key checks.
/// Lone surrogate escapes are rejected (they cannot be held in a Rust string).
pub fn parse_strict(bytes: &[u8]) -> Result<Value, IrError> {
    if bytes.len() > MAX_IR_BYTES {
        return Err(IrError::TooLarge("size"));
    }
    let src = std::str::from_utf8(bytes).map_err(|_| syntax("invalid UTF-8"))?;
    let mut p = Parser { src, b: src.as_bytes(), pos: 0 };
    p.skip_ws();
    let v = p.value(0)?;
    p.skip_ws();
    if p.pos < p.b.len() {
        return Err(syntax("trailing data after the JSON value"));
    }
    Ok(v)
}

struct Parser<'a> {
    src: &'a str,
    b: &'a [u8],
    pos: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.pos).copied()
    }

    fn bump(&mut self) {
        self.pos = self.pos.saturating_add(1);
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.bump();
        }
    }

    fn eat(&mut self, c: u8) -> Result<(), IrError> {
        if self.peek() == Some(c) {
            self.bump();
            Ok(())
        } else {
            Err(syntax("unexpected character"))
        }
    }

    fn literal(&mut self, word: &str, v: Value) -> Result<Value, IrError> {
        let matches = self
            .b
            .get(self.pos..)
            .is_some_and(|rest| rest.starts_with(word.as_bytes()));
        if matches {
            self.pos = self.pos.saturating_add(word.len());
            Ok(v)
        } else {
            Err(syntax("invalid literal"))
        }
    }

    fn enter(depth: u16) -> Result<u16, IrError> {
        let d = depth.checked_add(1).ok_or(IrError::TooLarge("depth"))?;
        if d > MAX_IR_DEPTH {
            Err(IrError::TooLarge("depth"))
        } else {
            Ok(d)
        }
    }

    fn value(&mut self, depth: u16) -> Result<Value, IrError> {
        match self.peek() {
            Some(b'{') => self.object(depth),
            Some(b'[') => self.array(depth),
            Some(b'"') => Ok(Value::String(self.string()?)),
            Some(b't') => self.literal("true", Value::Bool(true)),
            Some(b'f') => self.literal("false", Value::Bool(false)),
            Some(b'n') => self.literal("null", Value::Null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => Err(syntax("expected a JSON value")),
        }
    }

    fn object(&mut self, depth: u16) -> Result<Value, IrError> {
        let d = Self::enter(depth)?;
        self.bump(); // {
        let mut map = Map::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.bump();
            return Ok(Value::Object(map));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(syntax("expected an object key"));
            }
            let key = self.string()?;
            if map.contains_key(&key) {
                return Err(IrError::DuplicateKey(key));
            }
            self.skip_ws();
            self.eat(b':')?;
            self.skip_ws();
            let v = self.value(d)?;
            map.insert(key, v);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.bump(),
                Some(b'}') => {
                    self.bump();
                    return Ok(Value::Object(map));
                }
                _ => return Err(syntax("expected , or } in object")),
            }
        }
    }

    fn array(&mut self, depth: u16) -> Result<Value, IrError> {
        let d = Self::enter(depth)?;
        self.bump(); // [
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.bump();
            return Ok(Value::Array(items));
        }
        loop {
            self.skip_ws();
            items.push(self.value(d)?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.bump(),
                Some(b']') => {
                    self.bump();
                    return Ok(Value::Array(items));
                }
                _ => return Err(syntax("expected , or ] in array")),
            }
        }
    }

    fn string(&mut self) -> Result<String, IrError> {
        self.bump(); // opening quote
        let mut out = String::new();
        loop {
            let start = self.pos;
            while let Some(c) = self.peek() {
                if c == b'"' || c == b'\\' || c < 0x20 {
                    break;
                }
                self.bump();
            }
            // Run boundaries are ASCII delimiters, so they are char boundaries.
            let run = self.src.get(start..self.pos).ok_or_else(|| syntax("bad string run"))?;
            out.push_str(run);
            match self.peek() {
                Some(b'"') => {
                    self.bump();
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.bump();
                    self.escape(&mut out)?;
                }
                _ => return Err(syntax("unterminated string or control character")),
            }
        }
    }

    fn hex4(&mut self) -> Result<u32, IrError> {
        let mut v: u32 = 0;
        for _ in 0..4 {
            let c = self.peek().ok_or_else(|| syntax("short \\u escape"))?;
            let d = char::from(c).to_digit(16).ok_or_else(|| syntax("bad \\u escape"))?;
            v = v
                .checked_mul(16)
                .and_then(|x| x.checked_add(d))
                .ok_or_else(|| syntax("bad \\u escape"))?;
            self.bump();
        }
        Ok(v)
    }

    fn escape(&mut self, out: &mut String) -> Result<(), IrError> {
        let c = self.peek().ok_or_else(|| syntax("dangling backslash"))?;
        self.bump();
        let ch = match c {
            b'"' => '"',
            b'\\' => '\\',
            b'/' => '/',
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => {
                let hi = self.hex4()?;
                let cp = if (0xD800..=0xDBFF).contains(&hi) {
                    self.eat(b'\\').map_err(|_| syntax("lone high surrogate"))?;
                    self.eat(b'u').map_err(|_| syntax("lone high surrogate"))?;
                    let lo = self.hex4()?;
                    if !(0xDC00..=0xDFFF).contains(&lo) {
                        return Err(syntax("invalid surrogate pair"));
                    }
                    let hi_part = hi.checked_sub(0xD800).and_then(|x| x.checked_mul(0x400));
                    let lo_part = lo.checked_sub(0xDC00);
                    match (hi_part, lo_part) {
                        (Some(h), Some(l)) => h
                            .checked_add(l)
                            .and_then(|x| x.checked_add(0x10000))
                            .ok_or_else(|| syntax("invalid surrogate pair"))?,
                        _ => return Err(syntax("invalid surrogate pair")),
                    }
                } else if (0xDC00..=0xDFFF).contains(&hi) {
                    return Err(syntax("lone low surrogate"));
                } else {
                    hi
                };
                char::from_u32(cp).ok_or_else(|| syntax("invalid code point"))?
            }
            _ => return Err(syntax("invalid escape")),
        };
        out.push(ch);
        Ok(())
    }

    fn digits(&mut self) -> usize {
        let mut n = 0usize;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.bump();
            n = n.saturating_add(1);
        }
        n
    }

    fn number(&mut self) -> Result<Value, IrError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.bump();
        }
        match self.peek() {
            Some(b'0') => self.bump(),
            Some(b'1'..=b'9') => {
                self.digits();
            }
            _ => return Err(syntax("invalid number")),
        }
        let mut is_int = true;
        if self.peek() == Some(b'.') {
            is_int = false;
            self.bump();
            if self.digits() == 0 {
                return Err(syntax("invalid number fraction"));
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            is_int = false;
            self.bump();
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.bump();
            }
            if self.digits() == 0 {
                return Err(syntax("invalid number exponent"));
            }
        }
        let lex = self.src.get(start..self.pos).ok_or_else(|| syntax("bad number"))?;
        if is_int {
            if let Ok(i) = lex.parse::<i64>() {
                return Ok(Value::Number(Number::from(i)));
            }
            if let Ok(u) = lex.parse::<u64>() {
                return Ok(Value::Number(Number::from(u)));
            }
        }
        let f: f64 = lex.parse().map_err(|_| syntax("invalid number"))?;
        Number::from_f64(f)
            .map(Value::Number)
            .ok_or_else(|| syntax("number out of range"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(bytes: &[u8]) -> &'static str {
        match parse_strict(bytes) {
            Ok(_) => "OK",
            Err(e) => e.code(),
        }
    }

    #[test]
    fn accepts_plain_json() {
        let v = parse_strict(br#" {"a":[1,-2,true,null,"x\u00e9\n"],"b":{}} "#).unwrap();
        assert_eq!(v["a"][4], "x\u{e9}\n");
    }

    #[test]
    fn rejects_duplicate_keys_at_any_level() {
        assert_eq!(code(br#"{"a":1,"a":2}"#), "IR_DUPLICATE_KEY");
        assert_eq!(code(br#"{"x":{"y":[{"k":1,"k":1}]}}"#), "IR_DUPLICATE_KEY");
        // equal after escape decoding
        assert_eq!(code(br#"{"a":1,"\u0061":2}"#), "IR_DUPLICATE_KEY");
    }

    #[test]
    fn depth_limit_is_16() {
        let ok = format!("{}1{}", "[".repeat(16), "]".repeat(16));
        let bad = format!("{}1{}", "[".repeat(17), "]".repeat(17));
        assert_eq!(code(ok.as_bytes()), "OK");
        assert_eq!(code(bad.as_bytes()), "IR_TOO_LARGE");
        // far deeper than the limit must not overflow the stack
        let deep = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
        assert_eq!(code(deep.as_bytes()), "IR_TOO_LARGE");
    }

    #[test]
    fn size_limit_is_16_kib() {
        let pad = |n: usize| format!("[1{}]", " ".repeat(n));
        let exact = pad(MAX_IR_BYTES - 3);
        assert_eq!(exact.len(), MAX_IR_BYTES);
        assert_eq!(code(exact.as_bytes()), "OK");
        assert_eq!(code(pad(MAX_IR_BYTES - 2).as_bytes()), "IR_TOO_LARGE");
    }

    #[test]
    fn rejects_non_rfc8259() {
        for bad in [
            &b""[..], b"{", b"{\"a\":1,}", b"[1,]", b"01", b"-", b"1.", b".5", b"1e", b"+1", b"'a'", b"NaN",
            b"\"a\nb\"", b"\"\\x\"", b"\"\\ud800\"", b"\"\\udc00\"", b"\"\\ud800\\u0041\"", b"{} {}", b"nul",
            b"\xEF\xBB\xBF{}", b"\"\xff\"", b"{\"a\" 1}", b"[1 2]",
        ] {
            assert_ne!(code(bad), "OK", "{:?}", String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn surrogate_pairs_decode() {
        let v = parse_strict(br#""\ud83d\ude00""#).unwrap();
        assert_eq!(v, "\u{1F600}");
    }
}
