#!/bin/sh
# Inside the builder image (scripts/pipeline/builder.sh): compile each unit once (MNT-027).
#
#   build-once.sh cli    the release CLI, staged in api/staged (developer image builds)
#   build-once.sh gate   make ci's build stage: the release test archive is the one compiling
#                        invocation, and it builds target/<T>/release/kanbanr for the tests; that
#                        binary is staged (a copy and its sha256), then the doctests, the OpenAPI
#                        check and the build-stamp test run as checks, and the staged copy is
#                        proved unchanged
#
# Runs from the repository root. KANBANR_BUILD_OUT is the output folder: tests.tar.zst,
# nextest-version, checks.tsv (label, exit status, log per check) and one log per check.
# Output goes to stdout only; the gate keeps it as build.log.
set -eu

T=x86_64-unknown-linux-gnu
out="$KANBANR_BUILD_OUT"
mode="${1:-}"

case "$mode" in
    cli)
        (cd api && cargo build --locked --release -p kanbanr-cli --target "$T")
        scripts/pipeline/stage-binary.sh stage "$T"
        exit 0
        ;;
    gate) ;;
    *) echo "usage: $0 gate|cli" >&2; exit 2 ;;
esac

cargo nextest --version | sed -n '1s/^cargo-nextest //p' > "$out/nextest-version"

# The run's only compiling invocation.
KANBANR_TEST_PROFILE=release KANBANR_TEST_TARGET="$T" scripts/test.sh --archive "$out/tests.tar.zst"
if [ ! -f "$CARGO_TARGET_DIR/$T/release/kanbanr" ]; then
    echo "build-once: the test build left no kanbanr binary"
    exit 1
fi

# A copy and a digest, not a build.
scripts/pipeline/stage-binary.sh stage "$T"

n=0
: > "$out/checks.tsv"
check() {
    label="$1"
    shift
    n=$((n + 1))
    log="$out/$n.log"
    echo "build-once: $label"
    set +e
    "$@" > "$log" 2>&1
    rc=$?
    set -e
    cat "$log"
    printf '%s\t%s\t%s\n' "$label" "$rc" "$log" >> "$out/checks.tsv"
}

check "ci.yml release-legs: the doctests, release profile (build stage)" \
    env KANBANR_TEST_PROFILE=release KANBANR_TEST_TARGET="$T" scripts/test.sh --doc
check "ci.yml checks: The published OpenAPI matches the code" \
    sh -c 'cd api && "$CARGO_TARGET_DIR/'"$T"'/release/examples/openapi" --check'
check "ci.yml checks: Build stamp follows HEAD in a worktree" \
    env KANBANR_TEST_ARCHIVE="$out/tests.tar.zst" KANBANR_TEST_BIN="$PWD/api/staged/kanbanr" scripts/test.sh --ignored -E 'binary(build_stamp)'

# Nothing replaced the staged copy.
scripts/pipeline/stage-binary.sh check "$T"
exit 0
