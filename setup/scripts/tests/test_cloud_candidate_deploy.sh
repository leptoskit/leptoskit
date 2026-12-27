#!/usr/bin/env bash
# Offline regression & negative-gate test suite for independent Cloud-only
# candidate deployment (`deploy-cloud-candidate.yml`,
# `cloud_candidate_preflight.sh`, and `cloud_candidate_browser_smoke.sh`).
#
# Uses local git repos, stub `gh`/`docker`/`deno` binaries, and static workflow
# contract assertions. Never contacts GitHub, GHCR, 1Password, or any cluster.
#
# Run with:
#   bash setup/scripts/tests/test_cloud_candidate_deploy.sh
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd -P)"
preflight="$root/setup/scripts/cloud_candidate_preflight.sh"
browser_smoke="$root/setup/scripts/cloud_candidate_browser_smoke.sh"
fallback_mjs="$root/setup/scripts/cloud_candidate_browser_smoke.mjs"
candidate_wf="$root/.github/workflows/deploy-cloud-candidate.yml"
stable_wf="$root/.github/workflows/deploy-cloud-release.yml"
stable_preflight="$root/setup/scripts/cloud_release_preflight.sh"

for tool in git jq zip unzip bash awk grep; do
	command -v "$tool" >/dev/null 2>&1 || {
		printf 'error: %s is required\n' "$tool" >&2
		exit 1
	}
done

work="$(mktemp -d "${TMPDIR:-/tmp}/cloud-candidate-deploy-test.XXXXXX")"
trap 'rm -rf -- "$work"' EXIT INT TERM

passed=0
pass() {
	passed=$((passed + 1))
	printf 'PASS [%d] %s\n' "$passed" "$1"
}
fail() {
	printf 'FAIL: %s\n' "$*" >&2
	exit 1
}

sha256_file() {
	if command -v sha256sum >/dev/null 2>&1; then
		sha256sum "$1" | awk '{print tolower($1)}'
	else
		shasum -a 256 "$1" | awk '{print tolower($1)}'
	fi
}

expect_failure() {
	local name="$1" pattern="$2"
	shift 2
	local out status
	set +e
	out="$("$@" 2>&1)"
	status=$?
	set -e
	[ "$status" -ne 0 ] || fail "$name should have failed, got: $out"
	case "$out" in
	*"$pattern"*) ;;
	*) fail "$name failed with '$out', expected '$pattern'" ;;
	esac
	pass "$name"
}

# --- Build realistic local git repository with v0.5.0 -> candidate -> side ---

fixture_commit() {
	local dir="$1"
	shift
	git -C "$dir" -c user.email="fixture@example.invalid" -c user.name="fixture" -c commit.gpgsign=false commit "$@"
}

repo="$work/repo"
mkdir -p "$repo/.monochange/releases/r050"
cat >"$repo/Cargo.toml" <<'EOF'
[workspace.package]
version = "0.5.0"
EOF
cat >"$repo/.monochange/releases/r050/release.json" <<'EOF'
{
  "kind": "monochange.releaseRecord",
  "version": null,
  "provider": {"owner": "leptoskit", "repo": "leptoskit"},
  "release_targets": [
    {"tag": true, "release": true, "version": "0.5.0", "tag_name": "v0.5.0"}
  ]
}
EOF
git -C "$repo" init -q -b main
git -C "$repo" add -A
fixture_commit "$repo" -qm "release v0.5.0"
sha_v050="$(git -C "$repo" rev-parse HEAD)"
git -C "$repo" tag v0.5.0

# Commit BEFORE v0.5.0? Instead let's create v0.5.1 after cand1 so we can also test stale candidates cleanly.
printf 'cloud fix 1\n' >"$repo/cloud.txt"
git -C "$repo" add cloud.txt
fixture_commit "$repo" -qm "feat(cloud): candidate 1"
sha_cand1="$(git -C "$repo" rev-parse HEAD)"

printf 'cloud fix 2\n' >>"$repo/cloud.txt"
git -C "$repo" add cloud.txt
fixture_commit "$repo" -qm "feat(cloud): candidate 2"
sha_cand2="$(git -C "$repo" rev-parse HEAD)"

# Unmerged side branch commit (not on origin/main).
git -C "$repo" checkout -q -b side "$sha_v050"
printf 'side\n' >"$repo/side.txt"
git -C "$repo" add side.txt
fixture_commit "$repo" -qm "side branch commit"
sha_side="$(git -C "$repo" rev-parse HEAD)"
git -C "$repo" checkout -q main
git -C "$repo" update-ref refs/remotes/origin/main HEAD

# --- Fake `gh` and `docker` with immutable digest index verification ---

bin="$work/bin"
mkdir -p "$bin"

cat >"$bin/fake-gh" <<'FAKE_GH'
#!/usr/bin/env bash
set -euo pipefail
state="${FAKE_STATE:?}"
shift # api
while [ "$#" -gt 0 ]; do
	case "$1" in
	--paginate) shift ;;
	*) endpoint="$1"; shift ;;
	esac
