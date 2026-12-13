#!/usr/bin/env bash
# shellcheck disable=SC2016 # Markdown backticks are literal and bash -c expands its own variables.
# Fixtures for the cloud release orchestration. Nothing here reaches GitHub, a
# registry, a cluster, or 1Password: every external command is a stub whose
# answers the case controls. The protected workflow's three dependencies
# (`cloud-images.yml`, `with_cloud_release_secrets.sh`, and
# `deploy_cloud_release.sh`) are represented by temporary doubles only.
#
# Run with:
#
#   bash setup/scripts/tests/test_cloud_release.sh
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/cloud-release-tests.XXXXXX")"
trap 'rm -rf "$work"' EXIT

bin="$work/bin"
fixtures="$work/fixtures"
mkdir -p "$bin" "$fixtures"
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
	local output
	if ! output="$("$@" 2>&1)"; then
		fail "$name exited non-zero: $output"
	fi
	pass "$name"
}

expect_failure() {
	local name="$1" pattern="$2"
	shift 2
	local output status
	set +e
	output="$("$@" 2>&1)"
	status=$?
	set -e
	[ "$status" -ne 0 ] || fail "$name should have failed: $output"
	case "$output" in
	*"$pattern"*) ;;
	*) fail "$name failed with '$output', expected '$pattern'" ;;
	esac
	pass "$name"
}

assert_contains() {
	local file="$1" pattern="$2" name="$3"
	grep -Fq -- "$pattern" "$file" || fail "$name: $file does not contain '$pattern'"
}

sha256_file() {
	if command -v sha256sum >/dev/null 2>&1; then
		sha256sum "$1" | awk '{print $1}'
	else
		shasum -a 256 "$1" | awk '{print $1}'
	fi
}

digest_a="sha256:$(printf 'a%.0s' {1..64})"
digest_b="sha256:$(printf 'b%.0s' {1..64})"
digest_c="sha256:$(printf 'c%.0s' {1..64})"
digest_d="sha256:$(printf 'd%.0s' {1..64})"
release_sha="0123456789abcdef0123456789abcdef01234567"

export GITHUB_REPOSITORY="leptoskit/leptoskit"
export RELEASE_TAG="v0.4.0"
export RELEASE_SHA="$release_sha"
export CONTROL_DIGEST="$digest_a"
export WORKER_DIGEST="$digest_b"
export BUILDER_DIGEST="$digest_c"
export NOTIFICATIONS_DIGEST="$digest_d"

preflight="$root/setup/scripts/cloud_release_preflight.sh"
dispatch="$root/setup/scripts/dispatch_cloud_release.sh"
install="$root/setup/scripts/install_cloud_release_tools.sh"
public_tag_filter="$root/setup/scripts/release_record_public_tag.jq"

# --- source preflight ----------------------------------------------------

# Commits in the fixtures need an identity, but they must not make the
# project repository's identity or signing configuration part of the test.
fixture_commit() {
	local directory="$1"
	shift
	git -C "$directory" -c user.email="fixture@example.invalid" -c user.name="fixture" commit "$@"
}

make_repo() {
	local directory="$1"
	mkdir -p "$directory/.monochange/releases/abc"
	cat >"$directory/Cargo.toml" <<'EOF'
[workspace.package]
version = "0.4.0"
EOF
	cat >"$directory/.monochange/releases/abc/release.json" <<'EOF'
{
  "kind": "monochange.releaseRecord",
  "version": null,
  "provider": {"owner": "leptoskit", "repo": "leptoskit"},
  "release_targets": [
    {"tag": false, "release": false, "version": "0.3.1", "tag_name": "leptoskit_canvist/v0.3.1"},
    {"tag": true, "release": true, "version": "0.4.0", "tag_name": "v0.4.0"}
  ]
}
EOF
	git -C "$directory" init -q -b main
	git -C "$directory" add -A
	fixture_commit "$directory" -qm release
	git -C "$directory" tag v0.4.0
	git -C "$directory" update-ref refs/remotes/origin/main HEAD
}

repo="$work/repo"
make_repo "$repo"
source_sha="$(git -C "$repo" rev-parse HEAD)"

expect_success "source preflight accepts a committed multi-target release record" \
	env RELEASE_SHA="$source_sha" CLOUD_RELEASE_MAIN_REF=origin/main \
	bash -c "cd '$repo' && bash '$preflight' --source-only"

expect_failure "source preflight rejects a malformed tag" "not a canonical" \
	env RELEASE_TAG="0.4.0" bash -c "cd '$repo' && bash '$preflight' --source-only"

expect_failure "source preflight rejects a missing tag" "is not present" \
	env RELEASE_TAG="v0.4.1" bash -c "cd '$repo' && bash '$preflight' --source-only"

expect_failure "source preflight rejects a tag at another commit" "names" \
	env RELEASE_SHA="fedcba9876543210fedcba9876543210fedcba98" \
	bash -c "cd '$repo' && bash '$preflight' --source-only"

