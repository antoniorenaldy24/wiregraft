//! Canary-string disk scan (REQ-V-10, design §6.8; part of GO-2).
//!
//! A unique marker is planted in the corpus. After a run, every file under the given roots is searched
//! for the marker as raw bytes, hex, URL-percent form, Base64 (all three alignments), UTF-16LE and
//! UTF-16BE. Zero matches are required. A scan that could not read a file, or whose positive controls
//! were not found, is not a pass.
//!
//! Limit: this walks files. Raw block devices, swap, kernel memory and other hosts' disks are not
//! visible to it; the GO-2 checklist covers those by inspection `[VERIFY-BUILD]`.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;

use crate::error::VerifyError;

pub const MARKER_PREFIX: &str = "WGCANARY-";

/// A fresh marker from the CSPRNG.
pub fn new_marker() -> Result<String, VerifyError> {
    Ok(format!("{MARKER_PREFIX}{}", crate::rng::fresh_nonce()?))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    pub encoding: &'static str,
    pub bytes: Vec<u8>,
}

/// Every form of the marker the scan looks for.
pub fn patterns(marker: &str) -> Vec<Pattern> {
    let m = marker.as_bytes();
    let percent: Vec<u8> = m.iter().flat_map(|&b| if b.is_ascii_alphanumeric() || b == b'-' { vec![b] } else { format!("%{b:02X}").into_bytes() }).collect();
    let mut out = vec![
        Pattern { encoding: "raw", bytes: m.to_vec() },
        Pattern { encoding: "hex-lower", bytes: m.iter().flat_map(|b| format!("{b:02x}").into_bytes()).collect() },
        Pattern { encoding: "hex-upper", bytes: m.iter().flat_map(|b| format!("{b:02X}").into_bytes()).collect() },
        Pattern { encoding: "utf-16le", bytes: marker.encode_utf16().flat_map(u16::to_le_bytes).collect() },
        Pattern { encoding: "utf-16be", bytes: marker.encode_utf16().flat_map(u16::to_be_bytes).collect() },
    ];
    // A marker made only of unreserved characters is its own percent form: do not report it twice.
    if percent != m {
        out.push(Pattern { encoding: "percent", bytes: percent });
    }
    // Base64: the marker may start at any offset modulo 3 inside a larger encoded stream. Encode with
    // 0, 1 and 2 leading bytes and keep only the quartets that depend on the marker alone.
    for lead in 0..3usize {
        let mut buf = vec![b'A'; lead];
        buf.extend_from_slice(m);
        let enc = STANDARD.encode(&buf).into_bytes();
        // Quartet i covers bytes 3i..3i+3; keep those lying entirely inside the marker.
        let (i0, i1) = (lead.div_ceil(3), (lead + m.len()) / 3);
        if let Some(slice) = enc.get(i0 * 4..i1 * 4) {
            if slice.len() >= 16 {
                out.push(Pattern { encoding: ["base64+0", "base64+1", "base64+2"].get(lead).copied().unwrap_or("base64"), bytes: slice.to_vec() });
            }
        }
    }
    out
}

fn find(hay: &[u8], needle: &[u8]) -> bool {
    let Some(&first) = needle.first() else { return false };
    let mut i = 0usize;
    while i + needle.len() <= hay.len() {
        match hay.get(i..).and_then(|h| h.iter().position(|&b| b == first)) {
            None => return false,
            Some(p) => {
                let at = i + p;
                if hay.get(at..at + needle.len()) == Some(needle) {
                    return true;
                }
                i = at + 1;
            }
        }
    }
    false
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub path: PathBuf,
    pub encoding: &'static str,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanReport {
    pub files_scanned: u64,
    pub bytes_scanned: u64,
    pub matches: Vec<Match>,
    /// Files or directories that could not be read. The scan is inconclusive if any exist.
    pub unreadable: Vec<PathBuf>,
}

impl ScanReport {
    /// Zero matches and nothing unreadable.
    pub fn passed(&self) -> bool {
        self.matches.is_empty() && self.unreadable.is_empty()
    }
}