done
case "$endpoint" in
repos/*/releases\?per_page=*)
	cat "$state/releases.json"
	;;
repos/*/releases/tags/*)
	tag="${endpoint##*/}"
	if [ -f "$state/release-${tag}.json" ]; then
		cat "$state/release-${tag}.json"
	else
		printf 'HTTP 404\n' >&2
		exit 1
	fi
	;;
repos/*/actions/workflows/ci.yml/runs\?*)
	sha="${endpoint#*head_sha=}"
	sha="${sha%%&*}"
	if [ -f "$state/ci-runs-${sha}.json" ]; then
		cat "$state/ci-runs-${sha}.json"
	else
		printf '{"workflow_runs":[]}\n'
	fi
	;;
repos/*/actions/workflows/cloud-images.yml/runs\?*)
	sha="${endpoint#*head_sha=}"
	sha="${sha%%&*}"
	if [ -f "$state/cloud-runs-${sha}.json" ]; then
		cat "$state/cloud-runs-${sha}.json"
	else
		printf '{"workflow_runs":[]}\n'
	fi
	;;
repos/*/actions/workflows/publish.yml/runs\?*)
	sha="${endpoint#*head_sha=}"
	sha="${sha%%&*}"
	if [ -f "$state/publish-runs-${sha}.json" ]; then
		cat "$state/publish-runs-${sha}.json"
	else
		printf '{"workflow_runs":[]}\n'
	fi
	;;
repos/*/actions/runs/*/jobs\?*)
	rid="${endpoint#*runs/}"
	rid="${rid%%/jobs*}"
	cat "$state/jobs-${rid}.json"
	;;
repos/*/actions/runs/*/artifacts\?*)
	rid="${endpoint#*runs/}"
	rid="${rid%%/artifacts*}"
	cat "$state/artifacts-${rid}.json"
	;;
repos/*/actions/artifacts/*/zip)
	aid="${endpoint#*artifacts/}"
	aid="${aid%%/zip}"
	cat "$state/artifact-${aid}.zip"
	;;
*)
	printf 'unexpected gh api endpoint: %s\n' "$endpoint" >&2
	exit 1
	;;
esac
FAKE_GH
chmod +x "$bin/fake-gh"

cat >"$bin/fake-docker" <<'FAKE_DOCKER'
#!/usr/bin/env bash
set -euo pipefail
state="${FAKE_STATE:?}"
if [ "${1:-}" = "pull" ]; then
	printf 'pull %s\n' "$2" >>"$state/docker.log"
	exit 0
fi
[ "${1:-}" = "buildx" ] && [ "${2:-}" = "imagetools" ] && [ "${3:-}" = "inspect" ] || exit 1
ref="$4"
shift 4
case "$ref" in
*@sha256:*) ;;
*)
	printf 'FORBIDDEN mutable tag lookup: %s\n' "$ref" >&2
	exit 99
	;;
esac
image="${ref%@*}"
name="${image##*/}"
digest="${ref#*@}"
hex="${digest#sha256:}"
if [ "${1:-}" = "--raw" ]; then
	cat "$state/raw-${name}-${hex}.json"
elif [ "${1:-}" = "--format" ]; then
	cat "$state/labels-${name}-${hex}.json"
else
	exit 1
fi
FAKE_DOCKER
chmod +x "$bin/fake-docker"