side="$work/side"
make_repo "$side"
git -C "$side" checkout -q -b side
fixture_commit "$side" -q --allow-empty -m "not on main"
git -C "$side" tag -f v0.4.0
side_sha="$(git -C "$side" rev-parse HEAD)"
expect_failure "source preflight rejects a tag outside main" "is not on origin/main" \
	env RELEASE_SHA="$side_sha" bash -c "cd '$side' && bash '$preflight' --source-only"

handmade="$work/handmade"
make_repo "$handmade"
git -C "$handmade" rm -q .monochange/releases/abc/release.json
fixture_commit "$handmade" -qm "no release record"
git -C "$handmade" tag -f v0.4.0
git -C "$handmade" update-ref refs/remotes/origin/main HEAD
handmade_sha="$(git -C "$handmade" rev-parse HEAD)"
expect_failure "source preflight rejects a hand-made tag" "no release record" \
	env RELEASE_SHA="$handmade_sha" bash -c "cd '$handmade' && bash '$preflight' --source-only"

versioned="$work/versioned"
make_repo "$versioned"
cat >"$versioned/Cargo.toml" <<'EOF'
[workspace.package]
version = "0.3.0"
EOF
fixture_commit "$versioned" -qam "older workspace version"
git -C "$versioned" tag -f v0.4.0
git -C "$versioned" update-ref refs/remotes/origin/main HEAD
versioned_sha="$(git -C "$versioned" rev-parse HEAD)"
expect_failure "source preflight rejects a workspace version mismatch" "declares 0.3.0" \
	env RELEASE_SHA="$versioned_sha" bash -c "cd '$versioned' && bash '$preflight' --source-only"

# --- public preflight ----------------------------------------------------

cat >"$bin/gh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
case "$*" in
*"releases/tags/"*) cat "$GH_FIXTURES/release.json" ;;
*"releases?per_page=100"*) cat "$GH_FIXTURES/releases.json" ;;
*)
	echo "unexpected gh invocation: $*" >&2
	exit 1
	;;
esac
EOF
chmod +x "$bin/gh"
export GH_FIXTURES="$fixtures"

echo '{"tag_name":"v0.4.0","draft":false,"prerelease":false}' >"$fixtures/release.json"
cat >"$fixtures/releases.json" <<'EOF'
[{"tag_name":"v0.3.0","draft":false,"prerelease":false}]
[{"tag_name":"v0.4.0","draft":false,"prerelease":false},{"tag_name":"v0.5.0-rc.1","draft":false,"prerelease":true}]
EOF
expect_success "public preflight accepts the newest stable release" \
	env PATH="$bin:$PATH" bash "$preflight" --public-only

echo '{"tag_name":"v0.10.0","draft":false,"prerelease":false}' >"$fixtures/release.json"
cat >"$fixtures/releases.json" <<'EOF'
[{"tag_name":"v0.9.0","draft":false,"prerelease":false}]
[{"tag_name":"v0.10.0","draft":false,"prerelease":false},{"tag_name":"v0.11.0-rc.1","draft":false,"prerelease":true}]
EOF
expect_success "public preflight compares semver numerically" \
	env PATH="$bin:$PATH" RELEASE_TAG="v0.10.0" bash "$preflight" --public-only

echo '{"tag_name":"v0.4.0","draft":false,"prerelease":false}' >"$fixtures/release.json"
cat >"$fixtures/releases.json" <<'EOF'
[{"tag_name":"v0.4.0","draft":false,"prerelease":false}]
[{"tag_name":"v0.5.0","draft":false,"prerelease":false}]
EOF
expect_failure "public preflight refuses a stale retry" "stale rollout" \
	env PATH="$bin:$PATH" bash "$preflight" --public-only

cat >"$fixtures/releases.json" <<'EOF'
[{"tag_name":"v0.4.0","draft":false,"prerelease":false}]
EOF
echo '{"tag_name":"v0.4.0","draft":true,"prerelease":false}' >"$fixtures/release.json"
expect_failure "public preflight refuses a draft release" "draft" \
	env PATH="$bin:$PATH" bash "$preflight" --public-only

echo '{"tag_name":"v0.4.0","draft":false,"prerelease":true}' >"$fixtures/release.json"
expect_failure "public preflight refuses a prerelease" "prerelease" \
	env PATH="$bin:$PATH" bash "$preflight" --public-only

cat >"$fixtures/releases.json" <<'EOF'
[{"tag_name":"v0.4.0-rc.1","draft":false,"prerelease":true}]
EOF
echo '{"tag_name":"v0.4.0","draft":false,"prerelease":false}' >"$fixtures/release.json"
expect_failure "public preflight refuses a repository without a stable release" "no stable" \
	env PATH="$bin:$PATH" bash "$preflight" --public-only

cat >"$fixtures/releases.json" <<'EOF'
[{"tag_name":"v0.3.0","draft":false,"prerelease":false}]
[{"tag_name":"v0.4.0","draft":false,"prerelease":false},{"tag_name":"v0.5.0-rc.1","draft":false,"prerelease":true}]
EOF

