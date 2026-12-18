#!/usr/bin/env bash
# Resolves the canonical OCI `org.opencontainers.image.version` label for a
# Cloud image build at an exact commit revision.
#
# In `release` mode, the version label is always the verified `RELEASE_TAG`.
# In `main` (or `build-only`) mode, if `SOURCE_REVISION` itself adds a valid
# committed Monochange release record whose sole canonical `vMAJOR.MINOR.PATCH`
# public tag matches `[workspace.package].version` in `Cargo.toml` at that exact
# revision, the version label resolves to that canonical tag so `main` builds of
# release commits carry the exact OCI labels required for immutable release
# reuse. Non-release commits resolve to `SOURCE_REVISION` so unreleased commits
# never claim a release tag.
set -euo pipefail

git_cmd="${CLOUD_IMAGES_GIT:-git}"
mode="${IMAGE_MODE:-main}"
revision="${SOURCE_REVISION:-}"
release_tag="${RELEASE_TAG:-}"
repo="${GITHUB_REPOSITORY:-leptoskit/leptoskit}"
script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
target_filter="${CLOUD_IMAGES_TAG_FILTER:-$script_dir/release_record_public_tag.jq}"

fail() {
	printf 'cloud images version: %s\n' "$*" >&2
	exit 1
}

[[ "$revision" =~ ^[0-9a-f]{40}$ ]] ||
	fail "SOURCE_REVISION must be a lowercase 40-character commit SHA, got '${revision}'"
[[ "$repo" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] ||
	fail "GITHUB_REPOSITORY '${repo}' is not an owner/repository pair"

emit() {
	local version_label="$1" record_tag="$2"
	if [ -n "${GITHUB_OUTPUT:-}" ]; then
		{
			printf 'version_label=%s\n' "$version_label"
			printf 'release_record_tag=%s\n' "$record_tag"
		} >>"$GITHUB_OUTPUT"
	fi
	jq -cn --arg version_label "$version_label" --arg release_record_tag "$record_tag" \
		'{version_label: $version_label, release_record_tag: $release_record_tag}'
}

if [ "$mode" = "release" ]; then
	[[ "$release_tag" =~ ^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[0-9A-Za-z.-]+)?$ ]] ||
		fail "RELEASE_TAG must be a v-prefixed semver tag in release mode, got '${release_tag}'"
	emit "$release_tag" "$release_tag"
	exit 0
fi

# Inspect only release records newly added by SOURCE_REVISION itself so commits
# after a release do not inherit the previous release's tag.
added_records=()
while IFS= read -r path; do
	case "$path" in
	.monochange/releases/*/release.json)
		added_records+=("$path")
		;;
	esac
done < <("$git_cmd" diff-tree --root --no-commit-id --name-only --diff-filter=A -r "$revision" 2>/dev/null || true)

if [ "${#added_records[@]}" -ne 1 ]; then
	emit "$revision" ""
	exit 0
fi

record_path="${added_records[0]}"
record_json="$("$git_cmd" show "${revision}:${record_path}" 2>/dev/null || true)"
if [ -z "$record_json" ]; then
	emit "$revision" ""
	exit 0
fi

if ! jq -e --arg repo "$repo" '
	.kind == "monochange.releaseRecord"
	and ((.provider.owner // "") + "/" + (.provider.repo // "")) == $repo
' <<<"$record_json" >/dev/null 2>&1; then
	emit "$revision" ""
	exit 0
fi

public_tag="$(jq -er -f "$target_filter" <<<"$record_json" 2>/dev/null || true)"
if ! [[ "$public_tag" =~ ^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]]; then
	emit "$revision" ""
	exit 0
fi

expected_version="${public_tag#v}"
manifest_version="$("$git_cmd" show "${revision}:Cargo.toml" 2>/dev/null | awk '
	/^\[workspace\.package\]/ { inside = 1; next }
	/^\[/ { inside = 0 }
	inside && $1 == "version" { gsub(/"/, "", $3); print $3; exit }
' || true)"

if [ "$manifest_version" != "$expected_version" ]; then
	emit "$revision" ""
	exit 0
fi

emit "$public_tag" "$public_tag"
