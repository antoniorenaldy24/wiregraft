//! Deterministic generator PRNG (xoshiro256** seeded by splitmix64) and the only two uses of the
//! system CSPRNG: the case seed and the certificate nonce (REQ-V-04, §6.10).
//!
//! The generator is not a security primitive. The seed comes from the CSPRNG so a graft author cannot
//! predict the cases, and it is recorded so a failure replays.

use crate::error::VerifyError;

fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[derive(Debug, Clone)]
pub struct Rng {
    s: [u64; 4],
}

impl Rng {
    pub fn new(seed: u64) -> Rng {
        let mut st = seed;
        Rng { s: [splitmix(&mut st), splitmix(&mut st), splitmix(&mut st), splitmix(&mut st)] }
    }

    pub fn next_u64(&mut self) -> u64 {
        let result = self.s[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let t = self.s[1] << 17;
        self.s[2] ^= self.s[0];
        self.s[3] ^= self.s[1];
        self.s[1] ^= self.s[2];
        self.s[0] ^= self.s[3];
        self.s[2] ^= t;
        self.s[3] = self.s[3].rotate_left(45);
        result
    }

    /// Uniform in `0..n` (0 when `n == 0`). Modulo bias is irrelevant for test generation.
    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 {
            0
        } else {
            self.next_u64() % n
        }
    }

    pub fn range_usize(&mut self, lo: usize, hi_inclusive: usize) -> usize {
        if hi_inclusive <= lo {
            return lo;
        }
        let span = (hi_inclusive - lo) as u64 + 1;
        lo + self.below(span) as usize
    }

    /// True with probability `num/den`.
    pub fn chance(&mut self, num: u64, den: u64) -> bool {
        self.below(den) < num
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> Option<&'a T> {
        if items.is_empty() {
            None
        } else {
            items.get(self.below(items.len() as u64) as usize)
        }
    }

    pub fn range_i128(&mut self, lo: i128, hi: i128) -> i128 {
        if hi <= lo {
            return lo;
        }
        let span = (hi - lo) as u128 + 1;
        let r = (u128::from(self.next_u64()) << 64) | u128::from(self.next_u64());
        lo + (r % span) as i128
    }
}

/// A fresh seed from the operating system CSPRNG, never from the caller (REQ-V-04.1).
pub fn fresh_seed() -> Result<u64, VerifyError> {
    let mut b = [0u8; 8];
    getrandom::getrandom(&mut b).map_err(|e| VerifyError::Custody(format!("no CSPRNG: {e}")))?;
    // Keep it inside i64 so the JSON schema's integer (and JavaScript consumers) hold it exactly.
    Ok(u64::from_le_bytes(b) & 0x001F_FFFF_FFFF_FFFF)
}

/// A 128-bit nonce as 32 lowercase hex characters.
pub fn fresh_nonce() -> Result<String, VerifyError> {
    let mut b = [0u8; 16];
    getrandom::getrandom(&mut b).map_err(|e| VerifyError::Custody(format!("no CSPRNG: {e}")))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}