# --- image preflight -----------------------------------------------------

# `imagetools inspect --raw` must be hashed as bytes. These fixtures are raw
# OCI indexes whose file digests stand in for the registry digest.
raw_dir="$fixtures/raw"
mkdir -p "$raw_dir"
for name in control worker builder notifications; do
	cat >"$raw_dir/$name.json" <<EOF
{"schemaVersion":2,"mediaType":"application/vnd.oci.image.index.v1+json","name":"$name","manifests":[{"platform":{"os":"linux","architecture":"amd64"}},{"platform":{"os":"linux","architecture":"arm64"}}]}
EOF
done
cat >"$raw_dir/other.json" <<'EOF'
{"schemaVersion":2,"mediaType":"application/vnd.oci.image.index.v1+json","name":"other","manifests":[{"platform":{"os":"linux","architecture":"amd64"}},{"platform":{"os":"linux","architecture":"arm64"}}]}
EOF
cat >"$raw_dir/control-amd64.json" <<'EOF'
{"schemaVersion":2,"mediaType":"application/vnd.oci.image.index.v1+json","name":"control","manifests":[{"platform":{"os":"linux","architecture":"amd64"}}]}
EOF

image_digest() {
	printf 'sha256:%s' "$(sha256_file "$1")"
}

control_image_digest="$(image_digest "$raw_dir/control.json")"
worker_image_digest="$(image_digest "$raw_dir/worker.json")"
builder_image_digest="$(image_digest "$raw_dir/builder.json")"
notifications_image_digest="$(image_digest "$raw_dir/notifications.json")"

cat >"$bin/docker" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
[ "$#" -eq 5 ] && [ "$1" = "buildx" ] && [ "$2" = "imagetools" ] && [ "$3" = "inspect" ] &&
	[ "$5" = "--raw" ] ||
	{ echo "unexpected docker invocation: $*" >&2; exit 1; }
ref="$4"
case "$ref" in
*leptoskit-cloud-control:v0.4.0) file="${DOCKER_CONTROL_RAW:-$DOCKER_RAW_DIR/control.json}" ;;
*leptoskit-cloud-worker:v0.4.0) file="${DOCKER_WORKER_RAW:-$DOCKER_RAW_DIR/worker.json}" ;;
*leptoskit-cloud-builder:v0.4.0) file="${DOCKER_BUILDER_RAW:-$DOCKER_RAW_DIR/builder.json}" ;;
*leptoskit-cloud-notifications:v0.4.0) file="${DOCKER_NOTIFICATIONS_RAW:-$DOCKER_RAW_DIR/notifications.json}" ;;
*) echo "unexpected image reference: $ref" >&2; exit 1 ;;
esac
cat "$file"
EOF
chmod +x "$bin/docker"

image_env=(
	RELEASE_SHA="$release_sha"
	CONTROL_DIGEST="$control_image_digest"
	WORKER_DIGEST="$worker_image_digest"
	BUILDER_DIGEST="$builder_image_digest"
	NOTIFICATIONS_DIGEST="$notifications_image_digest"
	DOCKER_RAW_DIR="$raw_dir"
)

expect_success "image preflight hashes the four raw version indexes" \
	env PATH="$bin:$PATH" "${image_env[@]}" bash "$preflight" --images-only

expect_failure "image preflight rejects raw bytes that do not match the supplied digest" "hashes to" \
	env PATH="$bin:$PATH" "${image_env[@]}" DOCKER_CONTROL_RAW="$raw_dir/other.json" \
	bash "$preflight" --images-only

amd64_image_digest="$(image_digest "$raw_dir/control-amd64.json")"
expect_failure "image preflight requires a linux/arm64 manifest" "manifest list" \
	env PATH="$bin:$PATH" "${image_env[@]}" DOCKER_CONTROL_RAW="$raw_dir/control-amd64.json" \
	CONTROL_DIGEST="$amd64_image_digest" bash "$preflight" --images-only

expect_success "a complete simulated release passes every preflight" \
	env PATH="$bin:$PATH" "${image_env[@]}" RELEASE_SHA="$source_sha" CLOUD_RELEASE_MAIN_REF=origin/main \
	bash -c "cd '$repo' && bash '$preflight'"

# --- dispatch ------------------------------------------------------------

cat >"$bin/gh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >>"$GH_LOG"
case "$*" in
*"/dispatches"*)
	cat >"$GH_STATE/payload.json"
	[ "${GH_DISPATCH_EMPTY:-0}" = "1" ] && exit 0
	cat "$GH_DISPATCH_RESPONSE"
	;;
*"/actions/runs/"*)
	polls=$(( $(cat "$GH_STATE/polls" 2>/dev/null || echo 0) + 1 ))
	printf '%s\n' "$polls" >"$GH_STATE/polls"
	if [ -n "${GH_SUMMARY_REQUIRED:-}" ]; then
		grep -q -- "$GH_SUMMARY_REQUIRED" "${GITHUB_STEP_SUMMARY:-/dev/null}" ||
			{ echo "summary was not written before poll $polls" >&2; exit 9; }
	fi
	line="$(sed -n "${polls}p" "$GH_RUN_SCRIPT")"
	[ -n "$line" ] || line="$(tail -n 1 "$GH_RUN_SCRIPT")"
	[ "$line" != "ERROR" ] || { echo "temporary read failure" >&2; exit 1; }
	printf '%s' "$line"
	;;
