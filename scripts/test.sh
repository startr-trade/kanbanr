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
set -u

cd "$(dirname "$0")/../api" || exit 2

ignored=0
if [ "${1:-}" = "--ignored" ]; then
    ignored=1
    shift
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
