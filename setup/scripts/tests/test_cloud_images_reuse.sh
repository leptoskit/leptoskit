#!/usr/bin/env bash
# Offline positive and negative gate tests for exact-revision immutable Cloud
# image reuse, OCI version label resolution, and consolidated manifest
# publishing in `.github/workflows/cloud-images.yml`.
#
# Run with:
#   bash setup/scripts/tests/test_cloud_images_reuse.sh
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/cloud-images-reuse-tests.XXXXXX")"
trap 'rm -rf "$work"' EXIT

resolve_script="$root/setup/scripts/cloud_images_resolve_version.sh"
reuse_script="$root/setup/scripts/cloud_images_find_reusable.sh"
publish_script="$root/setup/scripts/cloud_images_publish_manifests.sh"
cloud_workflow="$root/.github/workflows/cloud-images.yml"
publish_workflow="$root/.github/workflows/publish.yml"

passed=0
fail() {
	printf 'FAIL: %s\n' "$*" >&2
	exit 1
}
pass() {
	printf 'PASS: %s\n' "$*"
	passed=$((passed + 1))
}

expect_success() {
	local name="$1"
	shift
	local out
	if ! out="$("$@" 2>&1)"; then
		fail "$name exited non-zero: $out"
	fi
	pass "$name"
}

expect_failure() {
	local name="$1" pattern="$2"
	shift 2
	local out status
	set +e
	out="$("$@" 2>&1)"
	status=$?
	set -e
	[ "$status" -ne 0 ] || fail "$name should have failed: $out"
	case "$out" in
	*"$pattern"*) ;;
	*) fail "$name failed with '$out', expected '$pattern'" ;;
	esac
	pass "$name"
}

sha256_file() {
	if command -v sha256sum >/dev/null 2>&1; then
		sha256sum <"$1" | awk '{print tolower($1)}'
	else
		shasum -a 256 <"$1" | awk '{print tolower($1)}'
	fi
}

fixture_commit() {
	local dir="$1"
	shift
	git -C "$dir" -c user.email="fixture@example.invalid" -c user.name="fixture" -c commit.gpgsign=false commit "$@"
}

# =========================================================================
# 1. OCI version label resolution (`cloud_images_resolve_version.sh`)
# =========================================================================

git_repo="$work/git-repo"
mkdir -p "$git_repo"
git -C "$git_repo" init -q -b main
cat >"$git_repo/Cargo.toml" <<'EOF'
[workspace.package]
version = "0.5.1"
EOF
git -C "$git_repo" add Cargo.toml
fixture_commit "$git_repo" -qm "initial"
init_sha="$(git -C "$git_repo" rev-parse HEAD)"

# Commit adding a valid release record for v0.5.2 matching Cargo.toml
mkdir -p "$git_repo/.monochange/releases/rel1"
cat >"$git_repo/Cargo.toml" <<'EOF'
[workspace.package]
version = "0.5.2"
EOF
cat >"$git_repo/.monochange/releases/rel1/release.json" <<'EOF'
{
  "kind": "monochange.releaseRecord",
  "version": null,
  "provider": {"owner": "leptoskit", "repo": "leptoskit"},
  "release_targets": [
    {"tag": true, "release": true, "version": "0.5.2", "tag_name": "v0.5.2"}
  ]
}
EOF
git -C "$git_repo" add -A
fixture_commit "$git_repo" -qm "chore(release): prepare release"
release_sha="$(git -C "$git_repo" rev-parse HEAD)"

# Follow-up non-release commit after the release commit
printf 'follow-up\n' >"$git_repo/note.txt"
git -C "$git_repo" add note.txt
fixture_commit "$git_repo" -qm "feat(cloud): follow-up"
followup_sha="$(git -C "$git_repo" rev-parse HEAD)"

# Commit with mismatched Cargo.toml version vs release record
mkdir -p "$git_repo/.monochange/releases/rel2"
cat >"$git_repo/.monochange/releases/rel2/release.json" <<'EOF'
{
  "kind": "monochange.releaseRecord",
  "version": null,
  "provider": {"owner": "leptoskit", "repo": "leptoskit"},
  "release_targets": [
    {"tag": true, "release": true, "version": "0.5.3", "tag_name": "v0.5.3"}
  ]
}
EOF
git -C "$git_repo" add -A
fixture_commit "$git_repo" -qm "mismatched cargo version"
mismatch_sha="$(git -C "$git_repo" rev-parse HEAD)"

res_out="$work/ver-release.json"
(cd "$git_repo" && IMAGE_MODE=main SOURCE_REVISION="$release_sha" GITHUB_REPOSITORY="leptoskit/leptoskit" \
	bash "$resolve_script" >"$res_out")
jq -e '.version_label == "v0.5.2" and .release_record_tag == "v0.5.2"' "$res_out" >/dev/null ||
	fail "release commit on main should resolve version_label=v0.5.2, got $(cat "$res_out")"
