//! Streaming tokenizer and splice planner (REQ-TK-01, REQ-O-02, REQ-B-01, REQ-B-04,
//! REQ-B-05, REQ-TK-02, REQ-TK-04).
//!
//! One byte-at-a-time state machine. A chunk is just a run of bytes, so the decision and the
//! spans cannot depend on how the body was chunked (I-15). OBSERVE and ENFORCE both call
//! `Tokenizer::feed` then `Tokenizer::finish`.
//!
//! Carried state is a fixed-size struct: a depth counter, 64 per-depth frames of target
//! bitmasks, a 64-byte key buffer, a UTF-8 validator and at most 64 recorded spans. Nothing
//! grows with the body. No allocation, no recursion, no panics (every lookup is `get`, every
//! counter is checked or saturating).

use core::marker::PhantomData;
use core::ops::Deref;

use crate::config::{Config, IntRule, Op, D_MAX, KEY_MAX};
use crate::decision::{Bypass, Decision, Metrics, Outcome, Skip, Spans, SyntaxClass};
use crate::utf8::Utf8;

const LITERALS: [&[u8]; 3] = [b"true", b"false", b"null"];
const BOOL_WORDS: [&[u8]; 2] = [b"true", b"false"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NumSt {
    Minus,
    Zero,
    Int,
    Dot,
    Frac,
    Exp,
    ExpSign,
    ExpDigits,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum St {
    TopStart,
    Done,
    ObjKeyOrEnd,
    ObjKey,
    ObjColon,
    ObjValue,
    ObjCommaOrEnd,
    ArrValueOrEnd,
    ArrValue,
    ArrCommaOrEnd,
    Str,
    Esc,
    EscU,
    Num(NumSt),
    /// (literal index, bytes matched so far)
    Lit(u8, u8),
    Failed(SyntaxClass),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StrKind {
    Key,
    Plain,
    /// A string value at a declared pointer: scan it for eligibility.
    Cand,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IntSt {
    Start,
    Minus,
    Zero,
    Digits,
    Bad,
}

/// Scan state of the string value at a declared pointer.
#[derive(Debug, Clone, Copy)]
struct Cand {
    target: usize,
    open: usize,
    backslash: bool,
    int: IntSt,
    neg: bool,
    acc: u64,
    over: bool,
    /// 0 = undecided, 1 = "true", 2 = "false".
    word: u8,
    widx: u8,
    wbad: bool,
}

impl Cand {
    const fn new() -> Self {
        Cand {
            target: 0,
            open: 0,
            backslash: false,
            int: IntSt::Start,
            neg: false,
            acc: 0,
            over: false,
            word: 0,
            widx: 0,
            wbad: false,
        }
    }

    fn int_byte(&mut self, b: u8) {
        self.int = match (self.int, b) {
            (IntSt::Start, b'-') => {
                self.neg = true;
                IntSt::Minus
            }
            (IntSt::Start, b'0') => IntSt::Zero,
            (IntSt::Start | IntSt::Minus, b'1'..=b'9') => {
                self.add_digit(b);
                IntSt::Digits
            }
            (IntSt::Digits, b'0'..=b'9') => {
                self.add_digit(b);
                IntSt::Digits
            }
            _ => IntSt::Bad,
        };
    }

    fn add_digit(&mut self, b: u8) {
        let d = u64::from(b.saturating_sub(b'0'));
        match self.acc.checked_mul(10).and_then(|a| a.checked_add(d)) {
            Some(v) => self.acc = v,
            None => self.over = true,
        }
    }

    fn int_ok(&self, rule: &IntRule) -> bool {
        if !matches!(self.int, IntSt::Zero | IntSt::Digits) || self.over {
            return false;
        }
        let magnitude = i128::from(self.acc);
        let value = if self.neg { 0i128.saturating_sub(magnitude) } else { magnitude };
        rule.admits(value)
    }

    fn bool_byte(&mut self, b: u8) {
        if self.wbad {
            return;
        }
        if self.word == 0 {
            match b {
                b't' => self.word = 1,
                b'f' => self.word = 2,
                _ => {
                    self.wbad = true;
                    return;
                }
            }
            self.widx = 1;
            return;
        }
        let expected = usize::from(self.word)
            .checked_sub(1)
            .and_then(|i| BOOL_WORDS.get(i))
            .and_then(|w| w.get(usize::from(self.widx)));
        if expected == Some(&b) {
            self.widx = self.widx.saturating_add(1);
        } else {
            self.wbad = true;
        }
    }

    fn bool_ok(&self) -> bool {
        if self.wbad || self.word == 0 {
            return false;
        }
        usize::from(self.word)
            .checked_sub(1)
            .and_then(|i| BOOL_WORDS.get(i))
            .is_some_and(|w| w.len() == usize::from(self.widx))
    }
}

/// Per-depth frame. Each field is a bitmask over declared targets (bit j = target j).
#[derive(Debug, Clone, Copy, Default)]
struct Frame {
    /// The container at this depth sits on the path of the first `depth - 1` tokens.
    prefix: u8,
    /// The current member's key matched token `depth - 1` of the target.
    key_match: u8,
    /// A key matching token `depth - 1` was already seen in this object (duplicate detection).
    seen: u8,
}

fn tmask(j: usize) -> u8 {
    u32::try_from(j).ok().and_then(|s| 1u8.checked_shl(s)).unwrap_or(0)
}

fn depth_bit(depth: u16) -> u64 {
    1u64.checked_shl(u32::from(depth.saturating_sub(1))).unwrap_or(0)
}

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

/// Streaming tokenizer. See the module docs.
#[derive(Debug, Clone)]
pub struct Tokenizer<'a, C: Deref<Target = Config> = &'a Config> {
    cfg: C,
    _borrow: PhantomData<&'a ()>,
    st: St,
    depth: u16,
    is_array: u64,
    frames: [Frame; D_MAX as usize],
    utf8: Utf8,
    pos: usize,
    kind: StrKind,
    key: [u8; KEY_MAX],
    key_len: usize,
    key_over: bool,
    key_lone: bool,
    hi: Option<u32>,
    u_n: u8,
    u_cp: u32,
    cand: Cand,
    spans: Spans,
    matches: u32,
    dup: bool,
}

impl<'a> Tokenizer<'a, &'a Config> {
    /// Borrow the configuration for the life of the tokenizer.
    pub fn new(cfg: &'a Config) -> Self {
        Self::with_config(cfg)
    }
}

impl<'a, C: Deref<Target = Config>> Tokenizer<'a, C> {
    /// Own or share the configuration (for example Rc<Config>), so a stream context can keep
    /// a tokenizer across callbacks without borrowing from another field.
    pub fn with_config(cfg: C) -> Self {
        Tokenizer {
            cfg,
            _borrow: PhantomData,
            st: St::TopStart,
            depth: 0,
            is_array: 0,
            frames: [Frame { prefix: 0, key_match: 0, seen: 0 }; D_MAX as usize],
            utf8: Utf8::new(),
            pos: 0,
            kind: StrKind::Plain,
            key: [0; KEY_MAX],
            key_len: 0,
            key_over: false,
            key_lone: false,
            hi: None,
            u_n: 0,
            u_cp: 0,
            cand: Cand::new(),
            spans: Spans::new(),
            matches: 0,
            dup: false,
        }
    }

    /// Bytes consumed so far.
    pub fn position(&self) -> usize {
        self.pos
    }

    /// Feed the next chunk. Any size, including empty and 1 byte. Never fails: errors are sticky
    /// and reported by `finish`.
    pub fn feed(&mut self, chunk: &[u8]) {
        for &b in chunk {
            self.step(b);
        }
    }

    fn fail(&mut self, class: SyntaxClass) {
        self.st = St::Failed(class);
    }

    fn step(&mut self, b: u8) {
        if matches!(self.st, St::Failed(_)) {
            return;
        }
        if !self.utf8.accept(b) {
            self.fail(SyntaxClass::InvalidUtf8);
            return;
        }
        // A number ends on the first byte that cannot continue it; that byte is then handled
        // by the enclosing state. One hand-back at most, so this loop runs twice at most.
        let mut handed_back = false;
        while !self.consume(b) {
            if handed_back {
                self.fail(SyntaxClass::Other);
                break;
            }
            handed_back = true;
        }
        match self.pos.checked_add(1) {
            Some(p) => self.pos = p,
            None => self.fail(SyntaxClass::Other),
        }
    }

    /// Returns `false` when the byte must be handled again in the new state.
    fn consume(&mut self, b: u8) -> bool {
        match self.st {
            St::Failed(_) => {}
            St::TopStart | St::ObjValue | St::ArrValue => {
                if !is_ws(b) {
                    self.begin_value(b);
                }
            }
            St::Done => {
                if !is_ws(b) {
                    self.fail(SyntaxClass::Trailing);
                }
            }
            St::ObjKeyOrEnd => {
                if is_ws(b) {
                } else if b == b'"' {
                    self.begin_key();
                } else if b == b'}' {
                    self.close();
                } else {
                    self.fail(SyntaxClass::Other);
                }
            }
            St::ObjKey => {
                if is_ws(b) {
                } else if b == b'"' {
                    self.begin_key();
                } else {
                    self.fail(SyntaxClass::Other);
                }
            }
            St::ObjColon => {
                if is_ws(b) {
                } else if b == b':' {
                    self.st = St::ObjValue;
                } else {
                    self.fail(SyntaxClass::Other);
                }
            }
            St::ObjCommaOrEnd => {
                if is_ws(b) {
                } else if b == b',' {
                    self.st = St::ObjKey;
                } else if b == b'}' {
                    self.close();
                } else {
                    self.fail(SyntaxClass::Other);
                }
            }
            St::ArrValueOrEnd => {
                if is_ws(b) {
                } else if b == b']' {
                    self.close();
                } else {
                    self.begin_value(b);
                }
            }
            St::ArrCommaOrEnd => {
                if is_ws(b) {
                } else if b == b',' {
                    self.st = St::ArrValue;
                } else if b == b']' {
                    self.close();
                } else {
                    self.fail(SyntaxClass::Other);
                }
            }
            St::Str => self.string_byte(b),
            St::Esc => self.escape_byte(b),
            St::EscU => self.escape_hex_byte(b),
            St::Num(n) => return self.number_byte(n, b),
            St::Lit(w, i) => self.literal_byte(w, i, b),
        }
        true
    }

    // ------------------------------------------------------------ structure

    fn frame(&self, depth: u16) -> Option<&Frame> {
        self.frames.get(usize::from(depth.checked_sub(1)?))
    }

    fn frame_mut(&mut self, depth: u16) -> Option<&mut Frame> {
        self.frames.get_mut(usize::from(depth.checked_sub(1)?))
    }

    fn is_array_at(&self, depth: u16) -> bool {
        self.is_array & depth_bit(depth) != 0
    }

    /// Targets whose key lives deeper than `depth` (so a container at `depth + 1` can still lead to them).
    fn deeper_mask(&self, depth: u16) -> u8 {
        let mut m = 0u8;
        for (j, t) in self.cfg.targets().iter().enumerate() {
            if t.depth() > usize::from(depth) {
                m |= tmask(j);
            }
        }
        m
    }

    /// Targets whose key lives exactly at `depth`.
    fn final_mask(&self, depth: u16) -> u8 {
        let mut m = 0u8;
        for (j, t) in self.cfg.targets().iter().enumerate() {
            if t.depth() == usize::from(depth) {
                m |= tmask(j);
            }
        }
        m
    }

    fn after_value(&mut self) {
        self.st = if self.depth == 0 {
            St::Done
        } else if self.is_array_at(self.depth) {
            St::ArrCommaOrEnd
        } else {
            St::ObjCommaOrEnd
        };
    }

    fn begin_value(&mut self, b: u8) {
        let in_obj_value = self.st == St::ObjValue;
        match b {
            b'{' => self.open(false),
            b'[' => self.open(true),
            b'"' => self.begin_value_string(in_obj_value),
            b'-' => self.st = St::Num(NumSt::Minus),
            b'0' => self.st = St::Num(NumSt::Zero),
            b'1'..=b'9' => self.st = St::Num(NumSt::Int),
            b't' => self.st = St::Lit(0, 1),
            b'f' => self.st = St::Lit(1, 1),
            b'n' => self.st = St::Lit(2, 1),
            _ => self.fail(SyntaxClass::Other),
        }
    }

    fn open(&mut self, array: bool) {
        let Some(nd) = self.depth.checked_add(1) else {
            self.fail(SyntaxClass::Depth);
            return;
        };
        if nd > D_MAX {
            self.fail(SyntaxClass::Depth);
            return;
        }
        let mut prefix = 0u8;
        if !array {
            let parent_match = if self.depth == 0 {
                u8::MAX
            } else if self.is_array_at(self.depth) {
                0
            } else {
                self.frame(self.depth).map_or(0, |f| f.key_match)
            };
            prefix = parent_match & self.deeper_mask(self.depth);
        }
        if let Some(f) = self.frame_mut(nd) {
            *f = Frame { prefix, key_match: 0, seen: 0 };
        }
        let bit = depth_bit(nd);
        if array {
            self.is_array |= bit;
        } else {
            self.is_array &= !bit;
        }
        self.depth = nd;
        self.st = if array { St::ArrValueOrEnd } else { St::ObjKeyOrEnd };
    }

    fn close(&mut self) {
        let d = self.depth;
        if let Some(f) = self.frame_mut(d) {
            *f = Frame::default();
        }
        self.is_array &= !depth_bit(d);
        self.depth = d.saturating_sub(1);
        self.after_value();
    }

    // ------------------------------------------------------------ strings and keys

    fn begin_key(&mut self) {
        self.kind = StrKind::Key;
        self.key_len = 0;
        self.key_over = false;
        self.key_lone = false;
        self.hi = None;
        self.st = St::Str;
    }

    fn begin_value_string(&mut self, in_obj_value: bool) {
        self.kind = StrKind::Plain;
        if in_obj_value {
            let m = self.frame(self.depth).map_or(0, |f| f.key_match) & self.final_mask(self.depth);
            if m != 0 {
                let mut cand = Cand::new();
                cand.target = usize::try_from(m.trailing_zeros()).unwrap_or(0);
                cand.open = self.pos;
                self.cand = cand;
                self.kind = StrKind::Cand;
            }
        }
        self.st = St::Str;
    }

    fn string_byte(&mut self, b: u8) {
        match b {
            b'"' => self.end_string(),
            b'\\' => {
                if self.kind == StrKind::Cand {
                    self.cand.backslash = true;
                }
                self.st = St::Esc;
            }
            0x00..=0x1F => self.fail(SyntaxClass::Other),
            _ => match self.kind {
                StrKind::Key => self.key_raw(b),
                StrKind::Cand => self.cand_byte(b),
                StrKind::Plain => {}
            },
        }
    }

    fn escape_byte(&mut self, b: u8) {
        let simple = match b {
            b'"' => Some(b'"'),
            b'\\' => Some(b'\\'),
            b'/' => Some(b'/'),
            b'b' => Some(0x08),
            b'f' => Some(0x0C),
            b'n' => Some(b'\n'),
            b'r' => Some(b'\r'),
            b't' => Some(b'\t'),
            _ => None,
        };
        if let Some(c) = simple {
            if self.kind == StrKind::Key {
                self.key_raw(c);
            }
            self.st = St::Str;
        } else if b == b'u' {
            self.u_n = 0;
            self.u_cp = 0;
            self.st = St::EscU;
        } else {
            self.fail(SyntaxClass::Other);
        }
    }

    fn escape_hex_byte(&mut self, b: u8) {
        let Some(d) = char::from(b).to_digit(16) else {
            self.fail(SyntaxClass::Other);
            return;
        };
        self.u_cp = self.u_cp.saturating_mul(16).saturating_add(d);
        self.u_n = self.u_n.saturating_add(1);
        if self.u_n >= 4 {
            if self.kind == StrKind::Key {
                self.key_unit(self.u_cp);
            }
            self.st = St::Str;
        }
    }

    fn end_string(&mut self) {
        match self.kind {
            StrKind::Key => {
                if self.hi.take().is_some() {
                    self.key_lone = true;
                }
                self.finish_key();
                self.st = St::ObjColon;
            }
            StrKind::Plain => self.after_value(),
            StrKind::Cand => {
                self.finish_cand();
                self.after_value();
            }
        }
    }

    // ------------------------------------------------------------ key decoding (REQ-B-05)

    fn key_push(&mut self, b: u8) {
        match self.key.get_mut(self.key_len) {
            Some(slot) => {
                *slot = b;
                self.key_len = self.key_len.saturating_add(1);
            }
            None => self.key_over = true,
        }
    }

    /// A decoded byte (raw, or a simple escape). A pending high surrogate is now known to be lone.
    fn key_raw(&mut self, b: u8) {
        if self.hi.take().is_some() {
            self.key_lone = true;
        }
        self.key_push(b);
    }

    fn key_char(&mut self, c: char) {
        let mut buf = [0u8; 4];
        for &b in c.encode_utf8(&mut buf).as_bytes() {
            self.key_push(b);
        }
    }

    /// A `\uXXXX` code unit inside a key.
    fn key_unit(&mut self, cu: u32) {
        if let Some(h) = self.hi.take() {
            if (0xDC00..=0xDFFF).contains(&cu) {
                let high = h.saturating_sub(0xD800).saturating_mul(0x400);
                let low = cu.saturating_sub(0xDC00);
                let cp = high.saturating_add(low).saturating_add(0x10000);
                match char::from_u32(cp) {
                    Some(c) => self.key_char(c),
                    None => self.key_lone = true,
                }
                return;
            }
            self.key_lone = true; // the pending high surrogate had no low partner
        }
        if (0xD800..=0xDBFF).contains(&cu) {
            self.hi = Some(cu);
        } else if (0xDC00..=0xDFFF).contains(&cu) {
            self.key_lone = true;
        } else {
            match char::from_u32(cu) {
                Some(c) => self.key_char(c),
                None => self.key_lone = true,
            }
        }
    }

    fn finish_key(&mut self) {
        let cfg = &self.cfg;
        let d = self.depth;
        let Some(idx) = d.checked_sub(1).map(usize::from) else {
            return;
        };
        let (prefix, mut seen) = match self.frames.get(idx) {
            Some(f) => (f.prefix, f.seen),
            None => return,
        };
        let mut km = 0u8;
        let mut dup = false;
        if !self.key_over && !self.key_lone {
            let key = self.key.get(..self.key_len).unwrap_or(&[]);
            for (j, t) in cfg.targets().iter().enumerate() {
                let m = tmask(j);
                if prefix & m == 0 || usize::from(d) > t.depth() {
                    continue;
                }
                if t.token(idx) == Some(key) {
                    if seen & m != 0 {
                        dup = true;
                    }
                    seen |= m;
                    km |= m;
                }
            }
        }
        if dup {
            self.dup = true;
        }
        if let Some(f) = self.frames.get_mut(idx) {
            f.key_match = km;
            f.seen = seen;
        }
    }

    // ------------------------------------------------------------ declared string values (REQ-B-01, REQ-TK-03)

    fn cand_byte(&mut self, b: u8) {
        match self.cfg.targets().get(self.cand.target).map(|t| t.op()) {
            Some(Op::Int(_)) => self.cand.int_byte(b),
            Some(Op::Bool) => self.cand.bool_byte(b),
            None => {}
        }
    }

    fn finish_cand(&mut self) {
        let Some(target) = self.cfg.targets().get(self.cand.target) else {
            return;
        };
        let eligible = !self.cand.backslash
            && match target.op() {
                Op::Int(rule) => self.cand.int_ok(&rule),
                Op::Bool => self.cand.bool_ok(),
            };
        if eligible {
            self.matches = self.matches.saturating_add(1);
            let _ = self.spans.push((self.cand.open, self.pos));
        }
    }

    // ------------------------------------------------------------ numbers and literals

    fn number_byte(&mut self, n: NumSt, b: u8) -> bool {
        let digit = b.is_ascii_digit();
        let next = match (n, b) {
            (NumSt::Minus, b'0') => Some(NumSt::Zero),
            (NumSt::Minus, b'1'..=b'9') => Some(NumSt::Int),
            (NumSt::Minus, _) => None,
            (NumSt::Zero, b'.') | (NumSt::Int, b'.') => Some(NumSt::Dot),
            (NumSt::Zero, b'e' | b'E') | (NumSt::Int, b'e' | b'E') | (NumSt::Frac, b'e' | b'E') => Some(NumSt::Exp),
            (NumSt::Zero, _) if digit => None, // leading zero
            (NumSt::Int, _) if digit => Some(NumSt::Int),
            (NumSt::Dot, _) if digit => Some(NumSt::Frac),
            (NumSt::Frac, _) if digit => Some(NumSt::Frac),
            (NumSt::Exp, b'+' | b'-') => Some(NumSt::ExpSign),
            (NumSt::Exp | NumSt::ExpSign, _) if digit => Some(NumSt::ExpDigits),
            (NumSt::ExpDigits, _) if digit => Some(NumSt::ExpDigits),
            _ => None,
        };
        match next {
            Some(s) => {
                self.st = St::Num(s);
                true
            }
            None => match n {
                // a complete number ends here; the byte belongs to the enclosing state
                NumSt::Zero | NumSt::Int | NumSt::Frac | NumSt::ExpDigits if !(n == NumSt::Zero && digit) => {
                    self.after_value();
                    false
                }
                _ => {
                    self.fail(SyntaxClass::Other);
                    true
                }
            },
        }
    }

    fn literal_byte(&mut self, w: u8, i: u8, b: u8) {
        let word = LITERALS.get(usize::from(w)).copied().unwrap_or(&[]);
        if word.get(usize::from(i)) != Some(&b) {
            self.fail(SyntaxClass::Other);
            return;
        }
        let ni = i.saturating_add(1);
        if usize::from(ni) >= word.len() {
            self.after_value();
        } else {
            self.st = St::Lit(w, ni);
        }
    }

    // ------------------------------------------------------------ result

    fn final_syntax(&self) -> Result<(), SyntaxClass> {
        match self.st {
            St::Failed(c) => Err(c),
            _ if self.utf8.pending() => Err(SyntaxClass::InvalidUtf8),
            St::Done => Ok(()),
            St::Num(NumSt::Zero | NumSt::Int | NumSt::Frac | NumSt::ExpDigits) if self.depth == 0 => Ok(()),
            _ => Err(SyntaxClass::Unterminated),
        }
    }

    /// End of body. The decision is a function of the bytes only, never of the chunking.
    pub fn finish(self) -> Decision {
        let syntax = self.final_syntax();
        let mut metrics = Metrics::default();
        let mut spans = Spans::new();
        let outcome = match syntax {
            Err(SyntaxClass::Depth) => {
                metrics.depth_bypass = 1;
                Outcome::Bypass(Bypass::Depth)
            }
            Err(c) => Outcome::Skip(Skip::Syntax(c)),
            Ok(()) => {
                if self.dup {
                    metrics.dup_key = 1;
                    Outcome::Skip(Skip::DupKey)
                } else if usize::try_from(self.matches).map_or(true, |m| m > self.cfg.max_spans()) {
                    metrics.span_limit = 1;
                    Outcome::Skip(Skip::SpanLimit)
                } else if self.spans.is_empty() {
                    Outcome::NoMatch
                } else {
                    spans = self.spans;
                    Outcome::Splice
                }
            }
        };
        Decision { syntax, outcome, spans, metrics }
    }
}

/// One-shot form: the whole body at once (what ENFORCE has after buffering).
pub fn plan(cfg: &Config, body: &[u8]) -> Decision {
    let mut t = Tokenizer::new(cfg);
    t.feed(body);
    t.finish()
}
