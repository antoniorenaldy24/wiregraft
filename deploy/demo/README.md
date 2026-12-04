# Local demo stack (`make demo`)

Simulated client drift against our test backend, with the real `wg-normalize.wasm` in Envoy, the real
`wg-controller` (Layer 2, ECDS option F, canaries, dry run, promotion, retire) and `wg-api` behind the UI.

```powershell
.\scripts\demo-up.ps1            # builds the Wasm modules and the UI if missing, starts everything, waits
python deploy\demo\smoke.py      # optional: break -> dry run -> A2 -> ENFORCE -> cheat 403 -> retire
.\scripts\demo-up.ps1 -Down      # stop and remove the volumes
```

`make demo` / `make demo-down` run the same script through `pwsh`. Open <http://127.0.0.1:8088>. The guarded
route is also published on `127.0.0.1:18080` for manual requests. The smoke test claims the only room (one per
IP, idle timeout 15 min); restart the stack before using the UI afterwards.

## Services (`deploy/docker-compose.demo.yml`)

| Service | Image | User | Role |
| --- | --- | --- | --- |
| `run-init` | python:3.12-slim | root, `CAP_CHOWN` only, no network | Renders `envoy.yaml` (role live, ECDS option F), writes the initial passthrough ECDS files, sets owner/group/mode of the socket directories (`run-init.sh`) |
| `backend-buggy` | python:3.12-slim | 10060 | `POST /api/v1/items` per `ops/openapi/sandbox-items.json`; `"limit":"25"` → 422, `"limit":25` → 201 |
| `backend-fixed` | python:3.12-slim | 10060 | Same contract; accepts both forms (canonical lexical integers only) → 201. Retire target |
| `envoy-live` | envoyproxy/envoy v1.39.1 (GO-14 digest) | 10040:10051 | The data plane with the graft slot. `127.0.0.1:18080` |
| `envoy-ref` | same digest, same `envoy.yaml` | 10040:10051 | Reference path for canaries; its effective config is what the certificate binds (check 9) |
| `demo-init` | `deploy/controller/Dockerfile` target `demo-init` | 10010 (+10051) | Writes `wg-controller.json`, `wg-api.json`, the catalog `demo-normalize` and its certificates, then exits |
| `wg-controller` | target `controller` | 10020 (+10050, 10051) | Unix sockets only, no published port; ledger key generated on its own tmpfs |
| `wg-api` | target `api` | 10030 (+10050) | HTTP for the UI proxy; holds no key; never mounts `/run/wg` |
| `ui` | nginx-unprivileged 1.27 | 101 | `ui/dist` and the same-origin proxy for `/api/v1/*` and `/healthz` (CSP `connect-src 'self'`) |
| `traffic` | python:3.12-slim | 10070 | Drift generator: 10 rps, 30% from `user-agent: app/4.2` with `"limit":"25"` |

The Wasm modules are bind-mounted read-only from `target/wasm-artifacts` (`scripts/build-wasm.ps1`). Envoy,
`wg-controller` and `wg-demo-init` see them at the same path, `/etc/wg/modules`.

## Sockets, ECDS file and permissions

| Path | Owner:group, mode | Reachable by |
| --- | --- | --- |
| `/run/wg/` (volume `wg-run`) | `0:10051`, `2770` (setgid) | envoy-live, wg-controller |
| `/run/wg/envoy-admin.sock` | `10040:10051`, `0660` (template `mode: 432`) | wg-controller |
| `/run/wg/ecds/wg.graft.slot1.json` | dir `10020:10051 2750`, file `0640` | written by wg-controller only, read by Envoy |
| `/run/wg-rpc/controller.sock` (volume `wg-rpc`) | `10020:10050`, `0660` | wg-api |
| `/run/wg-ref/envoy-admin.sock` (volume `wg-ref-run`) | `10040:10051`, `0660` | wg-demo-init (read-only mount, `GET /config_dump`) |

Setgid directories give each new socket the directory's group; `wg-controller` chmods its sockets to `0660`
after bind and writes ECDS files `0640`, whatever its umask. `wg-api` has neither group 10051 nor the
`/run/wg` mount, so it cannot reach Envoy admin or the ECDS files. `tests/deploy_contract.rs` checks that the
template, the renderer, both compose files, `run-init.sh` and `FileEcds` agree.

