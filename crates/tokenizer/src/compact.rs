//! In-place two-pointer compaction (REQ-TK-05). One pass, no second buffer, no JSON
//! parsing or re-serialization: the only bytes removed are the planned quote bytes.

/// Why a span list was refused. The buffer is left untouched in every case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompactError {
    /// Spans are not ascending, are overlapping, or an open offset is not before its close.
    BadOrder,
    /// An offset is past the end of the buffer.
    OutOfBounds,
    /// A planned byte is not a double quote.
    NotAQuote,
}

/// Delete the open and close quote bytes of every span from `buf`, shifting the rest left.
/// Returns the new length; bytes after it are unspecified and the caller truncates.
pub fn compact_in_place(buf: &mut [u8], spans: &[(usize, usize)]) -> Result<usize, CompactError> {
    // Validate everything first so a refusal never leaves a half-edited body.
    let mut floor = 0usize;
    for (i, &(open, close)) in spans.iter().enumerate() {
        if open >= close || (i > 0 && open < floor) {
            return Err(CompactError::BadOrder);
        }
        if buf.get(open).copied() != Some(b'"') || buf.get(close).copied() != Some(b'"') {
            return if close >= buf.len() || open >= buf.len() {
                Err(CompactError::OutOfBounds)
            } else {
                Err(CompactError::NotAQuote)
            };
        }
        floor = close.saturating_add(1);
    }

    let len = buf.len();
    let mut write = 0usize;
    let mut next = 0usize; // index of the next span to consume
    for read in 0..len {
        let removed = match spans.get(next) {
            Some(&(open, close)) => {
                if read == close {
                    next = next.saturating_add(1);
                    true
                } else {
                    read == open
                }
            }
            None => false,
        };
        if removed {
            continue;
        }
        let byte = buf.get(read).copied().ok_or(CompactError::OutOfBounds)?;
        *buf.get_mut(write).ok_or(CompactError::OutOfBounds)? = byte;
        write = write.saturating_add(1);
    }
    Ok(write)
}
