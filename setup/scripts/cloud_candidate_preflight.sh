#!/usr/bin/env bash
# Proves an immutable Cloud candidate on protected `main` may reach production
# without cutting a full 188-crate/CLI release and before any production
# credential is available.
#
# Modes:
#   --all (default):
#     1. Validates CANDIDATE_SHA is on protected origin/main and in HEAD history.
#     2. Enforces forward-only release ordering against the newest public stable
#        release unless explicit audited ROLLBACK=1 is requested with
#        EXPECTED_LIVE_REVISION and ROLLBACK_REASON.
#     3. Verifies a completed trusted same-repo `ci.yml` run succeeded on `main`
#        for exact CANDIDATE_SHA.
#     4. Resolves and verifies all four immutable multi-arch GHCR digests
#        strictly from trusted GitHub Actions artifact provenance (never mutable
#        tags) via `setup/scripts/cloud_images_find_reusable.sh` (REQUIRE_REUSE=1).
#     5. If optional operator digest pins are provided, requires all four pins
#        and verifies an exact byte-for-byte match against trusted provenance.
#
#   --release-order-only:
#     Re-checks source ancestry and release ordering immediately before the
#     deployment step reads `OP_SERVICE_ACCOUNT_TOKEN`, closing any window
#     while a run waited behind an older rollout or environment approval.
set -euo pipefail

git_cmd="${CLOUD_CANDIDATE_GIT:-git}"
gh_cmd="${CLOUD_CANDIDATE_GH:-gh}"
docker_cmd="${CLOUD_CANDIDATE_DOCKER:-docker}"
unzip_cmd="${CLOUD_CANDIDATE_UNZIP:-unzip}"
script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
resolve_version_cmd="${CLOUD_CANDIDATE_RESOLVE_VERSION:-$script_dir/cloud_images_resolve_version.sh}"
find_reusable_cmd="${CLOUD_CANDIDATE_FIND_REUSABLE:-$script_dir/cloud_images_find_reusable.sh}"
main_ref="${CLOUD_CANDIDATE_MAIN_REF:-origin/main}"

repo="${GITHUB_REPOSITORY:-}"
trusted_repo="${TRUSTED_REPOSITORY:-leptoskit/leptoskit}"
candidate_sha="${CANDIDATE_SHA:-}"
rollback="${ROLLBACK:-0}"
expected_live_revision="${EXPECTED_LIVE_REVISION:-}"
rollback_reason="${ROLLBACK_REASON:-}"

pin_control="${CONTROL_DIGEST:-}"
pin_worker="${WORKER_DIGEST:-}"
pin_builder="${BUILDER_DIGEST:-}"
pin_notifications="${NOTIFICATIONS_DIGEST:-}"

mode="all"
work=""

# shellcheck disable=SC2329 # Invoked via trap.
cleanup() {
	[ -z "$work" ] || rm -rf "$work"
}
trap cleanup EXIT INT TERM

fail() {
	printf 'cloud candidate preflight: %s\n' "$*" >&2
	exit 1
}

usage() {
	printf 'usage: %s [--all | --release-order-only]\n' "$0" >&2
	exit 64
}

for argument in "$@"; do
	case "$argument" in
	--all) mode="all" ;;
	--release-order-only) mode="release-order" ;;
	*) usage ;;
	esac
done

[ -n "$repo" ] || fail "GITHUB_REPOSITORY is required"
[[ "$repo" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] ||
	fail "GITHUB_REPOSITORY '${repo}' is not an owner/repository pair"
[ "$repo" = "$trusted_repo" ] ||
	fail "repository '${repo}' does not match trusted repository '${trusted_repo}'"

[[ "$candidate_sha" =~ ^[0-9a-f]{40}$ ]] ||
	fail "CANDIDATE_SHA must be a full lowercase 40-hex commit SHA, got '${candidate_sha}'"

case "$rollback" in
0 | 1) ;;
*) fail "ROLLBACK must be 0 or 1, got '${rollback}'" ;;
esac

