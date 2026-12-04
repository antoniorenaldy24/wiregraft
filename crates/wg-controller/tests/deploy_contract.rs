//! The deployment files and the controller agree on paths, the ECDS file name and socket access:
//! `deploy/envoy.yaml.tmpl`, `deploy/render_envoy.py`, `deploy/docker-compose.demo.yml`,
//! `deploy/controller/compose.controller.yml`, `deploy/demo/run-init.sh` and `ecds::FileEcds`.

use std::path::Path;

use wg_controller::ecds::{ecds_file_name, FileEcds};
use wg_controller::envoy::{StatNames, VCLUSTER_AFFECTED, VCLUSTER_CANARY, VCLUSTER_UNAFFECTED, VHOST};

fn read(rel: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}")).replace("\r\n", "\n")
}

/// The lines of a compose service: after `  <name>:` up to the next service or top-level key.
fn service(compose: &str, name: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for line in compose.lines() {
        let next_service = line.starts_with("  ") && !line.starts_with("   ");
        let top_level = !line.is_empty() && !line.starts_with(' ');
        if inside && (next_service || top_level) {
            break;
        }
        if line == format!("  {name}:") {
            inside = true;
        } else if inside {
            out.push_str(line);
            out.push('\n');
        }
    }
    assert!(!out.is_empty(), "service {name} not found");
    out
}

/// The value after `flag` in a YAML command list (`- --flag` then `- value`) or a flow list.
fn flag_value(block: &str, flag: &str) -> Option<String> {
    let tokens: Vec<String> = block
        .split(['\n', ',', '[', ']'])
        .map(|t| t.trim().trim_start_matches("- ").trim().trim_matches('"').to_string())
        .filter(|t| !t.is_empty())
        .collect();
    tokens.iter().position(|t| t == flag).and_then(|i| tokens.get(i + 1)).cloned()
}

#[test]
fn the_ecds_file_is_the_one_envoy_watches() {
    let render = read("deploy/render_envoy.py");
    let file = ecds_file_name("slot1");
    assert_eq!(file, "wg.graft.slot1.json");
    assert!(render.contains("\"ECDS_DIR\": \"/run/wg/ecds\""), "render_envoy.py ECDS_DIR");
    assert!(render.contains(&format!("\"ECDS_PATH\": \"/run/wg/ecds/{file}\"")), "render_envoy.py ECDS_PATH must name {file}");
    assert_eq!(FileEcds::new(Path::new("/run/wg/ecds"), "slot1").target(), Path::new("/run/wg/ecds").join(&file));
    let tmpl = read("deploy/envoy.yaml.tmpl");
    assert!(tmpl.contains("path: {{ECDS_PATH}}") && tmpl.contains("watched_directory: { path: {{ECDS_DIR}} }"));
}

#[test]
fn both_compose_files_use_the_template_paths() {
    let tmpl = read("deploy/envoy.yaml.tmpl");
    assert!(tmpl.contains("pipe: { path: /run/wg/envoy-admin.sock, mode: 432 }"), "admin socket 0660");
    for file in ["deploy/docker-compose.demo.yml", "deploy/controller/compose.controller.yml"] {
        let c = read(file);
        let ctl = service(&c, "wg-controller");
        assert_eq!(flag_value(&ctl, "--admin-socket").as_deref(), Some("/run/wg/envoy-admin.sock"), "{file}");
        assert_eq!(flag_value(&ctl, "--ecds-dir").as_deref(), Some("/run/wg/ecds"), "{file}");
        assert_eq!(flag_value(&ctl, "--rpc-socket").as_deref(), Some("/run/wg-rpc/controller.sock"), "{file}");
        assert!(ctl.contains(":/run/wg\n") || ctl.contains(":/run/wg "), "{file}: wg-controller mounts /run/wg");
        assert!(ctl.contains(":/run/wg-rpc"), "{file}: wg-controller mounts /run/wg-rpc");
        assert!(ctl.contains("group_add: [\"10050\", \"10051\"]"), "{file}: wg-controller holds wg-rpc and wg-dp");
        let api = service(&c, "wg-api");
        assert_eq!(flag_value(&api, "--rpc-socket").as_deref(), Some("/run/wg-rpc/controller.sock"), "{file}");
        assert!(api.contains("group_add: [\"10050\"]"), "{file}: wg-api holds wg-rpc only");
        assert!(!api.contains(":/run/wg\n") && !api.contains(":/run/wg ") && !api.contains("10051"), "{file}: wg-api never sees Envoy admin or ECDS");
    }
}

#[test]
fn the_demo_directories_give_each_socket_to_its_peers_only() {
    let init = read("deploy/demo/run-init.sh");
    for line in ["setdir /run/wg 0 10051 2770", "setdir /run/wg-rpc 0 10050 2770", "setdir /run/wg/ecds 10020 10051 2750"] {
        assert!(init.contains(line), "run-init.sh: {line}");
    }
    let c = read("deploy/docker-compose.demo.yml");
    assert!(c.contains("user: \"10040:10051\""), "Envoy runs in the wg-dp group");
    let demo = service(&c, "demo-init");
    assert!(demo.contains("wg-ref-run:/run/wg-ref:ro") && !demo.contains("wg-run:"), "wg-demo-init reads envoy-ref's admin only");
    assert_eq!(flag_value(&demo, "--ref-admin-socket").as_deref(), Some("/run/wg-ref/envoy-admin.sock"));
    // The ledger key is generated on wg-controller's own tmpfs, never on a shared volume.
    let ctl = service(&c, "wg-controller");
    assert!(ctl.contains("/run/secrets:uid=10020,gid=10020,mode=0700"));
    assert_eq!(flag_value(&ctl, "--ledger-key").as_deref(), Some("/run/secrets/wg_ledger_key"));
    assert!(flag_value(&ctl, "--tap-socket").is_none(), "no tap receiver in the demo (gRPC sink vs JSON Lines)");
}

#[test]
fn the_kpi_stats_are_the_template_virtual_clusters() {
    let tmpl = read("deploy/envoy.yaml.tmpl");
    assert!(tmpl.contains(&format!("- name: {VHOST}\n")), "virtual host {VHOST}");
    let at = |n: &str| tmpl.find(&format!("- name: {n}\n")).unwrap_or_else(|| panic!("virtual cluster {n}"));
    assert!(at(VCLUSTER_CANARY) < at(VCLUSTER_AFFECTED) && at(VCLUSTER_AFFECTED) < at(VCLUSTER_UNAFFECTED), "first match wins: canary, affected, unaffected");
    let n = StatNames::default();
    assert_eq!(n.kpi_affected_total, "vhost.app.vcluster.wg_affected.upstream_rq_total");
    assert_eq!(n.kpi_affected_2xx, "vhost.app.vcluster.wg_affected.upstream_rq_2xx");
    assert_eq!(n.kpi_unaffected_total, "vhost.app.vcluster.wg_unaffected.upstream_rq_total");
    assert_eq!(n.kpi_unaffected_2xx, "vhost.app.vcluster.wg_unaffected.upstream_rq_2xx");
    assert!(read("deploy/demo/backend/traffic.py").contains("AFFECTED_UA = \"app/4.2"), "the drift generator sends the affected label");
}
