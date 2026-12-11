#!/bin/sh
# Run a command under the conditions a hosted CI runner has and a developer's machine lacks
# (FTR-124), so a test that only passes on a large, personally configured Linux machine fails
# here instead of on the hosted runners after main is pushed.
#
#   scripts/hosted-conditions.sh [--no-cpus] <command…>
#
# - four CPUs: `taskset -c 0-3` when the machine has more than four. The standard library's
#   available_parallelism follows the affinity mask, so a test sees a runner's CPU count.
# - a temporary folder behind a symbolic link: TMPDIR=<scratch>/link/tmp with link -> real, so a
#   path a test was given differs from its resolved form (macOS /var and /private/var; a short
#   and a long user folder on Windows).
# - the git configuration of a Windows runner and no identity: HOME=<scratch>/link/home, whose
#   .gitconfig holds only core.autocrlf = true; no system configuration; no identity variables.
#
# --no-cpus applies the other conditions alone. Without taskset (and no --no-cpus) it exits 3
# before running anything. Otherwise it exits with the command's status. The scratch folder is
# removed on exit.
set -u

cpus=1
if [ "${1:-}" = "--no-cpus" ]; then
    cpus=0
    shift
fi
if [ "$#" -eq 0 ]; then
    echo "usage: hosted-conditions.sh [--no-cpus] <command…>" >&2
    exit 2
fi

pin=""
if [ "$cpus" -eq 1 ]; then
    if ! command -v taskset >/dev/null 2>&1; then
        echo "hosted-conditions: taskset is not installed (util-linux); nothing was run" >&2
        exit 3
    fi
    if [ "$(nproc)" -gt 4 ]; then
        pin="taskset -c 0-3"
    fi
fi

# The toolchain stays where it is when HOME moves. Its own cargo comes first on PATH: a wrapper
# earlier on PATH that finds cargo through $HOME, or sets TMPDIR itself, would lose the toolchain
# or undo the conditions below.
CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
PATH="$CARGO_HOME/bin:$PATH"
export CARGO_HOME RUSTUP_HOME PATH

scratch=$(mktemp -d "${TMPDIR:-/tmp}/hosted-conditions.XXXXXX") || exit 2
trap 'rm -rf "$scratch"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

mkdir -p "$scratch/real/tmp" "$scratch/real/home/.config" || exit 2
ln -s real "$scratch/link" || exit 2
printf '[core]\n\tautocrlf = true\n' > "$scratch/real/home/.gitconfig" || exit 2

TMPDIR="$scratch/link/tmp"
HOME="$scratch/link/home"
XDG_CONFIG_HOME="$HOME/.config"
GIT_CONFIG_NOSYSTEM=1
export TMPDIR HOME XDG_CONFIG_HOME GIT_CONFIG_NOSYSTEM
unset GIT_CONFIG_GLOBAL GIT_CONFIG_SYSTEM
unset GIT_AUTHOR_NAME GIT_AUTHOR_EMAIL GIT_COMMITTER_NAME GIT_COMMITTER_EMAIL EMAIL

if [ -n "$pin" ]; then
    cpu_note="4 CPUs (taskset -c 0-3)"
elif [ "$cpus" -eq 1 ]; then
    cpu_note="$(nproc) CPUs (no more than four here)"
else
    cpu_note="CPUs unchanged (--no-cpus)"
fi
echo "hosted-conditions: $cpu_note; core.autocrlf=true and no git identity; TMPDIR=$TMPDIR behind a symbolic link"

# shellcheck disable=SC2086 # $pin is empty or three words
$pin "$@"
status=$?
exit "$status"
