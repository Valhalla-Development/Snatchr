# syntax=docker/dockerfile:1
# Keep the builder and runtime on Trixie for compatible glibc versions.
FROM rust:1.97-slim-trixie AS dependencies
WORKDIR /app

# Git is needed for the pinned yt-dlp fork. xz2 links against liblzma.
RUN --mount=type=tmpfs,target=/var/lib/apt/lists \
    apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates git liblzma-dev pkg-config

# Keep compiled dependencies in a regular layer so the registry and CI
# cache exporters can reuse them even on machines with empty cache mounts.
# Remove just the two stubs' artifacts before copying the actual sources.
COPY Cargo.toml Cargo.lock ./
RUN mkdir src \
    && echo 'fn main() {}' > src/main.rs \
    && touch src/lib.rs \
    && cargo build --release --locked --bin snatchr \
    && cargo clean --release --package snatchr

FROM dependencies AS builder
COPY src/ ./src/
RUN --network=none cargo build --release --frozen --bin snatchr

FROM debian:trixie-slim
WORKDIR /app

# Keep Python for user-provided yt-dlp scripts and wget for existing probes.
# Pre-create writable directories for deployments running as UID 10001.
RUN --mount=type=tmpfs,target=/var/lib/apt/lists \
    apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates curl liblzma5 python3 wget zlib1g \
    && install -d -o 10001 -g 10001 /app/libs /app/downloads

COPY --from=builder /app/target/release/snatchr .
ENV HOST=0.0.0.0 DOCKER_ENV=true
EXPOSE 3000
CMD ["./snatchr"]

# Expand PORT at runtime. Probes should never leave the container via a proxy.
HEALTHCHECK --interval=30s --timeout=5s --start-period=5s --retries=3 \
    CMD wget --no-proxy --quiet --tries=1 --spider "http://127.0.0.1:${PORT:-3000}/health" || exit 1
