# wg-verifier container (D2)

Files: `Dockerfile`, `compose.verifier.yml`. **Not built or run in this repository.** GO-9 is not claimed.

## What the files set up

| Requirement | How | Checked by |
| --- | --- | --- |
| User `wgverify` (REQ-V-12) | `useradd --uid 10010`, `USER wgverify`, compose `user: 10010:10010` | `tests/container.rs` reads both files; GO-9 `docker top` [VERIFY-BUILD] |
| CPU-pinned | compose `cpuset: "2,3"` | GO-9 `docker inspect` [VERIFY-BUILD] |
| Key only as a secret on tmpfs | secret file mounted at `/run/secrets/wg_verifier_key` (mode 0400); the binary reads only that file, refuses a key anywhere else, and refuses to start if an environment variable looks like key material | `tests/custody.rs`; GO-9 `findmnt`, `/proc/1/environ` [VERIFY-BUILD] |
| No swap, no disk for raw corpus bytes | `memswap_limit == mem_limit`, `read_only: true`, tmpfs for `/tmp`, `/run/wg`, `/dev/shm/wg` | GO-2 canary scan (`wg-verifier canary-scan`) |
| Least privilege | `cap_drop: [ALL]`, `no-new-privileges`, `pids_limit`, internal network only | GO-9 [VERIFY-BUILD] |

## Deviation to know about

A Compose `secrets: file:` entry is a **bind mount of a host file**, not a tmpfs. For the key to stay off
disk, the host path must itself be on a tmpfs (for example `/run/wiregraft/verifier.key` created at deploy
time). In Swarm mode Docker mounts secrets on tmpfs by itself. GO-9 must record which of the two is in use.

## Runtime

`wg-verifier serve` listens on a Unix socket for `wg-controller`. Only `ping` is implemented today.
Certification needs the GO-2 harness (real `envoy-ref`/`envoy-graft` containers and the pinned backend)
and answers `NOT_IMPLEMENTED` until a `Pipeline` and `BackendPair` implementation over those containers exists.
