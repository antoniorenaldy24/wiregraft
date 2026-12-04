# wg-controller (D3a), wg-api (D3b) and the local demo's wg-demo-init: one build, three images.
# GO-9 is not claimed. Pin both base images by digest before GO-9 [VERIFY-BUILD].
# The build context is the repository root; deploy/controller/Dockerfile.dockerignore keeps it small.
# RUN --mount=type=cache needs BuildKit (the default builder of current Docker).
FROM rust:1.100-slim-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY schemas ./schemas
COPY policy ./policy
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p wg-controller \
 && mkdir -p /out \
 && cp target/release/wg-controller target/release/wg-api target/release/wg-demo-init /out/

# D3a: user wgctl, Unix sockets only, the ledger key as a secret file. No /run/wg in the image: the socket
# directories are volumes whose owner, group and setgid bit the deployment sets (a directory in the image
# would be copied into an empty named volume and override them).
FROM debian:bookworm-slim AS controller
RUN useradd --system --uid 10020 --user-group --no-create-home --shell /usr/sbin/nologin wgctl \
 && install -d -o wgctl -g wgctl -m 0700 /var/lib/wiregraft
COPY --from=build /out/wg-controller /usr/local/bin/wg-controller
COPY policy /etc/wiregraft/policy
USER wgctl
ENTRYPOINT ["/usr/local/bin/wg-controller"]

# D3b: user wgapi, no keys, HTTP behind the reverse proxy.
FROM debian:bookworm-slim AS api
RUN useradd --system --uid 10030 --user-group --no-create-home --shell /usr/sbin/nologin wgapi
COPY --from=build /out/wg-api /usr/local/bin/wg-api
COPY policy/approvers.toml /etc/wiregraft/policy/approvers.toml
USER wgapi
ENTRYPOINT ["/usr/local/bin/wg-api"]

# Local demo only (deploy/docker-compose.demo.yml): writes the demo configuration with an ephemeral verifier
# key held in memory and stand-in certificates, then exits. Not part of any production image.
FROM debian:bookworm-slim AS demo-init
RUN useradd --system --uid 10010 --user-group --no-create-home --shell /usr/sbin/nologin wgdemo
COPY --from=build /out/wg-demo-init /usr/local/bin/wg-demo-init
USER wgdemo
ENTRYPOINT ["/usr/local/bin/wg-demo-init"]