seed_verified_images() {
	local state="$1" sha="$2" ver_label="$3" run_id="$4" workflow_file="$5" art_base="$6"
	mkdir -p "$state"
	local names=(
		leptoskit-cloud-control
		leptoskit-cloud-worker
		leptoskit-cloud-builder
		leptoskit-cloud-notifications
	)
	local arts_json="[]" idx=0
	for name in "${names[@]}"; do
		idx=$((idx + 1))
		local amd_hex arm_hex raw_file idx_hex idx_digest aid zip_dir
		amd_hex="$(printf '%s-%s-amd64' "$sha" "$name" | sha256sum 2>/dev/null | awk '{print $1}' || printf '%s-%s-amd64' "$sha" "$name" | shasum -a 256 | awk '{print $1}')"
		arm_hex="$(printf '%s-%s-arm64' "$sha" "$name" | sha256sum 2>/dev/null | awk '{print $1}' || printf '%s-%s-arm64' "$sha" "$name" | shasum -a 256 | awk '{print $1}')"
		raw_file="$state/tmp-${name}.json"
		jq -cn --arg a "sha256:${amd_hex}" --arg b "sha256:${arm_hex}" '
			{
				schemaVersion: 2,
				mediaType: "application/vnd.oci.image.index.v1+json",
				manifests: [
					{mediaType: "application/vnd.oci.image.manifest.v1+json", digest: $a, size: 100, platform: {os: "linux", architecture: "amd64"}},
					{mediaType: "application/vnd.oci.image.manifest.v1+json", digest: $b, size: 100, platform: {os: "linux", architecture: "arm64"}}
				]
			}
		' >"$raw_file"
		idx_hex="$(sha256_file "$raw_file")"
		idx_digest="sha256:${idx_hex}"
		mv "$raw_file" "$state/raw-${name}-${idx_hex}.json"
		printf '%s\n' "$idx_digest" >"$state/digest-${sha}-${name}.txt"

		jq -cn --arg rev "$sha" --arg ver "$ver_label" '
			{
				"org.opencontainers.image.revision": $rev,
				"org.opencontainers.image.version": $ver,
				"org.opencontainers.image.source": "https://github.com/leptoskit/leptoskit"
			}
		' >"$state/labels-${name}-${amd_hex}.json"
		cp "$state/labels-${name}-${amd_hex}.json" "$state/labels-${name}-${arm_hex}.json"

		aid=$((art_base + idx))
		zip_dir="$work/zip-${run_id}-${aid}"
		mkdir -p "$zip_dir"
		printf 'ghcr.io/leptoskit/leptoskit/%s@%s\n' "$name" "$idx_digest" >"$zip_dir/${name}.digest.txt"
		(cd "$zip_dir" && zip -q "$state/artifact-${aid}.zip" "${name}.digest.txt")
		arts_json="$(jq -c --argjson id "$aid" --arg n "${name}-digest" '. + [{id: $id, name: $n, expired: false}]' <<<"$arts_json")"
	done
	jq -cn --argjson arts "$arts_json" '{artifacts: $arts}' >"$state/artifacts-${run_id}.json"

	if [ "$workflow_file" = "cloud-images.yml" ]; then
		jq -cn --argjson rid "$run_id" --arg sha "$sha" '
			{workflow_runs: [{
				id: $rid, head_sha: $sha, head_branch: "main",
				event: "push", status: "completed", conclusion: "success",
				created_at: "2026-12-14T02:00:00Z",
				repository: {full_name: "leptoskit/leptoskit"},
				head_repository: {full_name: "leptoskit/leptoskit"}
			}]}
		' >"$state/cloud-runs-${sha}.json"
		jq -cn '
			{jobs: [
				{name: "verify publication trust", conclusion: "success"},
				{name: "collect published digests", conclusion: "success"}
			]}
		' >"$state/jobs-${run_id}.json"
	else
		jq -cn --argjson rid "$run_id" --arg sha "$sha" '
			{workflow_runs: [{
				id: $rid, head_sha: $sha, head_branch: "v0.5.0",
				event: "push", status: "completed", conclusion: "success",
				created_at: "2026-12-14T01:00:00Z",
				repository: {full_name: "leptoskit/leptoskit"},
				head_repository: {full_name: "leptoskit/leptoskit"}
			}]}
		' >"$state/publish-runs-${sha}.json"
		jq -cn '
			{jobs: [
				{name: "build cloud release images / verify publication trust", conclusion: "success"},
				{name: "build cloud release images / collect published digests", conclusion: "success"}
			]}
		' >"$state/jobs-${run_id}.json"
	fi
}

seed_ci_success() {
	local state="$1" sha="$2" run_id="$3" conclusion="${4:-success}" branch="${5:-main}" event="${6:-push}"
	mkdir -p "$state"
	jq -cn --argjson rid "$run_id" --arg sha "$sha" --arg c "$conclusion" --arg b "$branch" --arg e "$event" '
		{workflow_runs: [{
			id: $rid, head_sha: $sha, head_branch: $b,
			event: $e, status: "completed", conclusion: $c,
			created_at: "2026-12-14T02:05:00Z",
			repository: {full_name: "leptoskit/leptoskit"},
			head_repository: {full_name: "leptoskit/leptoskit"}
		}]}
	' >"$state/ci-runs-${sha}.json"
}

seed_releases() {
	local state="$1"
	mkdir -p "$state"
	jq -cn '[{tag_name: "v0.5.0", draft: false, prerelease: false}]' >"$state/releases.json"
	jq -cn '{tag_name: "v0.5.0", draft: false, prerelease: false}' >"$state/release-v0.5.0.json"
}

state="$work/state-happy"
seed_releases "$state"
seed_ci_success "$state" "$sha_cand2" 8001
seed_verified_images "$state" "$sha_cand2" "$sha_cand2" 9001 "cloud-images.yml" 1000
seed_ci_success "$state" "$sha_v050" 8002
seed_verified_images "$state" "$sha_v050" "v0.5.0" 9002 "publish.yml" 2000

d_ctrl="$(cat "$state/digest-${sha_cand2}-leptoskit-cloud-control.txt")"
d_work="$(cat "$state/digest-${sha_cand2}-leptoskit-cloud-worker.txt")"
d_bldr="$(cat "$state/digest-${sha_cand2}-leptoskit-cloud-builder.txt")"
d_notf="$(cat "$state/digest-${sha_cand2}-leptoskit-cloud-notifications.txt")"

