#!/bin/sh
# Build the kanbanr image from a binary built and tested before it (MNT-027), for people and the
# e2e scripts outside make ci (make docker-build, make itest, deploy/tests/lib.sh):
#
#   scripts/pipeline/build-image.sh <tag>
#
# builder.sh cli compiles the release CLI in the pinned builder image and stages it in api/staged;
# docker/Dockerfile copies it in, running no compiler; the image's binary is then checked against
# the staged sha256. Under make ci's refusal builder.sh refuses: the gate's image stage tags the image.
set -eu

[ $# -eq 1 ] || { echo "usage: $0 <tag>" >&2; exit 2; }
tag="$1"
cd "$(dirname "$0")/../.."
scripts/pipeline/builder.sh cli
docker build --pull -q -f docker/Dockerfile --build-arg KANBANR_APT_REFRESH="$(date -u +%Y%m%dT%H%M%S%N)" -t "$tag" api/staged
scripts/pipeline/image-binary.sh check "$tag" "$(cat api/staged/kanbanr.sha256)"