*)
	echo "unexpected gh invocation: $*" >&2
	exit 1
	;;
esac
EOF
chmod +x "$bin/gh"

run_dispatch() {
	local state="$1" script="$2" response="$3" timeout="$4"
	shift 4
	mkdir -p "$state"
	env PATH="$bin:$PATH" GH_LOG="$state/log" GH_STATE="$state" \
		GH_RUN_SCRIPT="$script" GH_DISPATCH_RESPONSE="$response" \
		GITHUB_STEP_SUMMARY="$state/summary.md" GH_TOKEN="fixture" \
		CLOUD_RELEASE_POLL_INTERVAL_SECONDS=1 CLOUD_RELEASE_POLL_TIMEOUT_SECONDS="$timeout" \
		"$@" bash "$dispatch"
}

run_url="https://github.com/leptoskit/leptoskit/actions/runs/7"
echo '{"workflow_run_id":7}' >"$fixtures/dispatch-7.json"
cat >"$fixtures/success.jsonl" <<EOF
{"status":"queued","conclusion":null,"run_attempt":1,"html_url":"$run_url"}
{"status":"in_progress","conclusion":null,"run_attempt":1,"html_url":"$run_url"}
{"status":"completed","conclusion":"success","run_attempt":1,"html_url":"$run_url"}
EOF

success_state="$work/dispatch-success"
expect_success "dispatch follows the returned run to success" \
	run_dispatch "$success_state" "$fixtures/success.jsonl" "$fixtures/dispatch-7.json" 5 \
	env GH_SUMMARY_REQUIRED="actions/runs/7"
jq -e --arg tag "$RELEASE_TAG" --arg sha "$RELEASE_SHA" '
	.ref == "main"
	and (.inputs | keys | sort) == ["builder_digest","control_digest","notifications_digest","release_sha","release_tag","worker_digest"]
	and .inputs.release_tag == $tag and .inputs.release_sha == $sha
' "$success_state/payload.json" >/dev/null || fail "dispatch sent the wrong payload"
assert_contains "$success_state/summary.md" "$run_url" "dispatch links the run immediately"
assert_contains "$success_state/summary.md" '`success`' "dispatch records the conclusion"
pass "dispatch writes the link before the first poll"

for conclusion in failure cancelled timed_out; do
	echo "{\"status\":\"completed\",\"conclusion\":\"$conclusion\",\"run_attempt\":1,\"html_url\":\"$run_url\"}" \
		>"$fixtures/$conclusion.jsonl"
	state="$work/dispatch-$conclusion"
	expect_failure "dispatch fails when the run concludes $conclusion" "without success" \
		run_dispatch "$state" "$fixtures/$conclusion.jsonl" "$fixtures/dispatch-7.json" 5
	assert_contains "$state/summary.md" "\`$conclusion\`" "dispatch records $conclusion"
done

echo '{"status":"queued","conclusion":null,"run_attempt":1,"html_url":"https://github.com/leptoskit/leptoskit/actions/runs/7"}' \
	>"$fixtures/queued.jsonl"
expect_failure "dispatch times out instead of reporting a queued run" "did not finish within" \
	run_dispatch "$work/dispatch-timeout" "$fixtures/queued.jsonl" "$fixtures/dispatch-7.json" 1
assert_contains "$work/dispatch-timeout/summary.md" "timed out waiting" "dispatch records a timeout"

cat >"$fixtures/transient.jsonl" <<EOF
ERROR
{"status":"completed","conclusion":"success","run_attempt":1,"html_url":"$run_url"}
EOF
expect_success "dispatch retries a transient read failure" \
	run_dispatch "$work/dispatch-transient" "$fixtures/transient.jsonl" "$fixtures/dispatch-7.json" 5

for response in '{}' '{"workflow_run_id":0}' '{"workflow_run_id":"seven"}'; do
	printf '%s\n' "$response" >"$fixtures/dispatch-invalid.json"
	state="$work/dispatch-invalid-$(printf '%s' "$response" | tr -cd '[:alnum:]')"
	expect_failure "dispatch rejects an invalid workflow_run_id" "no positive workflow_run_id" \
		run_dispatch "$state" "$fixtures/queued.jsonl" "$fixtures/dispatch-invalid.json" 5
	if grep -q "/actions/runs/" "$state/log"; then
		fail "an invalid dispatch id still polled a run"
	fi
done

expect_failure "dispatch rejects an empty dispatch response" "empty dispatch response" \
	run_dispatch "$work/dispatch-empty" "$fixtures/queued.jsonl" /dev/null 5 env GH_DISPATCH_EMPTY=1

