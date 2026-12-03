//! Streaming UTF-8 validator with at most three bytes of carried state (REQ-TK-02.2).
//! Rejects overlong forms, surrogates (U+D800..U+DFFF) and code points above U+10FFFF.

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Utf8 {
    /// Continuation bytes still expected.
    need: u8,
    /// Allowed range of the next continuation byte.
    lo: u8,
    hi: u8,
}

impl Utf8 {
    pub(crate) const fn new() -> Self {
        Utf8 { need: 0, lo: 0x80, hi: 0xBF }
    }

    /// Feed one byte. `false` means the byte makes the stream invalid UTF-8.
    pub(crate) fn accept(&mut self, b: u8) -> bool {
        if self.need == 0 {
            let (need, lo, hi) = match b {
                0x00..=0x7F => return true,
                0xC2..=0xDF => (1, 0x80, 0xBF),
                0xE0 => (2, 0xA0, 0xBF),
                0xE1..=0xEC | 0xEE..=0xEF => (2, 0x80, 0xBF),
                0xED => (2, 0x80, 0x9F),
                0xF0 => (3, 0x90, 0xBF),
                0xF1..=0xF3 => (3, 0x80, 0xBF),
                0xF4 => (3, 0x80, 0x8F),
                _ => return false,
            };
            self.need = need;
            self.lo = lo;
            self.hi = hi;
            true
        } else if b >= self.lo && b <= self.hi {
            self.need = self.need.saturating_sub(1);
            self.lo = 0x80;
            self.hi = 0xBF;
            true
        } else {
            false
        }
    }

    /// A multi-byte sequence is still open (invalid if the input ends here).
    pub(crate) fn pending(&self) -> bool {
        self.need != 0
    }
}