pass "resolve_version maps a main release commit to its canonical release tag"

(cd "$git_repo" && IMAGE_MODE=main SOURCE_REVISION="$followup_sha" GITHUB_REPOSITORY="leptoskit/leptoskit" \
	bash "$resolve_script" >"$work/ver-followup.json")
jq -e --arg sha "$followup_sha" '.version_label == $sha and .release_record_tag == ""' "$work/ver-followup.json" >/dev/null ||
	fail "non-release follow-up commit must resolve to its SHA, got $(cat "$work/ver-followup.json")"
pass "resolve_version keeps non-release follow-up commits on main at their commit SHA"

(cd "$git_repo" && IMAGE_MODE=main SOURCE_REVISION="$init_sha" GITHUB_REPOSITORY="leptoskit/leptoskit" \
	bash "$resolve_script" >"$work/ver-init.json")
jq -e --arg sha "$init_sha" '.version_label == $sha and .release_record_tag == ""' "$work/ver-init.json" >/dev/null ||
	fail "plain commit must resolve to its SHA"
pass "resolve_version keeps plain commits at their commit SHA"

(cd "$git_repo" && IMAGE_MODE=main SOURCE_REVISION="$mismatch_sha" GITHUB_REPOSITORY="leptoskit/leptoskit" \
	bash "$resolve_script" >"$work/ver-mismatch.json")
jq -e --arg sha "$mismatch_sha" '.version_label == $sha and .release_record_tag == ""' "$work/ver-mismatch.json" >/dev/null ||
	fail "mismatched Cargo.toml must fall back to SHA, got $(cat "$work/ver-mismatch.json")"
pass "resolve_version refuses release record whose Cargo.toml version disagrees"

(cd "$git_repo" && IMAGE_MODE=release RELEASE_TAG="v0.5.2" SOURCE_REVISION="$release_sha" GITHUB_REPOSITORY="leptoskit/leptoskit" \
	bash "$resolve_script" >"$work/ver-relmode.json")
jq -e '.version_label == "v0.5.2" and .release_record_tag == "v0.5.2"' "$work/ver-relmode.json" >/dev/null ||
	fail "release mode must emit RELEASE_TAG"
pass "resolve_version emits RELEASE_TAG in release mode"

# =========================================================================
# 2. Fake GH + Docker registry fixture for immutable reuse & publish tests
# =========================================================================

bin="$work/bin"
mkdir -p "$bin"

cat >"$bin/gh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >>"${FIXTURE_STATE}/gh.log"
[ "${1:-}" = "api" ] || { echo "unexpected gh cmd: $*" >&2; exit 1; }
shift
endpoint=""
while [ "$#" -gt 0 ]; do
	case "$1" in
	--paginate) shift ;;
	repos/*) endpoint="$1"; shift ;;
	*) shift ;;
	esac
done
case "$endpoint" in
*"/actions/workflows/cloud-images.yml/runs"*)
	cat "${FIXTURE_STATE}/cloud_runs.json"
	;;
*"/actions/workflows/publish.yml/runs"*)
	cat "${FIXTURE_STATE}/publish_runs.json"
	;;
*"/actions/runs/"*"/jobs"*)
	rest="${endpoint#*/actions/runs/}"
	rid="${rest%%/jobs*}"
	cat "${FIXTURE_STATE}/jobs-${rid}.json"
	;;
*"/actions/runs/"*"/artifacts"*)
	rest="${endpoint#*/actions/runs/}"
	rid="${rest%%/artifacts*}"
	cat "${FIXTURE_STATE}/artifacts-${rid}.json"
	;;
*"/actions/artifacts/"*"/zip")
	rest="${endpoint#*/actions/artifacts/}"
	aid="${rest%%/zip*}"
	cat "${FIXTURE_STATE}/artifact-${aid}.zip"
	;;
*)
	echo "unexpected gh api endpoint: $endpoint" >&2
	exit 1
	;;
esac
EOF

cat >"$bin/docker" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >>"${FIXTURE_STATE}/docker.log"
[ "${1:-}" = "buildx" ] && [ "${2:-}" = "imagetools" ] || { echo "unexpected docker cmd: $*" >&2; exit 1; }
sub="${3:-}"
shift 3

case "$sub" in
inspect)
	ref="$1"
	shift
	mode="${1:-}"
	# Reject any unexpected mutable tag lookup when FORBID_TAG_INSPECT=1
	if [ "${FORBID_TAG_INSPECT:-0}" = "1" ] && [[ "$ref" != *"@sha256:"* ]]; then
		echo "FORBIDDEN mutable tag inspect: $ref" >&2
		exit 99
	fi
	key="$(printf '%s' "$ref" | tr '/:@' '___')"
	if [ "$mode" = "--raw" ]; then
		if [ -f "${FIXTURE_STATE}/err_${key}" ]; then
			cat "${FIXTURE_STATE}/err_${key}" >&2
			exit 1
		fi
		if [ ! -f "${FIXTURE_STATE}/raw_${key}" ]; then
			echo "ERROR: ${ref}: not found (MANIFEST_UNKNOWN)" >&2
			exit 1
		fi
		cat "${FIXTURE_STATE}/raw_${key}"
	elif [ "$mode" = "--format" ]; then
		if [ ! -f "${FIXTURE_STATE}/labels_${key}" ]; then
			echo "ERROR: no labels for ${ref}" >&2
			exit 1
		fi
		cat "${FIXTURE_STATE}/labels_${key}"
	else
		echo "unexpected inspect mode: $mode" >&2
		exit 1
	fi
	;;
