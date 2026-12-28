# Multi-stage distroless build — Phase 1.11
# Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
#
# Stage 1: build  — full Rust toolchain; produces a statically-linked binary.
# Stage 2: runtime — Google distroless (no shell, no package manager, minimal CVE surface).
#
# Build:  docker build -t valori-node:latest .
# Run:    docker run -p 3000:3000 -v $(pwd)/data:/data valori-node:latest
# Health: docker inspect --format '{{.State.Health.Status}}' <container>

# ── Stage 1: build ─────────────────────────────────────────────────────────────
FROM rust:slim-bookworm AS builder

WORKDIR /build

# System deps for openssl / linking.
RUN apt-get update && \
    apt-get install -y --no-install-recommends \
        pkg-config libssl-dev ca-certificates musl-tools && \
    rm -rf /var/lib/apt/lists/*

# Cache dependencies before copying source.
# Copy only Cargo manifests first; the build layer is invalidated only when
# dependencies change, not on every source edit.
COPY Cargo.toml Cargo.lock ./
COPY crates/valori-core/Cargo.toml      crates/valori-core/
COPY crates/valori-kernel/Cargo.toml    crates/valori-kernel/
COPY crates/valori-node/Cargo.toml      crates/valori-node/
COPY crates/valori-wire/Cargo.toml      crates/valori-wire/
COPY crates/valori-storage/Cargo.toml   crates/valori-storage/
COPY crates/valori-state/Cargo.toml     crates/valori-state/
COPY crates/valori-metadata/Cargo.toml  crates/valori-metadata/
COPY crates/valori-planner/Cargo.toml   crates/valori-planner/
COPY crates/valori-effect/Cargo.toml    crates/valori-effect/
COPY crates/valori-cli/Cargo.toml       crates/valori-cli/
COPY crates/valori-verify/Cargo.toml    crates/valori-verify/
COPY crates/valori-consensus/Cargo.toml crates/valori-consensus/
# valori-ffi and embedded are non-default workspace members but must be present
# for workspace resolution even though valori-node never depends on them.
COPY crates/valori-ffi/Cargo.toml       crates/valori-ffi/
COPY crates/valori-mcp/Cargo.toml       crates/valori-mcp/
COPY crates/valori-search/Cargo.toml    crates/valori-search/
COPY crates/valori-index/Cargo.toml     crates/valori-index/
COPY crates/valori-rag/Cargo.toml       crates/valori-rag/
COPY crates/valori-ingest/Cargo.toml    crates/valori-ingest/
COPY crates/valori-engine/Cargo.toml    crates/valori-engine/
COPY crates/valori-daemon/Cargo.toml    crates/valori-daemon/
COPY crates/valori-models/Cargo.toml    crates/valori-models/
COPY embedded/Cargo.toml                embedded/

# Stub src files to allow `cargo build` to populate the dep cache.
# valori-ffi / valori-mcp / embedded stubs are inert (not in valori-node's dep graph).
RUN for crate in valori-core valori-kernel valori-node valori-wire valori-storage valori-state valori-metadata valori-planner valori-effect valori-cli valori-verify valori-consensus valori-ffi valori-mcp valori-search valori-index valori-rag valori-ingest valori-engine valori-daemon valori-models; do \
        mkdir -p crates/$crate/src && \
        printf 'pub fn stub() {}\n' > crates/$crate/src/lib.rs && \
        printf 'fn main() {}\n' > crates/$crate/src/main.rs; \
    done && \
    mkdir -p embedded/src && printf 'fn main() {}\n' > embedded/src/main.rs

RUN cargo build --release -p valori-node --locked 2>/dev/null || true

# Now copy the real source and build.
COPY . .

RUN touch crates/*/src/*.rs && \
    cargo build --release -p valori-node --locked

# Create an empty /data directory owned by the nonroot UID (65532) so Docker
# initializes named volumes with the correct ownership on first mount.
# The nonroot user in distroless/cc-debian12 is UID/GID 65532.
RUN mkdir -p /data && chown 65532:65532 /data

# ── Stage 2: runtime (distroless) ─────────────────────────────────────────────
# gcr.io/distroless/cc-debian12 provides the C runtime (libc, libgcc) needed
# by Rust binaries compiled against the system glibc. No shell, no apt, no
# package manager — attack surface is minimal.
FROM gcr.io/distroless/cc-debian12:nonroot

# Copy the compiled binary.
COPY --from=builder /build/target/release/valori-node /usr/local/bin/valori-node

# Copy the pre-owned data directory BEFORE the VOLUME declaration.
# Docker initializes new named volumes from the image directory — including
# ownership. Changes made after VOLUME are discarded from the image layer,
# so the COPY must come first.
COPY --from=builder --chown=65532:65532 /data /data

# Data directory — mount a volume here for persistent storage.
VOLUME ["/data"]

# Environment defaults — override at runtime via -e or compose env:.
ENV VALORI_BIND=0.0.0.0:3000
ENV VALORI_DATA_DIR=/data
ENV VALORI_EVENT_LOG_PATH=/data/events.log
ENV VALORI_SNAPSHOT_PATH=/data/state.snap
# Phase 2 WP2.1: the private metrics listener defaults to loopback-only
# (127.0.0.1) for native/bare-metal installs, which is unreachable from
# outside this container's own network namespace even if published. A
# container deployment that opts in (VALORI_METRICS_ENABLED=1) needs this
# bound to the container's own interface instead, so a monitoring sidecar
# on the same private Docker network can reach it — the feature itself
# stays opt-in (VALORI_METRICS_ENABLED is NOT set here), only its bind
# default changes for this image. Do not publish/map port 9091 to the host
# unless you intend it to be reachable from outside this container's
# network — see docs/OBSERVABILITY.md's "Private metrics listener" section.
ENV VALORI_METRICS_BIND=0.0.0.0:9091

EXPOSE 3000
EXPOSE 3100
EXPOSE 9091

# Distroless has no curl; the binary probes its own TCP port and exits 0/1.
# start_period=20s gives Raft time to elect a leader before retries count.
HEALTHCHECK --interval=15s --timeout=3s --start-period=20s --retries=3 \
    CMD ["/usr/local/bin/valori-node", "--health-check"]

USER nonroot
ENTRYPOINT ["/usr/local/bin/valori-node"]
