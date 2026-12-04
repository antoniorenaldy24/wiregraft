//! wg-gate as Kiro runs it (Appendix B.1, REQ-K-03): the binary, hook JSON on stdin, exit 0 or 2,
//! nothing on stdout, at most one line on stderr.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use proptest::prelude::*;
use serde_json::{json, Value};
use wg_controller::fixtures;

static SEQ: AtomicU32 = AtomicU32::new(0);

/// A throwaway workspace: `<root>/ops` is the ops root, `<root>/policy` the policy directory.
struct Ws {
    root: PathBuf,
}

impl Ws {
    fn new() -> Ws {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
        let root = std::env::temp_dir().join(format!("wg-gate-{}-{}-{nanos}", std::process::id(), SEQ.fetch_add(1, Ordering::SeqCst)));
        let ops = root.join("ops");
        for d in [".kiro/steering", ".kiro/specs/grafts", "grafts/ir", "openapi", "bin"] {
            std::fs::create_dir_all(ops.join(d)).unwrap();
        }
        std::fs::create_dir_all(root.join("policy")).unwrap();
        std::fs::write(ops.join(".kiro/steering/incident.md"), "---\ninclusion: always\n---\n").unwrap();
        std::fs::write(ops.join("openapi/sandbox-items.json"), wg_verifier::fixtures::openapi_bytes()).unwrap();
        std::fs::write(root.join("policy/approvers.toml"), wg_controller::policyfile::DEFAULT_APPROVERS).unwrap();
        Ws { root }
    }

    fn ops(&self) -> PathBuf {
        self.root.join("ops")
    }

    /// Write `v` (JSON) under the ops root; returns the workspace-relative path.
    fn put(&self, rel: &str, v: &Value) -> String {
        std::fs::write(self.ops().join(rel), serde_json::to_vec_pretty(v).unwrap()).unwrap();
        rel.to_string()
    }
}

impl Drop for Ws {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Out {
    fn blocked(&self, code: &str) -> bool {
        self.code == 2 && self.stderr.starts_with(&format!("wg-gate: blocked ({code})"))
    }
}

fn exec(args: &[&str], cwd: &Path, stdin: &[u8]) -> Out {
    let mut child = Command::new(env!("CARGO_BIN_EXE_wg-gate"))
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The gate may exit before reading stdin (protect-shell); a broken pipe is fine.
    let _ = child.stdin.take().unwrap().write_all(stdin);
    let o = child.wait_with_output().unwrap();
    let out = Out { code: o.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&o.stdout).into(), stderr: String::from_utf8_lossy(&o.stderr).into() };
    // The contract: 0 or 2, never stdout, at most one stderr line of at most 300 characters.
    assert!(out.code == 0 || out.code == 2, "exit {} stderr {}", out.code, out.stderr);
    assert!(out.stdout.is_empty(), "stdout: {}", out.stdout);
    assert!(out.stderr.lines().count() <= 1 && out.stderr.trim_end().len() <= 300, "stderr: {}", out.stderr);
    assert_eq!(out.code == 0, out.stderr.is_empty(), "a block always says why; an allow says nothing");
    out
}

fn hook(cwd: &Path, tool: &str, input: Value) -> Vec<u8> {
    serde_json::to_vec(&json!({"hook_event_name": "PreToolUse", "cwd": cwd.to_str().unwrap(), "session_id": "t", "tool_name": tool, "tool_input": input})).unwrap()
}

const ACTIVATE: &str = "mcp_wiregraft_graft_activate_observe";

fn activate(ws: &Ws, input: Value) -> Out {
    exec(&["--mode", "activate"], &ws.ops(), &hook(&ws.ops(), ACTIVATE, input))
}

fn write(ws: &Ws, tool: &str, input: Value) -> Out {
    exec(&["--mode", "protect-write"], &ws.ops(), &hook(&ws.ops(), tool, input))
}