create)
	tags=()
	sources=()
	while [ "$#" -gt 0 ]; do
		case "$1" in
		--tag)
			tags+=("$2")
			shift 2
			;;
		*)
			sources+=("$1")
			shift
			;;
		esac
	done
	printf 'CREATE tags=[%s] sources=[%s]\n' "${tags[*]}" "${sources[*]}" >>"${FIXTURE_STATE}/creates.log"
	# Build the target index from source(s)
	out_file="${FIXTURE_STATE}/tmp_created.json"
	if [ "${#sources[@]}" -eq 1 ]; then
		src_key="$(printf '%s' "${sources[0]}" | tr '/:@' '___')"
		if [ "${MUTATE_CREATED_CHILD:-0}" = "1" ]; then
			jq '.manifests[0].digest = "sha256:9999999999999999999999999999999999999999999999999999999999999999"' \
				"${FIXTURE_STATE}/raw_${src_key}" >"$out_file"
		else
			cp "${FIXTURE_STATE}/raw_${src_key}" "$out_file"
		fi
	else
		manifests="[]"
		for src in "${sources[@]}"; do
			src_key="$(printf '%s' "$src" | tr '/:@' '___')"
			arch="$(cat "${FIXTURE_STATE}/arch_${src_key}")"
			dig="${src#*@}"
			manifests="$(jq -c --arg arch "$arch" --arg dig "$dig" \
				'. + [{mediaType:"application/vnd.oci.image.manifest.v1+json",digest:$dig,platform:{os:"linux",architecture:$arch}}]' \
				<<<"$manifests")"
		done
		jq -cn --argjson m "$manifests" \
			'{schemaVersion:2,mediaType:"application/vnd.oci.image.index.v1+json",manifests:$m}' >"$out_file"
	fi
	for t in "${tags[@]}"; do
		t_key="$(printf '%s' "$t" | tr '/:@' '___')"
		cp "$out_file" "${FIXTURE_STATE}/raw_${t_key}"
	done
	;;
*)
	echo "unexpected imagetools subcommand: $sub" >&2
	exit 1
	;;
esac
EOF
chmod +x "$bin/gh" "$bin/docker"

IMAGE_NAMES=(
	leptoskit-cloud-control
	leptoskit-cloud-worker
	leptoskit-cloud-builder
	leptoskit-cloud-notifications
)

make_zip_artifact() {
	local dest_zip="$1" filename="$2" content="$3"
	local staging="$work/zip-stage"
	rm -rf "$staging"
	mkdir -p "$staging"
	printf '%s\n' "$content" >"$staging/$filename"
	(cd "$staging" && zip -q "$dest_zip" "$filename")
}