ECDS option F uses one file name everywhere: `/run/wg/ecds/wg.graft.slot1.json` (`render_envoy.py`
`ECDS_PATH`, `ecds::ecds_file_name`). The content is JSON and Envoy picks its parser by extension.

## Keys and certificates

- **Verifier key:** 32 bytes from the OS CSPRNG inside `wg-demo-init`, never written. Only the public key and
  the key id (`wg-demo-verifier-<8 hex>`) reach `wg-controller.json` and `verifier.pub.json`.
- **Ledger key:** generated at every start by `wg-controller`'s entrypoint on its own tmpfs
  (`/run/secrets/wg_ledger_key`, `0600`). The ledger is on tmpfs too: a new key could not verify an old chain.
- **Graft certificate** of `graft-20261202-001` (`ops/.kiro/specs/grafts/demo-normalize.json`): produced by the
  verifier's own pipeline (`certify_graft`) against its **native model** of Envoy and the backend
  (`HarnessKind::NativeModel`): 10,000 independent cases plus directed and corpus cases, 0 counterexamples. It
  binds the `plugin_config` v2 hashes Layer 2 recomputes and the effective configuration of `envoy-ref`.
- **Interpreter certificate** of `wg-normalize`: a stand-in with only facts `wg-demo-init` checks itself
  (module hash, imports and memory limit parsed from the module, build provenance when it matches, native
  I-4/I-15/I-16). Fuzzing hours, V8 timing, fuel model and toolchain digest are recorded as not measured
  (0 / empty / zeros). The demo controller accepts 0 fuzzing hours through `demo_min_fuzz_cpu_hours`, which
  `load_controller_config` refuses under any profile other than `demo`.

None of this is GO-2 verification evidence. The UI labels the catalog certificate "Recorded";
`/etc/wiregraft/demo-summary.json` lists what the certificates are not.

## KPI

`observe_tick` and `canary` events carry `kpi` (`schemas/sse-event.json`): Affected (`user-agent` prefix
`app/4.2`) and Unaffected (every other request on the guarded route), success and n over a 10 s window. The
source is Envoy's virtual-cluster stats (`vhost.app.vcluster.wg_{affected,unaffected}.upstream_rq_{total,2xx}`);
controller canaries are counted in `wg_canary`, apart from both cohorts. A sample is emitted only when both
cohorts saw requests in the window.

## Known limitations

1. **No tap in the demo.** Envoy 1.39.1 aborts at start-up on a static `streaming_grpc` tap sink ("panic: not
   implemented", `tap_config_base.cc:123`), so the template's tap is admin-driven (`admin_config`,
   `config_id: wg.tap`) and nothing starts it. The controller's tap receiver reads JSON Lines and has no bridge
   from Envoy, so the incident engine and `d1/ir_suggest` see no traffic; the sandbox `break` emits its own
   incident event. [VERIFY-BUILD]
2. **KPI success is upstream 2xx only.** The "Accepted" half of the definition (response validates against
   the success schema) is not applied by the stats source. Our test backend's 2xx responses match the schema.
   [VERIFY-BUILD: GO-16]
3. **Effective config hash ignores `node.extensions`.** Two processes of the pinned image list the extension
   registry in different orders; it is build data, and the certificate pins the image digest.
4. **Envoy virtual clusters** were added to the template after GO-14 S1–S6 passed; they are stats-only and
   identical in every role, and they boot on the pinned image, but no GO-14 step covers them. [VERIFY-BUILD]
5. **One room for every browser.** All UI traffic reaches `wg-api` from the proxy's address, and `wg-api`
   allows one room per IP (`trusted_proxies` is empty).
6. **`backend-fixed` judges decoded strings.** A JSON-escaped `"\u0032\u0035"` decodes to `"25"` and is
   accepted, while the graft leaves escaped tokens alone. The retire probe sends plain `"25"`.
7. **Images:** Envoy is pinned by digest; python, nginx, rust and debian are pinned by tag only.
   [VERIFY-BUILD: GO-10a]
8. **Linux hosts:** `scripts/build-wasm.ps1` uses Windows path separators; on Linux build the modules with
   PowerShell 7 at your own risk or copy `target/wasm-artifacts` from a Windows build. [VERIFY-BUILD]
9. No ephemeral keyed approver yet (controller design §4.4 rule 6, GO-13), no D1 token (the Kiro agent path
   is not wired into this stack), no `wg-verifier` container (its `serve` answers `ping` only).