run_preflight() {
	(
		cd "$repo"
		FAKE_STATE="$state" \
			GITHUB_REPOSITORY="${TEST_REPO:-leptoskit/leptoskit}" \
			CLOUD_CANDIDATE_GH="$bin/fake-gh" \
			CLOUD_CANDIDATE_DOCKER="$bin/fake-docker" \
			bash "$preflight" "$@"
	)
}

# --- Preflight positive tests ---

gh_out="$work/gh-output.txt"
: >"$gh_out"
out_json="$(
	CANDIDATE_SHA="$sha_cand2" GITHUB_OUTPUT="$gh_out" run_preflight
)"
jq -e \
	--arg tag "cloud-${sha_cand2:0:12}" \
	--arg sha "$sha_cand2" \
	--arg c "$d_ctrl" --arg w "$d_work" --arg b "$d_bldr" --arg n "$d_notf" '
	.deploy_tag == $tag
	and .candidate_sha == $sha
	and .rollback == false
	and .ci_run_id == "8001"
	and .provenance_run_id == "9001"
	and .control_digest == $c
	and .worker_digest == $w
	and .builder_digest == $b
	and .notifications_digest == $n
' <<<"$out_json" >/dev/null || fail "happy preflight output mismatch: $out_json"
grep -Fq "deploy_tag=cloud-${sha_cand2:0:12}" "$gh_out" || fail "missing deploy_tag in GITHUB_OUTPUT"
grep -Fq "control_digest=${d_ctrl}" "$gh_out" || fail "missing control_digest in GITHUB_OUTPUT"
pass "Preflight verifies main candidate, green ci.yml, release ordering, and immutable multi-arch digests without mutable tag lookups"

out_pinned="$(
	CANDIDATE_SHA="$sha_cand2" \
		CONTROL_DIGEST="$d_ctrl" WORKER_DIGEST="$d_work" \
		BUILDER_DIGEST="$d_bldr" NOTIFICATIONS_DIGEST="$d_notf" \
		run_preflight
)"
[ "$(jq -r '.control_digest' <<<"$out_pinned")" = "$d_ctrl" ] || fail "pinned preflight mismatch"
pass "Preflight accepts matching operator digest pins across all four images"

# Rollback to prior verified public stable release v0.5.0 resolves canonical v0.5.0 deploy_tag!
out_rb="$(
	CANDIDATE_SHA="$sha_v050" ROLLBACK=1 \
		EXPECTED_LIVE_REVISION="$sha_cand2" \
		ROLLBACK_REASON="incident #42: revert worker regression" \
		run_preflight
)"
jq -e --arg sha "$sha_v050" '
	.deploy_tag == "v0.5.0"
	and .candidate_sha == $sha
	and .rollback == true
	and .provenance_workflow == "publish.yml"
' <<<"$out_rb" >/dev/null || fail "rollback preflight output mismatch: $out_rb"
pass "Audited rollback preflight to prior public stable release resolves canonical v0.5.0 tag and publish.yml provenance"

# --release-order-only passes for valid candidate without touching docker/ci.
out_ro="$(CANDIDATE_SHA="$sha_cand2" run_preflight --release-order-only)"
[ "$(jq -r '.deploy_tag' <<<"$out_ro")" = "cloud-${sha_cand2:0:12}" ] || fail "release-order-only mismatch"
pass "Pre-credential --release-order-only re-check passes for ordered candidate"

# --- Preflight negative gate tests ---

expect_failure "Preflight refuses untrusted repository" "does not match trusted repository" \
	env TEST_REPO="attacker/leptoskit" CANDIDATE_SHA="$sha_cand2" bash -c '
		cd "'"$repo"'"
		FAKE_STATE="'"$state"'" GITHUB_REPOSITORY="attacker/leptoskit" \
			CLOUD_CANDIDATE_GH="'"$bin/fake-gh"'" CLOUD_CANDIDATE_DOCKER="'"$bin/fake-docker"'" \
			bash "'"$preflight"'"
	'

expect_failure "Preflight refuses non-main side branch commit" "is not on origin/main" \
	bash -c '
		cd "'"$repo"'"
		FAKE_STATE="'"$state"'" GITHUB_REPOSITORY="leptoskit/leptoskit" \
			CANDIDATE_SHA="'"$sha_side"'" \
			CLOUD_CANDIDATE_GH="'"$bin/fake-gh"'" CLOUD_CANDIDATE_DOCKER="'"$bin/fake-docker"'" \
			bash "'"$preflight"'"
	'

expect_failure "Preflight refuses candidate without successful ci.yml run on main" "no successful completed ci.yml run on main" \
	bash -c '
		cd "'"$repo"'"
		FAKE_STATE="'"$state"'" GITHUB_REPOSITORY="leptoskit/leptoskit" \
			CANDIDATE_SHA="'"$sha_cand1"'" \
			CLOUD_CANDIDATE_GH="'"$bin/fake-gh"'" CLOUD_CANDIDATE_DOCKER="'"$bin/fake-docker"'" \
			bash "'"$preflight"'"
	'