build_full_state() {
	local state="$1" sha="$2" ver_label="$3" src_label="${4:-https://github.com/leptoskit/leptoskit}"
	rm -rf "$state"
	mkdir -p "$state"
	: >"$state/gh.log"
	: >"$state/docker.log"
	: >"$state/creates.log"
	echo '{"workflow_runs":[]}' >"$state/publish_runs.json"

	cat >"$state/cloud_runs.json" <<EOF
{
  "workflow_runs": [
    {
      "id": 50001,
      "event": "push",
      "head_branch": "main",
      "head_sha": "${sha}",
      "status": "completed",
      "conclusion": "success",
      "created_at": "2026-12-14T02:18:12Z",
      "repository": {"full_name": "leptoskit/leptoskit"},
      "head_repository": {"full_name": "leptoskit/leptoskit"}
    }
  ]
}
EOF
	cat >"$state/jobs-50001.json" <<'EOF'
{
  "jobs": [
    {"name": "verify publication trust", "conclusion": "success"},
    {"name": "Build leptoskit-cloud-control (amd64)", "conclusion": "success"},
    {"name": "Build leptoskit-cloud-control (arm64)", "conclusion": "success"},
    {"name": "collect published digests", "conclusion": "success"}
  ]
}
EOF

	local artifacts_json="[]"
	local aid=100 idx=0
	for name in "${IMAGE_NAMES[@]}"; do
		idx=$((idx + 1))
		aid=$((aid + 1))
		local image="ghcr.io/leptoskit/leptoskit/${name}"
		local amd_dig arm_dig
		amd_dig="sha256:$(printf "%02x" "$idx")$(printf 'a%.0s' {1..62})"
		arm_dig="sha256:$(printf "%02x" "$idx")$(printf 'b%.0s' {1..62})"

		local raw_file="$state/idx_${name}.json"
		jq -cn --arg amd "$amd_dig" --arg arm "$arm_dig" --arg n "$name" '{
			schemaVersion: 2,
			mediaType: "application/vnd.oci.image.index.v1+json",
			annotations: {"test.image": $n},
			manifests: [
				{mediaType: "application/vnd.oci.image.manifest.v1+json", digest: $amd, platform: {os: "linux", architecture: "amd64"}},
				{mediaType: "application/vnd.oci.image.manifest.v1+json", digest: $arm, platform: {os: "linux", architecture: "arm64"}}
			]
		}' >"$raw_file"
		local idx_dig
		idx_dig="sha256:$(sha256_file "$raw_file")"

		local idx_key amd_key arm_key
		idx_key="$(printf '%s' "${image}@${idx_dig}" | tr '/:@' '___')"
		amd_key="$(printf '%s' "${image}@${amd_dig}" | tr '/:@' '___')"
		arm_key="$(printf '%s' "${image}@${arm_dig}" | tr '/:@' '___')"

		cp "$raw_file" "$state/raw_${idx_key}"
		printf '{"schemaVersion":2,"mediaType":"application/vnd.oci.image.manifest.v1+json"}\n' >"$state/raw_${amd_key}"
		printf '{"schemaVersion":2,"mediaType":"application/vnd.oci.image.manifest.v1+json"}\n' >"$state/raw_${arm_key}"
		printf 'amd64\n' >"$state/arch_${amd_key}"
		printf 'arm64\n' >"$state/arch_${arm_key}"

		local labels_json
		labels_json="$(jq -cn --arg r "$sha" --arg v "$ver_label" --arg s "$src_label" '{
			"org.opencontainers.image.revision": $r,
			"org.opencontainers.image.version": $v,
			"org.opencontainers.image.source": $s
		}')"
		printf '%s\n' "$labels_json" >"$state/labels_${amd_key}"
		printf '%s\n' "$labels_json" >"$state/labels_${arm_key}"

		make_zip_artifact "$state/artifact-${aid}.zip" "${name}.digest.txt" "${image}@${idx_dig}"
		artifacts_json="$(jq -c --argjson id "$aid" --arg n "${name}-digest" \
			'. + [{id: $id, name: $n, expired: false}]' <<<"$artifacts_json")"
		printf '%s\n' "$idx_dig" >"$state/expected_${name}.digest"
		printf '%s\n' "$amd_dig" >"$state/expected_${name}-amd64.digest"
		printf '%s\n' "$arm_dig" >"$state/expected_${name}-arm64.digest"
	done
	jq -cn --argjson arts "$artifacts_json" '{artifacts: $arts}' >"$state/artifacts-50001.json"
}

run_reuse() {
	local state="$1" out_json="$2"
	shift 2
	env PATH="$bin:$PATH" FIXTURE_STATE="$state" FORBID_TAG_INSPECT=1 \
		GITHUB_REPOSITORY="leptoskit/leptoskit" TRUSTED_REPOSITORY="leptoskit/leptoskit" \
		SOURCE_REVISION="$release_sha" EXPECTED_VERSION_LABEL="v0.5.2" \
		EXPECTED_ARCHES="amd64 arm64" CURRENT_RUN_ID="99999" \
		OUTPUT_JSON="$out_json" "$@" bash "$reuse_script"
}

# --- Positive: full trusted multi-arch reuse with zero mutable tag lookups ---
ok_state="$work/state-ok"
build_full_state "$ok_state" "$release_sha" "v0.5.2"
expect_success "find_reusable verifies trusted main run across all 4 images x 2 platforms with zero tag lookups" \
	run_reuse "$ok_state" "$work/ok.json"
jq -e \
	--arg c "$(cat "$ok_state/expected_leptoskit-cloud-control.digest")" \
	--arg w "$(cat "$ok_state/expected_leptoskit-cloud-worker.digest")" \
	--arg b "$(cat "$ok_state/expected_leptoskit-cloud-builder.digest")" \
	--arg n "$(cat "$ok_state/expected_leptoskit-cloud-notifications.digest")" '
	.reusable == true
	and .provenance_run_id == "50001"
	and .provenance_workflow == "cloud-images.yml"
	and .control_digest == $c
	and .worker_digest == $w
	and .builder_digest == $b
	and .notifications_digest == $n
' "$work/ok.json" >/dev/null || fail "unexpected ok.json: $(cat "$work/ok.json")"
pass "find_reusable emits exact immutable digests and provenance run id"