if [ "$rollback" = "1" ]; then
	[[ "$expected_live_revision" =~ ^[0-9a-f]{40}$ ]] ||
		fail "EXPECTED_LIVE_REVISION must be a full lowercase 40-hex commit SHA when ROLLBACK=1"

	[ "$expected_live_revision" != "$candidate_sha" ] ||
		fail "rollback target CANDIDATE_SHA must differ from EXPECTED_LIVE_REVISION"

	[ -n "$rollback_reason" ] ||
		fail "ROLLBACK_REASON is required when ROLLBACK=1"

	[[ "$rollback_reason" != *$'\n'* && "$rollback_reason" != *$'\r'* && ! "$rollback_reason" =~ [[:cntrl:]] ]] ||
		fail "ROLLBACK_REASON must be a single line without control characters"

	[ "${#rollback_reason}" -le 200 ] ||
		fail "ROLLBACK_REASON must be 200 characters or fewer"

	[[ "$rollback_reason" =~ [^[:space:]] ]] ||
		fail "ROLLBACK_REASON must not be blank"
else
	[ -z "$expected_live_revision" ] ||
		fail "EXPECTED_LIVE_REVISION is only permitted when ROLLBACK=1"
	[ -z "$rollback_reason" ] ||
		fail "ROLLBACK_REASON is only permitted when ROLLBACK=1"
fi

# Operator digest pins are optional, but must be all-or-nothing when supplied.
has_any_pin=no

for pin_val in "$pin_control" "$pin_worker" "$pin_builder" "$pin_notifications"; do
	[ -z "$pin_val" ] || has_any_pin=yes
done

if [ "$has_any_pin" = "yes" ]; then
	for pin_name in CONTROL_DIGEST WORKER_DIGEST BUILDER_DIGEST NOTIFICATIONS_DIGEST; do
		val="${!pin_name:-}"
		[[ "$val" =~ ^sha256:[a-f0-9]{64}$ ]] ||
			fail "when pinning digests, all four digests are required as sha256:<64 hex>; ${pin_name} is '${val}'"
	done
fi

work="$(mktemp -d "${TMPDIR:-/tmp}/cloud-candidate-preflight.XXXXXX")" ||
	fail "cannot create work directory"

check_source() {
	local head
	"$git_cmd" rev-parse --verify --quiet "${candidate_sha}^{commit}" >/dev/null ||
		fail "candidate commit ${candidate_sha} is not present in the checkout"
	"$git_cmd" rev-parse --verify --quiet "${main_ref}^{commit}" >/dev/null ||
		fail "protected branch ${main_ref} is not present in the checkout"
	head="$("$git_cmd" rev-parse HEAD)" || fail "cannot read HEAD in the checkout"

	"$git_cmd" merge-base --is-ancestor "$candidate_sha" "$main_ref" ||
		fail "candidate commit ${candidate_sha} is not on ${main_ref}"
	"$git_cmd" merge-base --is-ancestor "$candidate_sha" "$head" ||
		fail "candidate commit ${candidate_sha} is not in the dispatched revision's history"

	if [ "$rollback" = "1" ]; then
		"$git_cmd" rev-parse --verify --quiet "${expected_live_revision}^{commit}" >/dev/null ||
			fail "EXPECTED_LIVE_REVISION ${expected_live_revision} is not present in the checkout"
		"$git_cmd" merge-base --is-ancestor "$expected_live_revision" "$main_ref" ||
			fail "EXPECTED_LIVE_REVISION ${expected_live_revision} is not on ${main_ref}"
	fi
}

release_record_tag=""
resolve_candidate_metadata() {
	local resolved
	resolved="$(
		IMAGE_MODE="main" \
			SOURCE_REVISION="$candidate_sha" \
			GITHUB_REPOSITORY="$repo" \
			CLOUD_IMAGES_GIT="$git_cmd" \
			GITHUB_OUTPUT="" \
			bash "$resolve_version_cmd"
	)" || fail "could not resolve OCI version metadata for ${candidate_sha}"
	release_record_tag="$(jq -r '.release_record_tag // ""' <<<"$resolved")"
}

deploy_tag="cloud-${candidate_sha:0:12}"

