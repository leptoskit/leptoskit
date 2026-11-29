#!/usr/bin/env bash
# Proves a cloud release may reach production without reading a production
# credential first.
#
# Run once before any secret is available and again immediately before the
# deployment step. The second run is what stops a run that waited behind an
# older deployment from rolling production back after a newer release shipped.
#
# Every fact is checked against an authority the dispatcher does not control:
#   - the tag, its commit, and the committed release record on main;
#   - the workspace version at that commit;
#   - the public GitHub release, including that it is the newest stable one;
#   - the four multi-arch manifests the version tag names on GHCR.
#
# `--public-only` narrows the checks to the public release. `--source-only` and
# `--images-only` exist for the fixtures, which cannot reach every authority.
set -euo pipefail

git_cmd="${CLOUD_RELEASE_GIT:-git}"
gh_cmd="${CLOUD_RELEASE_GH:-gh}"
docker_cmd="${CLOUD_RELEASE_DOCKER:-docker}"
repo="${GITHUB_REPOSITORY:-}"
mode="all"
work=""

cleanup() {
	[ -z "$work" ] || rm -rf "$work"
}
trap cleanup EXIT INT TERM

fail() {
	printf 'cloud release preflight: %s\n' "$*" >&2
	exit 1
}

usage() {
	printf 'usage: %s [--public-only | --source-only | --images-only]\n' "$0" >&2
	exit 64
}

for argument in "$@"; do
	case "$argument" in
	--public-only) mode="public" ;;
	--source-only) mode="source" ;;
	--images-only) mode="images" ;;
	*) usage ;;
	esac
done

