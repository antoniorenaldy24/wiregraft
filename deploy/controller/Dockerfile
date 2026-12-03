# wg-controller (D3a) and wg-api (D3b), one build, two images. NOT built or run in this repository yet:
# GO-9 is not claimed. Pin both base images by digest before GO-9 [VERIFY-BUILD].

FROM rust:1.100-slim-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY schemas ./schemas
COPY policy ./policy
RUN cargo build --release --locked -p wg-controller

# D3a: user wgctl, Unix sockets only, the ledger key as a secret file.
FROM debian:bookworm-slim AS controller
RUN useradd --system --uid 10020 --user-group --no-create-home --shell /usr/sbin/nologin wgctl \
 && install -d -o wgctl -g wgctl -m 0700 /run/wg /var/lib/wiregraft
COPY --from=build /src/target/release/wg-controller /usr/local/bin/wg-controller
COPY policy /etc/wiregraft/policy
USER wgctl
ENTRYPOINT ["/usr/local/bin/wg-controller"]

# D3b: user wgapi, no keys, HTTP behind the reverse proxy.
FROM debian:bookworm-slim AS api
RUN useradd --system --uid 10030 --user-group --no-create-home --shell /usr/sbin/nologin wgapi
COPY --from=build /src/target/release/wg-api /usr/local/bin/wg-api
COPY policy/approvers.toml /etc/wiregraft/policy/approvers.toml
USER wgapi
ENTRYPOINT ["/usr/local/bin/wg-api"]
