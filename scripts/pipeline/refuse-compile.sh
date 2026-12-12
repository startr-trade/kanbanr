#!/bin/sh
# make ci's refusal after its build stage (MNT-027). Cargo runs this as RUSTC_WORKSPACE_WRAPPER,
# for workspace members only, as `refuse-compile.sh <rustc> <args…>`: every unit was compiled once
# in the build stage, so a step that compiles a workspace package again fails, by step and package.
#
# A probe runs rustc as asked: a call with no --crate-name (a version query), or one that carries
# --print, which is how cargo asks about the target (`rustc - --crate-name ___ --print=file-names …`)
# and compiles nothing. A compile appends `<step>\t<package>` to KANBANR_REFUSED_LOG, when set, so
# make ci counts it even when the step's script swallows the exit status, and exits 101.
for arg in "$@"; do
    case "$arg" in
        --print*) exec "$@" ;;
    esac
done
for arg in "$@"; do
    if [ "$arg" = "--crate-name" ]; then
        step="${KANBANR_GATE_STEP:-make ci (after the build stage)}"
        package="${CARGO_PKG_NAME:-unknown}"
        if [ -n "${KANBANR_REFUSED_LOG:-}" ]; then
            printf '%s\t%s\n' "$step" "$package" >> "$KANBANR_REFUSED_LOG"
        fi
        echo "make ci: $step started a compile of $package after the build stage; the build stage compiles every unit once (MNT-027)" >&2
        exit 101
    fi
done
exec "$@"