fn scan_file(path: &Path, pats: &[Pattern], overlap: usize, rep: &mut ScanReport) {
    let Ok(mut f) = fs::File::open(path) else {
        rep.unreadable.push(path.to_path_buf());
        return;
    };
    let mut carry: Vec<u8> = Vec::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut found: Vec<&'static str> = Vec::new();
    loop {
        let n = match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => {
                rep.unreadable.push(path.to_path_buf());
                return;
            }
        };
        rep.bytes_scanned += n as u64;
        let mut window = std::mem::take(&mut carry);
        window.extend_from_slice(buf.get(..n).unwrap_or(&[]));
        for p in pats {
            if !found.contains(&p.encoding) && find(&window, &p.bytes) {
                found.push(p.encoding);
            }
        }
        let keep = window.len().saturating_sub(overlap);
        carry = window.get(keep..).unwrap_or(&[]).to_vec();
    }
    rep.files_scanned += 1;
    rep.matches.extend(found.into_iter().map(|encoding| Match { path: path.to_path_buf(), encoding }));
}

fn walk(dir: &Path, pats: &[Pattern], overlap: usize, rep: &mut ScanReport) {
    let Ok(rd) = fs::read_dir(dir) else {
        rep.unreadable.push(dir.to_path_buf());
        return;
    };
    for entry in rd {
        let Ok(entry) = entry else {
            rep.unreadable.push(dir.to_path_buf());
            continue;
        };
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            rep.unreadable.push(path);
            continue;
        };
        // Symlinks are not followed: a loop or a link out of the tree must not widen or hang the scan.
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            walk(&path, pats, overlap, rep);
        } else if ft.is_file() {
            scan_file(&path, pats, overlap, rep);
        }
    }
}

/// Scan every file under `roots` for `marker`.
pub fn scan_roots(roots: &[&Path], marker: &str) -> ScanReport {
    let pats = patterns(marker);
    let overlap = pats.iter().map(|p| p.bytes.len()).max().unwrap_or(1);
    let mut rep = ScanReport::default();
    for r in roots {
        if r.is_file() {
            scan_file(r, &pats, overlap, &mut rep);
        } else {
            walk(r, &pats, overlap, &mut rep);
        }
    }
    rep
}

/// Positive controls: plant the marker in every encoding in a scratch directory, scan it, and require
/// every encoding to be found. A scanner that cannot see planted copies must not report "zero matches".
pub fn positive_controls(scratch: &Path, marker: &str) -> Result<(), VerifyError> {
    let blind = |m: String| VerifyError::BackendSetup(format!("CANARY_SCAN_BLIND: {m}"));
    fs::create_dir_all(scratch).map_err(|e| blind(e.to_string()))?;
    let pats = patterns(marker);
    for (i, p) in pats.iter().enumerate() {
        let mut content = format!("padding-{i}-").into_bytes();
        content.extend_from_slice(&p.bytes);
        content.extend_from_slice(b"-tail");
        fs::write(scratch.join(format!("control-{}.bin", p.encoding)), content).map_err(|e| blind(e.to_string()))?;
    }
    let rep = scan_roots(&[scratch], marker);
    let result = (|| {
        for p in &pats {
            if !rep.matches.iter().any(|m| m.encoding == p.encoding && m.path.ends_with(format!("control-{}.bin", p.encoding))) {
                return Err(blind(format!("the planted {} copy was not found", p.encoding)));
            }
        }
        Ok(())
    })();
    for p in &pats {
        let _ = fs::remove_file(scratch.join(format!("control-{}.bin", p.encoding)));
    }
    result
}

/// The GO-2 scan: positive controls first, then the real scan of `roots`. The scratch directory for the
/// controls must not be inside any root.
pub fn scan_with_controls(roots: &[&Path], scratch: &Path, marker: &str) -> Result<ScanReport, VerifyError> {
    if roots.iter().any(|r| scratch.starts_with(r)) {
        return Err(VerifyError::BackendSetup("the control directory lies inside a scanned root".into()));
    }
    positive_controls(scratch, marker)?;
    Ok(scan_roots(roots, marker))
}