# --- Positive: prior trusted publish.yml run provenance ---
pub_prov_state="$work/state-pub-prov"
build_full_state "$pub_prov_state" "$release_sha" "v0.5.2"
echo '{"workflow_runs":[]}' >"$pub_prov_state/cloud_runs.json"
cat >"$pub_prov_state/publish_runs.json" <<EOF
{
  "workflow_runs": [
    {
      "id": 60001,
      "event": "workflow_dispatch",
      "head_branch": "v0.5.2",
      "head_sha": "${release_sha}",
      "status": "completed",
      "conclusion": "failure",
      "created_at": "2026-12-14T03:00:00Z",
      "repository": {"full_name": "leptoskit/leptoskit"},
      "head_repository": {"full_name": "leptoskit/leptoskit"}
    }
  ]
}
EOF
cat >"$pub_prov_state/jobs-60001.json" <<'EOF'
{
  "jobs": [
    {"name": "build cloud release images / verify publication trust", "conclusion": "success"},
    {"name": "build cloud release images / collect published digests", "conclusion": "success"},
    {"name": "dispatch the cloud production rollout", "conclusion": "failure"}
  ]
}
EOF
cp "$pub_prov_state/artifacts-50001.json" "$pub_prov_state/artifacts-60001.json"
expect_success "find_reusable accepts trusted prior publish.yml run when cloud-images succeeded" \
	run_reuse "$pub_prov_state" "$work/pub-prov.json"
jq -e '.reusable == true and .provenance_run_id == "60001" and .provenance_workflow == "publish.yml"' "$work/pub-prov.json" >/dev/null ||
	fail "expected publish.yml provenance reuse, got $(cat "$work/pub-prov.json")"
pass "find_reusable returns publish.yml provenance cleanly"

# --- Negative gate helper: checks BOTH safe fallback (REQUIRE_REUSE=0) AND hard fail (REQUIRE_REUSE=1) ---
expect_reuse_rejected() {
	local name="$1" state="$2" expected_reason="$3"
	shift 3
	local fallback_json
	fallback_json="$work/fallback-$(printf '%s' "$name" | tr -cd '[:alnum:]').json"
	expect_success "$name falls back safely (exit 0, reusable=false)" \
		run_reuse "$state" "$fallback_json" "$@"
	jq -e --arg r "$expected_reason" '.reusable == false and (.reason | contains($r))' "$fallback_json" >/dev/null ||
		fail "$name fallback JSON mismatch: $(cat "$fallback_json"), expected reason containing '$expected_reason'"
	expect_failure "$name fails closed when REQUIRE_REUSE=1" "$expected_reason" \
		run_reuse "$state" "$work/strict.json" env REQUIRE_REUSE=1 "$@"
}

# Negative 1: untrusted event (pull_request / pull_request_target)
pr_state="$work/state-pr"
build_full_state "$pr_state" "$release_sha" "v0.5.2"
jq '.workflow_runs[0].event = "pull_request_target"' "$pr_state/cloud_runs.json" >"$pr_state/cloud_runs.json.tmp"
mv "$pr_state/cloud_runs.json.tmp" "$pr_state/cloud_runs.json"
expect_reuse_rejected "untrusted pull_request_target event" "$pr_state" "no completed trusted workflow run"

# Negative 2: fork head_repository
fork_state="$work/state-fork"
build_full_state "$fork_state" "$release_sha" "v0.5.2"
jq '.workflow_runs[0].head_repository.full_name = "attacker/leptoskit"' "$fork_state/cloud_runs.json" >"$fork_state/cloud_runs.json.tmp"
mv "$fork_state/cloud_runs.json.tmp" "$fork_state/cloud_runs.json"
expect_reuse_rejected "fork head_repository" "$fork_state" "no completed trusted workflow run"

# Negative 3: non-main branch on cloud-images.yml
branch_state="$work/state-branch"
build_full_state "$branch_state" "$release_sha" "v0.5.2"
jq '.workflow_runs[0].head_branch = "feat/untrusted"' "$branch_state/cloud_runs.json" >"$branch_state/cloud_runs.json.tmp"
mv "$branch_state/cloud_runs.json.tmp" "$branch_state/cloud_runs.json"
expect_reuse_rejected "non-main branch cloud-images run" "$branch_state" "no completed trusted workflow run"

# Negative 4: failed job in prior run
failed_job_state="$work/state-failed-job"
build_full_state "$failed_job_state" "$release_sha" "v0.5.2"
jq '.jobs[1].conclusion = "failure"' "$failed_job_state/jobs-50001.json" >"$failed_job_state/jobs-50001.json.tmp"
mv "$failed_job_state/jobs-50001.json.tmp" "$failed_job_state/jobs-50001.json"
expect_reuse_rejected "prior run with failed job" "$failed_job_state" "did not all succeed"

# Negative 5: missing/expired 4th artifact (only 3 of 4 images)
missing_art_state="$work/state-missing-art"
build_full_state "$missing_art_state" "$release_sha" "v0.5.2"
jq '.artifacts[3].expired = true' "$missing_art_state/artifacts-50001.json" >"$missing_art_state/artifacts-50001.json.tmp"
mv "$missing_art_state/artifacts-50001.json.tmp" "$missing_art_state/artifacts-50001.json"
expect_reuse_rejected "expired notifications artifact (3/4 images)" "$missing_art_state" "missing non-expired artifact leptoskit-cloud-notifications-digest"

