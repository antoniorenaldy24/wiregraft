# wg-verifier (D2). NOT built or run in this repository yet: GO-9 is not claimed.
# Pin both base images by digest before GO-9 [VERIFY-BUILD]; tags below are for readability only.

FROM rust:1.100-slim-bookworm AS build
WORKDIR /src
# `policy/` is compiled in (include_str!) and `schemas/` is read by graft-ir's build script.
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY schemas ./schemas
COPY policy ./policy
RUN cargo build --release --locked -p wg-verifier

FROM debian:bookworm-slim
# User wgverify: no login shell, no home, no group memberships. CPU pinning is set in compose (cpuset).
RUN useradd --system --uid 10010 --user-group --no-create-home --shell /usr/sbin/nologin wgverify \
 && install -d -o wgverify -g wgverify -m 0700 /run/wg
COPY --from=build /src/target/release/wg-verifier /usr/local/bin/wg-verifier
COPY policy /etc/wiregraft/policy
USER wgverify
# No key in the image and none in the environment: the key is a file on tmpfs (REQ-V-12).
ENTRYPOINT ["/usr/local/bin/wg-verifier"]
CMD ["serve", "--socket", "/run/wg/verifier.sock", "--key", "/run/secrets/wg_verifier_key", "--keyid", "wg-verifier-2026-12"]