# --- tool installer ------------------------------------------------------

mkdir -p "$fixtures/ms" "$fixtures/ms-wrong" "$fixtures/ms-extra" "$fixtures/op"
cat >"$fixtures/ms/monosecret" <<'EOF'
#!/usr/bin/env bash
[ "${1:-}" = "--version" ] && echo "monosecret 0.5.4"
exit 0
EOF
cat >"$fixtures/ms-wrong/monosecret" <<'EOF'
#!/usr/bin/env bash
[ "${1:-}" = "--version" ] && echo "monosecret 9.9.9"
exit 0
EOF
cp "$fixtures/ms/monosecret" "$fixtures/ms-extra/monosecret"
printf 'extra\n' >"$fixtures/ms-extra/extra"
chmod +x "$fixtures/ms/monosecret" "$fixtures/ms-wrong/monosecret" "$fixtures/ms-extra/monosecret"
tar -czf "$fixtures/monosecret.tar.gz" -C "$fixtures/ms" monosecret
tar -czf "$fixtures/monosecret-wrong.tar.gz" -C "$fixtures/ms-wrong" monosecret
tar -czf "$fixtures/monosecret-extra.tar.gz" -C "$fixtures/ms-extra" monosecret extra
monosecret_sha="$(sha256_file "$fixtures/monosecret.tar.gz")"
wrong_sha="$(sha256_file "$fixtures/monosecret-wrong.tar.gz")"

cat >"$fixtures/op/op" <<'EOF'
#!/usr/bin/env bash
[ "${1:-}" = "--version" ] && echo "2.42.0"
exit 0
EOF
printf 'signature\n' >"$fixtures/op/op.sig"
chmod +x "$fixtures/op/op"
(cd "$fixtures/op" && zip -q "$fixtures/op.zip" op op.sig)
op_sha="$(sha256_file "$fixtures/op.zip")"

cat >"$fixtures/kubectl" <<'EOF'
#!/usr/bin/env bash
[ "${1:-}" = "version" ] && echo "Client Version: v1.35.10"
exit 0
EOF
chmod +x "$fixtures/kubectl"
kubectl_sha="$(sha256_file "$fixtures/kubectl")"

install_call() {
	local tool="$1" directory="$2" archive="$3" sha="$4" version="$5"
	env INSTALL="$install" TOOLS_DIR="$directory" CLOUD_RELEASE_TOOLS_DIR="$directory" \
		CLOUD_RELEASE_INSTALL="$tool" CLOUD_RELEASE_ARCHIVE="$archive" \
		CLOUD_RELEASE_SHA="$sha" CLOUD_RELEASE_VERSION="$version" \
		bash -c 'source "$INSTALL"; tools_dir="$TOOLS_DIR"; "$CLOUD_RELEASE_INSTALL" "$CLOUD_RELEASE_ARCHIVE" "$CLOUD_RELEASE_SHA" "$CLOUD_RELEASE_VERSION"'
}

expect_success "installer verifies and installs the MonoSecret archive" \
	install_call install_monosecret "$work/tools-ms" "$fixtures/monosecret.tar.gz" "$monosecret_sha" "0.5.4"
"$work/tools-ms/bin/monosecret" --version | grep -qx "monosecret 0.5.4" ||
	fail "the installed MonoSecret fixture does not run"

expect_failure "installer refuses a wrong MonoSecret checksum" "checksum mismatch" \
	install_call install_monosecret "$work/tools-bad-sha" "$fixtures/monosecret.tar.gz" "deadbeef" "0.5.4"

expect_failure "installer refuses a binary with the wrong version" "reports 'monosecret 9.9.9'" \
	install_call install_monosecret "$work/tools-bad-version" "$fixtures/monosecret-wrong.tar.gz" "$wrong_sha" "0.5.4"

expect_failure "installer refuses an archive with an unexpected member" "expected 'monosecret '" \
	install_call install_monosecret "$work/tools-extra" "$fixtures/monosecret-extra.tar.gz" \
	"$(sha256_file "$fixtures/monosecret-extra.tar.gz")" "0.5.4"

expect_success "installer verifies and installs kubectl" \
	install_call install_kubectl "$work/tools-kubectl" "$fixtures/kubectl" "$kubectl_sha" "v1.35.10"

expect_success "installer verifies and installs the 1Password CLI" \
	install_call install_op "$work/tools-op" "$fixtures/op.zip" "$op_sha" "2.42.0"

expect_failure "installer refuses a wrong 1Password CLI checksum" "checksum mismatch" \
	install_call install_op "$work/tools-op-bad" "$fixtures/op.zip" "deadbeef" "2.42.0"

if [ "$(uname -s)" != "Linux" ]; then
	expect_failure "installer refuses a non-Linux runner" "target Linux" \
		env CLOUD_RELEASE_TOOLS_DIR="$work/tools-platform" bash "$install"
fi

# --- console image -------------------------------------------------------