# Negative 6: duplicate digest across two images
dup_state="$work/state-dup"
build_full_state "$dup_state" "$release_sha" "v0.5.2"
ctrl_dig="$(cat "$dup_state/expected_leptoskit-cloud-control.digest")"
make_zip_artifact "$dup_state/artifact-102.zip" "leptoskit-cloud-worker.digest.txt" "ghcr.io/leptoskit/leptoskit/leptoskit-cloud-worker@${ctrl_dig}"
expect_reuse_rejected "duplicate digest across control and worker" "$dup_state" "duplicates digest"

# Negative 7: single-arch manifest (missing linux/arm64)
single_arch_state="$work/state-single-arch"
build_full_state "$single_arch_state" "$release_sha" "v0.5.2"
ctrl_amd="$(cat "$single_arch_state/expected_leptoskit-cloud-control-amd64.digest")"
jq -cn --arg amd "$ctrl_amd" '{
	schemaVersion: 2,
	mediaType: "application/vnd.oci.image.index.v1+json",
	manifests: [{mediaType: "application/vnd.oci.image.manifest.v1+json", digest: $amd, platform: {os: "linux", architecture: "amd64"}}]
}' >"$single_arch_state/single.json"
single_dig="sha256:$(sha256_file "$single_arch_state/single.json")"
single_key="$(printf '%s' "ghcr.io/leptoskit/leptoskit/leptoskit-cloud-control@${single_dig}" | tr '/:@' '___')"
cp "$single_arch_state/single.json" "$single_arch_state/raw_${single_key}"
make_zip_artifact "$single_arch_state/artifact-101.zip" "leptoskit-cloud-control.digest.txt" "ghcr.io/leptoskit/leptoskit/leptoskit-cloud-control@${single_dig}"
expect_reuse_rejected "single-arch manifest missing arm64" "$single_arch_state" "publishes [amd64], expected [amd64 arm64]"

# Negative 8: raw manifest hash mismatch
bad_hash_state="$work/state-bad-hash"
build_full_state "$bad_hash_state" "$release_sha" "v0.5.2"
ctrl_key="$(printf '%s' "ghcr.io/leptoskit/leptoskit/leptoskit-cloud-control@$(cat "$bad_hash_state/expected_leptoskit-cloud-control.digest")" | tr '/:@' '___')"
printf 'tampered' >>"$bad_hash_state/raw_${ctrl_key}"
expect_reuse_rejected "raw manifest SHA-256 mismatch" "$bad_hash_state" "raw manifest hashed to"

# Negative 9: wrong revision label on arm64
bad_rev_state="$work/state-bad-rev"
build_full_state "$bad_rev_state" "$release_sha" "v0.5.2"
arm_key="$(printf '%s' "ghcr.io/leptoskit/leptoskit/leptoskit-cloud-control@$(cat "$bad_rev_state/expected_leptoskit-cloud-control-arm64.digest")" | tr '/:@' '___')"
jq '."org.opencontainers.image.revision" = "0000000000000000000000000000000000000000"' "$bad_rev_state/labels_${arm_key}" >"$bad_rev_state/labels_${arm_key}.tmp"
mv "$bad_rev_state/labels_${arm_key}.tmp" "$bad_rev_state/labels_${arm_key}"
expect_reuse_rejected "wrong revision label on arm64" "$bad_rev_state" "revision label is"

# Negative 10: differing OCI version label (SHA instead of v0.5.2 in release mode)
diff_ver_state="$work/state-diff-ver"
build_full_state "$diff_ver_state" "$release_sha" "$release_sha"
expect_reuse_rejected "differing OCI version label (SHA vs v0.5.2)" "$diff_ver_state" "version label is"

# Negative 11: wrong OCI source label
bad_src_state="$work/state-bad-src"
build_full_state "$bad_src_state" "$release_sha" "v0.5.2" "https://github.com/attacker/leptoskit"
expect_reuse_rejected "wrong OCI source label" "$bad_src_state" "source label is"

# =========================================================================
# 3. Consolidated manifest publishing (`cloud_images_publish_manifests.sh`)
# =========================================================================

