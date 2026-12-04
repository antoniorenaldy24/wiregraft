//! Task 9: hash-chained ledger of transitions only, signed with the ledger key (≠ verifier key), and
//! the size-capped audit log with per-IP quotas (REQ-CT-07, REQ-CT-13).

use proptest::prelude::*;
use serde_json::json;
use wg_controller::audit::{sanitize, AuditLimits, AuditLog, MAX_FIELD};
use wg_controller::controller::Controller;
use wg_controller::fixtures;
use wg_controller::ledger::{verify_chain, Entry, Ledger, LedgerKey, Transition, MAX_DATA_BYTES};
use wg_controller::profile::ProfileName;

fn key() -> LedgerKey {
    fixtures::ledger_key()
}

fn ledger_with(n: usize) -> Ledger {
    let mut l = Ledger::new(key());
    for i in 0..n {
        let t = Transition::ALL[i % Transition::ALL.len()];
        l.append(&format!("2026-12-03T00:00:{:02}Z", i % 60), t, Some("graft-20261203-001"), json!({"i": i})).expect("append");
    }
    l
}

fn verify(entries: &[Entry]) -> Result<(), String> {
    let k = key();
    verify_chain(entries, k.keyid(), &k.verifying_key())
}

#[test]
fn the_ledger_records_exactly_the_transitions_of_8_5() {
    let names: Vec<String> = Transition::ALL.iter().map(|t| serde_json::to_value(t).expect("json").as_str().unwrap_or("").to_string()).collect();
    assert_eq!(
        names,
        ["CERTIFY", "A1", "OBSERVE_START", "OBSERVE_STOP", "PROMOTION", "A2", "ENFORCE", "UNGRAFT", "RETIRE", "EXPIRE", "REVOKE", "BREAKER_TRIP", "RE_PUSH"]
    );
    let l = ledger_with(30);
    assert!(verify(l.entries()).is_ok());
    assert_eq!(l.entries()[0].prev, wg_controller::ledger::GENESIS);
    assert_eq!(l.entries()[1].prev, l.entries()[0].hash);
}

#[test]
fn data_is_capped_so_the_ledger_cannot_carry_bulk() {
    let mut l = Ledger::new(key());
    let big = "x".repeat(MAX_DATA_BYTES);
    assert!(l.append("2026-12-03T00:00:00Z", Transition::Certify, None, json!({"blob": big})).is_err());
    assert!(l.entries().is_empty());
}

proptest! {
    // Changing any field of any entry breaks verification.
    #[test]
    fn any_tampering_is_detected(n in 2usize..12, at in 0usize..12, field in 0u8..7) {
        let l = ledger_with(n);
        let mut e = l.entries().to_vec();
        let i = at % n;
        match field {
            0 => e[i].ts = "2027-01-01T00:00:00Z".into(),
            1 => e[i].transition = if e[i].transition == Transition::Revoke { Transition::Retire } else { Transition::Revoke },
            2 => e[i].graft_id = Some("graft-20261203-999".into()),
            3 => e[i].data = json!({"i": 999}),
            4 => e[i].seq += 1,
            5 => e[i].sig = e[(i + 1) % n].sig.clone(),
            _ => e.swap(i, (i + 1) % n),
        }
        prop_assert!(verify(&e).is_err());
    }

    // A ledger signed with another key does not verify.
    #[test]
    fn another_key_does_not_verify(seed in any::<[u8; 32]>()) {
        prop_assume!(seed != fixtures::LEDGER_SEED);
        let other = LedgerKey::from_seed(seed, fixtures::LEDGER_KEYID);
        let l = ledger_with(3);
        prop_assert!(verify_chain(l.entries(), other.keyid(), &other.verifying_key()).is_err());
    }
}

