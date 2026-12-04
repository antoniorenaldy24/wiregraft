# GO-14 Envoy spike (S1-S6, S10)

Verification evidence for the Envoy data plane (spec: `.kiro/specs/envoy-data-plane/`). Evidence is written only to `docs/GO/GO-14/`. These scripts never touch `docs/GO/STATUS.md`.

## Prerequisites (Windows host)
- Docker Desktop, Linux containers.
- Rust with target `wasm32-unknown-unknown`, `wasm-tools`, Python 3.

## Layout
| Path | Purpose |
| --- | --- |
| `../../deploy/envoy.yaml.tmpl`, `render_envoy.py`, `render_ecds.py` | Template, renderer (`--role live\|ref\|graft`, `--spike`, `--ecds f\|g`), ECDS file writer |
| `wasm/` | `wg-passthrough` and `go14-probe` stubs. `build.ps1` builds on the host, strips, hashes into `wasm/out/hashes.json` |
| `echo/` | Upstream: raw-socket H1 on 8081 (decodes `Transfer-Encoding: chunked`), h2c on 8082 |
| `tools/` | python + curl sidecar. Runs client requests and admin calls over the shared `wg-run` volume |
| `s01_boot.py` ... `s10_body_size.py` | One script per step, prints `Sn PASS` or `Sn FAIL` |
| `run_all.py` | Runs everything, writes `docs/GO/GO-14/summary.{md,json}` |

## Notes
- Unix sockets (`/run/wg/envoy-admin.sock`) and ECDS files (`/run/wg/ecds/`) live in the named volume `wg-run`. Nothing socket-like is bind-mounted from Windows. Bind mounts are regular files only (`.wasm` read-only, scripts, `deploy/`).
- The spike renders ECDS Option F (`path_config_source` + `watched_directory`) and the `file_per_tap` sink. Without `--spike`, the template renders Option G and the admin-driven tap (`admin_config`): the pinned Envoy aborts at start-up on a static `streaming_grpc` sink.
- Field names that Envoy may reject are marked `[VERIFY-BUILD]` in the template. If the Envoy log shows a config rejection, S1 or the first swap fails and the log tail is in the evidence.
- Troubleshooting: `docker compose -f spike\go14\docker-compose.yml logs envoy`.