# Failed or PR-only ci.yml run must NOT pass!
state_bad_ci="$work/state-bad-ci"
cp -R "$state" "$state_bad_ci"
seed_ci_success "$state_bad_ci" "$sha_cand1" 8099 "failure" "main" "push"
expect_failure "Preflight refuses candidate whose ci.yml run failed" "no successful completed ci.yml run on main" \
	bash -c '
		cd "'"$repo"'"
		FAKE_STATE="'"$state_bad_ci"'" GITHUB_REPOSITORY="leptoskit/leptoskit" \
			CANDIDATE_SHA="'"$sha_cand1"'" \
			CLOUD_CANDIDATE_GH="'"$bin/fake-gh"'" CLOUD_CANDIDATE_DOCKER="'"$bin/fake-docker"'" \
			bash "'"$preflight"'"
	'

seed_ci_success "$state_bad_ci" "$sha_cand1" 8100 "success" "feat/pr" "pull_request"
expect_failure "Preflight refuses candidate with only a pull_request ci.yml run" "no successful completed ci.yml run on main" \
	bash -c '
		cd "'"$repo"'"
		FAKE_STATE="'"$state_bad_ci"'" GITHUB_REPOSITORY="leptoskit/leptoskit" \
			CANDIDATE_SHA="'"$sha_cand1"'" \
			CLOUD_CANDIDATE_GH="'"$bin/fake-gh"'" CLOUD_CANDIDATE_DOCKER="'"$bin/fake-docker"'" \
			bash "'"$preflight"'"
	'

# Missing trusted cloud-images build fails closed.
seed_ci_success "$state_bad_ci" "$sha_cand1" 8101 "success" "main" "push"
expect_failure "Preflight refuses candidate lacking verified immutable multi-arch images" "no verified immutable multi-arch Cloud image build" \
	bash -c '
		cd "'"$repo"'"
		FAKE_STATE="'"$state_bad_ci"'" GITHUB_REPOSITORY="leptoskit/leptoskit" \
			CANDIDATE_SHA="'"$sha_cand1"'" \
			CLOUD_CANDIDATE_GH="'"$bin/fake-gh"'" CLOUD_CANDIDATE_DOCKER="'"$bin/fake-docker"'" \
			bash "'"$preflight"'"
	'

# Partial operator digest pin refused.
expect_failure "Preflight refuses partial operator digest pins (1 of 4)" "all four digests are required" \
	bash -c '
		cd "'"$repo"'"
		FAKE_STATE="'"$state"'" GITHUB_REPOSITORY="leptoskit/leptoskit" \
			CANDIDATE_SHA="'"$sha_cand2"'" CONTROL_DIGEST="'"$d_ctrl"'" \
			CLOUD_CANDIDATE_GH="'"$bin/fake-gh"'" CLOUD_CANDIDATE_DOCKER="'"$bin/fake-docker"'" \
			bash "'"$preflight"'"
	'

# Mismatched operator digest pin refused.
wrong_digest="sha256:$(printf 'f%.0s' {1..64})"
expect_failure "Preflight refuses mismatched operator digest pin" "does not match trusted provenance" \
	bash -c '
		cd "'"$repo"'"
		FAKE_STATE="'"$state"'" GITHUB_REPOSITORY="leptoskit/leptoskit" \
			CANDIDATE_SHA="'"$sha_cand2"'" \
			CONTROL_DIGEST="'"$wrong_digest"'" WORKER_DIGEST="'"$d_work"'" \
			BUILDER_DIGEST="'"$d_bldr"'" NOTIFICATIONS_DIGEST="'"$d_notf"'" \
			CLOUD_CANDIDATE_GH="'"$bin/fake-gh"'" CLOUD_CANDIDATE_DOCKER="'"$bin/fake-docker"'" \
			bash "'"$preflight"'"
	'

# Forward candidate older than newest public stable release is refused (both --all and --release-order-only!).
git -C "$repo" tag v0.5.1 "$sha_cand2"
state_newer_rel="$work/state-newer-rel"
cp -R "$state" "$state_newer_rel"
jq -cn '[{tag_name:"v0.5.0",draft:false,prerelease:false},{tag_name:"v0.5.1",draft:false,prerelease:false}]' >"$state_newer_rel/releases.json"
expect_failure "Preflight --release-order-only refuses stale forward candidate behind newer public stable release" "refusing stale candidate" \
	bash -c '
		cd "'"$repo"'"
		FAKE_STATE="'"$state_newer_rel"'" GITHUB_REPOSITORY="leptoskit/leptoskit" \
			CANDIDATE_SHA="'"$sha_cand1"'" \
			CLOUD_CANDIDATE_GH="'"$bin/fake-gh"'" CLOUD_CANDIDATE_DOCKER="'"$bin/fake-docker"'" \
			bash "'"$preflight"'" --release-order-only
	'