# The control plane serves the console from `pkg/`, and the page's loader
# imports `leptoskit_cloud_app.js` and `leptoskit_cloud_app_bg.wasm`. Raw
# compiler output has neither, so the image runs the lockfile's
# wasm-bindgen-cli for the web target under the console's stem and keeps the
# snippets its glue imports.
dockerfile="$root/crates/leptoskit_cloud_app/Dockerfile"
wasm_bindgen_version="$(
	awk '
		$0 == "name = \"wasm-bindgen\"" { found = 1; next }
		found && /^version = / { gsub(/"/, "", $3); print $3; exit }
	' "$root/Cargo.lock"
)"
[ -n "$wasm_bindgen_version" ] || fail "Cargo.lock does not pin wasm-bindgen"
assert_contains "$dockerfile" "cargo install --locked wasm-bindgen-cli --version $wasm_bindgen_version" \
	"the console image installs the lockfile's wasm-bindgen-cli"
assert_contains "$dockerfile" \
	"wasm-bindgen --target web --out-dir /srv/site/pkg --out-name leptoskit_cloud_app" \
	"the console image binds the web package under the console stem"
assert_contains "$dockerfile" "test -s /srv/site/pkg/leptoskit_cloud_app.js" \
	"the image verifies the loader is nonempty"
assert_contains "$dockerfile" "test -s /srv/site/pkg/leptoskit_cloud_app_bg.wasm" \
	"the image verifies the bound Wasm is nonempty"
assert_contains "$dockerfile" "export function hydrate(" "the image verifies the hydrate export"
assert_contains "$dockerfile" "/srv/site/pkg/snippets" "the image verifies the bindgen snippets"
if grep -Fq -- "cp /src/target/wasm32-unknown-unknown/release/leptoskit_cloud_app.wasm /srv/site/pkg/" "$dockerfile"; then
	fail "the console image copies raw Wasm without the wasm-bindgen glue"
fi
pass "the console image ships a hydrating wasm-bindgen package"

# --- workflow policy -----------------------------------------------------

deploy_workflow="$root/.github/workflows/deploy-cloud-release.yml"
publish_workflow="$root/.github/workflows/publish.yml"
release_workflow="$root/.github/workflows/release.yml"

extract_step() {
	awk -v name="$1" '
		$0 == ("      - name: " name) { step = 1; next }
		step && /^        run: \|$/ { run = 1; next }
		run && /^      - name:/ { exit }
		run { sub(/^          /, ""); print }
	' "$2" >"$3"
	[ -s "$3" ] || fail "could not extract workflow step '$1'"
}

# Run the workflow's own version step against a throwaway repository: the
# canonical-tag decision and the dry-run notice are code, not comments.
validate_script="$work/validate-step.sh"
extract_step "extract the version from the tag" "$publish_workflow" "$validate_script"

release_repo="$work/release-repo"
mkdir -p "$release_repo"
git -C "$release_repo" init -q -b main
fixture_commit "$release_repo" -q --allow-empty -m release

extract_step "confirm the commit is a release commit" "$release_workflow" "$work/resolve-release.sh"
extract_step "create the release tag" "$release_workflow" "$work/create-tag.sh"
extract_step "create the draft release" "$release_workflow" "$work/create-draft.sh"
extract_step "dispatch the publish workflow" "$release_workflow" "$work/dispatch-publish.sh"
mkdir -p "$release_repo/setup/scripts" "$work/release-bin"
cp "$public_tag_filter" "$release_repo/setup/scripts/"
cat >"$work/release-bin/monochange" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
sha="$(git rev-parse HEAD)"
jq -n --arg sha "$sha" --slurpfile record "$RECORD" \
	'{resolved_commit: $sha, record_commit: $sha, record: $record[0]}'
EOF
cat >"$work/release-bin/gh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
case "$*" in
"api repos/"*"/git/ref/tags/"* | "release view "*) exit 1 ;;
"api repos/"*"/git/refs -f ref=refs/tags/"* | "release create "* | "workflow run publish.yml "*)
	printf '%s\n' "$*" >>"$WRITES"
	;;
*) exit 2 ;;
esac
EOF
chmod +x "$work/release-bin/"*

run_release_finalizer() (
	export RECORD="$1" WRITES="$work/release-writes" GITHUB_OUTPUT="$work/resolve-release.out"
	export PATH="$work/release-bin:$PATH"
	: >"$WRITES"
	: >"$GITHUB_OUTPUT"
	cd "$release_repo"
	bash "$work/resolve-release.sh" || exit "$?"
	TAG="$(sed -n 's/^tag=//p' "$GITHUB_OUTPUT")"
	export TAG
	bash "$work/create-tag.sh" && bash "$work/create-draft.sh" && bash "$work/dispatch-publish.sh"
)

assert_finalized_tag() {
	local tag="$1"
	[ "$(wc -l <"$work/release-writes" | tr -d ' ')" = 3 ] || fail "expected three writes for $tag"
	assert_contains "$work/release-writes" "ref=refs/tags/$tag" "creates the resolved tag"
	assert_contains "$work/release-writes" "release create $tag --draft" "drafts the resolved tag"
	assert_contains "$work/release-writes" "workflow run publish.yml --ref $tag -f tag=$tag" \
		"dispatches publishing for the resolved tag"
}

