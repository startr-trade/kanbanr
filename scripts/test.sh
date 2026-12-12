#!/bin/sh
# Run kanbanr's Rust tests: through cargo-nextest when it is installed, else
# cargo test (MNT-010). nextest skips doctests, so they run after it, always.
#
#   scripts/test.sh [--ignored] [cargo args…]
#
# KANBANR_TEST_RUNNER=nextest|cargo forces the runner. CARGO_BUILD_JOBS, when
# set, caps compile parallelism (nextest's -j means test threads, so it gets
# --build-jobs). KANBANR_NEXTEST_PROFILE names the nextest profile (default `default`; the
# hosted-conditions leg uses `hosted`, FTR-124). The exit status is the first non-zero status of the commands.
#
# The release legs test the build that ships (MNT-024): KANBANR_TEST_PROFILE=release builds and
# runs the tests in the release profile (nextest --cargo-profile release, cargo test --release),
# KANBANR_TEST_TARGET=<triple> adds --target, and KANBANR_TEST_BIN, read by the tests themselves,
# names the program they run (an absolute path; the staged release binary).
#
# Three forms build or run one half only (MNT-027):
#
#   scripts/test.sh --archive <file> [nextest args…]   build the test executables into a nextest
#       archive and run nothing (cargo nextest archive); make ci's build stage, in the builder image
#   scripts/test.sh --doc                              run the doctests only (cargo test --doc)
#   KANBANR_TEST_ARCHIVE=<file> scripts/test.sh [--ignored] [nextest args…]
#       run the tests from that archive and build nothing. KANBANR_TEST_BIN must name the staged
#       binary; the archive must have been built for this workspace path (its tests read paths
#       compiled in), by a nextest no newer than this one. KANBANR_BOARD_FENCE defaults to temp,
#       as api/.cargo/config.toml sets it. KANBANR_TEST_PROFILE and KANBANR_TEST_TARGET are not
#       used: the archive was built with them.
set -u

cd "$(dirname "$0")/../api" || exit 2

ignored=0
mode=run
archive_out=""
case "${1:-}" in
    --ignored)
        ignored=1
        shift
        ;;
    --archive)
        if [ $# -lt 2 ]; then
            echo "test.sh: --archive needs a file" >&2
            exit 2
        fi
        mode=archive
        archive_out="$2"
        shift 2
        ;;
    --doc)
        mode=doc
        shift
        ;;
esac
if [ "$mode" = run ] && [ -n "${KANBANR_TEST_ARCHIVE:-}" ]; then
    mode=from-archive
fi

runner="${KANBANR_TEST_RUNNER:-}"
probe() {
    version=$(cargo nextest --version 2>/dev/null) || return 1
    version=$(printf '%s\n' "$version" | sed -n '1s/^cargo-nextest //p')
}
case "$runner" in
    nextest)
        if ! probe; then
            echo "cargo-nextest is not installed: cargo install cargo-nextest --locked" >&2
            exit 2
        fi
        ;;
    cargo) ;;
    "")
        if probe; then
            runner=nextest
        else
            runner=cargo
        fi
        ;;
    *)
        echo "KANBANR_TEST_RUNNER is nextest or cargo" >&2
        exit 2
        ;;
esac

if [ "$runner" = nextest ]; then
    echo "test.sh: cargo-nextest ${version}"
elif [ -n "${KANBANR_TEST_RUNNER:-}" ]; then
    echo "test.sh: cargo test (KANBANR_TEST_RUNNER=cargo)"
else
    echo "test.sh: cargo test (cargo-nextest not installed)"
fi

jobs="${CARGO_BUILD_JOBS:-}"
# Unset means nextest's own `default` profile, and the command line stays as it was.
profile="${KANBANR_NEXTEST_PROFILE:-}"
target="${KANBANR_TEST_TARGET:-}"
nextest_profile=""
cargo_profile=""
case "${KANBANR_TEST_PROFILE:-}" in
    "" | dev | test) ;;
    release)
        nextest_profile="--cargo-profile release"
        cargo_profile="--release"
        ;;
    *)
        echo "KANBANR_TEST_PROFILE is release, or unset for the dev profile" >&2
        exit 2
        ;;
esac
if [ -n "$nextest_profile$target" ]; then
    echo "test.sh: ${KANBANR_TEST_PROFILE:-dev} profile${target:+, target $target}"