# Rollback validation negative gates.
expect_failure "Rollback refuses missing EXPECTED_LIVE_REVISION" "EXPECTED_LIVE_REVISION must be a full lowercase 40-hex" \
	bash -c '
		cd "'"$repo"'"
		FAKE_STATE="'"$state"'" GITHUB_REPOSITORY="leptoskit/leptoskit" \
			CANDIDATE_SHA="'"$sha_v050"'" ROLLBACK=1 ROLLBACK_REASON="missing cas" \
			CLOUD_CANDIDATE_GH="'"$bin/fake-gh"'" CLOUD_CANDIDATE_DOCKER="'"$bin/fake-docker"'" \
			bash "'"$preflight"'"
	'

expect_failure "Rollback refuses missing ROLLBACK_REASON" "ROLLBACK_REASON is required" \
	bash -c '
		cd "'"$repo"'"
		FAKE_STATE="'"$state"'" GITHUB_REPOSITORY="leptoskit/leptoskit" \
			CANDIDATE_SHA="'"$sha_v050"'" ROLLBACK=1 EXPECTED_LIVE_REVISION="'"$sha_cand2"'" \
			CLOUD_CANDIDATE_GH="'"$bin/fake-gh"'" CLOUD_CANDIDATE_DOCKER="'"$bin/fake-docker"'" \
			bash "'"$preflight"'"
	'

expect_failure "Rollback refuses multiline ROLLBACK_REASON" "must be a single line" \
	bash -c '
		cd "'"$repo"'"
		FAKE_STATE="'"$state"'" GITHUB_REPOSITORY="leptoskit/leptoskit" \
			CANDIDATE_SHA="'"$sha_v050"'" ROLLBACK=1 EXPECTED_LIVE_REVISION="'"$sha_cand2"'" \
			ROLLBACK_REASON=$'\''line1\nline2'\'' \
			CLOUD_CANDIDATE_GH="'"$bin/fake-gh"'" CLOUD_CANDIDATE_DOCKER="'"$bin/fake-docker"'" \
			bash "'"$preflight"'"
	'

expect_failure "Rollback refuses same target and EXPECTED_LIVE_REVISION" "must differ from EXPECTED_LIVE_REVISION" \
	bash -c '
		cd "'"$repo"'"
		FAKE_STATE="'"$state"'" GITHUB_REPOSITORY="leptoskit/leptoskit" \
			CANDIDATE_SHA="'"$sha_cand2"'" ROLLBACK=1 EXPECTED_LIVE_REVISION="'"$sha_cand2"'" \
			ROLLBACK_REASON="noop rollback" \
			CLOUD_CANDIDATE_GH="'"$bin/fake-gh"'" CLOUD_CANDIDATE_DOCKER="'"$bin/fake-docker"'" \
			bash "'"$preflight"'"
	'

expect_failure "Forward mode refuses stray ROLLBACK_REASON" "only permitted when ROLLBACK=1" \
	bash -c '
		cd "'"$repo"'"
		FAKE_STATE="'"$state"'" GITHUB_REPOSITORY="leptoskit/leptoskit" \
			CANDIDATE_SHA="'"$sha_cand2"'" ROLLBACK=0 ROLLBACK_REASON="stray" \
			CLOUD_CANDIDATE_GH="'"$bin/fake-gh"'" CLOUD_CANDIDATE_DOCKER="'"$bin/fake-docker"'" \
			bash "'"$preflight"'"
	'

# --- Browser smoke wrapper tests (immutable digest enforcement + coordination) ---

cat >"$bin/fake-deno" <<'FAKE_DENO'
#!/usr/bin/env bash
set -euo pipefail
printf 'IMAGE=%s ARGS=%s\n' "${LEPTOSKIT_CLOUD_CONTROL_IMAGE:-}" "$*" >>"${FAKE_DENO_LOG:?}"
FAKE_DENO
chmod +x "$bin/fake-deno"

smoke_state="$work/smoke"
mkdir -p "$smoke_state"

expect_failure "Browser smoke refuses mutable :main tag" "must be a tagless immutable" \
	env CONTROL_IMAGE="ghcr.io/leptoskit/leptoskit/leptoskit-cloud-control:main" \
	CLOUD_SMOKE_DOCKER="$bin/fake-docker" CLOUD_SMOKE_DENO="$bin/fake-deno" \
	bash "$browser_smoke"

expect_failure "Browser smoke refuses hybrid :v0.5.0@sha256:... tag ref" "must be a tagless immutable" \
	env CONTROL_IMAGE="ghcr.io/leptoskit/leptoskit/leptoskit-cloud-control:v0.5.0@${d_ctrl}" \
	CLOUD_SMOKE_DOCKER="$bin/fake-docker" CLOUD_SMOKE_DENO="$bin/fake-deno" \
	bash "$browser_smoke"

