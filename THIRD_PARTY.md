# Third-Party Components

> Source: `SSOT-Kiroween.md` §3.1. Every reused OSS component is listed with its SPDX license identifier. Vendored Rust crates (`cargo vendor`) are listed in the generated section at the end. Rows start unverified; set **Verified** to the date you checked the upstream license file.

| Component | Version / digest | SPDX license | Source | How it is used | Modified? | Verified |
| --- | --- | --- | --- | --- | --- | --- |
| Envoy proxy | `<digest from docs/PINNING.md>` | `Apache-2.0` | https://github.com/envoyproxy/envoy | Container image, unmodified | No | |
| proxy-wasm Rust SDK (only if D-13 = S) | `<version>` | `Apache-2.0` | https://github.com/proxy-wasm/proxy-wasm-rust-sdk | Crate dependency | No | |
| serde_json | `<version>` | `MIT OR Apache-2.0` | https://github.com/serde-rs/json | Parser differential (I-2B-D) | No | |
| python-jsonschema | `<version>` | `MIT` | https://github.com/python-jsonschema/jsonschema | CI schema checks only | No | |
| ureq | `2.12.1` | `MIT OR Apache-2.0` | https://github.com/algesten/ureq | `wg-mcp` HTTPS client to `wg-api` | No | |
| rustls | `0.23.48` | `Apache-2.0 OR ISC OR MIT` | https://github.com/rustls/rustls | TLS for `wg-mcp` (via ureq) | No | |
| ring | `0.17.14` | `Apache-2.0 AND ISC` | https://github.com/briansmith/ring | Crypto provider for rustls in `wg-mcp` | No | |
| webpki-roots | `0.26.11`, `1.0.12` | `CDLA-Permissive-2.0` | https://github.com/rustls/webpki-roots | Mozilla root certificates for `wg-mcp` TLS | No | |
| PyYAML | `>=6` | `MIT` | https://github.com/yaml/pyyaml | CI `check-kiro-config` only | No | |
| Target backend (D-02) | `<digest + commit>` | `<SPDX>` | `<URL>` | Container image, unmodified; `backend-fixed` patch shipped as a diff in `scenarios/` | Patch as diff | |
| Music for the video | `<track>` | `<license>` | `<URL>` | Video soundtrack | No | |

## Vendored Rust crates

_Generated with `cargo vendor` + `cargo about` (or equivalent) before freeze._
