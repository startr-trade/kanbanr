# syntax=docker/dockerfile:1
# The builder image (MNT-027): make ci's build stage compiles the CLI and the release test
# executables in it, once. Same Debian suite as docker/Dockerfile's runtime (trixie): a binary
# built here starts in the image. Bump the tag with rust-toolchain.toml.
FROM rust:1.99.0-slim-trixie
RUN apt-get update && apt-get install -y --no-install-recommends \
        cmake make perl gcc libc6-dev git ca-certificates \
    && rm -rf /var/lib/apt/lists/*
RUN rustup component add rustfmt clippy
ARG NEXTEST_VERSION=0.9.151
RUN cargo install --locked --version "${NEXTEST_VERSION}" cargo-nextest

# The build stage runs this image as the caller (--user in scripts/pipeline/builder.sh); the image
# itself names a non-root user so that it never defaults to root (DEF-141).
USER 10001
# The image runs one command and exits; it has no health to report.
HEALTHCHECK NONE
