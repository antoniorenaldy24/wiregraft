//! Task 1 (key custody, container files), task 8 (canary-string disk scan) and task 9 (oracle mutation testing).

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use common::*;
use proptest::prelude::*;
use wg_verifier::canary::{new_marker, patterns, positive_controls, scan_roots, scan_with_controls, ScanReport};
use wg_verifier::custody::{env_leaks_a_key, Custody};
use wg_verifier::fixtures::Sandbox;
use wg_verifier::model::Fault;
use wg_verifier::mutants::{evaluate, log_survivors, pbt_ce_entry, report_markdown, run_mutation_suite, MutantOutcome};
use wg_verifier::policy::{NormalizationPolicy, DEFAULT_NORMALIZATION};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("wgv-{name}-{}", new_marker().expect("marker").replace(':', "")));
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}

// ---------------------------------------------------------------- task 1: custody and container files

#[test]
fn the_key_is_read_only_from_a_secret_file_and_never_printed() {
    let dir = scratch("key");
    let hex = "0f".repeat(32);
    let p = dir.join("verifier.key");
    fs::write(&p, format!("{hex}\n")).expect("write");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).expect("chmod");
    }
    let c = Custody::from_secret_file(&p, "wg-verifier-2026-12", false).expect("hex key");
    assert_eq!(c.keyid(), "wg-verifier-2026-12");
    let shown = format!("{c:?}");
    assert!(shown.contains("redacted") && !shown.contains(&hex) && !shown.contains("0f0f"), "{shown}");
    // Raw 32 bytes work too and give the same public key as the hex form.
    let raw = dir.join("raw.key");
    fs::write(&raw, [0x0fu8; 32]).expect("write");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&raw, fs::Permissions::from_mode(0o400)).expect("chmod");
    }
    assert_eq!(Custody::from_secret_file(&raw, "k", false).expect("raw").verifying_key(), c.verifying_key());
    // Wrong lengths, non-hex text and an empty key id are refused.
    for (name, bytes) in [("short.key", b"abcd".to_vec()), ("nonhex.key", "zz".repeat(32).into_bytes()), ("empty.key", Vec::new())] {
        let f = dir.join(name);
        fs::write(&f, bytes).expect("write");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&f, fs::Permissions::from_mode(0o600)).expect("chmod");
        }
        assert_eq!(Custody::from_secret_file(&f, "k", false).expect_err(name).code(), "KEY_CUSTODY", "{name}");
    }
    assert!(Custody::from_secret_file(&p, "", false).is_err());
    assert!(Custody::from_secret_file(&dir.join("missing.key"), "k", false).is_err());
    // In the container the key must sit under /run/secrets or the tmpfs mount, nowhere else.
    let e = Custody::from_secret_file(&p, "k", true).expect_err("outside the secret directories");
    assert!(e.to_string().contains("/run/secrets") && e.to_string().contains("/dev/shm/wg"), "{e}");
    fs::remove_dir_all(&dir).ok();
}

#[cfg(unix)]
#[test]
fn a_key_file_readable_by_others_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("perm");
    let p = dir.join("k");
    fs::write(&p, "0f".repeat(32)).expect("write");
    fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).expect("chmod");
    assert!(Custody::from_secret_file(&p, "k", false).expect_err("group/other readable").to_string().contains("group or others"));
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn environment_variables_that_look_like_keys_are_detected() {
    let hex = "ab".repeat(32);
    let b64 = STANDARD.encode([7u8; 32]);
    let vars = vec![
        ("WG_VERIFIER_KEY".to_string(), hex.clone()),
        ("SIGNING_SEED".to_string(), b64),
        ("PATH".to_string(), "/usr/bin".to_string()),
        ("GIT_COMMIT".to_string(), hex.clone()), // a hash, not named like a secret
        ("API_TOKEN".to_string(), "short".to_string()),
    ];
    assert_eq!(env_leaks_a_key(&vars), vec!["WG_VERIFIER_KEY".to_string(), "SIGNING_SEED".to_string()]);
    assert!(env_leaks_a_key(&[]).is_empty());
}