#[test]
fn the_shipped_sandbox_spec_is_the_verifier_fixture_spec() {
    let shipped = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ops/openapi/sandbox-items.json")).unwrap();
    assert_eq!(graft_ir::sha256_hex(&shipped).unwrap(), wg_verifier::fixtures::openapi_sha256());
    assert_eq!(shipped, wg_verifier::fixtures::openapi_bytes());
}

#[test]
fn activate_allows_normalize_and_block_with_the_local_schema() {
    let ws = Ws::new();
    let n = ws.put("grafts/ir/n.json", &fixtures::normalize_ir("graft-20261203-001", &["/limit"]));
    let o = activate(&ws, json!({"ir_path": n}));
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(activate(&ws, json!({"ir_path": n, "expected_tier": "NORMALIZE"})).code, 0);
    assert!(activate(&ws, json!({"ir_path": n, "expected_tier": "BLOCK"})).blocked("TIER_MISMATCH"));
    let b = ws.put(".kiro/specs/grafts/b.json", &fixtures::block_a1_ir("graft-20261203-002", "json_syntax_error"));
    assert_eq!(activate(&ws, json!({"ir_path": b, "expected_tier": "BLOCK"})).code, 0);
    // The Power-installed server name matches too (the matcher fallback names it this way).
    let o = exec(&["--mode", "activate"], &ws.ops(), &hook(&ws.ops(), "mcp_power_wiregraft_wiregraft_graft_activate_observe", json!({"ir_path": n})));
    assert_eq!(o.code, 0, "{}", o.stderr);
}