pub_reuse_state="$work/state-pub-reuse"
build_full_state "$pub_reuse_state" "$release_sha" "v0.5.2"
pub_out="$work/pub-reuse.out"
: >"$pub_out"
expect_success "publish_manifests tags all 4 release images from verified immutable digests" \
	env PATH="$bin:$PATH" FIXTURE_STATE="$pub_reuse_state" \
	GITHUB_REPOSITORY="leptoskit/leptoskit" IMAGE_MODE="release" \
	SOURCE_REVISION="$release_sha" RELEASE_TAG="v0.5.2" VERSION_LABEL="v0.5.2" \
	EXPECTED_ARCHES="amd64 arm64" REUSE_VERIFIED_DIGESTS="true" \
	REUSED_CONTROL_DIGEST="$(cat "$pub_reuse_state/expected_leptoskit-cloud-control.digest")" \
	REUSED_WORKER_DIGEST="$(cat "$pub_reuse_state/expected_leptoskit-cloud-worker.digest")" \
	REUSED_BUILDER_DIGEST="$(cat "$pub_reuse_state/expected_leptoskit-cloud-builder.digest")" \
	REUSED_NOTIFICATIONS_DIGEST="$(cat "$pub_reuse_state/expected_leptoskit-cloud-notifications.digest")" \
	PUBLISHED_DIGESTS_DIR="$work/pub-reuse-pins" GITHUB_OUTPUT="$pub_out" \
	bash "$publish_script"
[ "$(wc -l <"$pub_reuse_state/creates.log" | tr -d ' ')" = "4" ] ||
	fail "expected 4 imagetools create calls for fresh release tag, got $(cat "$pub_reuse_state/creates.log")"
grep -Fq "control_digest=$(cat "$pub_reuse_state/expected_leptoskit-cloud-control.digest")" "$pub_out" ||
	fail "missing control_digest output"
pass "publish_manifests emits exact verified digests and pins on reuse"

# Second run when :v0.5.2 already exists must reuse WITHOUT calling imagetools create
: >"$pub_reuse_state/creates.log"
expect_success "publish_manifests reuses existing valid release tag without overwriting" \
	env PATH="$bin:$PATH" FIXTURE_STATE="$pub_reuse_state" \
	GITHUB_REPOSITORY="leptoskit/leptoskit" IMAGE_MODE="release" \
	SOURCE_REVISION="$release_sha" RELEASE_TAG="v0.5.2" VERSION_LABEL="v0.5.2" \
	EXPECTED_ARCHES="amd64 arm64" REUSE_VERIFIED_DIGESTS="true" \
	REUSED_CONTROL_DIGEST="$(cat "$pub_reuse_state/expected_leptoskit-cloud-control.digest")" \
	REUSED_WORKER_DIGEST="$(cat "$pub_reuse_state/expected_leptoskit-cloud-worker.digest")" \
	REUSED_BUILDER_DIGEST="$(cat "$pub_reuse_state/expected_leptoskit-cloud-builder.digest")" \
	REUSED_NOTIFICATIONS_DIGEST="$(cat "$pub_reuse_state/expected_leptoskit-cloud-notifications.digest")" \
	PUBLISHED_DIGESTS_DIR="$work/pub-reuse-pins-2" GITHUB_OUTPUT="$work/pub-reuse-2.out" \
	bash "$publish_script"
[ ! -s "$pub_reuse_state/creates.log" ] ||
	fail "existing valid release tag must not trigger imagetools create"
pass "publish_manifests skips imagetools create when release tag already matches"

# Negative: mutated child platform digest during create fails closed (even if labels match)
mut_state="$work/state-mut"
build_full_state "$mut_state" "$release_sha" "v0.5.2"
mut_child_key="$(printf '%s' "ghcr.io/leptoskit/leptoskit/leptoskit-cloud-control@sha256:9999999999999999999999999999999999999999999999999999999999999999" | tr '/:@' '___')"
orig_amd_key="$(printf '%s' "ghcr.io/leptoskit/leptoskit/leptoskit-cloud-control@$(cat "$mut_state/expected_leptoskit-cloud-control-amd64.digest")" | tr '/:@' '___')"
cp "$mut_state/labels_${orig_amd_key}" "$mut_state/labels_${mut_child_key}"
expect_failure "publish_manifests fails closed if tagged index alters child platform digests" "platform digests" \
	env PATH="$bin:$PATH" FIXTURE_STATE="$mut_state" MUTATE_CREATED_CHILD=1 \
	GITHUB_REPOSITORY="leptoskit/leptoskit" IMAGE_MODE="release" \
	SOURCE_REVISION="$release_sha" RELEASE_TAG="v0.5.2" VERSION_LABEL="v0.5.2" \
	EXPECTED_ARCHES="amd64 arm64" REUSE_VERIFIED_DIGESTS="true" \
	REUSED_CONTROL_DIGEST="$(cat "$mut_state/expected_leptoskit-cloud-control.digest")" \
	REUSED_WORKER_DIGEST="$(cat "$mut_state/expected_leptoskit-cloud-worker.digest")" \
	REUSED_BUILDER_DIGEST="$(cat "$mut_state/expected_leptoskit-cloud-builder.digest")" \
	REUSED_NOTIFICATIONS_DIGEST="$(cat "$mut_state/expected_leptoskit-cloud-notifications.digest")" \
	PUBLISHED_DIGESTS_DIR="$work/pub-mut-pins" \
	bash "$publish_script"

