#!/bin/sh
# The binary that ships is the binary the tests ran (MNT-024 R-4).
#
#   scripts/pipeline/stage-binary.sh stage <target>   copy the release build to api/staged/ and
#                                                     record its sha256 beside it
#   scripts/pipeline/stage-binary.sh check <target>   fail when the staged copy is no longer the
#                                                     one recorded
#
# Building the workspace's tests in the release profile relinks target/<target>/release/kanbanr
# with features the CLI alone does not turn on, so its sha256 changes. The release leg therefore
# stages the CLI's own build first, the tests run the staged copy (KANBANR_TEST_BIN), `check`
# proves nothing replaced it, and the staged copy is what is packaged.
#
# CARGO_TARGET_DIR, when set, is where the build is read from (default api/target).
set -eu

usage() { echo "usage: $0 stage|check <target>" >&2; exit 2; }
[ $# -eq 2 ] || usage
cmd="$1"
target="$2"
root="$(cd "$(dirname "$0")/../.." && pwd)"
staged="$root/api/staged"
built="${CARGO_TARGET_DIR:-$root/api/target}/$target/release/kanbanr"

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk '{print $1}'
    else
        shasum -a 256 "$1" | awk '{print $1}'
    fi
}

exe=""
case "$target" in *windows*) exe=".exe" ;; esac

case "$cmd" in
    stage)
        [ -f "$built$exe" ] || { echo "stage-binary: no build at $built$exe" >&2; exit 1; }
        mkdir -p "$staged"
        cp -p "$built$exe" "$staged/kanbanr$exe"
        sha256 "$staged/kanbanr$exe" > "$staged/kanbanr$exe.sha256"
        echo "staged $staged/kanbanr$exe ($(cat "$staged/kanbanr$exe.sha256"))"
        ;;
    check)
        [ -f "$staged/kanbanr$exe" ] && [ -f "$staged/kanbanr$exe.sha256" ] \
            || { echo "stage-binary: nothing staged in $staged" >&2; exit 1; }
        want="$(cat "$staged/kanbanr$exe.sha256")"
        got="$(sha256 "$staged/kanbanr$exe")"
        if [ "$got" != "$want" ]; then
            echo "::error::the staged binary changed: sha256 $got, recorded $want when it was staged; the binary the tests ran is not the one that would ship" >&2
            exit 1
        fi
        echo "the staged binary is the one the tests ran ($got)"
        ;;
    *) usage ;;
esac