[ -n "$repo" ] || fail "GITHUB_REPOSITORY is required"
[[ "$repo" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] ||
	fail "GITHUB_REPOSITORY '$repo' is not an owner/repository pair"
[ -n "${RELEASE_TAG:-}" ] || fail "RELEASE_TAG is required"
[[ "$RELEASE_TAG" =~ ^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] ||
	fail "RELEASE_TAG '$RELEASE_TAG' is not a canonical vMAJOR.MINOR.PATCH release tag"
version="${RELEASE_TAG#v}"

require_digest() {
	local name="$1" value="${!1:-}"
	[[ "$value" =~ ^sha256:[a-f0-9]{64}$ ]] ||
		fail "$name must be a sha256 digest, got '$value'"
}

require_release_inputs() {
	[ -n "${RELEASE_SHA:-}" ] || fail "RELEASE_SHA is required"
	[[ "$RELEASE_SHA" =~ ^[0-9a-f]{40}$ ]] ||
		fail "RELEASE_SHA must be a full lowercase commit id, got '$RELEASE_SHA'"
}

sha256_of() {
	if command -v sha256sum >/dev/null 2>&1; then
		sha256sum "$1" | awk '{print $1}'
	else
		shasum -a 256 "$1" | awk '{print $1}'
	fi
}

# The tag must name the dispatched revision, and that revision must be part of
# the protected branch the deployment scripts are read from. A release record
# written by the release workflow before the tag names the exact tag, version,
# and repository, so a hand-made tag cannot pass.
check_source() {
	require_release_inputs
	local tag_commit main_ref head record record_json public_tag found manifest_version
	local target_filter
	target_filter="$(dirname -- "${BASH_SOURCE[0]}")/release_record_public_tag.jq"
	tag_commit="$("$git_cmd" rev-parse --verify --quiet "refs/tags/${RELEASE_TAG}^{commit}")" ||
		fail "tag ${RELEASE_TAG} is not present in the checkout; fetch tags before verifying"
	[ "$tag_commit" = "$RELEASE_SHA" ] ||
		fail "tag ${RELEASE_TAG} names ${tag_commit}, not the dispatched ${RELEASE_SHA}"

	head="$("$git_cmd" rev-parse HEAD)" || fail "cannot read HEAD in the checkout"
	main_ref="${CLOUD_RELEASE_MAIN_REF:-origin/main}"
	"$git_cmd" rev-parse --verify --quiet "${main_ref}^{commit}" >/dev/null ||
		fail "the protected branch ${main_ref} is not present in the checkout"
	"$git_cmd" merge-base --is-ancestor "$RELEASE_SHA" "$main_ref" ||
		fail "tag commit ${RELEASE_SHA} is not on ${main_ref}, so it is not a release main carries"
	"$git_cmd" merge-base --is-ancestor "$RELEASE_SHA" "$head" ||
		fail "tag commit ${RELEASE_SHA} is not in the dispatched revision's history"

	found=false
	while IFS= read -r record; do
		[ -n "$record" ] || continue
		record_json="$("$git_cmd" show "${RELEASE_SHA}:${record}")" || continue
		if jq -e --arg repo "$repo" '
				.kind == "monochange.releaseRecord"
				and (.provider.owner + "/" + .provider.repo) == $repo
			' <<<"$record_json" >/dev/null &&
			public_tag="$(jq -er -f "$target_filter" <<<"$record_json" 2>/dev/null)" &&
			[ "$public_tag" = "$RELEASE_TAG" ]; then
			found=true
			break
		fi
	done < <("$git_cmd" ls-tree -r --name-only "$RELEASE_SHA" -- .monochange/releases |
		grep -E '/release\.json$' || true)
	[ "$found" = true ] ||
		fail "no release record at ${RELEASE_SHA} names ${RELEASE_TAG} ${version} for ${repo}"

	manifest_version="$("$git_cmd" show "${RELEASE_SHA}:Cargo.toml" | awk '
		/^\[workspace\.package\]/ { inside = 1; next }
		/^\[/ { inside = 0 }
		inside && $1 == "version" { gsub(/"/, "", $3); print $3; exit }
	')" || fail "cannot read Cargo.toml at ${RELEASE_SHA}"
	[ "$manifest_version" = "$version" ] ||
		fail "Cargo.toml at ${RELEASE_SHA} declares ${manifest_version:-no version}, tag says ${version}"
}

# The public release must be final, and the newest stable semver release. A
# retry for an older tag is refused here before any credential exists.
#
# The highest version is computed from the public release list rather than read
# from GitHub's "latest" marker. `finalize-release` can rerun for an older tag,
# and a marker that moved, or did not move, must not decide whether production
# rolls back. The deployment script repeats the same decision from the cluster's
# recorded release before it changes anything.
check_public() {
	local release_json latest_tag
	release_json="$("$gh_cmd" api "repos/${repo}/releases/tags/${RELEASE_TAG}")" ||
		fail "the public release ${RELEASE_TAG} does not exist"
	jq -e --arg tag "$RELEASE_TAG" '
		.tag_name == $tag and .draft == false and .prerelease == false
	' <<<"$release_json" >/dev/null ||
		fail "the release ${RELEASE_TAG} is a draft, a prerelease, or a different tag"

	latest_tag="$("$gh_cmd" api --paginate "repos/${repo}/releases?per_page=100" | jq -sr '
		add
		| map(select(.draft == false and .prerelease == false) | .tag_name)
		| map(select(test("^v(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)$")))
		| map({tag: ., parts: (.[1:] | split(".") | map(tonumber))})
		| sort_by(.parts)
		| last.tag // empty
	')" || fail "cannot read the public release list"
	[ -n "$latest_tag" ] || fail "the repository has no stable public release"
	[ "$latest_tag" = "$RELEASE_TAG" ] ||
		fail "refusing a stale rollout: ${latest_tag} is the newest stable public release, not ${RELEASE_TAG}"
}

# The version tag on GHCR must hash to exactly the digests this run was
# dispatched with, and every image must still be a two-platform manifest list.
#
# The digest is the SHA-256 of the raw index bytes the registry serves, so those
# bytes go straight to a file and are hashed there. `--format` output and shell
# command substitution both normalize the object and would not be the digest.
check_images() {
	require_release_inputs
	require_digest CONTROL_DIGEST
	require_digest WORKER_DIGEST
	require_digest BUILDER_DIGEST
	require_digest NOTIFICATIONS_DIGEST
	local name digest ref raw actual
	local repo_lower="${repo,,}"
	work="$(mktemp -d "${TMPDIR:-/tmp}/cloud-release-preflight.XXXXXX")" ||
		fail "cannot create a work directory"

	for name in control worker builder notifications; do
		case "$name" in
		control) digest="$CONTROL_DIGEST" ;;
		worker) digest="$WORKER_DIGEST" ;;
		builder) digest="$BUILDER_DIGEST" ;;
		notifications) digest="$NOTIFICATIONS_DIGEST" ;;
		esac

		ref="ghcr.io/${repo_lower}/leptoskit-cloud-${name}:${RELEASE_TAG}"
		raw="$work/${name}.json"
		"$docker_cmd" buildx imagetools inspect "$ref" --raw >"$raw" ||
			fail "cannot read the raw manifest for ${ref}"
		actual="$(sha256_of "$raw")" || fail "cannot hash the raw manifest for ${ref}"
		[[ "$actual" =~ ^[a-f0-9]{64}$ ]] ||
			fail "${ref} produced an unreadable SHA-256: ${actual:-empty}"
		[ "sha256:${actual}" = "$digest" ] ||
			fail "${ref} hashes to sha256:${actual}, not the dispatched ${digest}"
		jq -e '
			(.manifests | type == "array" and length > 0)
			and any(.manifests[]; .platform.os == "linux" and .platform.architecture == "amd64")
			and any(.manifests[]; .platform.os == "linux" and .platform.architecture == "arm64")
		' "$raw" >/dev/null ||
			fail "${ref} is not a linux/amd64 and linux/arm64 manifest list"
	done
}

case "$mode" in
source) check_source ;;
public) check_public ;;
images) check_images ;;
all)
	check_source
	check_public
	check_images
	;;
esac

printf 'cloud release preflight: %s is eligible (%s checks)\n' "$RELEASE_TAG" "$mode"
