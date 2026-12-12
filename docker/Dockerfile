# syntax=docker/dockerfile:1
# One image, one binary: `kanbanr serve` over the mounted data folder, the monitor inside it.
# The binary is built and tested before the image (MNT-027): this file runs no compiler. The build
# context is a folder holding that binary as `kanbanr`:
#     scripts/pipeline/build-image.sh kanbanr        # builds and stages it, then this
#     docker build -f docker/Dockerfile -t kanbanr api/staged
# Debian trixie, the suite docker/builder.Dockerfile builds on, so the binary's glibc is here.
FROM debian:trixie-slim
# Only CA certs (so any git HTTPS sync verifies TLS). libgit2 is linked statically — no git needed.
# `upgrade` applies the security fixes Debian has published since the base image was last built
# (FEAT-161): the release's scan refuses a fixable finding, and the base image can lag the archive
# by days.
# Changes on every local release-gate build, so this layer is never taken from the cache and
# the image carries today's fixes (MNT-006). Empty in a build that has no cache to hide behind.
ARG KANBANR_APT_REFRESH=""
RUN echo "package refresh: ${KANBANR_APT_REFRESH:-none}" \
    && apt-get update && apt-get upgrade -y --no-install-recommends \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
# Just the binary: the monitor, the skill and the OpenAPI description are inside it.
COPY kanbanr /usr/local/bin/kanbanr

ENV KANBANR_DATA_DIR=/data \
    KANBANR_BIND=0.0.0.0:8080
EXPOSE 8080
VOLUME ["/data"]
# Not root (FEAT-132). The daemon only reads the board, and a board's files are world-readable as git
# writes them, so an unprivileged user needs nothing more; a container escape then lands without root.
RUN useradd --system --uid 10001 --no-create-home --shell /usr/sbin/nologin kanbanr
USER 10001

# Healthy means the daemon answers /healthz. No curl in a slim image, so bash's /dev/tcp asks.
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD ["bash", "-c", "exec 3<>/dev/tcp/127.0.0.1/8080 && printf 'GET /healthz HTTP/1.0\\r\\nHost: localhost\\r\\n\\r\\n' >&3 && head -1 <&3 | grep -q ' 200 '"]

# The view daemon is read-only and unauthenticated; expose it beyond localhost only behind a
# reverse proxy you control.
CMD ["kanbanr", "serve"]