# Delegation to full console_image_browser.mjs when present.
fake_console_test="$smoke_state/console_image_browser.mjs"
printf '// stub full suite\n' >"$fake_console_test"
: >"$smoke_state/deno.log"
: >"$smoke_state/docker.log"
FAKE_STATE="$smoke_state" FAKE_DENO_LOG="$smoke_state/deno.log" \
	GITHUB_REPOSITORY="leptoskit/leptoskit" CONTROL_DIGEST="$d_ctrl" \
	CLOUD_SMOKE_DOCKER="$bin/fake-docker" CLOUD_SMOKE_DENO="$bin/fake-deno" \
	CLOUD_SMOKE_CONSOLE_TEST="$fake_console_test" \
	bash "$browser_smoke" >/dev/null
grep -Fq "pull ghcr.io/leptoskit/leptoskit/leptoskit-cloud-control@${d_ctrl}" "$smoke_state/docker.log" ||
	fail "browser smoke did not pull immutable control digest"
grep -Fq "IMAGE=ghcr.io/leptoskit/leptoskit/leptoskit-cloud-control@${d_ctrl}" "$smoke_state/deno.log" ||
	fail "browser smoke did not pass immutable image to deno"
grep -Fq "$fake_console_test" "$smoke_state/deno.log" ||
	fail "browser smoke did not delegate to console_image_browser.mjs when present"
pass "Browser smoke pulls immutable digest and delegates to console_image_browser.mjs when present"

# Fallback to cloud_candidate_browser_smoke.mjs when console_image_browser.mjs is absent.
: >"$smoke_state/deno.log"
FAKE_STATE="$smoke_state" FAKE_DENO_LOG="$smoke_state/deno.log" \
	GITHUB_REPOSITORY="leptoskit/leptoskit" CONTROL_DIGEST="$d_ctrl" \
	CLOUD_SMOKE_DOCKER="$bin/fake-docker" CLOUD_SMOKE_DENO="$bin/fake-deno" \
	CLOUD_SMOKE_CONSOLE_TEST="$smoke_state/does-not-exist.mjs" \
	bash "$browser_smoke" >/dev/null
grep -Fq "$fallback_mjs" "$smoke_state/deno.log" ||
	fail "browser smoke did not fall back to cloud_candidate_browser_smoke.mjs"
pass "Browser smoke falls back cleanly to cloud_candidate_browser_smoke.mjs when console_image_browser.mjs is absent"

# A rollback keeps the lightweight smoke even when the full suite is present.
: >"$smoke_state/deno.log"
FAKE_STATE="$smoke_state" FAKE_DENO_LOG="$smoke_state/deno.log" ROLLBACK=1 \
	GITHUB_REPOSITORY="leptoskit/leptoskit" CONTROL_DIGEST="$d_ctrl" \
	CLOUD_SMOKE_DOCKER="$bin/fake-docker" CLOUD_SMOKE_DENO="$bin/fake-deno" \
	CLOUD_SMOKE_CONSOLE_TEST="$fake_console_test" \
	bash "$browser_smoke" >/dev/null
grep -Fq "$fallback_mjs" "$smoke_state/deno.log" ||
	fail "a rollback did not run cloud_candidate_browser_smoke.mjs"
awk '/^  browser-smoke:/ { on = 1 } /^  deploy:/ { on = 0 } on' "$candidate_wf" | grep -Fq "ROLLBACK: \${{ inputs.rollback && '1' || '0' }}" ||
	fail "browser-smoke must tell the smoke script about a rollback"
pass "Browser smoke keeps the lightweight check for a rollback"

# --- Workflow contract & release integrity checks ---

# 1. Trigger must be manual workflow_dispatch ONLY (no automatic triggers).
if grep -qE '^  (push|pull_request|pull_request_target|schedule|workflow_run|workflow_call):' "$candidate_wf"; then
	fail "deploy-cloud-candidate.yml must only trigger on manual workflow_dispatch"
fi
grep -Fq '  workflow_dispatch:' "$candidate_wf" || fail "missing workflow_dispatch trigger"
pass "deploy-cloud-candidate.yml triggers ONLY on manual workflow_dispatch (zero automatic production deploys)"

# 2. preflight_only must default to true.
awk '
	/preflight_only:/ { in_pf = 1; next }
	in_pf && /^      [a-z_]+:/ { in_pf = 0 }
	in_pf && /default: true/ { found = 1 }
	END { exit(found ? 0 : 1) }
' "$candidate_wf" || fail "preflight_only must default to true in deploy-cloud-candidate.yml"
pass "deploy-cloud-candidate.yml defaults preflight_only to true"

# 3. Shared concurrency group `cloud-production` with cancel-in-progress: false.
grep -Fq '  group: cloud-production' "$candidate_wf" || fail "missing shared cloud-production concurrency group"
grep -Fq '  cancel-in-progress: false' "$candidate_wf" || fail "concurrency must set cancel-in-progress: false"
pass "deploy-cloud-candidate.yml shares cloud-production concurrency lock without cancellation"