# Because stale candidates must never jump ahead of the newest public stable
# release, enforce forward-only ordering; rollback mode keeps cloud-<sha>
# unless the target exactly matches a verified stable release tag.
check_release_order() {
	local releases_raw latest_tag latest_sha tag_commit release_json tag_ref
	releases_raw="$("$gh_cmd" api --paginate "repos/${repo}/releases?per_page=100" 2>"$work/releases.err")" ||
		fail "cannot read public GitHub releases: $(tr '\n' ' ' <"$work/releases.err")"

	latest_tag="$(jq -sr '
		add
		| map(select(.draft == false and .prerelease == false) | .tag_name)
		| map(select(test("^v(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)$")))
		| map({tag: ., parts: (.[1:] | split(".") | map(tonumber))})
		| sort_by(.parts)
		| last.tag // empty
	' <<<"$releases_raw")" || fail "cannot parse public release list"

	if [ "$rollback" = "0" ]; then
		if [ -n "$latest_tag" ]; then
			latest_sha="$("$git_cmd" rev-parse --verify --quiet "refs/tags/${latest_tag}^{commit}")" ||
				fail "newest public stable release tag ${latest_tag} is not present in the checkout; fetch tags before verifying"
			"$git_cmd" merge-base --is-ancestor "$latest_sha" "$candidate_sha" ||
				fail "refusing stale candidate ${candidate_sha}: newest public stable release ${latest_tag} (${latest_sha}) is not an ancestor; use an audited rollback if downgrading intentionally"
		fi
		deploy_tag="cloud-${candidate_sha:0:12}"
	else
		# When rolling back to a commit that corresponds to a verified public
		# stable release, preserve its canonical semver tag on cluster metadata.
		deploy_tag="cloud-${candidate_sha:0:12}"
		if [[ "$release_record_tag" =~ ^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]]; then
			tag_ref="refs/tags/${release_record_tag}^{commit}"
			if tag_commit="$("$git_cmd" rev-parse --verify --quiet "$tag_ref" 2>/dev/null)" &&
				[ "$tag_commit" = "$candidate_sha" ]; then
				if release_json="$("$gh_cmd" api "repos/${repo}/releases/tags/${release_record_tag}" 2>/dev/null)" &&
					jq -e --arg tag "$release_record_tag" '
						.tag_name == $tag and .draft == false and .prerelease == false
					' <<<"$release_json" >/dev/null; then
					deploy_tag="$release_record_tag"
				fi
			fi
		fi
	fi
}

