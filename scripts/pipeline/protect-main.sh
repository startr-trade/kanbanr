#!/bin/sh
# Main's branch protection (MNT-024 R-5): print the request, and with --apply send it.
#
#   scripts/pipeline/protect-main.sh [--apply] [owner/repo]
#
# Main moves only to a commit whose required check `verified` is green, by a fast-forward push:
# linear history, enforced for administrators too, no force push, no deletion. No pull request is
# required, since the release branch lands by pushing main to the commit its pull request's run
# verified. The check is not strict: the verified commit already contains main.
#
# The repository's owner runs this; no workflow and no agent does. The repository is the argument,
# else GITHUB_REPOSITORY. `gh` is called through GH.
set -eu

apply=0
if [ "${1:-}" = "--apply" ]; then
    apply=1
    shift
fi
repo="${1:-${GITHUB_REPOSITORY:-}}"

body='{
  "required_status_checks": {"strict": false, "checks": [{"context": "verified"}]},
  "enforce_admins": true,
  "required_pull_request_reviews": null,
  "restrictions": null,
  "required_linear_history": true,
  "allow_force_pushes": false,
  "allow_deletions": false
}'

echo "PUT repos/${repo:-<owner/repo>}/branches/main/protection"
echo "$body"
if [ "$apply" -eq 1 ]; then
    [ -n "$repo" ] || { echo "protect-main: name the repository (owner/repo)" >&2; exit 2; }
    printf '%s\n' "$body" | "${GH:-gh}" api -X PUT "repos/$repo/branches/main/protection" --input -
fi