# 4. Protected environment, browser-smoke dependency, pre-secret re-check, and step-only OP_SERVICE_ACCOUNT_TOKEN.
grep -Fq '    environment: cloud-production' "$candidate_wf" || fail "deploy job must target environment: cloud-production"
grep -Fq '    needs: [preflight, browser-smoke]' "$candidate_wf" || fail "deploy job must depend on [preflight, browser-smoke]"
grep -Fq 'bash setup/scripts/cloud_candidate_preflight.sh --release-order-only' "$candidate_wf" || fail "deploy job must re-check candidate ordering before reading secrets"
grep -Fq '          LK_DEPLOY_MODE: candidate' "$candidate_wf" || fail "deploy step must set LK_DEPLOY_MODE: candidate"
[ "$(grep -c '^          OP_SERVICE_ACCOUNT_TOKEN:' "$candidate_wf")" = "1" ] ||
	fail "OP_SERVICE_ACCOUNT_TOKEN must appear exactly once, at step scope"
! grep -qE '^ {0,8}OP_SERVICE_ACCOUNT_TOKEN:' "$candidate_wf" ||
	fail "OP_SERVICE_ACCOUNT_TOKEN appears outside step scope"
secret_refs="$(grep -oE '\$\{\{ *secrets\.[A-Za-z0-9_]+ *\}\}' "$candidate_wf" | sort -u)"
# shellcheck disable=SC2016 # GitHub Actions expression syntax is literal.
[ "$secret_refs" = '${{ secrets.OP_SERVICE_ACCOUNT_TOKEN }}' ] ||
	fail "deploy-cloud-candidate.yml references unexpected secrets: $secret_refs"
pass "deploy-cloud-candidate.yml enforces environment gate, browser-smoke gate, pre-secret ordering re-check, and step-only OP_SERVICE_ACCOUNT_TOKEN"

# 5. Both workflows roll out the same way.
for workflow in "$candidate_wf" "$stable_wf"; do
	grep -Fq "bash setup/scripts/with_cloud_release_secrets.sh bash setup/scripts/release_cloud.sh" "$workflow" ||
		fail "$(basename "$workflow") must roll out with release_cloud.sh"
done
[ -f "$stable_preflight" ] || fail "cloud_release_preflight.sh is missing"
pass "Both deploy workflows roll out with release_cloud.sh"

# 6. A release opens its console in a browser before production changes, too.
grep -Fq '    needs: [preflight, browser-smoke]' "$stable_wf" ||
	fail "deploy-cloud-release.yml must open the console in a browser before it rolls out"
# shellcheck disable=SC2016 # GitHub Actions expression syntax is literal.
grep -Fq '          CONTROL_DIGEST: ${{ needs.digests.outputs.control_digest }}' "$root/.github/workflows/cloud-images.yml" ||
	fail "cloud-images.yml must open the console it published in a browser"
for workflow in "$candidate_wf" "$stable_wf" "$root/.github/workflows/cloud-images.yml"; do
	grep -Fq 'bash setup/scripts/cloud_candidate_browser_smoke.sh' "$workflow" ||
		fail "$(basename "$workflow") must run the browser smoke"
done
pass "Every path to production opens the console in a browser first"

# The journeys come from the image's revision, not from whatever main says now.
for pair in "$candidate_wf|needs.preflight.outputs.candidate_sha" "$stable_wf|inputs.release_sha"; do
	workflow="${pair%%|*}"
	smoke_job="$(awk '/^  browser-smoke:/ { on = 1 } /^  deploy:/ { on = 0 } on' "$workflow")"
	grep -Fq "ref: \${{ ${pair#*|} }}" <<<"$smoke_job" ||
		fail "$(basename "$workflow") must check out the journeys at the image's revision"
	grep -Fq "CLOUD_SMOKE_CONSOLE_TEST: \${{ github.workspace }}/image-source/" <<<"$smoke_job" ||
		fail "$(basename "$workflow") must run the image's own journeys"
done
pass "Both deploy workflows run the journeys of the image's own revision"

# 7. Static linters: shellcheck, actionlint, zizmor.
if command -v shellcheck >/dev/null 2>&1; then
	shellcheck "$preflight" "$browser_smoke" "$root/setup/scripts/deploy_cloud_release.sh" "$root/setup/scripts/tests/test_cloud_candidate_deploy.sh" ||
		fail "shellcheck rejected candidate deploy scripts"
	pass "shellcheck accepts all candidate deploy scripts and tests"
fi

if command -v actionlint >/dev/null 2>&1; then
	(cd "$root" && actionlint .github/workflows/deploy-cloud-candidate.yml) ||
		fail "actionlint rejected deploy-cloud-candidate.yml"
	pass "actionlint accepts deploy-cloud-candidate.yml"
fi

if command -v zizmor >/dev/null 2>&1; then
	(cd "$root" && zizmor --no-online-audits --no-progress .github/workflows/deploy-cloud-candidate.yml) ||
		fail "zizmor rejected deploy-cloud-candidate.yml"
	pass "zizmor accepts deploy-cloud-candidate.yml with zero findings"
fi

printf '\nOK: %d Cloud candidate deploy test(s) passed\n' "$passed"
