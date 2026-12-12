#!/bin/sh
# make ci's build stage, and developer image builds, in the pinned builder image (MNT-027).
#
#   scripts/pipeline/builder.sh gate   one compiling invocation: the release test archive, which
#                                      builds the CLI binary with it; then the staged copy, the
#                                      doctests, the OpenAPI check and the build-stamp test
#   scripts/pipeline/builder.sh cli    the release CLI only, staged in api/staged (make docker-build)
#
# The image is docker/builder.Dockerfile, tagged by the file's hash and built once. The repository
# and the builder folder are mounted at their own absolute paths, so paths compiled into the test
# executables are valid on the host and the archive's remap is the identity.
#
# KANBANR_BUILDER_DIR             the builder folder (default ${XDG_CACHE_HOME:-~/.cache}/kanbanr-ci/builder):
#                                 target/, cargo-home/, home/ and out/
# KANBANR_BUILDER_TARGET_MAX_GB   target/ is removed whole above this size (default 40)
# KANBANR_BUILDER_CARGO_MAX_GB    cargo-home/registry is removed above this size (default 10)
# CARGO_BUILD_JOBS                the container's CPUs and cargo's jobs (default nproc - 2, at least 1)
# KANBANR_CI_MEMORY_MAX           the container's memory cap (default 7G)
# KANBANR_GIT_SHA, KANBANR_BUILD_DATE   the build stamp (default HEAD and its commit date)
#
# Under make ci's refusal (KANBANR_REFUSED_LOG set, after the build stage) it builds nothing: it
# logs the step and exits 101.
set -eu

if [ -n "${KANBANR_REFUSED_LOG:-}" ]; then
    step="${KANBANR_GATE_STEP:-make ci (after the build stage)}"
    printf '%s\t%s\n' "$step" "builder.sh (container build)" >> "$KANBANR_REFUSED_LOG"
    echo "builder.sh: $step started a build after make ci's build stage (MNT-027)" >&2
    exit 101
fi

mode="${1:-}"
case "$mode" in
    gate | cli) ;;
    *) echo "usage: $0 gate|cli" >&2; exit 2 ;;
esac

if ! command -v docker >/dev/null 2>&1 || ! docker info >/dev/null 2>&1; then
    echo "builder.sh: docker is not available; the build stage runs in the pinned builder image (docker/builder.Dockerfile)" >&2
    exit 4
fi

repo="$(cd "$(dirname "$0")/../.." && pwd -P)"
dir="${KANBANR_BUILDER_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/kanbanr-ci/builder}"
mkdir -p "$dir"
dir="$(cd "$dir" && pwd -P)"
tag="kanbanr-builder:$(sha256sum "$repo/docker/builder.Dockerfile" | cut -c1-12)"
if ! docker image inspect "$tag" >/dev/null 2>&1; then
    if ! docker build -q -f "$repo/docker/builder.Dockerfile" -t "$tag" "$repo/docker"; then
        from="$(sed -n 's/^FROM \(rust:[^ ]*\).*/\1/p' "$repo/docker/builder.Dockerfile" | head -n 1)"
        echo "builder.sh: the pinned builder image could not be built (${from:-rust:?} from docker/builder.Dockerfile)" >&2
        exit 5
    fi
fi

# Bound and prune: a changed builder image or an oversized folder starts cold.
gib() { du -s --block-size=1G "$1" 2>/dev/null | cut -f1; }
target_max="${KANBANR_BUILDER_TARGET_MAX_GB:-40}"
cargo_max="${KANBANR_BUILDER_CARGO_MAX_GB:-10}"
if [ -d "$dir/target" ]; then
    size="$(gib "$dir/target")"
    if [ "$(cat "$dir/target/.builder-image" 2>/dev/null || true)" != "$tag" ] || [ "${size:-0}" -gt "$target_max" ]; then
        rm -rf "$dir/target"
        echo "builder.sh: pruned $dir/target (${size:-0} GiB, bound $target_max)"
    fi
fi
if [ -d "$dir/cargo-home" ]; then
    size="$(gib "$dir/cargo-home")"
    if [ "${size:-0}" -gt "$cargo_max" ]; then
        rm -rf "$dir/cargo-home/registry"
        echo "builder.sh: pruned $dir/cargo-home/registry (${size:-0} GiB, bound $cargo_max)"
    fi
fi
mkdir -p "$dir/target" "$dir/cargo-home" "$dir/home" "$dir/out"
printf '%s\n' "$tag" > "$dir/target/.builder-image"
find "$dir/out" -mindepth 1 -delete

# The build stamp: build.rs reruns on these, so every invocation must see the same values.
if [ -z "${KANBANR_GIT_SHA:-}" ]; then
    KANBANR_GIT_SHA="$(git -C "$repo" rev-parse HEAD)"
fi
if [ -z "${KANBANR_BUILD_DATE:-}" ]; then
    KANBANR_BUILD_DATE="$(git -C "$repo" log -1 --format=%cd --date=short)"
fi
export KANBANR_GIT_SHA KANBANR_BUILD_DATE
git_mount=""
common="$(git -C "$repo" rev-parse --git-common-dir 2>/dev/null || true)"
if [ -n "$common" ]; then
    common="$(cd "$repo" && cd "$common" && pwd -P)"
    case "$common" in
        "$repo" | "$repo"/*) ;;
        *) git_mount="-v $common:$common:ro" ;;
    esac
fi

jobs="${CARGO_BUILD_JOBS:-$(( $(nproc) - 2 ))}"
[ "$jobs" -ge 1 ] 2>/dev/null || jobs=1
mem="${KANBANR_CI_MEMORY_MAX:-7G}"

set +e
# shellcheck disable=SC2086 # git_mount is empty or one -v option
docker run --rm --init --user "$(id -u):$(id -g)" --cpus "$jobs" --memory "$mem" \
    -v "$repo:$repo" -v "$dir:$dir" $git_mount -w "$repo" \
    -e HOME="$dir/home" -e CARGO_HOME="$dir/cargo-home" -e CARGO_TARGET_DIR="$dir/target" \
    -e CARGO_BUILD_JOBS="$jobs" -e CARGO_INCREMENTAL=0 -e CARGO_TERM_COLOR=never \
    -e KANBANR_BUILD_OUT="$dir/out" -e KANBANR_GIT_SHA -e KANBANR_BUILD_DATE \
    "$tag" sh scripts/pipeline/build-once.sh "$mode"
rc=$?
set -e
if [ "$rc" -eq 137 ]; then
    echo "builder.sh: the build reached the memory cap ($mem; set KANBANR_CI_MEMORY_MAX)" >&2
    exit 137
fi
[ "$rc" -eq 0 ] || exit "$rc"
printf '%s\n' "$repo/api" > "$dir/out/workspace-root"
echo "$dir/out"