#[test]
fn activate_blocks_every_refuse_ir() {
    let ws = Ws::new();
    // A string field: no table row (Normalize needs an integer at the pointer).
    let s = ws.put("grafts/ir/s.json", &fixtures::normalize_ir("graft-20261203-003", &["/name"]));
    let o = activate(&ws, json!({"ir_path": s}));
    assert!(o.blocked("TIER_C_NOT_ACTIVATABLE"), "{}", o.stderr);
    // The claimed tier cannot rescue it.
    assert!(activate(&ws, json!({"ir_path": s, "expected_tier": "NORMALIZE"})).blocked("TIER_C_NOT_ACTIVATABLE"));
    // A tier field in the IR does not load at all.
    let mut v = fixtures::normalize_ir("graft-20261203-004", &["/limit"]);
    v["tier"] = json!("NORMALIZE");
    let t = ws.put("grafts/ir/t.json", &v);
    let o = activate(&ws, json!({"ir_path": t}));
    assert!(o.blocked("TIER_C_NOT_ACTIVATABLE") && o.stderr.contains("IR_SCHEMA"), "{}", o.stderr);
    // The shipped refuse example (business-meaning change).
    let clamp: Value = serde_json::from_slice(&std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ops/.kiro/specs/grafts/refuse-clamp.json")).unwrap()).unwrap();
    let c = ws.put(".kiro/specs/grafts/refuse-clamp.json", &clamp);
    assert!(activate(&ws, json!({"ir_path": c})).blocked("TIER_C_NOT_ACTIVATABLE"));
    // Without the OpenAPI document the IR names, a Normalize IR is REFUSE (fail closed).
    std::fs::remove_file(ws.ops().join("openapi/sandbox-items.json")).unwrap();
    let n = ws.put("grafts/ir/n.json", &fixtures::normalize_ir("graft-20261203-001", &["/limit"]));
    let o = activate(&ws, json!({"ir_path": n}));
    assert!(o.blocked("TIER_C_NOT_ACTIVATABLE") && o.stderr.contains("openapi"), "{}", o.stderr);
    // Over 16 KiB.
    std::fs::write(ws.ops().join("grafts/ir/big.json"), vec![b' '; graft_ir::MAX_IR_BYTES + 10]).unwrap();
    let o = activate(&ws, json!({"ir_path": "grafts/ir/big.json"}));
    assert!(o.blocked("TIER_C_NOT_ACTIVATABLE") && o.stderr.contains("IR_TOO_LARGE"), "{}", o.stderr);
}

#[test]
fn a2_needs_a_keyed_approver_that_is_not_revoked() {
    let ws = Ws::new();
    let key = ed25519_dalek::SigningKey::from_bytes(&fixtures::APPROVER_SEED);
    let mut v = wg_verifier::fixtures::block_a2_semantic_ir("json_depth_exceeds", Some(8), None, fixtures::APPROVER_ID, &key).unwrap();
    v["graft_id"] = json!("graft-20261203-005");
    let p = ws.put("grafts/ir/a2.json", &v);
    // The shipped registry lists no keyed approver.
    assert!(activate(&ws, json!({"ir_path": p})).blocked("TIER_C_NOT_ACTIVATABLE"));
    let toml = format!(
        "version = 1\nclasses = [\"keyed\", \"sandbox_demo\", \"auto_demo\"]\n\n[[keyed]]\napprover_id = \"{}\"\nkeyid = \"{}\"\npublic_key = \"{}\"\naudiences = [\"sandbox-room-*\"]\n",
        fixtures::APPROVER_ID,
        fixtures::APPROVER_KEYID,
        STANDARD.encode(key.verifying_key().to_bytes())
    );
    std::fs::write(ws.root.join("policy/approvers.toml"), toml).unwrap();
    let o = activate(&ws, json!({"ir_path": p, "expected_tier": "BLOCK"}));
    assert_eq!(o.code, 0, "{}", o.stderr);
    std::fs::write(ws.root.join("policy/revocations.toml"), format!("version = 1\nrevoked = [\"approver:{}\"]\n", fixtures::APPROVER_ID)).unwrap();
    assert!(activate(&ws, json!({"ir_path": p})).blocked("TIER_C_NOT_ACTIVATABLE"));
    std::fs::write(ws.root.join("policy/revocations.toml"), "not toml [").unwrap();
    assert!(activate(&ws, json!({"ir_path": p})).blocked("TIER_C_NOT_ACTIVATABLE"), "an unreadable revocation list fails closed");
}

#[test]
fn activate_needs_a_confined_readable_ir_path() {
    let ws = Ws::new();
    let n = ws.put("grafts/ir/n.json", &fixtures::normalize_ir("graft-20261203-001", &["/limit"]));
    assert!(activate(&ws, json!({})).blocked("NO_IR_PATH"));
    assert!(activate(&ws, json!({"ir_path": 7})).blocked("BAD_INPUT"));
    assert!(activate(&ws, json!({"ir_path": n, "expected_tier": 1})).blocked("BAD_INPUT"));
    assert!(activate(&ws, json!({"ir_path": "grafts/ir/missing.json"})).blocked("IR_UNREADABLE"));
    std::fs::write(ws.ops().join("openapi/copy.json"), serde_json::to_vec(&fixtures::normalize_ir("graft-20261203-001", &["/limit"])).unwrap()).unwrap();
    assert!(activate(&ws, json!({"ir_path": "openapi/copy.json"})).blocked("PATH_OUTSIDE_ALLOWED"));
    assert!(activate(&ws, json!({"ir_path": "grafts/ir/../../openapi/copy.json"})).blocked("PATH_OUTSIDE_ALLOWED"));
    let o = exec(&["--mode", "activate"], &ws.ops(), &hook(&ws.ops(), "mcp_wiregraft_graft_status", json!({"ir_path": n})));
    assert!(o.blocked("WRONG_TOOL"));
}

#[test]
fn protect_write_allows_only_the_two_graft_directories() {
    let ws = Ws::new();
    for p in ["grafts/ir/x.json", ".kiro/specs/grafts/graft-20261203-001/requirements.md", "./grafts/ir/sub/../y.json"] {
        let o = write(&ws, "fs_write", json!({"path": p, "text": "{}"}));
        assert_eq!(o.code, 0, "{p}: {}", o.stderr);
    }
    let abs = ws.ops().join("grafts").join("ir").join("z.json");
    assert_eq!(write(&ws, "fs_write", json!({"path": abs.to_str().unwrap(), "text": "{}"})).code, 0);
    assert_eq!(write(&ws, "delete_file", json!({"targetFile": "grafts/ir/x.json", "explanation": "x"})).code, 0);
    for p in [
        ".kiro/steering/incident.md",
        ".kiro/settings/mcp.json",
        ".kiro/hooks/wiregraft.json",
        "bin/wg-gate",
        "grafts/ir",
        "grafts/irx/a.json",
        "grafts/ir/../../bin/wg-gate",
        "../policy/approvers.toml",
        "openapi/sandbox-items.json",
    ] {
        assert!(write(&ws, "fs_write", json!({"path": p, "text": "x"})).blocked("PATH_OUTSIDE_ALLOWED"), "{p}");
    }
    let elsewhere = ws.root.join("policy").join("approvers.toml");
    assert!(write(&ws, "fs_append", json!({"path": elsewhere.to_str().unwrap(), "text": "x"})).blocked("PATH_OUTSIDE_ALLOWED"));
    // Every path a tool names must be allowed.
    assert!(write(&ws, "smart_relocate", json!({"sourcePath": "grafts/ir/x.json", "destinationPath": "bin/x"})).blocked("PATH_OUTSIDE_ALLOWED"));
    assert_eq!(write(&ws, "smart_relocate", json!({"sourcePath": "grafts/ir/x.json", "destinationPath": ".kiro/specs/grafts/x.json"})).code, 0);
    assert!(write(&ws, "semantic_rename", json!({"path": "grafts/ir/x.json", "line": 0})).blocked("WRITE_DENIED"));
    assert!(write(&ws, "fs_write", json!({"text": "no path"})).blocked("NO_PATH"));
    assert!(write(&ws, "fs_write", json!({"path": ["grafts/ir/a.json", "bin/b"]})).blocked("PATH_OUTSIDE_ALLOWED"));
}

#[test]
fn protect_write_resolves_repo_relative_paths_from_the_repo_root() {
    let ws = Ws::new();
    // The workspace is the repository root; the ops root is found at ./ops.
    let input = hook(&ws.root, "fs_write", json!({"path": "ops/grafts/ir/x.json"}));
    let o = exec(&["--mode", "protect-write"], &ws.root, &input);
    assert_eq!(o.code, 0, "{}", o.stderr);
    let input = hook(&ws.root, "fs_write", json!({"path": "grafts/ir/x.json"}));
    assert!(exec(&["--mode", "protect-write"], &ws.root, &input).blocked("PATH_OUTSIDE_ALLOWED"));
}

#[cfg(unix)]
#[test]
fn a_symlink_inside_an_allowed_directory_is_refused() {
    let ws = Ws::new();
    std::os::unix::fs::symlink(ws.root.join("policy"), ws.ops().join("grafts/ir/link")).unwrap();
    assert!(write(&ws, "fs_write", json!({"path": "grafts/ir/link/approvers.toml"})).blocked("PATH_REFUSED"));
}

#[test]
fn protect_shell_blocks_everything() {
    let ws = Ws::new();
    for input in [hook(&ws.ops(), "execute_bash", json!({"command": "ls"})), Vec::new(), b"garbage".to_vec()] {
        assert!(exec(&["--mode", "protect-shell"], &ws.ops(), &input).blocked("SHELL_DENIED"));
    }
}

#[test]
fn bad_arguments_input_and_layout_fail_closed() {
    let ws = Ws::new();
    let good = hook(&ws.ops(), "fs_write", json!({"path": "grafts/ir/x.json"}));
    assert_eq!(exec(&["--mode", "protect-write"], &ws.ops(), &good).code, 0);
    assert!(exec(&[], &ws.ops(), &good).blocked("BAD_ARGS"));
    assert!(exec(&["--mode", "allow"], &ws.ops(), &good).blocked("BAD_ARGS"));
    assert!(exec(&["--mode"], &ws.ops(), &good).blocked("BAD_ARGS"));
    assert!(exec(&["--mode", "protect-write", "--yes"], &ws.ops(), &good).blocked("BAD_ARGS"));
    assert_eq!(exec(&["--mode=protect-write"], &ws.ops(), &good).code, 0);
    assert!(exec(&["--mode", "protect-write"], &ws.ops(), b"").blocked("NO_INPUT"));
    assert!(exec(&["--mode", "protect-write"], &ws.ops(), b"{not json").blocked("BAD_INPUT"));
    let post = serde_json::to_vec(&json!({"hook_event_name": "PostToolUse", "tool_name": "fs_write", "tool_input": {"path": "grafts/ir/x.json"}})).unwrap();
    assert!(exec(&["--mode", "protect-write"], &ws.ops(), &post).blocked("WRONG_EVENT"));
    // No ops root anywhere: block.
    let elsewhere = ws.root.join("policy");
    let input = hook(&elsewhere, "fs_write", json!({"path": "grafts/ir/x.json"}));
    assert!(exec(&["--mode", "protect-write"], &elsewhere, &input).blocked("NO_OPS_ROOT"));
    // An explicit ops root must carry the marker.
    assert!(exec(&["--mode", "protect-write", "--ops-root", elsewhere.to_str().unwrap()], &elsewhere, &input).blocked("NO_OPS_ROOT"));
    let o = exec(&["--mode", "protect-write", "--ops-root", ws.ops().to_str().unwrap()], &elsewhere, &hook(&ws.ops(), "fs_write", json!({"path": "grafts/ir/x.json"})));
    assert_eq!(o.code, 0, "{}", o.stderr);
    // Over 1 MiB of stdin.
    assert!(exec(&["--mode", "protect-write"], &ws.ops(), &vec![b' '; wg_gate::MAX_STDIN_BYTES + 1]).blocked("INPUT_TOO_LARGE"));
}

#[test]
fn the_shipped_ops_examples() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let ops = repo.join("ops");
    let run = |file: &str| {
        let input = hook(&repo, ACTIVATE, json!({"ir_path": format!("ops/.kiro/specs/grafts/{file}")}));
        exec(&["--mode", "activate"], &repo, &input)
    };
    assert!(ops.join("openapi/sandbox-items.json").is_file());
    assert_eq!(run("block-a1.json").code, 0, "A1 needs no schema");
    // The demo names the SHA-256 of ops/openapi/sandbox-items.json, so `limit` is a schema integer: NORMALIZE.
    let demo = run("demo-normalize.json");
    assert_eq!(demo.code, 0, "{}", demo.stderr);
    let spec = std::fs::read(ops.join("openapi/sandbox-items.json")).unwrap();
    let ir: Value = serde_json::from_slice(&std::fs::read(ops.join(".kiro/specs/grafts/demo-normalize.json")).unwrap()).unwrap();
    assert_eq!(ir["openapi_spec_sha256"].as_str(), Some(graft_ir::sha256_hex(&spec).unwrap().as_str()));
    let classified = wg_gate::local::classify_with(&std::fs::read(ops.join(".kiro/specs/grafts/demo-normalize.json")).unwrap(), &ops.join("openapi"), &repo.join("policy"));
    assert_eq!(classified.tier, graft_ir::Tier::Normalize, "{:?}", classified.reason);
    // Clamping is never a catalog transform, whatever the schema says.
    assert!(run("refuse-clamp.json").blocked("TIER_C_NOT_ACTIVATABLE"));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(40))]

    /// Whatever arrives on stdin, the exit code is 0 or 2 (checked in `exec`), and garbage never allows.
    #[test]
    fn arbitrary_stdin_never_yields_another_exit_code(bytes in proptest::collection::vec(any::<u8>(), 0..300), mode in 0usize..3) {
        let ws = Ws::new();
        let m = ["activate", "protect-write", "protect-shell"][mode];
        let o = exec(&["--mode", m], &ws.ops(), &bytes);
        prop_assert_eq!(o.code, 2);
    }
}
