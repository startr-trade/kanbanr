#!/bin/sh
# The image carries the tested binary (MNT-027).
#
#   scripts/pipeline/image-binary.sh context <artifact-dir> <context-dir>
#       take the Linux x86_64 release leg's archive and its recorded sha256 from <artifact-dir>,
#       extract `kanbanr` into <context-dir> (the image's build context) and check it against the
#       record, which is copied beside it as kanbanr.sha256
#   scripts/pipeline/image-binary.sh check <image> <sha256>
#       the image's /usr/local/bin/kanbanr has that sha256; the image is never run for this
set -eu

usage() { echo "usage: $0 context <artifact-dir> <context-dir> | check <image> <sha256>" >&2; exit 2; }

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum | awk '{print $1}'
    else
        shasum -a 256 | awk '{print $1}'
    fi
}

case "${1:-}" in
    context)
        [ $# -eq 3 ] || usage
        artifacts="$2"
        context="$3"
        set -- "$artifacts"/kanbanr-v*-x86_64-unknown-linux-gnu.tar.gz
        if [ $# -ne 1 ] || [ ! -f "$1" ]; then
            echo "image-binary: want one kanbanr-v*-x86_64-unknown-linux-gnu.tar.gz in $artifacts" >&2
            exit 1
        fi
        archive="$1"
        record="${archive%.tar.gz}.bin.sha256"
        [ -f "$record" ] || { echo "image-binary: no $record beside $archive" >&2; exit 1; }
        want="$(awk '{print $1; exit}' "$record")"
        mkdir -p "$context"
        member="$(tar -tzf "$archive" | grep -E '(^|/)kanbanr$' | head -n 1)"
        [ -n "$member" ] || { echo "image-binary: $archive holds no kanbanr" >&2; exit 1; }
        tar -xzOf "$archive" "$member" > "$context/kanbanr"
        chmod 0755 "$context/kanbanr"
        got="$(sha256 < "$context/kanbanr")"
        if [ "$got" != "$want" ]; then
            echo "image-binary: the kanbanr in $archive has sha256 $got, but $record records $want" >&2
            exit 1
        fi
        printf '%s\n' "$want" > "$context/kanbanr.sha256"
        echo "image context $context: kanbanr $want, the Linux release leg's tested binary"
        ;;
    check)
        [ $# -eq 3 ] || usage
        image="$2"
        want="$3"
        cid="$(docker create "$image")"
        trap 'docker rm "$cid" >/dev/null 2>&1 || true' EXIT
        got="$(docker cp "$cid:/usr/local/bin/kanbanr" - | tar -xOf - | sha256)"
        if [ "$got" = "$want" ]; then
            echo "the image's kanbanr is the tested binary ($got)"
            exit 0
        fi
        echo "::error::the image $image carries kanbanr $got, not the tested binary $want"
        exit 1
        ;;
    *) usage ;;
esac