#[test]
fn the_signing_key_signs_and_only_its_public_key_verifies() {
    let sb = sandbox();
    let env = wg_verifier::dsse::sign("t", b"{}", sb.custody.keyid(), &ed25519_dalek::SigningKey::from_bytes(&[7u8; 32]));
    assert!(env.verify("t", sb.custody.keyid(), &sb.custody.verifying_key()).is_ok());
    assert!(env.verify("t", sb.custody.keyid(), &Custody::from_seed([8u8; 32], "x").verifying_key()).is_err());
}

fn deploy_file(name: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../deploy/verifier").join(name)).expect("deploy file")
}

#[test]
fn the_container_files_declare_user_cpu_pinning_and_a_tmpfs_secret() {
    let docker = deploy_file("Dockerfile");
    assert!(docker.contains("useradd") && docker.contains("wgverify") && docker.contains("USER wgverify"));
    assert!(!docker.lines().any(|l| l.trim_start().starts_with("ENV") && { let u = l.to_uppercase(); u.contains("KEY") || u.contains("SECRET") || u.contains("TOKEN") }), "no secret in ENV");
    assert!(!docker.lines().any(|l| l.trim_start().starts_with("ARG") && l.to_uppercase().contains("KEY")), "no secret in ARG");
    assert!(!docker.contains(".key ") && !docker.contains("COPY secrets"), "no key file is copied into the image");
    assert!(docker.contains("--locked"), "reproducible dependency resolution");
    let compose = deploy_file("compose.verifier.yml");
    for needle in [
        "user: \"10010:10010\"",
        "read_only: true",
        "cap_drop: [ALL]",
        "no-new-privileges:true",
        "cpuset:",
        "mem_limit: 2g",
        "memswap_limit: 2g",
        "internal: true",
        "mode: 0400",
        "uid: \"10010\"",
        "/dev/shm/wg:",
        "wg_verifier_key",
        "environment: {}",
    ] {
        assert!(compose.contains(needle), "compose lacks {needle}");
    }
    assert!(!compose.contains("ports:"), "the verifier publishes no ports");
    // The deviation (compose file secrets are bind mounts) is written down next to the secret.
    assert!(compose.contains("bind mounts") && deploy_file("README.md").contains("Deviation"));
    // The command reads the key from the secret path only.
    assert!(docker.contains("/run/secrets/wg_verifier_key") && compose.contains("wg_verifier_key"));
}

// ---------------------------------------------------------------- task 8: canary scan

#[test]
fn markers_are_unique_and_have_the_prefix() {
    let (a, b) = (new_marker().expect("a"), new_marker().expect("b"));
    assert!(a.starts_with("WGCANARY-") && a.len() == 9 + 32);
    assert_ne!(a, b);
}