ci_run_id=""
check_ci() {
	local ci_runs ci_runs_url
	ci_runs_url="repos/${repo}/actions/workflows/ci.yml/runs?head_sha=${candidate_sha}"
	ci_runs_url+="&status=completed&per_page=20"
	ci_runs="$("$gh_cmd" api "$ci_runs_url" 2>"$work/ci.err")" ||
		fail "cannot query ci.yml runs for ${candidate_sha}: $(tr '\n' ' ' <"$work/ci.err")"
	ci_run_id="$(jq -r \
		--arg repo "$trusted_repo" \
		--arg sha "$candidate_sha" '
		[
			(.workflow_runs // [])[]
			| select((.repository.full_name // "") == $repo)
			| select((.head_repository.full_name // "") == $repo)
			| select((.head_sha // "") == $sha)
			| select((.status // "") == "completed" and (.conclusion // "") == "success")
			| select((.event // "") == "push" or (.event // "") == "workflow_dispatch")
			| select((.head_branch // "") == "main")
		]
		| sort_by(.created_at)
		| last.id // empty
	' <<<"$ci_runs")"
	[ -n "$ci_run_id" ] ||
		fail "no successful completed ci.yml run on main found for exact candidate revision ${candidate_sha}"
}

control_digest=""
worker_digest=""
builder_digest=""
notifications_digest=""
provenance_run_id=""
provenance_workflow=""

check_images() {
	local expected_labels="$candidate_sha"
	if [ -n "$release_record_tag" ]; then
		expected_labels="${release_record_tag},${candidate_sha}"
	fi

	local reuse_json
	reuse_json="$(
		GITHUB_REPOSITORY="$repo" \
			TRUSTED_REPOSITORY="$trusted_repo" \
			SOURCE_REVISION="$candidate_sha" \
			EXPECTED_VERSION_LABELS="$expected_labels" \
			EXPECTED_ARCHES="amd64 arm64" \
			ALLOW_PUBLISH_WORKFLOW_PROVENANCE="1" \
			REQUIRE_REUSE="1" \
			CLOUD_IMAGES_GH="$gh_cmd" \
			CLOUD_IMAGES_DOCKER="$docker_cmd" \
			CLOUD_IMAGES_UNZIP="$unzip_cmd" \
			GITHUB_OUTPUT="" \
			bash "$find_reusable_cmd"
	)" || fail "no verified immutable multi-arch Cloud image build exists for ${candidate_sha}"

	[ "$(jq -r '.reusable' <<<"$reuse_json")" = "true" ] ||
		fail "candidate image verification returned reusable=false"

	control_digest="$(jq -r '.control_digest' <<<"$reuse_json")"
	worker_digest="$(jq -r '.worker_digest' <<<"$reuse_json")"
	builder_digest="$(jq -r '.builder_digest' <<<"$reuse_json")"
	notifications_digest="$(jq -r '.notifications_digest' <<<"$reuse_json")"
	provenance_run_id="$(jq -r '.provenance_run_id' <<<"$reuse_json")"
	provenance_workflow="$(jq -r '.provenance_workflow' <<<"$reuse_json")"

	if [ "$has_any_pin" = "yes" ]; then
		[ "$pin_control" = "$control_digest" ] ||
			fail "pinned CONTROL_DIGEST ${pin_control} does not match trusted provenance ${control_digest}"
		[ "$pin_worker" = "$worker_digest" ] ||
			fail "pinned WORKER_DIGEST ${pin_worker} does not match trusted provenance ${worker_digest}"
		[ "$pin_builder" = "$builder_digest" ] ||
			fail "pinned BUILDER_DIGEST ${pin_builder} does not match trusted provenance ${builder_digest}"
		[ "$pin_notifications" = "$notifications_digest" ] ||
			fail "pinned NOTIFICATIONS_DIGEST ${pin_notifications} does not match trusted provenance ${notifications_digest}"
	fi
}

check_source
resolve_candidate_metadata
check_release_order

if [ "$mode" = "all" ]; then
	check_ci
	check_images
fi

summary_json="$(jq -cn \
	--arg deploy_tag "$deploy_tag" \
	--arg candidate_sha "$candidate_sha" \
	--arg rollback "$rollback" \
	--arg ci_run_id "$ci_run_id" \
	--arg provenance_run_id "$provenance_run_id" \
	--arg provenance_workflow "$provenance_workflow" \
	--arg control_digest "$control_digest" \
	--arg worker_digest "$worker_digest" \
	--arg builder_digest "$builder_digest" \
	--arg notifications_digest "$notifications_digest" '
	{
		deploy_tag: $deploy_tag,
		candidate_sha: $candidate_sha,
		rollback: ($rollback == "1"),
		ci_run_id: $ci_run_id,
		provenance_run_id: $provenance_run_id,
		provenance_workflow: $provenance_workflow,
		control_digest: $control_digest,
		worker_digest: $worker_digest,
		builder_digest: $builder_digest,
		notifications_digest: $notifications_digest
	}
')"

if [ -n "${GITHUB_OUTPUT:-}" ]; then
	{
		printf 'deploy_tag=%s\n' "$deploy_tag"
		printf 'candidate_sha=%s\n' "$candidate_sha"
		printf 'ci_run_id=%s\n' "$ci_run_id"
		printf 'provenance_run_id=%s\n' "$provenance_run_id"
		printf 'provenance_workflow=%s\n' "$provenance_workflow"
		printf 'control_digest=%s\n' "$control_digest"
		printf 'worker_digest=%s\n' "$worker_digest"
		printf 'builder_digest=%s\n' "$builder_digest"
		printf 'notifications_digest=%s\n' "$notifications_digest"
	} >>"$GITHUB_OUTPUT"
fi

printf '%s\n' "$summary_json"
