#!/usr/bin/env bash
# Detect a Monochange release pull request targeting main.
#
# Detection is independent of the pull request actor and succeeds on either a
# release branch or a newly added `.monochange/releases/*/release.json` record.
# The caller checks out the pull request merge tree, so the record diff is
# against the tree that would land on the base branch. Any git or input error
# fails the job instead of silently classifying the pull request as ordinary.
set -euo pipefail

root="${REPO_ROOT:-$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd -P)}"
base_ref="${BASE_REF:-}"
head_ref="${HEAD_REF:-}"
base_sha="${BASE_SHA:-}"
head_sha="${HEAD_SHA:-}"

if [[ -z "$base_sha" ]]; then
	echo "BASE_SHA is required to detect a release pull request" >&2
	exit 1
fi
if [[ -z "$head_sha" ]]; then
	head_sha="$(git -C "$root" rev-parse HEAD)"
fi
if ! git -C "$root" cat-file -e "${base_sha}^{commit}" 2>/dev/null; then
	echo "base commit ${base_sha} is not available in the checkout" >&2
	exit 1
fi
if ! git -C "$root" cat-file -e "${head_sha}^{commit}" 2>/dev/null; then
	echo "head commit ${head_sha} is not available in the checkout" >&2
	exit 1
fi

release=false
branch=false
record=false

if [[ "$base_ref" == "main" ]]; then
	if [[ "$head_ref" == monochange/release/* ]]; then
		branch=true
	fi

	added=""
	if ! added="$(git -C "$root" diff --name-only --diff-filter=A "$base_sha" "$head_sha" -- .monochange/releases)"; then
		echo "could not inspect added release records between ${base_sha} and ${head_sha}" >&2
		exit 1
	fi
	while IFS= read -r path; do
		[[ -n "$path" ]] || continue
		if [[ "$path" =~ ^\.monochange/releases/[^/]+/release\.json$ ]]; then
			record=true
			break
		fi
	done <<<"$added"

	if [[ "$branch" == "true" || "$record" == "true" ]]; then
		release=true
	fi
fi

if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
	{
		echo "release=${release}"
		echo "branch=${branch}"
		echo "record=${record}"
	} >>"$GITHUB_OUTPUT"
fi

echo "release=${release} branch=${branch} record=${record}"