multi_record="$repo/.monochange/releases/abc/release.json"
expect_success "finalizer uses the sole public target in a multi-target record" run_release_finalizer "$multi_record"
assert_finalized_tag "v0.4.0"
jq '.version = "0.3.0" |
	.release_targets = [{tag: true, release: true, version: "0.3.0", tag_name: "v0.3.0"}]' \
	"$multi_record" >"$fixtures/prior-record.json"
expect_success "finalizer accepts a prior single-target record" run_release_finalizer "$fixtures/prior-record.json"
assert_finalized_tag "v0.3.0"

jq '.release_targets = []' "$multi_record" >"$fixtures/absent-target.json"
jq '.release_targets += [.release_targets[1]]' "$multi_record" >"$fixtures/ambiguous-target.json"
jq '.release_targets[1].tag_name = "v0.3.1"' "$multi_record" >"$fixtures/mismatched-target.json"
for failing_case in absent ambiguous mismatched; do
	expect_failure "finalizer rejects $failing_case public targets before writes" "public release target" \
		run_release_finalizer "$fixtures/$failing_case-target.json"
	[ ! -s "$work/release-writes" ] || fail "$failing_case target caused a release write"
	[ ! -s "$work/resolve-release.out" ] || fail "$failing_case target emitted a tag"
done

run_validate() {
	local tag="$1" dry_run="$2" output="$3"
	: >"$output"
	env RELEASE_TAG="$tag" DRY_RUN="$dry_run" GITHUB_OUTPUT="$output" \
		bash -c "cd '$release_repo' && bash '$validate_script'"
}

run_validate "v0.4.0" "false" "$work/validate-release.out" >/dev/null
assert_contains "$work/validate-release.out" "version=0.4.0" "the version step records the version"
assert_contains "$work/validate-release.out" "tag=v0.4.0" "the version step records the tag"
assert_contains "$work/validate-release.out" "cloud_eligible=true" "a canonical tag is cloud eligible"
run_validate "v0.4" "false" "$work/validate-draft.out" >/dev/null
assert_contains "$work/validate-draft.out" "cloud_eligible=false" "a non-canonical tag is not cloud eligible"
run_validate "v0.4.0" "true" "$work/validate-dry.out" >"$work/validate-dry.log"
assert_contains "$work/validate-dry.out" "cloud_eligible=true" "a dry run still records eligibility"
assert_contains "$work/validate-dry.log" "Dry run: cloud images and the production rollout are skipped." \
	"a dry run announces that it skips the cloud jobs"
pass "the version step separates a release from a dry run"

assert_contains "$publish_workflow" "if: inputs.dry_run != true && needs.validate.outputs.cloud_eligible == 'true'" \
	"both cloud jobs skip a dry run"
assert_contains "$deploy_workflow" "vars.LEPTOSKIT_DEPLOY_RUNNER" "deploy selects its runner from a repository variable"
assert_contains "$deploy_workflow" "environment: cloud-production" "deploy uses the protected environment"
assert_contains "$deploy_workflow" "if: github.ref == 'refs/heads/main'" "deploy stays main-only"
assert_contains "$deploy_workflow" "bash setup/scripts/with_cloud_release_secrets.sh bash setup/scripts/deploy_cloud_release.sh" \
	"the workflow passes the rollout through the agreed wrapper"
assert_contains "$deploy_workflow" "preflight_only:" \
	"the workflow exposes a server-side preflight dispatch mode"
assert_contains "$deploy_workflow" "LK_DEPLOY_PREFLIGHT:" \
	"the workflow passes LK_DEPLOY_PREFLIGHT to the rollout step"
assert_contains "$deploy_workflow" "LK_DEPLOY_VERIFY_READYZ:" \
	"the workflow enables post-rollout /readyz verification on live deploys"
assert_contains "$deploy_workflow" "timeout-minutes: 90" "the protected rollout has its own budget"
assert_contains "$publish_workflow" "timeout-minutes: 240" "publish waits long enough for the rollout"

cloud_line="$(grep -n '^  cloud-images:' "$publish_workflow" | cut -d: -f1)"
deploy_line="$(grep -n '^  deploy-cloud-release:' "$publish_workflow" | cut -d: -f1)"
final_line="$(grep -n '^  finalize-release:' "$publish_workflow" | cut -d: -f1)"
[ -n "$cloud_line" ] && [ -n "$deploy_line" ] && [ -n "$final_line" ] ||
	fail "publish is missing a cloud job or the finalize anchor"
[ "$cloud_line" -lt "$final_line" ] && [ "$deploy_line" -lt "$final_line" ] ||
	fail "cloud jobs must be inserted before finalize-release"
pass "cloud jobs sit at an independent anchor before finalize-release"

[ "$(grep -c 'inputs.dry_run != true' "$publish_workflow")" -ge 3 ] ||
	fail "dry_run does not gate the cloud jobs"