fi
status=0

# Keep the first non-zero status; later commands still run.
note() {
    if [ "$1" -ne 0 ] && [ "$status" -eq 0 ]; then
        status=$1
    fi
}

case "$mode" in
    archive)
        if [ "$runner" != nextest ]; then
            echo "test.sh: an archive needs cargo-nextest" >&2
            exit 2
        fi
        cargo nextest archive --locked --workspace ${jobs:+--build-jobs "$jobs"} $nextest_profile ${target:+--target "$target"} --archive-file "$archive_out" "$@"
        exit $?
        ;;
    doc)
        cargo test --locked --workspace --doc ${jobs:+--jobs "$jobs"} $cargo_profile ${target:+--target "$target"}
        exit $?
        ;;
    from-archive)
        file="$KANBANR_TEST_ARCHIVE"
        if [ "$runner" != nextest ]; then
            echo "test.sh: an archive runs only under cargo-nextest" >&2
            exit 2
        fi
        if [ ! -f "$file" ]; then
            echo "test.sh: no test archive at $file; make ci's build stage writes it" >&2
            exit 2
        fi
        if [ -z "${KANBANR_TEST_BIN:-}" ] || [ ! -f "$KANBANR_TEST_BIN" ] || [ ! -x "$KANBANR_TEST_BIN" ]; then
            echo "test.sh: an archive run needs KANBANR_TEST_BIN, the staged binary" >&2
            exit 2
        fi
        dir=$(dirname "$file")
        here=$(pwd -P)
        if [ -f "$dir/workspace-root" ]; then
            built_for=$(cat "$dir/workspace-root")
            # Compare resolved paths: a symlinked or relative spelling of the same folder is the same.
            resolved=$(cd "$built_for" 2>/dev/null && pwd -P) || resolved="$built_for"
            if [ "$resolved" != "$here" ]; then
                echo "test.sh: the archive was built for $built_for; its tests read paths compiled in, so it runs from there only" >&2
                exit 2
            fi
        fi
        if [ -f "$dir/nextest-version" ]; then
            made_by=$(cat "$dir/nextest-version")
            if [ -n "$made_by" ] && [ "$made_by" != "$version" ]; then
                newest=$(printf '%s\n%s\n' "$made_by" "$version" | sort -V | tail -n 1)
                if [ "$newest" = "$made_by" ]; then
                    echo "test.sh: the archive was made by cargo-nextest $made_by, newer than this cargo-nextest ${version:-(unknown)}" >&2
                    exit 2
                fi
            fi
        fi
        KANBANR_BOARD_FENCE="${KANBANR_BOARD_FENCE:-temp}"
        export KANBANR_BOARD_FENCE
        echo "test.sh: archive $file; the doctests ran in the build stage"
        if [ "$ignored" -eq 1 ]; then
            cargo nextest run --archive-file "$file" --workspace-remap "$here" --no-fail-fast ${profile:+--profile "$profile"} --run-ignored only "$@"
        else
            cargo nextest run --archive-file "$file" --workspace-remap "$here" --no-fail-fast ${profile:+--profile "$profile"} "$@"
        fi
        exit $?
        ;;
esac

if [ "$runner" = nextest ]; then
    if [ "$ignored" -eq 1 ]; then
        cargo nextest run --locked --no-fail-fast ${jobs:+--build-jobs "$jobs"} ${profile:+--profile "$profile"} $nextest_profile ${target:+--target "$target"} --run-ignored only "$@"
        note $?
    else
        cargo nextest run --locked --workspace --no-fail-fast ${jobs:+--build-jobs "$jobs"} ${profile:+--profile "$profile"} $nextest_profile ${target:+--target "$target"} "$@"
        note $?
        cargo test --locked --workspace --doc ${jobs:+--jobs "$jobs"} $cargo_profile ${target:+--target "$target"}
        note $?
    fi
else
    if [ "$ignored" -eq 1 ]; then
        cargo test --locked ${jobs:+--jobs "$jobs"} $cargo_profile ${target:+--target "$target"} "$@" -- --ignored
        note $?
    else
        cargo test --locked --workspace --no-fail-fast ${jobs:+--jobs "$jobs"} $cargo_profile ${target:+--target "$target"} "$@"
        note $?
    fi
fi

exit "$status"
