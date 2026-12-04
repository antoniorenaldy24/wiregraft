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
| React, React DOM, scheduler | `19.3.1`, `19.3.1`, `0.28.0` | `MIT` | https://github.com/facebook/react | Operating Room UI (`ui/`), bundled into `ui/dist` | No | |
| Vite, @vitejs/plugin-react | `8.4.1`, `6.3.1` | `MIT` | https://github.com/vitejs/vite | `ui/` build and dev server only | No | |
| TypeScript, typescript-eslint, ESLint (+ react, react-hooks, jsx-a11y plugins) | `6.0.3`, `8.74.0`, `9.39.5` | `Apache-2.0` (TypeScript), `MIT` (others) | https://github.com/microsoft/TypeScript, https://github.com/typescript-eslint/typescript-eslint, https://github.com/eslint/eslint | `ui/` typecheck and lint only | No | |
| json-schema-to-typescript | `16.0.0` | `MIT` | https://github.com/bcherny/json-schema-to-typescript | `ui/` type generation from `schemas/*.json` only | No | |
| Vitest, jsdom, Testing Library, fast-check, Ajv | `5.1.2`, `29.1.1`, `16.3.3`, `4.11.0`, `8.20.0` | `MIT` | https://github.com/vitest-dev/vitest, https://github.com/jsdom/jsdom, https://github.com/testing-library, https://github.com/dubzzz/fast-check, https://github.com/ajv-validator/ajv | `ui/` tests only (Ajv: differential oracle and `replay:publish` validation) | No | |
| axe-core | `4.14.1` | `MPL-2.0` | https://github.com/dequelabs/axe-core | `ui/` accessibility tests only, not shipped | No | |
| Target backend (D-02) | `<digest + commit>` | `<SPDX>` | `<URL>` | Container image, unmodified; `backend-fixed` patch shipped as a diff in `scenarios/` | Patch as diff | |
| Music for the video | `<track>` | `<license>` | `<URL>` | Video soundtrack | No | |

## Vendored Rust crates

_Generated with `cargo vendor` + `cargo about` (or equivalent) before freeze._
