# wg-controller (D3a) and wg-api (D3b)
Files: `Dockerfile` (targets `controller`, `api` and the local demo's `demo-init`), `Dockerfile.dockerignore`
(build context), `compose.controller.yml` (VPS fragment, not started here). The local demo stack
(`deploy/docker-compose.demo.yml`, `deploy/demo/README.md`) builds and runs the same images. GO-3, GO-5, GO-9,
GO-13 and GO-14 are not claimed.
| Requirement | How | Checked by |
| --- | --- | --- |
| No internet listener (REQ-CT-13) | the controller binds Unix sockets only; no `ports:` | `tests/api.rs` scans the sources for `TcpListener`; GO-9 `ss -lntp` [VERIFY-BUILD] |
| Ledger key ≠ verifier key | `Controller::new` refuses a ledger key or key id that is in the verifier allowlist | `tests/ledger_audit.rs` |
| Ledger key as a secret file | `/run/secrets/wg_ledger_key`, no group or other bits; refused anywhere else; refused if the environment looks like key material | `tests/ledger_audit.rs`; GO-9 [VERIFY-BUILD] |
| wg-api holds no keys | no secret mounted; `api.rs`, `http.rs`, `rpc.rs` and the binary never reference key types | `tests/api.rs` |
| Socket access by peer only | `/run/wg` (Envoy admin, ECDS) and `/run/wg-rpc` (RPC) are setgid directories of two different groups; sockets `0660`, ECDS files `0640`; wg-api never mounts `/run/wg` | `tests/deploy_contract.rs`; seen live in the demo stack |
| Swap and core dumps off (REQ-CT-10.2) | `memswap_limit == mem_limit`, `ulimits.core: 0`, `read_only` | GO-2 canary scan, GO-9 [VERIFY-BUILD] |
## Paths (same in both compose files and `deploy/envoy.yaml.tmpl`)
| Flag | Path |
| --- | --- |
| `--admin-socket` | `/run/wg/envoy-admin.sock` (template `admin.address.pipe`, mode 432 = 0660) |
| `--ecds-dir` | `/run/wg/ecds` (option F `watched_directory`; the file is `wg.graft.slot1.json`) |
| `--rpc-socket` (both binaries) | `/run/wg-rpc/controller.sock` |
| `--tap-socket` | optional; nothing in Envoy writes JSON Lines to it yet (the template's tap is admin-driven) |
## Not built yet
- ECDS option G (gRPC server): needs protobuf/gRPC dependencies. Option F (`FileEcds`, atomic rename into the
  watched directory) is implemented and runs in the demo stack.
- A bridge from Envoy's tap to the tap receiver. Envoy 1.39.1 aborts on a static `streaming_grpc` tap sink, so
  the template uses `admin_config` (`/tap` on the admin socket) and the receiver gets no traffic [VERIFY-BUILD].
- `d1/verify` for an IR outside the sandbox catalog answers `503 VERIFIER_UNAVAILABLE`: `wg-verifier serve`
  only answers `ping` today.
Same deviation as the verifier: plain Compose file secrets are bind mounts, not tmpfs. The demo stack instead
generates its ledger key on the controller's own tmpfs at every start.
