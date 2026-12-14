# syntax=docker/dockerfile:1
#
# The Runewatt server with its web UI (docs/docker.md).
#
#   docker build -t runewatt .
#   docker run -d --name runewatt --network host -v runewatt-config:/config runewatt
#
# Multi-arch without emulation: the web UI is built once, and the server is cross-compiled for
# each target on the build machine (tonistiigi/xx), so
#   docker buildx build --platform linux/amd64,linux/arm64 .
# runs at native speed on an x86 machine.
#
# `--target dist` exports the server and the web UI as files instead (what a release attaches):
#   docker buildx build --target dist --platform linux/amd64,linux/arm64 -o out .

ARG RUST_VERSION=1.100
ARG NODE_VERSION=24
ARG DEBIAN=trixie
# The server is built on an older Debian so the binary also runs on systems with glibc 2.36
# (Debian 12, Raspberry Pi OS bookworm, Ubuntu 23.04 and later).
ARG BUILD_DEBIAN=bookworm

# ---- Web UI (the same bundle for every architecture) ---------------------------------------
FROM --platform=$BUILDPLATFORM node:${NODE_VERSION}-${DEBIAN}-slim AS web
WORKDIR /src/web
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY web/ ./
# About reads the application release from the workspace manifest.
COPY Cargo.toml /src/Cargo.toml
# The plugin common dictionary, which the web app reads its state words from (docs/localization.md).
COPY crates/runewatt-pkg/locales/common /src/crates/runewatt-pkg/locales/common
COPY plugins/ /src/plugins/
COPY sdk/ui/ /src/sdk/ui/
# Only the bundle. Type checking and tests need fixtures from the rest of the repository and
# belong in CI, not in the image build.
RUN npx vite build

# ---- Rust toolchain that cross-compiles for the target platform ----------------------------
FROM --platform=$BUILDPLATFORM tonistiigi/xx:1.10.0 AS xx

FROM --platform=$BUILDPLATFORM rust:${RUST_VERSION}-${BUILD_DEBIAN} AS chef
COPY --from=xx / /
RUN apt-get update \
 && apt-get install -y --no-install-recommends clang lld \
 && rm -rf /var/lib/apt/lists/*
RUN cargo install cargo-chef --locked --version 0.1.78
WORKDIR /src

# The dependency list, so dependencies stay cached until Cargo.toml or Cargo.lock change.
FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS build
ARG TARGETPLATFORM
RUN xx-apt-get install -y --no-install-recommends xx-c-essentials xx-cxx-essentials
COPY --from=planner /src/recipe.json recipe.json
RUN xx-cargo chef cook --release --locked --recipe-path recipe.json -p runewatt-server
COPY . .
# target/ goes in the same step, so this layer holds only the binary. Left in, it's ~750 MB for
# each architecture and each commit in CI's build cache, which can never be reused and pushes
# out the dependency layers above that can.
# runewatt-lan-agent rides along for the LAN agent sidecar (docs/lan-deployment.md, option C).
RUN xx-cargo build --release --locked -p runewatt-server --bin runewatt-server -p runewatt-lan --bin runewatt-lan-agent \
 && out="target/$(xx-cargo --print-target-triple)/release" \
 && xx-verify "$out/runewatt-server" \
 && xx-verify "$out/runewatt-lan-agent" \
 && cp "$out/runewatt-server" "$out/runewatt-lan-agent" / \
 && rm -rf target

# ---- Files for a release archive ------------------------------------------------------------
# WASI components are architecture independent. Build once on the builder's native platform.
FROM --platform=$BUILDPLATFORM rust:${RUST_VERSION}-${BUILD_DEBIAN} AS plugins
RUN apt-get update && apt-get install -y --no-install-recommends python3 clang \
 && rm -rf /var/lib/apt/lists/* \
 && rustup target add wasm32-wasip2
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p runewatt-pkg --bin rwp \
 && python3 plugins/release.py --rwp target/release/rwp --out /out/plugins

# ---- Offline Pocket TTS (pinned Azazel Labs fork, model and licensed voices) ----------------
# The fork reads the tokenizer in Rust and builds without downloads: nothing in it is C or C++.
# xx-c-essentials is only the target's C library and start files, which linking any binary needs.
FROM chef AS tts-build
ARG TARGETPLATFORM
RUN xx-apt-get install -y --no-install-recommends xx-c-essentials
RUN git clone https://github.com/Azazel-Labs/pocket-tts.git /pocket \
 && cd /pocket && git checkout c7389c5f5c99fe740484b5f29934a8d05202641f
WORKDIR /pocket/rust
# Use runtime-dispatched f32 kernels; don't require AVX2 on older home servers.
ENV RUSTFLAGS=""
RUN xx-cargo build --release --locked --no-default-features \
 && cp "target/$(xx-cargo --print-target-triple)/release/pocket-tts" /pocket-tts \
 && xx-verify /pocket-tts

FROM --platform=$BUILDPLATFORM python:3.13-slim-bookworm AS tts-assets
ARG TTS_NONCOMMERCIAL=0
COPY packaging/tts /inputs
RUN if [ "$TTS_NONCOMMERCIAL" = 1 ]; then extra=--noncommercial; else extra=; fi; \
    python /inputs/prepare.py --out /tts $extra

FROM scratch AS dist
COPY --from=build /runewatt-server /runewatt-server
COPY --from=web /src/web/dist /web
COPY --from=plugins /out/plugins /plugins
COPY --from=tts-assets /tts /tts
COPY --from=tts-build /pocket-tts /tts/pocket-tts

# ---- Runtime --------------------------------------------------------------------------------
FROM debian:${DEBIAN}-slim
# ca-certificates: plugin catalogs and HTTPS integrations check certificates against the
# system's roots.
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd --system --gid 1000 runewatt \
 && useradd --system --uid 1000 --gid runewatt --groups dialout --home-dir /config --no-create-home --shell /usr/sbin/nologin runewatt \
 && mkdir /config /run/runewatt-agent \
 && chown runewatt:runewatt /config /run/runewatt-agent
COPY --from=build /runewatt-server /usr/local/bin/runewatt-server
COPY --from=build /runewatt-lan-agent /usr/local/bin/runewatt-lan-agent
COPY --from=web /src/web/dist /usr/share/runewatt/web
COPY --from=plugins /out/plugins /usr/share/runewatt/plugins
COPY --from=tts-assets /tts /usr/share/runewatt/tts
COPY --from=tts-build /pocket-tts /usr/share/runewatt/tts/pocket-tts

# Everything else is a setting in the web UI (Settings), saved in /config.
# PUID/PGID: who the server runs as. It starts as root only to give /config to that user (a
# host folder Docker made is root's), then switches to it before doing anything else
# (crates/runewatt-server/src/run_as.rs).
ENV RUNEWATT_CONFIG_DIR=/config \
    RUNEWATT_BIND=0.0.0.0:9288 \
    RUNEWATT_WEB_DIR=/usr/share/runewatt/web \
    RUNEWATT_TTS_DIR=/usr/share/runewatt/tts \
    RUNEWATT_BUNDLED_PLUGINS=/usr/share/runewatt/plugins \
    RUNEWATT_PICTURE_FOLDERS=/pictures \
    PUID=1000 \
    PGID=1000
VOLUME /config
# 9288: the web app and API. 1883: the built-in MQTT broker, for devices (docs/mqtt-broker.md).
EXPOSE 9288 1883
# No demo devices or demo setting in a real home. Arguments after
# the image name are added: `docker run … runewatt token list`.
ENTRYPOINT ["runewatt-server", "--no-demo"]