# Negative: transient 503 error must NOT be treated as 404 to overwrite
err503_state="$work/state-503"
build_full_state "$err503_state" "$release_sha" "v0.5.2"
tag_key="$(printf '%s' "ghcr.io/leptoskit/leptoskit/leptoskit-cloud-control:v0.5.2" | tr '/:@' '___')"
printf 'ERROR: 503 Service Unavailable\n' >"$err503_state/err_${tag_key}"
expect_failure "publish_manifests refuses to treat HTTP 503 as manifest absent" "Cannot read" \
	env PATH="$bin:$PATH" FIXTURE_STATE="$err503_state" \
	GITHUB_REPOSITORY="leptoskit/leptoskit" IMAGE_MODE="release" \
	SOURCE_REVISION="$release_sha" RELEASE_TAG="v0.5.2" VERSION_LABEL="v0.5.2" \
	EXPECTED_ARCHES="amd64 arm64" REUSE_VERIFIED_DIGESTS="true" \
	REUSED_CONTROL_DIGEST="$(cat "$err503_state/expected_leptoskit-cloud-control.digest")" \
	REUSED_WORKER_DIGEST="$(cat "$err503_state/expected_leptoskit-cloud-worker.digest")" \
	REUSED_BUILDER_DIGEST="$(cat "$err503_state/expected_leptoskit-cloud-builder.digest")" \
	REUSED_NOTIFICATIONS_DIGEST="$(cat "$err503_state/expected_leptoskit-cloud-notifications.digest")" \
	PUBLISHED_DIGESTS_DIR="$work/pub-503-pins" \
	bash "$publish_script"
[ ! -s "$err503_state/creates.log" ] || fail "503 error must never trigger imagetools create"
pass "publish_manifests never overwrites on transient registry 503"

# Positive: fallback build path (REUSE_VERIFIED_DIGESTS=false) merges 8 arch digests in 1 runner
build_state="$work/state-build"
build_full_state "$build_state" "$release_sha" "v0.5.2"
arch_dir="$work/built-arches"
mkdir -p "$arch_dir"
for name in "${IMAGE_NAMES[@]}"; do
	cp "$build_state/expected_${name}-amd64.digest" "$arch_dir/${name}-amd64.digest"
	cp "$build_state/expected_${name}-arm64.digest" "$arch_dir/${name}-arm64.digest"
done
expect_success "publish_manifests fallback merges all 4x2 freshly built arch digests in one runner" \
	env PATH="$bin:$PATH" FIXTURE_STATE="$build_state" \
	GITHUB_REPOSITORY="leptoskit/leptoskit" IMAGE_MODE="main" \
	SOURCE_REVISION="$release_sha" VERSION_LABEL="v0.5.2" \
	EXPECTED_ARCHES="amd64 arm64" REUSE_VERIFIED_DIGESTS="false" \
	ARCH_DIGESTS_DIR="$arch_dir" PUBLISHED_DIGESTS_DIR="$work/pub-build-pins" \
	GITHUB_OUTPUT="$work/pub-build.out" \
	bash "$publish_script"
[ "$(wc -l <"$build_state/creates.log" | tr -d ' ')" = "4" ] ||
	fail "expected 4 imagetools create calls in build fallback mode"
pass "publish_manifests fallback produces all 4 multi-arch manifests cleanly"

# =========================================================================
# 4. Workflow invariants and static checks
# =========================================================================

grep -Fq "if: needs.guard.outputs.reuse != 'true'" "$cloud_workflow" ||
	fail "cloud-images.yml images job must skip on verified reuse"
grep -Fq "VERSION_LABEL: \${{ needs.guard.outputs.version_label }}" "$cloud_workflow" ||
	fail "cloud-images.yml images job must use resolved version_label"
if grep -Eq '^  merge:' "$cloud_workflow"; then
	fail "cloud-images.yml should consolidate merge into single digests runner"
fi
grep -Fq "actions: read" "$publish_workflow" ||
	fail "publish.yml cloud-images caller must pass actions: read"
pass "cloud-images.yml and publish.yml maintain reuse and single-runner invariants"

if command -v shellcheck >/dev/null 2>&1; then
	shellcheck "$resolve_script" "$reuse_script" "$publish_script" "${BASH_SOURCE[0]}" ||
		fail "shellcheck rejected cloud image reuse scripts"
	pass "shellcheck accepts cloud image reuse scripts"
fi

if command -v actionlint >/dev/null 2>&1; then
	(cd "$root" && actionlint .github/workflows/cloud-images.yml .github/workflows/publish.yml) ||
		fail "actionlint rejected cloud-images.yml or publish.yml"
	pass "actionlint accepts cloud-images.yml and publish.yml"
fi

if command -v zizmor >/dev/null 2>&1; then
	(cd "$root" && zizmor --no-online-audits --no-progress .github) ||
		fail "zizmor rejected .github"
	pass "zizmor accepts .github"
fi

printf '\n%d cloud image reuse tests passed\n' "$passed"