grep -q 'cloud_eligible' "$publish_workflow" || fail "publish does not compute cloud eligibility"
grep -Fq 'v(0|[1-9][0-9]*)' "$publish_workflow" || fail "publish does not require a canonical tag"
pass "dry_run and canonical tags gate the cloud jobs"

[ "$(grep -c '^          GH_TOKEN:' "$deploy_workflow")" = 2 ] ||
	fail "GH_TOKEN is not step-only in the deploy workflow"
! grep -qE '^ {0,8}GH_TOKEN:' "$deploy_workflow" || fail "GH_TOKEN appears below step scope"
[ "$(grep -c '^          OP_SERVICE_ACCOUNT_TOKEN:' "$deploy_workflow")" = 1 ] ||
	fail "OP_SERVICE_ACCOUNT_TOKEN must appear exactly once, in the rollout step"
! grep -qE '^ {0,8}OP_SERVICE_ACCOUNT_TOKEN:' "$deploy_workflow" ||
	fail "OP_SERVICE_ACCOUNT_TOKEN appears below step scope"
pass "GH_TOKEN and the production token stay step-only"

secret_refs="$(grep -oE '\$\{\{ *secrets\.[A-Za-z0-9_]+ *\}\}' "$deploy_workflow" | sort -u)"
[ "$secret_refs" = '${{ secrets.OP_SERVICE_ACCOUNT_TOKEN }}' ] ||
	fail "the deploy workflow references unexpected secrets: $secret_refs"
if grep -q "secrets: inherit" "$deploy_workflow" "$publish_workflow"; then
	fail "a workflow inherits every secret"
fi
pass "the deploy workflow references only the production token"

for pin in \
	'f7e74c520b04e198f7dd93334beefe8f3e061e346831b0e344469bd58bb7f1e7' \
	'c49a28f1f4efc4d475ed05f47f2ce8e563bf7bef69ed77fe1b924ea6d83b6327' \
	'261fe3844a43e7e83a3d85e8a9f36411729436a1d3add1dc7dd46cbbceebe9e5'; do
	assert_contains "$install" "$pin" "the installer pins every official archive"
done

# Actionlint and zizmor run on a disposable tree whose `cloud-images.yml` and
# two rollout scripts are temporary doubles, so this test never needs the other
# owners' implementations and never ships a copy of them.
tree="$work/tree"
mkdir -p "$tree/.github/workflows" "$tree/setup/scripts"
cp "$deploy_workflow" "$publish_workflow" "$tree/.github/workflows/"
cp "$preflight" "$dispatch" "$install" "$public_tag_filter" "$tree/setup/scripts/"
cp "$root/.github/zizmor.yml" "$tree/.github/zizmor.yml"
cat >"$tree/.github/workflows/cloud-images.yml" <<'EOF'
name: cloud images double
on:
  workflow_call:
    inputs:
      release_tag:
        required: true
        type: string
      release_sha:
        required: true
        type: string
    outputs:
      control_digest:
        value: ${{ jobs.digests.outputs.control_digest }}
      worker_digest:
        value: ${{ jobs.digests.outputs.worker_digest }}
      builder_digest:
        value: ${{ jobs.digests.outputs.builder_digest }}
      notifications_digest:
        value: ${{ jobs.digests.outputs.notifications_digest }}
jobs:
  digests:
    runs-on: ubuntu-24.04
    outputs:
      control_digest: ${{ steps.collect.outputs.control_digest }}
      worker_digest: ${{ steps.collect.outputs.worker_digest }}
      builder_digest: ${{ steps.collect.outputs.builder_digest }}
      notifications_digest: ${{ steps.collect.outputs.notifications_digest }}
    steps:
      - id: collect
        run: |
          echo "control_digest=sha256:placeholder" >> "$GITHUB_OUTPUT"
EOF
printf '#!/usr/bin/env bash\nexit 0\n' >"$tree/setup/scripts/with_cloud_release_secrets.sh"
printf '#!/usr/bin/env bash\nexit 0\n' >"$tree/setup/scripts/deploy_cloud_release.sh"
chmod +x "$tree/setup/scripts/with_cloud_release_secrets.sh" "$tree/setup/scripts/deploy_cloud_release.sh"

if command -v actionlint >/dev/null 2>&1; then
	(cd "$tree" && actionlint .github/workflows/publish.yml .github/workflows/deploy-cloud-release.yml) ||
		fail "actionlint rejected the cloud release workflows"
	pass "actionlint accepts the cloud release workflows"
else
	printf 'SKIP: actionlint is not installed\n'
fi

if command -v zizmor >/dev/null 2>&1; then
	(cd "$tree" && zizmor --offline --config .github/zizmor.yml .github/workflows/deploy-cloud-release.yml) ||
		fail "zizmor rejected the deploy workflow"
	pass "zizmor accepts the deploy workflow"
else
	printf 'SKIP: zizmor is not installed\n'
fi

printf '\n%d cloud release tests passed\n' "$passed"
