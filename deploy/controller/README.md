# wg-controller (D3a) and wg-api (D3b)

Files: `Dockerfile` (targets `controller` and `api`), `compose.controller.yml`. **Not built or run in this
repository.** GO-3, GO-5, GO-9, GO-13 and GO-14 are not claimed.

| Requirement | How | Checked by |
| --- | --- | --- |
| No internet listener (REQ-CT-13) | the controller binds Unix sockets only; no `ports:` | `tests/api.rs` scans the sources for `TcpListener`; GO-9 `ss -lntp` [VERIFY-BUILD] |
| Ledger key ≠ verifier key | `Controller::new` refuses a ledger key or key id that is in the verifier allowlist | `tests/ledger_audit.rs` |
| Ledger key as a secret file | `/run/secrets/wg_ledger_key`, mode 0400; refused anywhere else; refused if the environment looks like key material | `tests/ledger_audit.rs`; GO-9 [VERIFY-BUILD] |
| wg-api holds no keys | no secret mounted; `api.rs`, `http.rs`, `rpc.rs` and the binary never reference key types | `tests/api.rs` |
| Swap and core dumps off (REQ-CT-10.2) | `memswap_limit == mem_limit`, `ulimits.core: 0`, `read_only` | GO-2 canary scan, GO-9 [VERIFY-BUILD] |

## Not built yet

- ECDS option G (gRPC server): needs protobuf/gRPC dependencies. Option F (`FileEcds`, atomic rename into the
  watched directory) is implemented.
- The `#[cfg(unix)]` code of both binaries is not compiled on the Windows host this crate was developed on.
- `d1/verify` for an IR outside the sandbox catalog answers `503 VERIFIER_UNAVAILABLE`: `wg-verifier serve`
  only answers `ping` today.

Same deviation as the verifier: plain Compose file secrets are bind mounts, not tmpfs.