#[test]
fn positive_controls_find_every_encoding_and_clean_up() {
    let dir = scratch("controls");
    let marker = new_marker().expect("marker");
    positive_controls(&dir, &marker).expect("every encoding is found");
    assert_eq!(fs::read_dir(&dir).expect("dir").count(), 0, "control files are removed");
    let names: Vec<&str> = patterns(&marker).iter().map(|p| p.encoding).collect();
    for want in ["raw", "hex-lower", "hex-upper", "utf-16le", "utf-16be", "base64+0", "base64+1", "base64+2"] {
        assert!(names.contains(&want), "{want}");
    }
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_planted_marker_is_found_in_every_form_and_a_clean_tree_passes() {
    let root = scratch("tree");
    let marker = new_marker().expect("marker");
    fs::create_dir_all(root.join("a/b")).expect("dirs");
    fs::write(root.join("a/clean.log"), b"nothing to see here").expect("clean");
    fs::write(root.join("a/b/empty.bin"), b"").expect("empty");
    let clean = scan_roots(&[&root], &marker);
    assert!(clean.passed() && clean.files_scanned == 2, "{clean:?}");

    for p in patterns(&marker) {
        let mut content = b"prefix-".to_vec();
        content.extend_from_slice(&p.bytes);
        fs::write(root.join("a/b").join(format!("{}.dat", p.encoding)), content).expect("plant");
    }
    let rep = scan_roots(&[&root], &marker);
    assert!(!rep.passed());
    for p in patterns(&marker) {
        assert!(rep.matches.iter().any(|m| m.encoding == p.encoding && m.path.ends_with(format!("{}.dat", p.encoding))), "{} not found", p.encoding);
    }
    // A different marker finds nothing in the same tree.
    assert!(scan_roots(&[&root], &new_marker().expect("other")).matches.is_empty());
    fs::remove_dir_all(&root).ok();
}

#[test]
fn a_marker_straddling_the_read_buffer_boundary_is_still_found() {
    let root = scratch("straddle");
    let marker = new_marker().expect("marker");
    for offset_from_end in [1usize, 5, 20, 40] {
        let mut data = vec![b'.'; (1 << 20) - offset_from_end];
        data.extend_from_slice(marker.as_bytes());
        data.extend(vec![b'.'; 1000]);
        fs::write(root.join(format!("big-{offset_from_end}.bin")), data).expect("write");
    }
    let rep = scan_roots(&[&root], &marker);
    assert_eq!(rep.matches.len(), 4, "{rep:?}");
    fs::remove_dir_all(&root).ok();
}

#[test]
fn the_scan_with_controls_refuses_a_control_directory_inside_a_root_and_a_blind_scratch() {
    let root = scratch("root");
    let marker = new_marker().expect("marker");
    let inside = root.join("controls");
    assert_eq!(scan_with_controls(&[&root], &inside, &marker).expect_err("inside").code(), "BACKEND_SETUP");
    // A scratch path that cannot be created (a file is in the way) makes the controls fail loudly.
    let outside = scratch("ctl");
    let file = outside.join("not-a-dir");
    fs::write(&file, b"x").expect("file");
    let e = scan_with_controls(&[&root], &file.join("sub"), &marker);
    assert!(e.is_err(), "positive controls must be able to run");
    assert!(e.expect_err("blind").to_string().contains("CANARY_SCAN_BLIND"));
    fs::write(root.join("x.txt"), b"hi").expect("file");
    let ok = scan_with_controls(&[&root], &outside, &marker).expect("scan");
    assert!(ok.passed() && ok.files_scanned >= 1);
    fs::remove_dir_all(&root).ok();
    fs::remove_dir_all(&outside).ok();
}

#[test]
fn an_unreadable_path_makes_the_scan_inconclusive_not_clean() {
    let rep = ScanReport { files_scanned: 3, bytes_scanned: 10, matches: vec![], unreadable: vec![PathBuf::from("/var/lib/x")] };
    assert!(!rep.passed());
    let missing = scan_roots(&[Path::new("definitely-not-a-real-dir-wg")], "WGCANARY-x");
    assert!(!missing.unreadable.is_empty() && !missing.passed(), "{missing:?}");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    // A marker embedded in any Base64 stream, at any alignment, is found.
    #[test]
    fn base64_embedded_at_any_alignment_is_found(prefix in proptest::collection::vec(any::<u8>(), 0..9), suffix in proptest::collection::vec(any::<u8>(), 0..9)) {
        let marker = "WGCANARY-0123456789abcdef0123456789abcdef";
        let mut raw = prefix.clone();
        raw.extend_from_slice(marker.as_bytes());
        raw.extend_from_slice(&suffix);
        let encoded = STANDARD.encode(&raw).into_bytes();
        let hit = patterns(marker).iter().filter(|p| p.encoding.starts_with("base64")).any(|p| encoded.windows(p.bytes.len()).any(|w| w == p.bytes.as_slice()));
        prop_assert!(hit, "prefix {} bytes", prefix.len());
    }

    // The marker is found wherever it sits in a file, and absent otherwise.
    #[test]
    fn raw_marker_is_found_at_any_offset(before in 0usize..5000, after in 0usize..5000) {
        let root = scratch("prop");
        let marker = new_marker().expect("marker");
        let mut data = vec![b'x'; before];
        data.extend_from_slice(marker.as_bytes());
        data.extend(vec![b'y'; after]);
        fs::write(root.join("f"), &data).expect("write");
        prop_assert_eq!(scan_roots(&[&root], &marker).matches.len(), 1);
        fs::write(root.join("f"), &data[..before]).expect("write");
        prop_assert!(scan_roots(&[&root], &marker).passed());
        fs::remove_dir_all(&root).ok();
    }
}

// ---------------------------------------------------------------- task 9: oracle mutation testing

#[test]
fn every_mutant_is_rejected_by_the_differential_and_the_correct_graft_passes() {
    let sb = Sandbox::new().expect("sandbox");
    let (mutants, controls) = run_mutation_suite(&sb, 400, 20_261_203).expect("suite");
    assert_eq!(mutants.len(), 5);
    for m in &mutants {
        assert!(!m.survived(), "{} on {} survived: log it as a PBT-CE", m.fault.name(), m.target);
    }
    let by = |f: Fault| mutants.iter().find(|m| m.fault == f).expect("mutant").rejected_by.clone().expect("rejected").0;
    assert_eq!(by(Fault::StaleContentLength), "I-3");
    assert_eq!(by(Fault::LeakingCounter), "I-16");
    assert_eq!(by(Fault::DepthWrap), "I-2A");
    assert_eq!(by(Fault::ObserveMutates), "I-2B-obs");
    assert!(matches!(by(Fault::OffByOneSplice).as_str(), "I-2B" | "I-2B-D"), "{}", by(Fault::OffByOneSplice));
    // The unmutated controls pass: the checks are not simply rejecting everything.
    assert!(controls.len() == 2 && controls.iter().all(|c| c.survived()), "a correct graft must not be rejected: {controls:?}");
    // The rejected mutants come with shrunk counterexamples.
    assert!(mutants.iter().all(|m| m.counterexample.is_some() || m.fault == Fault::LeakingCounter));
    let table = report_markdown(&mutants);
    assert_eq!(table.matches("| rejected |").count(), 5);
    assert!(!table.contains("SURVIVED"));
}

#[test]
fn a_mutant_the_checks_cannot_see_is_reported_as_a_survivor_and_logged_as_a_pbt_ce() {
    // DepthWrap only corrupts the Block depth trigger. Run against a Normalize graft it changes nothing,
    // so no check can reject it: a genuine survivor, used to exercise the logging path.
    let sb = Sandbox::new().expect("sandbox");
    let adm = sb.normalize().expect("adm");
    let policy = NormalizationPolicy::parse(DEFAULT_NORMALIZATION).expect("policy");
    let o = evaluate(&adm, Fault::DepthWrap, 200, 5, &policy).expect("evaluated");
    assert!(o.survived());
    let dir = scratch("pbtce");
    let register = dir.join("PBT-COUNTEREXAMPLES.md");
    fs::write(&register, "# register\n").expect("seed file");
    assert_eq!(log_survivors(&register, std::slice::from_ref(&o), 6, "abc1234").expect("logged"), 1);
    let text = fs::read_to_string(&register).expect("read");
    for needle in ["PBT-CE-006", "origin:       oracle-mutant", "commit (bug): abc1234", "seed: 5", "found in:     host-model", "fix commit:", "the mutant SURVIVED", "depth-wrap"] {
        assert!(text.contains(needle), "entry lacks {needle}:\n{text}");
    }
    // Rejected mutants are not logged.
    let rejected = MutantOutcome { rejected_by: Some(("I-3".into(), "ENFORCE".into(), "d".into())), ..o.clone() };
    assert_eq!(log_survivors(&dir.join("other.md"), &[rejected.clone()], 7, "abc").expect("none"), 0);
    assert!(!dir.join("other.md").exists());
    assert!(pbt_ce_entry(7, &rejected, "abc").contains("property:     I-3 + REQ-V-11"));
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn mutants_only_differ_from_the_correct_graft_in_the_injected_fault() {
    let sb = sandbox();
    let r = rig(&sb.normalize().expect("adm"));
    // Fault::None is the identity wrapper, and every fault has a distinct name for the register.
    let mut names: Vec<&str> = Fault::MUTANTS.iter().map(|f| f.name()).collect();
    names.push(Fault::None.name());
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), 6);
    assert_eq!(r.base.clone().with_fault(Fault::None).name(), format!("{}+none", r.base.name()));
}

use wg_verifier::pipeline::Pipeline;