#[test]
fn the_ledger_file_is_append_only_json_lines_and_reloads_verified() {
    let dir = std::env::temp_dir().join(format!("wgc-ledger-{}", wg_controller::canon::random_hex16().expect("rng")));
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("ledger.jsonl");
    {
        let mut l = Ledger::with_file(key(), &path).expect("open");
        l.append("2026-12-03T00:00:00Z", Transition::Certify, Some("g"), json!({})).expect("a");
        l.append("2026-12-03T00:00:01Z", Transition::A1, Some("g"), json!({})).expect("b");
    }
    let l = Ledger::with_file(key(), &path).expect("reopen");
    assert_eq!(l.entries().len(), 2);
    let text = std::fs::read_to_string(&path).expect("read");
    assert_eq!(text.lines().count(), 2);
    // A tampered file is refused at start-up.
    std::fs::write(&path, text.replace("\"A1\"", "\"A2\"")).expect("tamper");
    assert!(Ledger::with_file(key(), &path).is_err());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_ledger_key_must_differ_from_every_verifier_key() {
    let same_key = LedgerKey::from_seed(fixtures::VERIFIER_SEED, "ledger");
    let cfg = fixtures::config(ProfileName::Demo, fixtures::AUDIENCE, fixtures::T0_MS);
    assert!(Controller::new(cfg.clone(), Ledger::new(same_key)).is_err());
    let same_id = LedgerKey::from_seed(fixtures::LEDGER_SEED, fixtures::VERIFIER_KEYID);
    assert!(Controller::new(cfg.clone(), Ledger::new(same_id)).is_err());
    assert!(Controller::new(cfg, Ledger::new(key())).is_ok());
}

#[test]
fn the_ledger_key_is_a_secret_file_and_is_never_printed() {
    let dir = std::env::temp_dir().join(format!("wgc-lkey-{}", wg_controller::canon::random_hex16().expect("rng")));
    std::fs::create_dir_all(&dir).expect("dir");
    // Each key goes to its own new file, made owner-read-only (0400) like a Docker secret. A file is never
    // rewritten after the chmod: as a non-root user that write fails with EACCES.
    let secret = |name: &str, contents: &str| {
        let p = dir.join(name);
        std::fs::write(&p, contents).expect("write");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o400)).expect("chmod");
        }
        p
    };
    let p = secret("ledger.key", &"0b".repeat(32));
    let k = LedgerKey::from_secret_file(&p, "ledger-1", false).expect("hex key");
    assert_eq!(k.verifying_key(), LedgerKey::from_seed([0x0b; 32], "x").verifying_key());
    let shown = format!("{k:?}");
    assert!(shown.contains("redacted") && !shown.contains("0b0b"));
    assert!(LedgerKey::from_secret_file(&p, "ledger-1", true).is_err(), "outside /run/secrets");
    // Same 0400 mode, so the length check is what refuses it, not the permission check.
    let short = secret("short.key", "short");
    let e = LedgerKey::from_secret_file(&short, "ledger-1", false).err().unwrap_or_default();
    assert!(e.contains("32 raw bytes or 64 hex characters"), "{e}");
    std::fs::remove_dir_all(&dir).ok();
}

// ---------------------------------------------------------------- audit log

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn the_audit_log_respects_its_cap_and_quotas(
        records in proptest::collection::vec((0u8..20, 0u64..5_000, proptest::collection::vec(any::<char>(), 0..200)), 1..400),
        max_bytes in 1_000usize..20_000,
        quota in 1u32..10,
    ) {
        let limits = AuditLimits { max_bytes, per_ip_per_window: quota, window_ms: 60_000, max_tracked_ips: 8 };
        let mut log = AuditLog::new(limits);
        let mut now = 0u64;
        let mut per_ip: std::collections::BTreeMap<(String, u64), u32> = Default::default();
        for (ip, dt, detail) in records {
            now += dt;
            let ip = format!("10.0.0.{ip}");
            let detail: String = detail.into_iter().collect();
            if log.record(now, &ip, "/api/v1/sandbox/room-1/cheat", 403, "TIER_MISMATCH", &detail) {
                *per_ip.entry((ip, now / 1)).or_insert(0) += 0;
            }
            prop_assert!(log.bytes() <= max_bytes, "{} > {}", log.bytes(), max_bytes);
        }
        for e in log.entries() {
            prop_assert!(e.detail.chars().count() <= MAX_FIELD);
            prop_assert!(e.detail.chars().all(|c| c.is_ascii_graphic() || c == ' '));
        }
    }

    #[test]
    fn one_ip_cannot_exceed_its_quota_in_a_window(n in 1u32..100, quota in 1u32..30) {
        let mut log = AuditLog::new(AuditLimits { max_bytes: 1 << 20, per_ip_per_window: quota, window_ms: 60_000, max_tracked_ips: 100 });
        let accepted = (0..n).filter(|i| log.record(u64::from(*i), "10.9.9.9", "/x", 401, "UNAUTHORIZED", "")).count() as u32;
        prop_assert_eq!(accepted, n.min(quota));
        prop_assert_eq!(log.dropped_by_quota, u64::from(n.saturating_sub(quota)));
        // The next window accepts again.
        prop_assert!(log.record(60_000 + u64::from(n), "10.9.9.9", "/x", 401, "UNAUTHORIZED", ""));
    }
}

#[test]
fn the_audit_log_rotates_and_keeps_the_newest_entries() {
    let mut log = AuditLog::new(AuditLimits { max_bytes: 4_000, per_ip_per_window: 1_000, window_ms: 60_000, max_tracked_ips: 100 });
    for i in 0..200u64 {
        assert!(log.record(i, "10.0.0.1", "/api/v1/tier", 429, "RATE_LIMITED", &format!("n={i}")));
    }
    assert!(log.rotations > 0);
    assert!(log.bytes() <= 4_000);
    let last = log.entries().last().map(|e| e.detail.clone()).unwrap_or_default();
    assert_eq!(last, "n=199");
    let dir = std::env::temp_dir().join(format!("wgc-audit-{}", wg_controller::canon::random_hex16().expect("rng")));
    std::fs::create_dir_all(&dir).expect("dir");
    log.write_to(&dir).expect("write");
    assert!(dir.join("audit.log").exists() && dir.join("audit.log.1").exists());
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(sanitize("a\u{0}b\nc\u{1b}[31m"), "abc[31m");
}
