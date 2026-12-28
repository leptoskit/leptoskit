#!/usr/bin/env bash
# Offline fixture tests for idempotent partial-release recovery and strict
# asset/checksum verification in `.github/workflows/publish.yml`.
#
# Run with:
#
#   bash setup/scripts/tests/test_publish_recovery.sh
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/publish-recovery-tests.XXXXXX")"
trap 'rm -rf "$work"' EXIT

publish_workflow="$root/.github/workflows/publish.yml"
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
		sha256sum "$1" | tr -d '\r' | awk '{print $1}'
	else
		shasum -a 256 "$1" | tr -d '\r' | awk '{print $1}'
	fi
}

sha512_file() {
	if command -v sha512sum >/dev/null 2>&1; then
		sha512sum "$1" | tr -d '\r' | awk '{print $1}'
	else
		shasum -a 512 "$1" | tr -d '\r' | awk '{print $1}'
	fi
}

extract_step() {
	awk -v name="$1" '
		$0 == ("      - name: " name) { step = 1; next }
		step && /^        run: \|$/ { run = 1; next }
		run && (/^      - / || /^  [A-Za-z0-9_-]+:/) { exit }
		run { sub(/^          /, ""); print }
	' "$2" >"$3"
	[ -s "$3" ] || fail "could not extract workflow step '$1'"
}

# Extract the real workflow steps under test.
steps_dir="$work/steps"
mkdir -p "$steps_dir"
extract_step "inspect draft release baseline" "$publish_workflow" "$steps_dir/validate_baseline.sh"
extract_step "plan devtools archive build" "$publish_workflow" "$steps_dir/devtools_plan.sh"
extract_step "check existing devtools archive" "$publish_workflow" "$steps_dir/devtools_check.sh"
extract_step "upload the interface to the draft release" "$publish_workflow" "$steps_dir/devtools_upload.sh"
extract_step "plan target release recovery" "$publish_workflow" "$steps_dir/upload_plan.sh"
extract_step "bound linker memory and build jobs for linux arm64" "$publish_workflow" "$steps_dir/arm64_bounds.sh"
extract_step "pre-build leptoskit binary to avoid parallel fat LTO" "$publish_workflow" "$steps_dir/prebuild_cli.sh"
extract_step "guard cli release upload" "$publish_workflow" "$steps_dir/guard_cli.sh"
extract_step "verify target release assets" "$publish_workflow" "$steps_dir/upload_verify.sh"
extract_step "download the release archives" "$publish_workflow" "$steps_dir/attest_download.sh"

# Stub cargo (returns metadata matching the workspace's 5 CLI/cloud binary crates,
# and logs build invocations for pre-build assertions) and cross.
cat >"$fixtures/cargo-metadata.json" <<'EOF'
{
  "packages": [
    {"name": "leptoskit_cli", "targets": [{"kind": ["bin"], "name": "leptoskit"}, {"kind": ["bin"], "name": "lk"}]},
    {"name": "leptoskit_cloud_platform", "targets": [{"kind": ["bin"], "name": "leptoskit-cloud-platform"}]},
    {"name": "leptoskit_cloud_worker", "targets": [{"kind": ["bin"], "name": "leptoskit-cloud-worker"}]},
    {"name": "leptoskit_cloud_notifications", "targets": [{"kind": ["bin"], "name": "leptoskit-cloud-notifications"}]},
    {"name": "leptoskit_cloud_app", "targets": [{"kind": ["bin"], "name": "leptoskit-cloud-control"}]}
  ]
}
EOF

cat >"$bin/cargo" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [ "${1:-}" = "metadata" ]; then
	cat "$CARGO_METADATA_FILE"
	exit 0
fi
printf 'cargo %s\n' "$*" >>"${BUILD_LOG:-/dev/null}"
EOF

cat >"$bin/cross" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'cross %s\n' "$*" >>"${BUILD_LOG:-/dev/null}"
EOF

# Stub gh reading from per-case state directory ($GH_STATE):
#   $GH_STATE/release.json      (release metadata + assets)
#   $GH_STATE/assets/<name>     (asset bytes served by gh release download)
#   $GH_STATE/runs.json         (workflow runs payload)
#   $GH_STATE/jobs-<id>-<att>.json
#   $GH_STATE/artifacts-<id>.json
#   $GH_STATE/gh.log            (optional call log)
cat >"$bin/gh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >>"${GH_STATE}/gh.log"
cmd="${1:-}"
sub="${2:-}"
case "$cmd $sub" in
"release view")
	if [ -f "$GH_STATE/release_missing" ]; then
		echo "release not found" >&2
		exit 1
	fi
	if [ "${GH_CRLF:-0}" = "1" ]; then
		sed 's/$/\r/' "$GH_STATE/release.json"
	else
		cat "$GH_STATE/release.json"
	fi
	;;
"release download")
	shift 2
	dir="."
	patterns=()
	while [ "$#" -gt 0 ]; do
		case "$1" in
		--repo)
			shift 2
			;;
		--pattern)
			patterns+=("$2")
			shift 2
			;;
		--dir)
			dir="$2"
			shift 2
			;;
		*)
			shift
			;;
		esac
	done
	mkdir -p "$dir"
	for p in "${patterns[@]}"; do
		matched=0
		for f in "$GH_STATE/assets"/*; do
			[ -e "$f" ] || continue
			base="$(basename "$f")"
			# shellcheck disable=SC2053 # Intentional glob pattern matching from gh --pattern.
			if [[ "$base" == $p ]]; then
				cp "$f" "$dir/$base"
				matched=1
			fi
		done
		if [ "$matched" -eq 0 ]; then
			echo "no asset matched pattern $p" >&2
			exit 1
		fi
	done
	;;
"release upload")
	printf '%s\n' "$*" >>"${GH_STATE}/uploads.log"
	;;
"api "*)
	shift
	endpoint=""
	while [ "$#" -gt 0 ]; do
		case "$1" in
		--paginate)
			shift
			;;
		repos/*)
			endpoint="$1"
			shift
			;;
		*)
			shift
			;;
		esac
	done
	case "$endpoint" in
	*"/actions/workflows/publish.yml/runs"*)
		cat "$GH_STATE/runs.json"
		;;
	*"/actions/runs/"*"/attempts/"*"/jobs"*)
		rest="${endpoint#*/actions/runs/}"
		run_id="${rest%%/attempts/*}"
		rest="${rest#*/attempts/}"
		attempt="${rest%%/jobs*}"
		if [ -f "$GH_STATE/jobs-${run_id}-${attempt}.json" ]; then
			cat "$GH_STATE/jobs-${run_id}-${attempt}.json"
		else
			echo '{"jobs":[]}'
		fi
		;;
	*"/actions/runs/"*"/artifacts"*)
		rest="${endpoint#*/actions/runs/}"
		run_id="${rest%%/artifacts*}"
		if [ -f "$GH_STATE/artifacts-${run_id}.json" ]; then
			cat "$GH_STATE/artifacts-${run_id}.json"
		else
			echo '{"artifacts":[]}'
		fi
		;;
	*)
		echo "unexpected gh api endpoint: $endpoint" >&2
		exit 1
		;;
	esac
	;;
*)
	echo "unexpected gh invocation: $*" >&2
	exit 1
	;;
esac
EOF
chmod +x "$bin/cargo" "$bin/cross" "$bin/gh"

export GITHUB_REPOSITORY="leptoskit/leptoskit"
export RELEASE_TAG="v0.5.0"
export VERSION="0.5.0"
export REVISION="1111111111111111111111111111111111111111"
export CARGO_METADATA_FILE="$fixtures/cargo-metadata.json"

ALL_PREFIXES=(
	leptoskit
	leptoskit-cloud-platform
	leptoskit-cloud-worker
	leptoskit-cloud-notifications
	leptoskit-cloud-control
)

# Fixture builder helpers
init_gh_state() {
	local state="$1"
	local release_id="${2:-9001}"
	local is_draft="${3:-true}"
	rm -rf "$state"
	mkdir -p "$state/assets"
	: >"$state/gh.log"
	: >"$state/uploads.log"
	jq -n --argjson id "$release_id" --argjson draft "$is_draft" --arg tag "$RELEASE_TAG" \
		'{databaseId: $id, isDraft: $draft, isPrerelease: false, tagName: $tag, targetCommitish: "main", assets: []}' \
		>"$state/release.json"
	echo '{"workflow_runs":[]}' >"$state/runs.json"
}

add_asset_to_state() {
	local state="$1"
	local name="$2"
	local asset_id="$3"
	local created_at="${4:-2026-12-10T10:05:00Z}"
	local updated_at="${5:-2026-12-10T10:05:01Z}"
	local digest_override="${6:-}"
	local path="$state/assets/$name"
	local size digest
	size="$(wc -c <"$path" | tr -d ' ')"
	if [ -n "$digest_override" ]; then
		digest="$digest_override"
	else
		digest="sha256:$(sha256_file "$path")"
	fi
	jq --arg name "$name" --argjson aid "$asset_id" --argjson size "$size" \
		--arg digest "$digest" --arg created "$created_at" --arg updated "$updated_at" \
		--arg url "https://api.github.com/repos/leptoskit/leptoskit/releases/assets/${asset_id}" \
		'.assets += [{
			name: $name,
			state: "uploaded",
			size: $size,
			digest: $digest,
			apiUrl: $url,
			createdAt: $created,
			updatedAt: $updated
		}]' "$state/release.json" >"$state/release.json.tmp"
	mv "$state/release.json.tmp" "$state/release.json"
}

add_devtools_assets() {
	local state="$1"
	local next_id_var="$2"
	local created_at="${3:-2026-12-10T10:05:00Z}"
	local tar_name="leptoskit-devtools-${VERSION}.tar.gz"
	local sha_name="${tar_name}.sha256"
	printf 'devtools-archive-bytes-%s\n' "$VERSION" >"$state/assets/$tar_name"
	local tar_sha
	tar_sha="$(sha256_file "$state/assets/$tar_name")"
	printf '%s\n' "$tar_sha" >"$state/assets/$sha_name"
	local aid="${!next_id_var}"
	add_asset_to_state "$state" "$tar_name" "$aid" "$created_at" "$created_at"
	aid=$((aid + 1))
	add_asset_to_state "$state" "$sha_name" "$aid" "$created_at" "$created_at"
	printf -v "$next_id_var" '%d' "$((aid + 1))"
	printf '%s' "$tar_sha"
}

make_archive_with_members() {
	local format="$1"
	local out_file="$2"
	shift 2
	local stage
	stage="$(mktemp -d "$work/stage.XXXXXX")"
	local m
	for m in "$@"; do
		printf 'bin-%s\n' "$m" >"$stage/$m"
	done
	rm -f "$out_file"
	if [ "$format" = "tar.gz" ]; then
		tar -czf "$out_file" -C "$stage" "$@"
	elif [ "$format" = "zip" ]; then
		(cd "$stage" && zip -q "$out_file" "$@")
	fi
	rm -rf "$stage"
}

add_binary_set_assets() {
	local state="$1"
	local target="$2"
	local prefix="$3"
	local next_id_var="$4"
	local created_at="${5:-2026-12-10T10:15:00Z}"
	local crlf="${6:-0}"
	local base="${prefix}-${target}-${RELEASE_TAG}"
	local aid="${!next_id_var}"
	local ext=""
	if [[ "$target" == *-windows-msvc ]]; then
		ext=".exe"
	fi
	local members=()
	if [ "$prefix" = "leptoskit" ]; then
		members=("leptoskit${ext}" "lk${ext}")
	else
		members=("${prefix}${ext}")
	fi

	make_archive_with_members tar.gz "$state/assets/${base}.tar.gz" "${members[@]}"
	local tar_sha256 tar_sha512
	tar_sha256="$(sha256_file "$state/assets/${base}.tar.gz")"
	tar_sha512="$(sha512_file "$state/assets/${base}.tar.gz")"
	add_asset_to_state "$state" "${base}.tar.gz" "$aid" "$created_at" "$created_at"
	aid=$((aid + 1))

	if [[ "$target" == *-windows-msvc ]]; then
		make_archive_with_members zip "$state/assets/${base}.zip" "${members[@]}"
		local zip_sha256 zip_sha512
		zip_sha256="$(sha256_file "$state/assets/${base}.zip")"
		zip_sha512="$(sha512_file "$state/assets/${base}.zip")"
		if [ "$crlf" = "1" ]; then
			printf '%s *%s.tar.gz\r\n%s *%s.zip\r\n' "$tar_sha256" "$base" "$zip_sha256" "$base" >"$state/assets/${base}.sha256"
			printf '%s *%s.tar.gz\r\n%s *%s.zip\r\n' "$tar_sha512" "$base" "$zip_sha512" "$base" >"$state/assets/${base}.sha512"
		else
			printf '%s *%s.tar.gz\n%s *%s.zip\n' "$tar_sha256" "$base" "$zip_sha256" "$base" >"$state/assets/${base}.sha256"
			printf '%s *%s.tar.gz\n%s *%s.zip\n' "$tar_sha512" "$base" "$zip_sha512" "$base" >"$state/assets/${base}.sha512"
		fi
		add_asset_to_state "$state" "${base}.zip" "$aid" "$created_at" "$created_at"
		aid=$((aid + 1))
		add_asset_to_state "$state" "${base}.sha256" "$aid" "$created_at" "$created_at"
		aid=$((aid + 1))
		add_asset_to_state "$state" "${base}.sha512" "$aid" "$created_at" "$created_at"
		aid=$((aid + 1))
	else
		printf '%s  %s.tar.gz\n' "$tar_sha256" "$base" >"$state/assets/${base}.sha256"
		printf '%s  %s.tar.gz\n' "$tar_sha512" "$base" >"$state/assets/${base}.sha512"
		add_asset_to_state "$state" "${base}.sha256" "$aid" "$created_at" "$created_at"
		aid=$((aid + 1))
		add_asset_to_state "$state" "${base}.sha512" "$aid" "$created_at" "$created_at"
		aid=$((aid + 1))
	fi
	printf -v "$next_id_var" '%d' "$aid"
}

add_trusted_push_run() {
	local state="$1"
	local run_id="${2:-48987889355}"
	local created_at="${3:-2026-12-10T10:00:00Z}"
	local updated_at="${4:-2026-12-10T10:30:00Z}"
	local status="${5:-completed}"
	jq --argjson id "$run_id" --arg sha "$REVISION" \
		--arg created "$created_at" --arg updated "$updated_at" --arg status "$status" \
		'.workflow_runs += [{
			id: $id,
			event: "push",
			head_sha: $sha,
			head_branch: "v0.5.0",
			status: $status,
			created_at: $created,
			updated_at: $updated,
			run_attempt: 1
		}]' "$state/runs.json" >"$state/runs.json.tmp"
	mv "$state/runs.json.tmp" "$state/runs.json"
	jq -n --arg created "$created_at" --arg updated "$updated_at" \
		'{jobs: [{name: "validate", conclusion: "success", started_at: $created, completed_at: $updated}]}' \
		>"$state/jobs-${run_id}-1.json"
}

run_step() {
	local script="$1"
	local state="$2"
	local runner_temp="$3"
	shift 3
	mkdir -p "$runner_temp"
	env PATH="$bin:$PATH" GH_STATE="$state" RUNNER_TEMP="$runner_temp" \
		GH_TOKEN="fixture-token" GITHUB_RUN_ID="999999" \
		RELEASE_WAIT_ATTEMPTS="2" RELEASE_WAIT_SECONDS="0" \
		"$@" bash "$script"
}

run_step_with_bash() {
	local interpreter="$1"
	local script="$2"
	local state="$3"
	local runner_temp="$4"
	shift 4
	mkdir -p "$runner_temp"
	env PATH="$bin:$PATH" GH_STATE="$state" RUNNER_TEMP="$runner_temp" \
		GH_TOKEN="fixture-token" GITHUB_RUN_ID="999999" \
		RELEASE_WAIT_ATTEMPTS="2" RELEASE_WAIT_SECONDS="0" \
		"$@" "$interpreter" "$script"
}

# =========================================================================
# 1. Fresh release (0 assets) + dry_run + arm64 memory bounds + pre-build
# =========================================================================

fresh_state="$work/state-fresh"
fresh_rt="$work/rt-fresh"
init_gh_state "$fresh_state"

expect_success "validate baseline accepts fresh empty draft release" \
	run_step "$steps_dir/validate_baseline.sh" "$fresh_state" "$fresh_rt"
[ -f "$fresh_rt/release-baseline/baseline.json" ] || fail "baseline.json was not written"
jq -e '.release_id == 9001 and (.assets | length) == 0 and (.trusted_run_ids | length) == 0' \
	"$fresh_rt/release-baseline/baseline.json" >/dev/null || fail "unexpected fresh baseline.json"
pass "fresh baseline.json records empty inventory and release_id"

out_devtools_fresh="$fresh_rt/devtools.out"
: >"$out_devtools_fresh"
expect_success "devtools check sees 0/2 assets and sets reuse=false" \
	run_step "$steps_dir/devtools_check.sh" "$fresh_state" "$fresh_rt" \
	env BASELINE_FILE="$fresh_rt/release-baseline/baseline.json" GITHUB_OUTPUT="$out_devtools_fresh"
assert_contains "$out_devtools_fresh" "reuse=false" "devtools reuse=false on fresh release"

mkdir -p "$fresh_rt/devtools"
printf 'new-devtools-tar\n' >"$fresh_rt/devtools/leptoskit-devtools-${VERSION}.tar.gz"
sha256_file "$fresh_rt/devtools/leptoskit-devtools-${VERSION}.tar.gz" >"$fresh_rt/devtools/leptoskit-devtools-${VERSION}.tar.gz.sha256"
expect_success "devtools upload succeeds without --clobber on fresh release" \
	run_step "$steps_dir/devtools_upload.sh" "$fresh_state" "$fresh_rt" \
	env BASELINE_FILE="$fresh_rt/release-baseline/baseline.json"
if grep -Fq -- "--clobber" "$fresh_state/uploads.log"; then
	fail "devtools upload must not pass --clobber"
fi
assert_contains "$fresh_state/uploads.log" "leptoskit-devtools-${VERSION}.tar.gz" "devtools upload recorded"
pass "devtools upload omits --clobber"

out_dry="$fresh_rt/dry.out"
: >"$out_dry"
: >"$fresh_state/gh.log"
expect_success "dry_run recovery plan emits all needs without gh API queries" \
	run_step "$steps_dir/upload_plan.sh" "$fresh_state" "$fresh_rt" \
	env TARGET="x86_64-unknown-linux-gnu" DRY_RUN="true" \
	BASELINE_FILE="$fresh_rt/release-baseline/baseline.json" GITHUB_OUTPUT="$out_dry"
[ ! -s "$fresh_state/gh.log" ] || fail "dry_run should not invoke gh"
for key in need_any need_cli need_cloud_platform need_cloud_worker need_cloud_notifications need_cloud_control; do
	assert_contains "$out_dry" "${key}=true" "dry_run sets $key=true"
done
pass "dry_run preserves full build matrix with zero API calls"

for target in x86_64-unknown-linux-gnu x86_64-pc-windows-msvc; do
	plan_out="$fresh_rt/plan-${target}.out"
	: >"$plan_out"
	expect_success "fresh release plan needs all 5 sets for $target" \
		run_step "$steps_dir/upload_plan.sh" "$fresh_state" "$fresh_rt" \
		env TARGET="$target" DRY_RUN="false" \
		BASELINE_FILE="$fresh_rt/release-baseline/baseline.json" GITHUB_OUTPUT="$plan_out"
	for key in need_any need_cli need_cloud_platform need_cloud_worker need_cloud_notifications need_cloud_control; do
		assert_contains "$plan_out" "${key}=true" "fresh $target sets $key=true"
	done
done

# ARM64 Linux linker memory bounds & passthrough preservation
arm64_env="$fresh_rt/arm64.env"
: >"$arm64_env"
expect_success "arm64 linker bounds preserve musl CROSS_BUILD_ENV_PASSTHROUGH" \
	run_step "$steps_dir/arm64_bounds.sh" "$fresh_state" "$fresh_rt" \
	env RUSTFLAGS="-C target-feature=+crt-static" CROSS_BUILD_ENV_PASSTHROUGH="TARGET_CFLAGS" GITHUB_ENV="$arm64_env"
assert_contains "$arm64_env" "--no-keep-memory" "arm64 RUSTFLAGS includes --no-keep-memory"
assert_contains "$arm64_env" "--reduce-memory-overheads" "arm64 RUSTFLAGS includes --reduce-memory-overheads"
assert_contains "$arm64_env" "CARGO_BUILD_JOBS=1" "arm64 sets CARGO_BUILD_JOBS=1"
assert_contains "$arm64_env" "MALLOC_ARENA_MAX=2" "arm64 sets MALLOC_ARENA_MAX=2"
assert_contains "$arm64_env" "CROSS_BUILD_ENV_PASSTHROUGH=TARGET_CFLAGS RUSTFLAGS CARGO_BUILD_JOBS MALLOC_ARENA_MAX" "arm64 preserves TARGET_CFLAGS passthrough"
pass "arm64 bounds configure RUSTFLAGS, CARGO_BUILD_JOBS=1, MALLOC_ARENA_MAX=2, and passthrough"

# Sequential pre-build of leptoskit and lk (--jobs 1 on arm64 linux, cross for musl)
prebuild_log="$fresh_rt/prebuild.log"
: >"$prebuild_log"
expect_success "pre-build builds leptoskit then lk with --jobs 1 on arm64 musl" \
	run_step "$steps_dir/prebuild_cli.sh" "$fresh_state" "$fresh_rt" \
	env TARGET="aarch64-unknown-linux-musl" LEPTOSKIT_DEVTOOLS_UI_SHA256="$(printf '0%.0s' {1..64})" BUILD_LOG="$prebuild_log"
assert_contains "$prebuild_log" "cross build --profile dist --bin leptoskit --locked --manifest-path crates/leptoskit_cli/Cargo.toml --target aarch64-unknown-linux-musl --jobs 1" "prebuild leptoskit arm64 musl"
assert_contains "$prebuild_log" "cross build --profile dist --bin lk --locked --manifest-path crates/leptoskit_cli/Cargo.toml --target aarch64-unknown-linux-musl --jobs 1" "prebuild lk arm64 musl"
pass "pre-build runs sequentially with --jobs 1 on arm64 musl"

# macOS runs `shell: bash` with /bin/bash 3.2, where a `set -u` script dies on
# an empty `"${array[@]}"` expansion. The extracted step must build both
# binaries there for Darwin (no optional arguments) and keep `--jobs 1` with
# cargo or cross on ARM Linux.
runner_bash=/bin/bash
[ -x "$runner_bash" ] || fail "expected $runner_bash to exist"
runner_bash_version="$("$runner_bash" -c "printf '%s' \"\$BASH_VERSION\"")"
[ -n "$runner_bash_version" ] || fail "could not read the version of $runner_bash"
printf 'Running the pre-build regression under %s (%s)\n' "$runner_bash" "$runner_bash_version"

prebuild_cases=(
	"x86_64-apple-darwin:cargo:"
	"aarch64-apple-darwin:cargo:"
	"aarch64-unknown-linux-gnu:cargo: --jobs 1"
	"aarch64-unknown-linux-musl:cross: --jobs 1"
)
for entry in "${prebuild_cases[@]}"; do
	target="${entry%%:*}"
	rest="${entry#*:}"
	tool="${rest%%:*}"
	extra="${rest#*:}"
	build_log="$fresh_rt/prebuild-${target}-runner-bash.log"
	: >"$build_log"
	expect_success "pre-build builds both binaries under /bin/bash $runner_bash_version on $target" \
		run_step_with_bash "$runner_bash" "$steps_dir/prebuild_cli.sh" "$fresh_state" "$fresh_rt" \
		env TARGET="$target" LEPTOSKIT_DEVTOOLS_UI_SHA256="$(printf '0%.0s' {1..64})" BUILD_LOG="$build_log"
	expected="$(
		printf '%s build --profile dist --bin leptoskit --locked --manifest-path crates/leptoskit_cli/Cargo.toml --target %s%s\n' "$tool" "$target" "$extra"
		printf '%s build --profile dist --bin lk --locked --manifest-path crates/leptoskit_cli/Cargo.toml --target %s%s' "$tool" "$target" "$extra"
	)"
	actual="$(cat "$build_log")"
	[ "$actual" = "$expected" ] || fail "pre-build under /bin/bash on $target logged '$actual', expected '$expected'"
	pass "pre-build runs sequentially under /bin/bash with $tool$extra on $target"
done

# =========================================================================
# 2. Partial recovery matching exact v0.5.0 attempt-1 96-asset state
# =========================================================================

partial_state="$work/state-partial"
partial_rt="$work/rt-partial"
init_gh_state "$partial_state" 9500 true
add_trusted_push_run "$partial_state" 48987889355 "2026-12-10T10:00:00Z" "2026-12-10T10:30:00Z"

# shellcheck disable=SC2034 # Incremented via printf -v by add_* helpers.
next_id=5000
devtools_sha="$(add_devtools_assets "$partial_state" next_id "2026-12-10T10:06:00Z")"

# Complete targets in v0.5.0 attempt-1 state: Windows (40) + x86_64 Linux (30)
for target in x86_64-unknown-linux-gnu x86_64-unknown-linux-musl x86_64-pc-windows-msvc aarch64-pc-windows-msvc; do
	crlf=0
	if [[ "$target" == *-windows-msvc ]]; then
		crlf=1
	fi
	for prefix in "${ALL_PREFIXES[@]}"; do
		add_binary_set_assets "$partial_state" "$target" "$prefix" next_id "2026-12-10T10:15:00Z" "$crlf"
	done
done

# Both macOS targets (x86_64-apple-darwin + aarch64-apple-darwin): 4 complete sets (24), missing leptoskit-cloud-control
for target in x86_64-apple-darwin aarch64-apple-darwin; do
	for prefix in leptoskit leptoskit-cloud-platform leptoskit-cloud-worker leptoskit-cloud-notifications; do
		add_binary_set_assets "$partial_state" "$target" "$prefix" next_id "2026-12-10T10:20:00Z"
	done
done

expect_success "validate baseline accepts exact v0.5.0 partial release (96 assets)" \
	run_step "$steps_dir/validate_baseline.sh" "$partial_state" "$partial_rt"
jq -e '.release_id == 9500 and (.assets | length) == 96 and .trusted_run_ids == [48987889355]' \
	"$partial_rt/release-baseline/baseline.json" >/dev/null || fail "partial baseline.json mismatch"
pass "partial baseline.json captures all 96 pre-existing assets and trusted run"

partial_96_state="$work/state-partial-96"
cp -R "$partial_state" "$partial_96_state"

# Positive job-window check: when all owning jobs are present and match asset timestamps, validate passes
job_window_ok_state="$work/state-job-window-ok"
cp -R "$partial_96_state" "$job_window_ok_state"
cat >"$job_window_ok_state/jobs-48987889355-1.json" <<'EOF'
{
  "jobs": [
    {"name": "validate", "conclusion": "success", "started_at": "2026-12-10T10:00:05Z", "completed_at": "2026-12-10T10:02:00Z"},
    {"name": "build the DevTools interface", "conclusion": "success", "started_at": "2026-12-10T10:04:00Z", "completed_at": "2026-12-10T10:08:00Z"},
    {"name": "build x86_64-unknown-linux-gnu", "conclusion": "success", "started_at": "2026-12-10T10:10:00Z", "completed_at": "2026-12-10T10:18:00Z"},
    {"name": "build x86_64-unknown-linux-musl", "conclusion": "success", "started_at": "2026-12-10T10:10:00Z", "completed_at": "2026-12-10T10:18:00Z"},
    {"name": "build x86_64-pc-windows-msvc", "conclusion": "success", "started_at": "2026-12-10T10:10:00Z", "completed_at": "2026-12-10T10:18:00Z"},
    {"name": "build aarch64-pc-windows-msvc", "conclusion": "success", "started_at": "2026-12-10T10:10:00Z", "completed_at": "2026-12-10T10:18:00Z"},
    {"name": "build x86_64-apple-darwin", "conclusion": "success", "started_at": "2026-12-10T10:18:00Z", "completed_at": "2026-12-10T10:25:00Z"},
    {"name": "build aarch64-apple-darwin", "conclusion": "success", "started_at": "2026-12-10T10:18:00Z", "completed_at": "2026-12-10T10:25:00Z"}
  ]
}
EOF
expect_success "validate baseline accepts partial release when all owning job windows match" \
	run_step "$steps_dir/validate_baseline.sh" "$job_window_ok_state" "$work/rt-jobwin-ok"

# Check Condition B trusted run (workflow_dispatch on main with validate success + release-baseline-$RELEASE_TAG artifact)
cond_b_state="$work/state-cond-b"
cond_b_rt="$work/rt-cond-b"
cp -R "$partial_state" "$cond_b_state"
cat >"$cond_b_state/runs.json" <<'EOF'
{
  "workflow_runs": [
    {
      "id": 77701,
      "event": "workflow_dispatch",
      "head_sha": "2222222222222222222222222222222222222222",
      "head_branch": "main",
      "status": "completed",
      "created_at": "2026-12-10T10:00:00Z",
      "updated_at": "2026-12-10T10:30:00Z",
      "run_attempt": 2
    }
  ]
}
EOF
echo '{"jobs":[{"name":"validate","conclusion":"success","started_at":"2026-12-10T10:00:10Z","completed_at":"2026-12-10T10:02:00Z"}]}' >"$cond_b_state/jobs-77701-1.json"
echo '{"jobs":[{"name":"upload-assets","conclusion":"failure","started_at":"2026-12-10T10:10:00Z","completed_at":"2026-12-10T10:30:00Z"}]}' >"$cond_b_state/jobs-77701-2.json"
echo '{"artifacts":[{"name":"release-baseline-v0.5.0","expired":false}]}' >"$cond_b_state/artifacts-77701.json"
expect_success "validate baseline accepts workflow_dispatch on main with validate success across attempts + tag artifact" \
	run_step "$steps_dir/validate_baseline.sh" "$cond_b_state" "$cond_b_rt"

# DevTools reuse on partial state
devtools_out="$partial_rt/devtools-reuse.out"
: >"$devtools_out"
expect_success "devtools check reuses valid existing archive" \
	run_step "$steps_dir/devtools_check.sh" "$partial_state" "$partial_rt" \
	env BASELINE_FILE="$partial_rt/release-baseline/baseline.json" GITHUB_OUTPUT="$devtools_out"
assert_contains "$devtools_out" "reuse=true" "devtools reuse=true"
assert_contains "$devtools_out" "sha256=$devtools_sha" "devtools emits verified sha256"

# Complete x86_64 Linux and Windows targets skip all 5
for target in x86_64-unknown-linux-gnu x86_64-unknown-linux-musl x86_64-pc-windows-msvc aarch64-pc-windows-msvc; do
	plan_complete="$partial_rt/plan-${target}.out"
	: >"$plan_complete"
	expect_success "plan skips all 5 sets for complete $target" \
		run_step "$steps_dir/upload_plan.sh" "$partial_state" "$partial_rt" \
		env TARGET="$target" DRY_RUN="false" \
		BASELINE_FILE="$partial_rt/release-baseline/baseline.json" GITHUB_OUTPUT="$plan_complete"
	for key in need_any need_cli need_cloud_platform need_cloud_worker need_cloud_notifications need_cloud_control; do
		assert_contains "$plan_complete" "${key}=false" "$target sets $key=false"
	done
done

# Partial macOS targets (aarch64-apple-darwin and x86_64-apple-darwin) need ONLY cloud_control
for mac_target in aarch64-apple-darwin x86_64-apple-darwin; do
	plan_mac="$partial_rt/plan-${mac_target}.out"
	: >"$plan_mac"
	expect_success "plan for $mac_target requests only cloud_control" \
		run_step "$steps_dir/upload_plan.sh" "$partial_state" "$partial_rt" \
		env TARGET="$mac_target" DRY_RUN="false" \
		BASELINE_FILE="$partial_rt/release-baseline/baseline.json" GITHUB_OUTPUT="$plan_mac"
	assert_contains "$plan_mac" "need_any=true" "$mac_target need_any=true"
	assert_contains "$plan_mac" "need_cli=false" "$mac_target skips cli"
	assert_contains "$plan_mac" "need_cloud_platform=false" "$mac_target skips cloud_platform"
	assert_contains "$plan_mac" "need_cloud_worker=false" "$mac_target skips cloud_worker"
	assert_contains "$plan_mac" "need_cloud_notifications=false" "$mac_target skips cloud_notifications"
	assert_contains "$plan_mac" "need_cloud_control=true" "$mac_target needs cloud_control"
done

# Empty ARM64 Linux targets need all 5
for arm_target in aarch64-unknown-linux-gnu aarch64-unknown-linux-musl; do
	plan_arm64="$partial_rt/plan-${arm_target}.out"
	: >"$plan_arm64"
	expect_success "plan for missing $arm_target requests all 5" \
		run_step "$steps_dir/upload_plan.sh" "$partial_state" "$partial_rt" \
		env TARGET="$arm_target" DRY_RUN="false" \
		BASELINE_FILE="$partial_rt/release-baseline/baseline.json" GITHUB_OUTPUT="$plan_arm64"
	for key in need_any need_cli need_cloud_platform need_cloud_worker need_cloud_notifications need_cloud_control; do
		assert_contains "$plan_arm64" "${key}=true" "$arm_target sets $key=true"
	done
done

# Guard passes for missing cloud_control, fails for existing cli
expect_success "guard-upload passes for missing leptoskit-cloud-control on aarch64-apple-darwin" \
	env PATH="$bin:$PATH" GH_STATE="$partial_state" GH_TOKEN="fixture" \
	BASELINE_FILE="$partial_rt/release-baseline/baseline.json" \
	bash "$partial_rt/guard-upload.sh" "leptoskit-cloud-control-aarch64-apple-darwin-${RELEASE_TAG}"

# Complete the remaining sets and verify target + full 132-asset attest-assets
for mac_target in x86_64-apple-darwin aarch64-apple-darwin; do
	add_binary_set_assets "$partial_state" "$mac_target" "leptoskit-cloud-control" next_id "2026-12-10T10:25:00Z"
done
expect_success "verify target release assets succeeds for recovered aarch64-apple-darwin" \
	run_step "$steps_dir/upload_verify.sh" "$partial_state" "$partial_rt" \
	env TARGET="aarch64-apple-darwin" BASELINE_FILE="$partial_rt/release-baseline/baseline.json"

for target in aarch64-unknown-linux-gnu aarch64-unknown-linux-musl; do
	for prefix in "${ALL_PREFIXES[@]}"; do
		add_binary_set_assets "$partial_state" "$target" "$prefix" next_id "2026-12-10T10:40:00Z"
	done
done

expect_success "attest-assets verifies all 132 downloaded assets and checksums" \
	run_step "$steps_dir/attest_download.sh" "$partial_state" "$partial_rt" \
	env DEVTOOLS_SHA256="$devtools_sha" BASELINE_FILE="$partial_rt/release-baseline/baseline.json"
[ "$(find "$partial_rt/release-asset-attestations" -maxdepth 1 -type f | wc -l | tr -d ' ')" = "132" ] ||
	fail "attest-assets did not retain 132 files"
pass "attest-assets retained all 132 verified assets"

# =========================================================================
# 3. Fail-closed negative cases
# =========================================================================

# 3a. Already public release (isDraft: false)
pub_state="$work/state-public"
cp -R "$partial_state" "$pub_state"
jq '.isDraft = false' "$pub_state/release.json" >"$pub_state/release.json.tmp"
mv "$pub_state/release.json.tmp" "$pub_state/release.json"

expect_failure "validate baseline rejects already-public release" "must still be a draft" \
	run_step "$steps_dir/validate_baseline.sh" "$pub_state" "$work/rt-pub"
expect_failure "devtools check rejects already-public release" "no longer a draft" \
	run_step "$steps_dir/devtools_check.sh" "$pub_state" "$partial_rt" \
	env BASELINE_FILE="$partial_rt/release-baseline/baseline.json" GITHUB_OUTPUT="$work/rt-pub-dt.out"
expect_failure "upload plan rejects already-public release" "no longer a draft" \
	run_step "$steps_dir/upload_plan.sh" "$pub_state" "$partial_rt" \
	env TARGET="x86_64-unknown-linux-gnu" DRY_RUN="false" \
	BASELINE_FILE="$partial_rt/release-baseline/baseline.json" GITHUB_OUTPUT="$work/rt-pub-plan.out"
expect_failure "guard-upload rejects already-public release" "no longer a draft" \
	env PATH="$bin:$PATH" GH_STATE="$pub_state" GH_TOKEN="fixture" \
	BASELINE_FILE="$partial_rt/release-baseline/baseline.json" \
	bash "$partial_rt/guard-upload.sh" "leptoskit-aarch64-unknown-linux-gnu-${RELEASE_TAG}"
expect_failure "attest-assets rejects already-public release" "no longer a draft" \
	run_step "$steps_dir/attest_download.sh" "$pub_state" "$partial_rt" \
	env DEVTOOLS_SHA256="$devtools_sha" BASELINE_FILE="$partial_rt/release-baseline/baseline.json"

# 3b. Partial asset sets (1/3 Unix, 2/3 Unix, 2/4 Windows, 3/4 Windows, 1/2 DevTools)
make_partial_drop_case() {
	local dst="$1"
	shift
	cp -R "$partial_state" "$dst"
	for drop_name in "$@"; do
		jq --arg n "$drop_name" '.assets |= map(select(.name != $n))' "$dst/release.json" >"$dst/release.json.tmp"
		mv "$dst/release.json.tmp" "$dst/release.json"
		rm -f "$dst/assets/$drop_name"
	done
}

# 1/3 Unix (drop .sha256 and .sha512)
p_unix_1="$work/state-p-unix-1"
make_partial_drop_case "$p_unix_1" \
	"leptoskit-x86_64-unknown-linux-gnu-${RELEASE_TAG}.sha256" \
	"leptoskit-x86_64-unknown-linux-gnu-${RELEASE_TAG}.sha512"
expect_failure "validate rejects 1/3 Unix binary set" "partial asset group" \
	run_step "$steps_dir/validate_baseline.sh" "$p_unix_1" "$work/rt-pu1"
# Use clean empty baseline directory (with lib.sh) so fetch_and_verify_draft_release passes before group check
mkdir -p "$work/empty-baseline-dir"
cp "$fresh_rt/release-baseline/lib.sh" "$work/empty-baseline-dir/lib.sh"
jq '.release_id = 9500' "$fresh_rt/release-baseline/baseline.json" >"$work/empty-baseline-dir/baseline.json"
empty_base_9500="$work/empty-baseline-dir/baseline.json"
expect_failure "upload plan rejects 1/3 Unix binary set" "Partial binary asset set" \
	run_step "$steps_dir/upload_plan.sh" "$p_unix_1" "$work/rt-pu1-plan" \
	env TARGET="x86_64-unknown-linux-gnu" DRY_RUN="false" \
	BASELINE_FILE="$empty_base_9500" GITHUB_OUTPUT="$work/pu1.out"

# 2/3 Unix (drop .sha512)
p_unix_2="$work/state-p-unix-2"
make_partial_drop_case "$p_unix_2" "leptoskit-x86_64-unknown-linux-gnu-${RELEASE_TAG}.sha512"
expect_failure "validate rejects 2/3 Unix binary set" "partial asset group" \
	run_step "$steps_dir/validate_baseline.sh" "$p_unix_2" "$work/rt-pu2"
expect_failure "upload plan rejects 2/3 Unix binary set" "Partial binary asset set" \
	run_step "$steps_dir/upload_plan.sh" "$p_unix_2" "$work/rt-pu2-plan" \
	env TARGET="x86_64-unknown-linux-gnu" DRY_RUN="false" \
	BASELINE_FILE="$empty_base_9500" GITHUB_OUTPUT="$work/pu2.out"

# 2/4 Windows (drop .sha256 and .sha512)
p_win_2="$work/state-p-win-2"
make_partial_drop_case "$p_win_2" \
	"leptoskit-x86_64-pc-windows-msvc-${RELEASE_TAG}.sha256" \
	"leptoskit-x86_64-pc-windows-msvc-${RELEASE_TAG}.sha512"
expect_failure "validate rejects 2/4 Windows binary set" "partial asset group" \
	run_step "$steps_dir/validate_baseline.sh" "$p_win_2" "$work/rt-pw2"
expect_failure "upload plan rejects 2/4 Windows binary set" "Partial binary asset set" \
	run_step "$steps_dir/upload_plan.sh" "$p_win_2" "$work/rt-pw2-plan" \
	env TARGET="x86_64-pc-windows-msvc" DRY_RUN="false" \
	BASELINE_FILE="$empty_base_9500" GITHUB_OUTPUT="$work/pw2.out"

# 3/4 Windows (drop .zip)
p_win_3="$work/state-p-win-3"
make_partial_drop_case "$p_win_3" "leptoskit-x86_64-pc-windows-msvc-${RELEASE_TAG}.zip"
expect_failure "validate rejects 3/4 Windows binary set" "partial asset group" \
	run_step "$steps_dir/validate_baseline.sh" "$p_win_3" "$work/rt-pw3"
expect_failure "upload plan rejects 3/4 Windows binary set" "Partial binary asset set" \
	run_step "$steps_dir/upload_plan.sh" "$p_win_3" "$work/rt-pw3-plan" \
	env TARGET="x86_64-pc-windows-msvc" DRY_RUN="false" \
	BASELINE_FILE="$empty_base_9500" GITHUB_OUTPUT="$work/pw3.out"

# 1/2 DevTools
p_dt_1="$work/state-p-dt-1"
make_partial_drop_case "$p_dt_1" "leptoskit-devtools-${VERSION}.tar.gz.sha256"
expect_failure "validate rejects 1/2 DevTools set" "partial asset group" \
	run_step "$steps_dir/validate_baseline.sh" "$p_dt_1" "$work/rt-pdt1"
expect_failure "devtools check rejects 1/2 DevTools set" "Partial DevTools asset set" \
	run_step "$steps_dir/devtools_check.sh" "$p_dt_1" "$work/rt-pdt1-dt" \
	env BASELINE_FILE="$empty_base_9500" GITHUB_OUTPUT="$work/pdt1.out"

# 3c. Corrupted .sha256 / .sha512 mismatch or missing Windows .zip checksum entry
update_asset_digest_in_json() {
	local state="$1"
	local name="$2"
	local new_digest new_size
	new_digest="sha256:$(sha256_file "$state/assets/$name")"
	new_size="$(wc -c <"$state/assets/$name" | tr -d ' ')"
	jq --arg n "$name" --arg d "$new_digest" --argjson s "$new_size" \
		'.assets |= map(if .name == $n then .digest = $d | .size = $s else . end)' \
		"$state/release.json" >"$state/release.json.tmp"
	mv "$state/release.json.tmp" "$state/release.json"
}

bad_sha256_state="$work/state-bad-sha256"
cp -R "$partial_state" "$bad_sha256_state"
printf '%s  leptoskit-x86_64-unknown-linux-gnu-%s.tar.gz\n' "$(printf 'f%.0s' {1..64})" "$RELEASE_TAG" \
	>"$bad_sha256_state/assets/leptoskit-x86_64-unknown-linux-gnu-${RELEASE_TAG}.sha256"
update_asset_digest_in_json "$bad_sha256_state" "leptoskit-x86_64-unknown-linux-gnu-${RELEASE_TAG}.sha256"
expect_failure "upload plan rejects Unix .sha256 mismatch" "Checksum mismatch (sha256)" \
	run_step "$steps_dir/upload_plan.sh" "$bad_sha256_state" "$work/rt-bs256" \
	env TARGET="x86_64-unknown-linux-gnu" DRY_RUN="false" \
	BASELINE_FILE="$empty_base_9500" GITHUB_OUTPUT="$work/bs256.out"
expect_failure "attest-assets rejects Unix .sha256 mismatch" "Checksum mismatch (sha256)" \
	run_step "$steps_dir/attest_download.sh" "$bad_sha256_state" "$work/rt-bs256-att" \
	env DEVTOOLS_SHA256="$devtools_sha" BASELINE_FILE="$empty_base_9500"

bad_sha512_state="$work/state-bad-sha512"
cp -R "$partial_state" "$bad_sha512_state"
printf '%s  leptoskit-x86_64-unknown-linux-gnu-%s.tar.gz\n' "$(printf 'f%.0s' {1..128})" "$RELEASE_TAG" \
	>"$bad_sha512_state/assets/leptoskit-x86_64-unknown-linux-gnu-${RELEASE_TAG}.sha512"
update_asset_digest_in_json "$bad_sha512_state" "leptoskit-x86_64-unknown-linux-gnu-${RELEASE_TAG}.sha512"
expect_failure "upload plan rejects Unix .sha512 mismatch" "Checksum mismatch (sha512)" \
	run_step "$steps_dir/upload_plan.sh" "$bad_sha512_state" "$work/rt-bs512" \
	env TARGET="x86_64-unknown-linux-gnu" DRY_RUN="false" \
	BASELINE_FILE="$empty_base_9500" GITHUB_OUTPUT="$work/bs512.out"
expect_failure "attest-assets rejects Unix .sha512 mismatch" "Checksum mismatch (sha512)" \
	run_step "$steps_dir/attest_download.sh" "$bad_sha512_state" "$work/rt-bs512-att" \
	env DEVTOOLS_SHA256="$devtools_sha" BASELINE_FILE="$empty_base_9500"

missing_zip_entry_state="$work/state-missing-zip-entry"
cp -R "$partial_state" "$missing_zip_entry_state"
win_base="leptoskit-x86_64-pc-windows-msvc-${RELEASE_TAG}"
printf '%s *%s.tar.gz\n' "$(sha256_file "$missing_zip_entry_state/assets/${win_base}.tar.gz")" "$win_base" \
	>"$missing_zip_entry_state/assets/${win_base}.sha256"
update_asset_digest_in_json "$missing_zip_entry_state" "${win_base}.sha256"
expect_failure "upload plan rejects Windows .sha256 missing .zip entry" "expected 2" \
	run_step "$steps_dir/upload_plan.sh" "$missing_zip_entry_state" "$work/rt-mze" \
	env TARGET="x86_64-pc-windows-msvc" DRY_RUN="false" \
	BASELINE_FILE="$empty_base_9500" GITHUB_OUTPUT="$work/mze.out"
expect_failure "attest-assets rejects Windows .sha256 missing .zip entry" "expected 2" \
	run_step "$steps_dir/attest_download.sh" "$missing_zip_entry_state" "$work/rt-mze-att" \
	env DEVTOOLS_SHA256="$devtools_sha" BASELINE_FILE="$empty_base_9500"

bad_win_zip_sha512_state="$work/state-bad-win-zip-sha512"
cp -R "$partial_state" "$bad_win_zip_sha512_state"
printf '%s *%s.tar.gz\n%s *%s.zip\n' \
	"$(sha512_file "$bad_win_zip_sha512_state/assets/${win_base}.tar.gz")" "$win_base" \
	"$(printf 'e%.0s' {1..128})" "$win_base" \
	>"$bad_win_zip_sha512_state/assets/${win_base}.sha512"
update_asset_digest_in_json "$bad_win_zip_sha512_state" "${win_base}.sha512"
expect_failure "upload plan rejects Windows .zip .sha512 mismatch" "Checksum mismatch (sha512)" \
	run_step "$steps_dir/upload_plan.sh" "$bad_win_zip_sha512_state" "$work/rt-bwz512" \
	env TARGET="x86_64-pc-windows-msvc" DRY_RUN="false" \
	BASELINE_FILE="$empty_base_9500" GITHUB_OUTPUT="$work/bwz512.out"
expect_failure "attest-assets rejects Windows .zip .sha512 mismatch" "Checksum mismatch (sha512)" \
	run_step "$steps_dir/attest_download.sh" "$bad_win_zip_sha512_state" "$work/rt-bwz512-att" \
	env DEVTOOLS_SHA256="$devtools_sha" BASELINE_FILE="$empty_base_9500"

# 3d. API .digest mismatch vs downloaded bytes
digest_mismatch_state="$work/state-digest-mismatch"
cp -R "$partial_state" "$digest_mismatch_state"
printf 'corrupted-downloaded-bytes\n' >"$digest_mismatch_state/assets/leptoskit-x86_64-unknown-linux-gnu-${RELEASE_TAG}.tar.gz"
expect_failure "upload plan rejects downloaded archive vs API digest mismatch" "does not match release API digest" \
	run_step "$steps_dir/upload_plan.sh" "$digest_mismatch_state" "$work/rt-dm" \
	env TARGET="x86_64-unknown-linux-gnu" DRY_RUN="false" \
	BASELINE_FILE="$partial_rt/release-baseline/baseline.json" GITHUB_OUTPUT="$work/dm.out"
expect_failure "attest-assets rejects downloaded archive vs API digest mismatch" "does not match API digest" \
	run_step "$steps_dir/attest_download.sh" "$digest_mismatch_state" "$work/rt-dm-att" \
	env DEVTOOLS_SHA256="$devtools_sha" BASELINE_FILE="$partial_rt/release-baseline/baseline.json"

dt_digest_mismatch_state="$work/state-dt-digest-mismatch"
cp -R "$partial_state" "$dt_digest_mismatch_state"
printf 'corrupted-devtools-bytes\n' >"$dt_digest_mismatch_state/assets/leptoskit-devtools-${VERSION}.tar.gz"
expect_failure "devtools check rejects downloaded archive vs API digest mismatch" "does not match release API digest" \
	run_step "$steps_dir/devtools_check.sh" "$dt_digest_mismatch_state" "$work/rt-dtdm" \
	env BASELINE_FILE="$partial_rt/release-baseline/baseline.json" GITHUB_OUTPUT="$work/dtdm.out"

# 3e. DevTools hash mismatch vs devtools-ui expected hash (and .sha256 text mismatch)
dt_text_mismatch_state="$work/state-dt-text-mismatch"
cp -R "$partial_state" "$dt_text_mismatch_state"
printf '%s\n' "$(printf 'e%.0s' {1..64})" >"$dt_text_mismatch_state/assets/leptoskit-devtools-${VERSION}.tar.gz.sha256"
update_asset_digest_in_json "$dt_text_mismatch_state" "leptoskit-devtools-${VERSION}.tar.gz.sha256"
expect_failure "devtools check rejects .sha256 file mismatch vs archive" "do not match archive sha256" \
	run_step "$steps_dir/devtools_check.sh" "$dt_text_mismatch_state" "$work/rt-dttm" \
	env BASELINE_FILE="$empty_base_9500" GITHUB_OUTPUT="$work/dttm.out"
expect_failure "attest-assets rejects wrong DEVTOOLS_SHA256 vs downloaded DevTools archive" "!= devtools-ui output" \
	run_step "$steps_dir/attest_download.sh" "$partial_state" "$work/rt-dtatt" \
	env DEVTOOLS_SHA256="$(printf 'd%.0s' {1..64})" BASELINE_FILE="$partial_rt/release-baseline/baseline.json"

# 3f. Unexpected/stray asset filename on release
stray_state="$work/state-stray"
cp -R "$partial_state" "$stray_state"
printf 'stray-bytes\n' >"$stray_state/assets/leptoskit-x86_64-unknown-linux-gnu-${RELEASE_TAG}.sig"
add_asset_to_state "$stray_state" "leptoskit-x86_64-unknown-linux-gnu-${RELEASE_TAG}.sig" 99999 "2026-12-10T10:20:00Z" "2026-12-10T10:20:00Z"
expect_failure "validate rejects unexpected stray asset on draft release" "unexpected stray asset" \
	run_step "$steps_dir/validate_baseline.sh" "$stray_state" "$work/rt-stray-val"
expect_failure "upload plan rejects stray asset for target" "unexpected stray asset for x86_64-unknown-linux-gnu" \
	run_step "$steps_dir/upload_plan.sh" "$stray_state" "$work/rt-stray-plan" \
	env TARGET="x86_64-unknown-linux-gnu" DRY_RUN="false" \
	BASELINE_FILE="$empty_base_9500" GITHUB_OUTPUT="$work/stray.out"
expect_failure "attest-assets rejects release with 133 assets including stray" "expected 132 release assets" \
	run_step "$steps_dir/attest_download.sh" "$stray_state" "$work/rt-stray-att" \
	env DEVTOOLS_SHA256="$devtools_sha" BASELINE_FILE="$partial_rt/release-baseline/baseline.json"

# 3g. Missing trusted prior publish.yml run or timestamp outside trusted runs
no_run_state="$work/state-no-run"
cp -R "$partial_state" "$no_run_state"
echo '{"workflow_runs":[]}' >"$no_run_state/runs.json"
expect_failure "validate rejects pre-existing assets with no trusted prior run" "no trusted prior publish.yml run" \
	run_step "$steps_dir/validate_baseline.sh" "$no_run_state" "$work/rt-norun"

# Wrong tag artifact on main dispatch must NOT count as trusted
wrong_tag_art_state="$work/state-wrong-tag-art"
cp -R "$cond_b_state" "$wrong_tag_art_state"
echo '{"artifacts":[{"name":"release-baseline-v0.4.0","expired":false}]}' >"$wrong_tag_art_state/artifacts-77701.json"
expect_failure "validate rejects main dispatch carrying wrong-tag baseline artifact" "no trusted prior publish.yml run" \
	run_step "$steps_dir/validate_baseline.sh" "$wrong_tag_art_state" "$work/rt-wrongtag"

# Asset created before trusted run window
early_asset_state="$work/state-early-asset"
cp -R "$partial_state" "$early_asset_state"
jq '.assets[0].createdAt = "2026-12-10T09:59:00Z"' "$early_asset_state/release.json" >"$early_asset_state/release.json.tmp"
mv "$early_asset_state/release.json.tmp" "$early_asset_state/release.json"
expect_failure "validate rejects asset created before trusted run window" "outside every trusted run/job window" \
	run_step "$steps_dir/validate_baseline.sh" "$early_asset_state" "$work/rt-early"

# Asset updated after trusted run window
late_asset_state="$work/state-late-asset"
cp -R "$partial_state" "$late_asset_state"
jq '.assets[0].updatedAt = "2026-12-10T10:35:00Z"' "$late_asset_state/release.json" >"$late_asset_state/release.json.tmp"
mv "$late_asset_state/release.json.tmp" "$late_asset_state/release.json"
expect_failure "validate rejects asset updated after trusted run window" "outside every trusted run/job window" \
	run_step "$steps_dir/validate_baseline.sh" "$late_asset_state" "$work/rt-late"

# Asset in out-of-band gap between two trusted runs
gap_asset_state="$work/state-gap-asset"
cp -R "$partial_state" "$gap_asset_state"
add_trusted_push_run "$gap_asset_state" 48987889399 "2026-12-10T12:00:00Z" "2026-12-10T12:30:00Z"
jq '.assets[0].createdAt = "2026-12-10T11:00:00Z" | .assets[0].updatedAt = "2026-12-10T11:00:00Z"' \
	"$gap_asset_state/release.json" >"$gap_asset_state/release.json.tmp"
mv "$gap_asset_state/release.json.tmp" "$gap_asset_state/release.json"
expect_failure "validate rejects asset in gap between two trusted runs" "outside every trusted run/job window" \
	run_step "$steps_dir/validate_baseline.sh" "$gap_asset_state" "$work/rt-gap"

# Asset created in run 1 and updated in run 2 (split across runs)
split_asset_state="$work/state-split-asset"
cp -R "$gap_asset_state" "$split_asset_state"
jq '.assets[0].createdAt = "2026-12-10T10:06:00Z" | .assets[0].updatedAt = "2026-12-10T12:10:00Z"' \
	"$split_asset_state/release.json" >"$split_asset_state/release.json.tmp"
mv "$split_asset_state/release.json.tmp" "$split_asset_state/release.json"
expect_failure "validate rejects asset created in run 1 and updated in run 2" "outside every trusted run/job window" \
	run_step "$steps_dir/validate_baseline.sh" "$split_asset_state" "$work/rt-split"

# Asset timestamp outside its completed owning job interval even while run is in_progress
job_window_state="$work/state-job-window"
cp -R "$partial_96_state" "$job_window_state"
jq '.workflow_runs[0].status = "in_progress"' "$job_window_state/runs.json" >"$job_window_state/runs.json.tmp"
mv "$job_window_state/runs.json.tmp" "$job_window_state/runs.json"
cat >"$job_window_state/jobs-48987889355-1.json" <<'EOF'
{
  "jobs": [
    {"name": "validate", "conclusion": "success", "started_at": "2026-12-10T10:00:05Z", "completed_at": "2026-12-10T10:02:00Z"},
    {"name": "build the DevTools interface", "conclusion": "success", "started_at": "2026-12-10T10:04:00Z", "completed_at": "2026-12-10T10:08:00Z"},
    {"name": "build x86_64-unknown-linux-gnu", "conclusion": "success", "started_at": "2026-12-10T10:10:00Z", "completed_at": "2026-12-10T10:18:00Z"}
  ]
}
EOF
jq '
  .assets |= map(
    if .name == "leptoskit-devtools-0.5.0.tar.gz" then
      .createdAt = "2026-12-10T10:25:00Z" | .updatedAt = "2026-12-10T10:25:00Z"
    else . end
  )
' "$job_window_state/release.json" >"$job_window_state/release.json.tmp"
mv "$job_window_state/release.json.tmp" "$job_window_state/release.json"
expect_failure "validate rejects asset outside completed owning job interval" \
	"asset leptoskit-devtools-0.5.0.tar.gz timestamps (created=2026-12-10T10:25:00Z, updated=2026-12-10T10:25:00Z) fall outside every trusted run/job window" \
	run_step "$steps_dir/validate_baseline.sh" "$job_window_state" "$work/rt-jobwin"

# Non-DevTools binary asset outside its completed owning job interval (while inside run and another target's job window)
job_window_nondt_state="$work/state-job-window-nondt"
cp -R "$partial_96_state" "$job_window_nondt_state"
jq '.workflow_runs[0].status = "in_progress"' "$job_window_nondt_state/runs.json" >"$job_window_nondt_state/runs.json.tmp"
mv "$job_window_nondt_state/runs.json.tmp" "$job_window_nondt_state/runs.json"
cat >"$job_window_nondt_state/jobs-48987889355-1.json" <<'EOF'
{
  "jobs": [
    {"name": "validate", "conclusion": "success", "started_at": "2026-12-10T10:00:05Z", "completed_at": "2026-12-10T10:02:00Z"},
    {"name": "build the DevTools interface", "conclusion": "success", "started_at": "2026-12-10T10:04:00Z", "completed_at": "2026-12-10T10:08:00Z"},
    {"name": "build x86_64-unknown-linux-gnu", "conclusion": "success", "started_at": "2026-12-10T10:10:00Z", "completed_at": "2026-12-10T10:18:00Z"},
    {"name": "build aarch64-pc-windows-msvc", "conclusion": "success", "started_at": "2026-12-10T10:20:00Z", "completed_at": "2026-12-10T10:30:00Z"}
  ]
}
EOF
jq --arg tag "$RELEASE_TAG" '
  .assets |= map(
    if (.name | contains("-aarch64-pc-windows-msvc-")) then
      .createdAt = "2026-12-10T10:22:00Z" | .updatedAt = "2026-12-10T10:22:00Z"
    elif .name == ("leptoskit-x86_64-unknown-linux-gnu-" + $tag + ".tar.gz") then
      .createdAt = "2026-12-10T10:25:00Z" | .updatedAt = "2026-12-10T10:25:00Z"
    else . end
  )
' "$job_window_nondt_state/release.json" >"$job_window_nondt_state/release.json.tmp"
mv "$job_window_nondt_state/release.json.tmp" "$job_window_nondt_state/release.json"
expect_failure "validate rejects non-DevTools asset outside completed owning job interval" \
	"asset leptoskit-x86_64-unknown-linux-gnu-${RELEASE_TAG}.tar.gz timestamps (created=2026-12-10T10:25:00Z, updated=2026-12-10T10:25:00Z) fall outside every trusted run/job window" \
	run_step "$steps_dir/validate_baseline.sh" "$job_window_nondt_state" "$work/rt-jobwin-nondt"

# 3h. Overwrite/race detection (baseline asset ID/digest mutation & pre-upload race)
mutated_id_state="$work/state-mutated-id"
cp -R "$partial_state" "$mutated_id_state"
jq '.assets |= map(if .name == "leptoskit-devtools-0.5.0.tar.gz" then .apiUrl = "https://api.github.com/repos/leptoskit/leptoskit/releases/assets/888888" else . end)' \
	"$mutated_id_state/release.json" >"$mutated_id_state/release.json.tmp"
mv "$mutated_id_state/release.json.tmp" "$mutated_id_state/release.json"

expect_failure "upload plan detects mutated baseline asset_id" "id changed" \
	run_step "$steps_dir/upload_plan.sh" "$mutated_id_state" "$work/rt-mutid-plan" \
	env TARGET="aarch64-unknown-linux-gnu" DRY_RUN="false" \
	BASELINE_FILE="$partial_rt/release-baseline/baseline.json" GITHUB_OUTPUT="$work/mutid.out"
expect_failure "guard-upload detects mutated baseline asset_id" "id changed" \
	env PATH="$bin:$PATH" GH_STATE="$mutated_id_state" GH_TOKEN="fixture" \
	BASELINE_FILE="$partial_rt/release-baseline/baseline.json" \
	bash "$partial_rt/guard-upload.sh" "leptoskit-aarch64-unknown-linux-gnu-${RELEASE_TAG}"
expect_failure "attest-assets detects mutated baseline asset_id" "id changed" \
	run_step "$steps_dir/attest_download.sh" "$mutated_id_state" "$work/rt-mutid-att" \
	env DEVTOOLS_SHA256="$devtools_sha" BASELINE_FILE="$partial_rt/release-baseline/baseline.json"

mutated_digest_state="$work/state-mutated-digest"
cp -R "$partial_state" "$mutated_digest_state"
jq --arg bad "sha256:$(printf '9%.0s' {1..64})" \
	'.assets |= map(if .name == "leptoskit-devtools-0.5.0.tar.gz" then .digest = $bad else . end)' \
	"$mutated_digest_state/release.json" >"$mutated_digest_state/release.json.tmp"
mv "$mutated_digest_state/release.json.tmp" "$mutated_digest_state/release.json"
expect_failure "upload verify detects mutated baseline asset digest" "digest mutated" \
	run_step "$steps_dir/upload_verify.sh" "$mutated_digest_state" "$partial_rt" \
	env TARGET="x86_64-unknown-linux-gnu" BASELINE_FILE="$partial_rt/release-baseline/baseline.json"

# Race: asset appears before upload_the_interface / guard-upload
race_dt_state="$work/state-race-dt"
init_gh_state "$race_dt_state" 9001 true
# shellcheck disable=SC2034 # Incremented via printf -v by add_devtools_assets.
race_id=100
add_devtools_assets "$race_dt_state" race_id >/dev/null
expect_failure "devtools upload fails closed if archive appeared before upload (race)" "already exists on draft release" \
	run_step "$steps_dir/devtools_upload.sh" "$race_dt_state" "$fresh_rt" \
	env BASELINE_FILE="$fresh_rt/release-baseline/baseline.json"

expect_failure "guard-upload fails closed if asset exists before upload (race)" "matching assets already exist" \
	env PATH="$bin:$PATH" GH_STATE="$partial_state" GH_TOKEN="fixture" \
	BASELINE_FILE="$partial_rt/release-baseline/baseline.json" \
	bash "$partial_rt/guard-upload.sh" "leptoskit-aarch64-apple-darwin-${RELEASE_TAG}"

# 3i. Archive binary payload checks (missing lk, missing leptoskit, missing lk.exe in zip, empty archive)
recompute_unix_set_checksums() {
	local state="$1"
	local base="$2"
	local t_sha256 t_sha512
	t_sha256="$(sha256_file "$state/assets/${base}.tar.gz")"
	t_sha512="$(sha512_file "$state/assets/${base}.tar.gz")"
	printf '%s  %s.tar.gz\n' "$t_sha256" "$base" >"$state/assets/${base}.sha256"
	printf '%s  %s.tar.gz\n' "$t_sha512" "$base" >"$state/assets/${base}.sha512"
	update_asset_digest_in_json "$state" "${base}.tar.gz"
	update_asset_digest_in_json "$state" "${base}.sha256"
	update_asset_digest_in_json "$state" "${base}.sha512"
}

missing_lk_state="$work/state-missing-lk"
cp -R "$partial_state" "$missing_lk_state"
x64_cli_base="leptoskit-x86_64-unknown-linux-gnu-${RELEASE_TAG}"
make_archive_with_members tar.gz "$missing_lk_state/assets/${x64_cli_base}.tar.gz" "leptoskit"
recompute_unix_set_checksums "$missing_lk_state" "$x64_cli_base"
expect_failure "upload plan rejects CLI archive missing lk binary" "missing expected binary payload 'lk'" \
	run_step "$steps_dir/upload_plan.sh" "$missing_lk_state" "$work/rt-nolk-plan" \
	env TARGET="x86_64-unknown-linux-gnu" DRY_RUN="false" \
	BASELINE_FILE="$empty_base_9500" GITHUB_OUTPUT="$work/nolk.out"
expect_failure "upload verify rejects CLI archive missing lk binary" "missing expected binary payload 'lk'" \
	run_step "$steps_dir/upload_verify.sh" "$missing_lk_state" "$work/rt-nolk-verify" \
	env TARGET="x86_64-unknown-linux-gnu" BASELINE_FILE="$empty_base_9500"
expect_failure "attest-assets rejects CLI archive missing lk binary" "missing expected binary payload 'lk'" \
	run_step "$steps_dir/attest_download.sh" "$missing_lk_state" "$work/rt-nolk-att" \
	env DEVTOOLS_SHA256="$devtools_sha" BASELINE_FILE="$empty_base_9500"

missing_leptoskit_state="$work/state-missing-leptoskit"
cp -R "$partial_state" "$missing_leptoskit_state"
make_archive_with_members tar.gz "$missing_leptoskit_state/assets/${x64_cli_base}.tar.gz" "lk"
recompute_unix_set_checksums "$missing_leptoskit_state" "$x64_cli_base"
expect_failure "upload plan rejects CLI archive missing leptoskit binary" "missing expected binary payload 'leptoskit'" \
	run_step "$steps_dir/upload_plan.sh" "$missing_leptoskit_state" "$work/rt-noleptoskit-plan" \
	env TARGET="x86_64-unknown-linux-gnu" DRY_RUN="false" \
	BASELINE_FILE="$empty_base_9500" GITHUB_OUTPUT="$work/noleptoskit.out"
expect_failure "attest-assets rejects CLI archive missing leptoskit binary" "missing expected binary payload 'leptoskit'" \
	run_step "$steps_dir/attest_download.sh" "$missing_leptoskit_state" "$work/rt-noleptoskit-att" \
	env DEVTOOLS_SHA256="$devtools_sha" BASELINE_FILE="$empty_base_9500"

missing_win_lk_state="$work/state-missing-win-lk"
cp -R "$partial_state" "$missing_win_lk_state"
make_archive_with_members zip "$missing_win_lk_state/assets/${win_base}.zip" "leptoskit.exe"
printf '%s *%s.tar.gz\n%s *%s.zip\n' \
	"$(sha256_file "$missing_win_lk_state/assets/${win_base}.tar.gz")" "$win_base" \
	"$(sha256_file "$missing_win_lk_state/assets/${win_base}.zip")" "$win_base" \
	>"$missing_win_lk_state/assets/${win_base}.sha256"
printf '%s *%s.tar.gz\n%s *%s.zip\n' \
	"$(sha512_file "$missing_win_lk_state/assets/${win_base}.tar.gz")" "$win_base" \
	"$(sha512_file "$missing_win_lk_state/assets/${win_base}.zip")" "$win_base" \
	>"$missing_win_lk_state/assets/${win_base}.sha512"
update_asset_digest_in_json "$missing_win_lk_state" "${win_base}.zip"
update_asset_digest_in_json "$missing_win_lk_state" "${win_base}.sha256"
update_asset_digest_in_json "$missing_win_lk_state" "${win_base}.sha512"
expect_failure "upload plan rejects Windows .zip missing lk.exe" "missing expected binary payload 'lk.exe'" \
	run_step "$steps_dir/upload_plan.sh" "$missing_win_lk_state" "$work/rt-nowinlk-plan" \
	env TARGET="x86_64-pc-windows-msvc" DRY_RUN="false" \
	BASELINE_FILE="$empty_base_9500" GITHUB_OUTPUT="$work/nowinlk.out"
expect_failure "attest-assets rejects Windows .zip missing lk.exe" "missing expected binary payload 'lk.exe'" \
	run_step "$steps_dir/attest_download.sh" "$missing_win_lk_state" "$work/rt-nowinlk-att" \
	env DEVTOOLS_SHA256="$devtools_sha" BASELINE_FILE="$empty_base_9500"

empty_archive_state="$work/state-empty-archive"
cp -R "$partial_state" "$empty_archive_state"
empty_stage="$(mktemp -d "$work/empty-stage.XXXXXX")"
tar -czf "$empty_archive_state/assets/${x64_cli_base}.tar.gz" -C "$empty_stage" -T /dev/null
rm -rf "$empty_stage"
recompute_unix_set_checksums "$empty_archive_state" "$x64_cli_base"
expect_failure "upload plan rejects empty archive (0 entries)" "contains zero entries" \
	run_step "$steps_dir/upload_plan.sh" "$empty_archive_state" "$work/rt-emptyarc-plan" \
	env TARGET="x86_64-unknown-linux-gnu" DRY_RUN="false" \
	BASELINE_FILE="$empty_base_9500" GITHUB_OUTPUT="$work/emptyarc.out"
expect_failure "attest-assets rejects empty archive (0 entries)" "contains zero entries" \
	run_step "$steps_dir/attest_download.sh" "$empty_archive_state" "$work/rt-emptyarc-att" \
	env DEVTOOLS_SHA256="$devtools_sha" BASELINE_FILE="$empty_base_9500"

# =========================================================================
# 3j. Windows path, backslash, and drive-colon regression tests
# =========================================================================

REAL_TAR="$(command -v tar)"
REAL_UNZIP="$(command -v unzip)"
REAL_ENV="$(command -v env)"
REAL_BASH="$(command -v bash)"
if command -v sha256sum >/dev/null 2>&1; then
	REAL_SHA256_BIN="$(command -v sha256sum)"
	REAL_SHA256_MODE="gnu"
else
	REAL_SHA256_BIN="$(command -v shasum)"
	REAL_SHA256_MODE="shasum"
fi
if command -v sha512sum >/dev/null 2>&1; then
	REAL_SHA512_BIN="$(command -v sha512sum)"
	REAL_SHA512_MODE="gnu"
else
	REAL_SHA512_BIN="$(command -v shasum)"
	REAL_SHA512_MODE="shasum"
fi
export REAL_TAR REAL_UNZIP REAL_SHA256_BIN REAL_SHA256_MODE REAL_SHA512_BIN REAL_SHA512_MODE

win_bin="$work/win-bin"
mkdir -p "$win_bin"

cat >"$win_bin/cygpath" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [ "${1:-}" = "-u" ]; then
	shift
fi
p="${1:-}"
case "$p" in
D:\\a\\_temp | D:/a/_temp)
	printf '%s\n' "$WIN_CYGPATH_ROOT"
	;;
D:\\a\\_temp\\* | D:\\a\\_temp/* | D:/a/_temp/* | D:/a/_temp\\*)
	rest="${p#D:[\\/]a[\\/]_temp}"
	rest="${rest//\\//}"
	printf '%s%s\n' "$WIN_CYGPATH_ROOT" "$rest"
	;;
*)
	printf '%s\n' "$p"
	;;
esac
EOF

cat >"$win_bin/sha256sum" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [ "$#" -gt 0 ] && [[ "$1" == *\\* ]]; then
	printf '\\'
fi
if [ "$REAL_SHA256_MODE" = "gnu" ]; then
	exec "$REAL_SHA256_BIN" "$@"
else
	exec "$REAL_SHA256_BIN" -a 256 "$@"
fi
EOF

cat >"$win_bin/sha512sum" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [ "$#" -gt 0 ] && [[ "$1" == *\\* ]]; then
	printf '\\'
fi
if [ "$REAL_SHA512_MODE" = "gnu" ]; then
	exec "$REAL_SHA512_BIN" "$@"
else
	exec "$REAL_SHA512_BIN" -a 512 "$@"
fi
EOF

cat >"$win_bin/tar" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
for arg in "$@"; do
	case "$arg" in
	*:* | *\\*)
		echo "tar: Cannot connect to ${arg%%:*}: resolve failed (simulated MSYS2 colon/backslash error for '$arg')" >&2
		exit 2
		;;
	esac
done
exec "$REAL_TAR" "$@"
EOF

cat >"$win_bin/unzip" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
for arg in "$@"; do
	case "$arg" in
	*:* | *\\*)
		echo "unzip: cannot find or open $arg (simulated colon/backslash error)" >&2
		exit 9
		;;
	esac
done
exec "$REAL_UNZIP" "$@"
EOF

chmod +x "$win_bin/cygpath" "$win_bin/sha256sum" "$win_bin/sha512sum" "$win_bin/tar" "$win_bin/unzip"

# 3j.1 Unit tests for sha256_file, sha512_file, normalize_tool_path, list_archive_entries
win_lib="$partial_rt/release-baseline/lib.sh"
win_unit_root="$work/win-unit-root"
win_bs_dir="$work/winbackslash/D:\\a\\_temp"
mkdir -p "$win_unit_root/sub" "$win_bs_dir"

printf 'windows-hash-fixture-payload\n' >"$win_unit_root/sub/sample.bin"
cp "$win_unit_root/sub/sample.bin" "$win_bs_dir/sample.bin"
expected_sample_256="$(sha256_file "$win_unit_root/sub/sample.bin")"
expected_sample_512="$(sha512_file "$win_unit_root/sub/sample.bin")"

make_archive_with_members tar.gz "$win_unit_root/sub/cli.tar.gz" "leptoskit.exe" "lk.exe"
make_archive_with_members zip "$win_unit_root/sub/cli.zip" "leptoskit.exe" "lk.exe"
cp "$win_unit_root/sub/cli.tar.gz" "$win_bs_dir/cli.tar.gz"
cp "$win_unit_root/sub/cli.zip" "$win_bs_dir/cli.zip"

# Verify our stub reproduces GNU Windows backslash escaping when passed a filename argument.
stub_bs_256="$(PATH="$win_bin:$PATH" sha256sum "$win_bs_dir/sample.bin")"
[[ "$stub_bs_256" == \\* ]] || fail "expected sha256sum stub to emit leading backslash for arg '$win_bs_dir/sample.bin', got '$stub_bs_256'"
stub_bs_512="$(PATH="$win_bin:$PATH" sha512sum "$win_bs_dir/sample.bin")"
[[ "$stub_bs_512" == \\* ]] || fail "expected sha512sum stub to emit leading backslash for arg '$win_bs_dir/sample.bin', got '$stub_bs_512'"
pass "Windows GNU sha256sum/sha512sum stubs reproduce leading backslash on filename args"

run_lib_check() {
	local custom_path="$1"
	local cyg_root="$2"
	local check_script="$3"
	shift 3
	"$REAL_ENV" PATH="$custom_path" WIN_CYGPATH_ROOT="$cyg_root" \
		"$REAL_BASH" -euo pipefail "$check_script" "$win_lib" "$@"
}

win_checks="$work/win-checks"
mkdir -p "$win_checks"

cat >"$win_checks/check_hashes.sh" <<'EOF'
source "$1"
exp256="$2"
exp512="$3"
unix_p="$4"
bs_p="$5"
win_p='D:\a\_temp\sub\sample.bin'
for p in "$unix_p" "$bs_p" "$win_p"; do
	got256="$(sha256_file "$p")"
	got512="$(sha512_file "$p")"
	[ "$got256" = "$exp256" ] || {
		echo "sha256 mismatch for $p: $got256 != $exp256" >&2
		exit 1
	}
	[ "$got512" = "$exp512" ] || {
		echo "sha512 mismatch for $p: $got512 != $exp512" >&2
		exit 1
	}
done
EOF

expect_success "sha256_file/sha512_file handle forward-slash, backslash, and D:\\ paths" \
	run_lib_check "$win_bin:$PATH" "$win_unit_root" "$win_checks/check_hashes.sh" \
	"$expected_sample_256" "$expected_sample_512" "$win_unit_root/sub/sample.bin" "$win_bs_dir/sample.bin"

# Also test literal backslash path without cygpath on PATH (fallback path).
win_bin_nocyg="$work/win-bin-nocyg"
mkdir -p "$win_bin_nocyg"
ln -sf "$win_bin/sha256sum" "$win_bin_nocyg/sha256sum"
ln -sf "$win_bin/sha512sum" "$win_bin_nocyg/sha512sum"
ln -sf "$win_bin/tar" "$win_bin_nocyg/tar"
ln -sf "$win_bin/unzip" "$win_bin_nocyg/unzip"
for tool in bash env tr awk dirname basename sed gzip; do
	ln -sf "$(command -v "$tool")" "$win_bin_nocyg/$tool"
done

cat >"$win_checks/check_nocyg.sh" <<'EOF'
source "$1"
exp256="$2"
exp512="$3"
bs_file="$4"
bs_tar="$5"
bs_zip="$6"
[ "$(normalize_tool_path "$bs_file")" = "$bs_file" ]
[ "$(sha256_file "$bs_file")" = "$exp256" ]
[ "$(sha512_file "$bs_file")" = "$exp512" ]
tar_entries="$(list_archive_entries "$bs_tar" | tr "\n" " ")"
[ "$tar_entries" = "leptoskit.exe lk.exe " ] || {
	echo "unexpected tar entries: $tar_entries" >&2
	exit 1
}
zip_entries="$(list_archive_entries "$bs_zip" | tr "\n" " ")"
[ "$zip_entries" = "leptoskit.exe lk.exe " ] || {
	echo "unexpected zip entries: $zip_entries" >&2
	exit 1
}
EOF

expect_success "normalize_tool_path, sha*_file, and list_archive_entries work without cygpath" \
	run_lib_check "$win_bin_nocyg" "" "$win_checks/check_nocyg.sh" \
	"$expected_sample_256" "$expected_sample_512" "$win_bs_dir/sample.bin" "$win_bs_dir/cli.tar.gz" "$win_bs_dir/cli.zip"

cat >"$win_checks/check_cyg_archives.sh" <<'EOF'
source "$1"
exp_unix="$2"
[ "$(normalize_tool_path 'D:\a\_temp\sub\cli.tar.gz')" = "$exp_unix/sub/cli.tar.gz" ]
verify_archive_binaries 'D:\a\_temp\sub\cli.tar.gz' "leptoskit" "x86_64-pc-windows-msvc"
verify_archive_binaries 'D:\a\_temp\sub\cli.zip' "leptoskit" "x86_64-pc-windows-msvc"
EOF

expect_success "normalize_tool_path and list_archive_entries resolve D:\\ drive paths via cygpath" \
	run_lib_check "$win_bin:$PATH" "$win_unit_root" "$win_checks/check_cyg_archives.sh" "$win_unit_root"

# shasum fallback: enforces stdin (no file arg), lowercases uppercase hex, validates regex.
bin_shasum_upper="$work/bin-shasum-upper"
mkdir -p "$bin_shasum_upper"
for tool in bash env cat tr awk; do
	ln -sf "$(command -v "$tool")" "$bin_shasum_upper/$tool"
done
cat >"$bin_shasum_upper/shasum" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [ "$#" -ne 2 ] || [ "${1:-}" != "-a" ]; then
	echo "shasum expected stdin invocation (-a <alg>)" >&2
	exit 2
fi
cat >/dev/null
if [ "$2" = "256" ]; then
	printf '%s  -\n' "$(printf 'A%.0s' {1..64})"
elif [ "$2" = "512" ]; then
	printf '%s  -\n' "$(printf 'B%.0s' {1..128})"
else
	exit 2
fi
EOF
chmod +x "$bin_shasum_upper/shasum"

cat >"$win_checks/check_shasum_upper.sh" <<'EOF'
source "$1"
got256="$(sha256_file "$2")"
got512="$(sha512_file "$2")"
[ "$got256" = "$(printf 'a%.0s' {1..64})" ] || {
	echo "unexpected shasum 256: $got256" >&2
	exit 1
}
[ "$got512" = "$(printf 'b%.0s' {1..128})" ] || {
	echo "unexpected shasum 512: $got512" >&2
	exit 1
}
EOF

expect_success "sha256_file/sha512_file shasum fallback uses stdin and lowercases hex" \
	run_lib_check "$bin_shasum_upper" "" "$win_checks/check_shasum_upper.sh" "$win_unit_root/sub/sample.bin"

# Fail-closed digest validation on malformed / backslash-prefixed / wrong-length output.
bin_bad_hash="$work/bin-bad-hash"
mkdir -p "$bin_bad_hash"
for tool in bash env tr awk; do
	ln -sf "$(command -v "$tool")" "$bin_bad_hash/$tool"
done
cat >"$bin_bad_hash/sha256sum" <<'EOF'
#!/usr/bin/env bash
printf '%s  -\n' "${MOCK_BAD_HASH:?}"
EOF
cat >"$bin_bad_hash/sha512sum" <<'EOF'
#!/usr/bin/env bash
printf '%s  -\n' "${MOCK_BAD_HASH:?}"
EOF
chmod +x "$bin_bad_hash/sha256sum" "$bin_bad_hash/sha512sum"

cat >"$win_checks/run_sha256.sh" <<'EOF'
source "$1"
sha256_file "$2"
EOF
cat >"$win_checks/run_sha512.sh" <<'EOF'
source "$1"
sha512_file "$2"
EOF

run_bad_hash_check() {
	local check_script="$1"
	local bad_hash="$2"
	local sample="$3"
	"$REAL_ENV" PATH="$bin_bad_hash" MOCK_BAD_HASH="$bad_hash" \
		"$REAL_BASH" -euo pipefail "$check_script" "$win_lib" "$sample"
}

expect_failure "sha256_file rejects backslash-prefixed digest output" "Unexpected sha256 output" \
	run_bad_hash_check "$win_checks/run_sha256.sh" "\\$(printf 'a%.0s' {1..64})" "$win_unit_root/sub/sample.bin"
expect_failure "sha256_file rejects short digest output" "Unexpected sha256 output" \
	run_bad_hash_check "$win_checks/run_sha256.sh" "deadbeef" "$win_unit_root/sub/sample.bin"
expect_failure "sha512_file rejects non-hex digest output" "Unexpected sha512 output" \
	run_bad_hash_check "$win_checks/run_sha512.sh" "$(printf 'z%.0s' {1..128})" "$win_unit_root/sub/sample.bin"

# 7z fallback normalizing Windows backslashes before stripping leading ./
bin_7z="$work/bin-7z"
mkdir -p "$bin_7z"
ln -sf "$win_bin/cygpath" "$bin_7z/cygpath"
for tool in bash env dirname basename tr awk sed; do
	ln -sf "$(command -v "$tool")" "$bin_7z/$tool"
done
cat >"$bin_7z/7z" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
for arg in "$@"; do
	case "$arg" in
	*:* | *\\*)
		echo "7z unexpected non-relative path: $arg" >&2
		exit 2
		;;
	esac
done
printf '7-Zip [64] 17.05\r\n\r\n----------\r\nPath = .\\leptoskit-0.5.0\\leptoskit.exe\r\nSize = 123\r\nPath = .\\leptoskit-0.5.0\\lk.exe\r\nSize = 456\r\n'
EOF
chmod +x "$bin_7z/7z"

cat >"$win_checks/check_7z.sh" <<'EOF'
source "$1"
entries="$(list_archive_entries 'D:\a\_temp\sub\cli.zip' | tr "\n" " ")"
[ "$entries" = "leptoskit-0.5.0/leptoskit.exe leptoskit-0.5.0/lk.exe " ] || {
	echo "unexpected 7z entries: $entries" >&2
	exit 1
}
verify_archive_binaries 'D:\a\_temp\sub\cli.zip' "leptoskit" "x86_64-pc-windows-msvc"
EOF

expect_success "list_archive_entries 7z fallback normalizes Windows backslashes and verifies binaries" \
	run_lib_check "$bin_7z" "$win_unit_root" "$win_checks/check_7z.sh"

# 3j.2 End-to-end Windows recovery reuse and tamper rejection under simulated D:\a\_temp
win_cwd="$work/win-e2e-cwd"
mkdir -p "$win_cwd/unix_temp"
ln -s "unix_temp" "$win_cwd/D:\\a\\_temp"
win_path="$win_bin:$bin:$PATH"

run_win_step() {
	local script="$1"
	local state="$2"
	local cwd="$3"
	shift 3
	(
		cd "$cwd"
		env PATH="$win_path" GH_STATE="$state" RUNNER_TEMP='D:\a\_temp' \
			WIN_CYGPATH_ROOT="$cwd/unix_temp" \
			GH_TOKEN="fixture-token" GITHUB_RUN_ID="999999" \
			RELEASE_WAIT_ATTEMPTS="2" RELEASE_WAIT_SECONDS="0" \
			"$@" bash "$script"
	)
}

expect_success "validate baseline succeeds under simulated D:\\a\\_temp Windows harness" \
	run_win_step "$steps_dir/validate_baseline.sh" "$partial_96_state" "$win_cwd"

for win_target in x86_64-pc-windows-msvc aarch64-pc-windows-msvc; do
	win_plan_out="$win_cwd/unix_temp/plan-${win_target}.out"
	: >"$win_plan_out"
	expect_success "Windows recovery plan skips all 5 sets for $win_target under D:\\a\\_temp" \
		run_win_step "$steps_dir/upload_plan.sh" "$partial_96_state" "$win_cwd" \
		env TARGET="$win_target" DRY_RUN="false" \
		BASELINE_FILE='D:\a\_temp/release-baseline/baseline.json' GITHUB_OUTPUT="$win_plan_out"
	for key in need_any need_cli need_cloud_platform need_cloud_worker need_cloud_notifications need_cloud_control; do
		assert_contains "$win_plan_out" "${key}=false" "Windows $win_target sets $key=false"
	done

	expect_success "Windows verify target assets succeeds for $win_target under D:\\a\\_temp" \
		run_win_step "$steps_dir/upload_verify.sh" "$partial_96_state" "$win_cwd" \
		env TARGET="$win_target" BASELINE_FILE='D:\a\_temp/release-baseline/baseline.json'
done

# Tamper rejection under simulated D:\a\_temp Windows harness
win_base_file='D:\a\_temp/release-baseline/baseline.json'
mkdir -p "$win_cwd/unix_temp/empty-baseline"
cp "$win_cwd/unix_temp/release-baseline/lib.sh" "$win_cwd/unix_temp/empty-baseline/lib.sh"
jq '.release_id = 9500' "$fresh_rt/release-baseline/baseline.json" >"$win_cwd/unix_temp/empty-baseline/baseline.json"
win_empty_base='D:\a\_temp/empty-baseline/baseline.json'

win_tamper_tar_state="$work/state-win-tamper-tar"
cp -R "$partial_96_state" "$win_tamper_tar_state"
printf 'tampered-tar-bytes\n' >"$win_tamper_tar_state/assets/${win_base}.tar.gz"
expect_failure "Windows harness rejects tampered .tar.gz vs API digest" "does not match release API digest" \
	run_win_step "$steps_dir/upload_plan.sh" "$win_tamper_tar_state" "$win_cwd" \
	env TARGET="x86_64-pc-windows-msvc" DRY_RUN="false" \
	BASELINE_FILE="$win_base_file" GITHUB_OUTPUT="$work/win-ttar.out"

win_tamper_zip_state="$work/state-win-tamper-zip"
cp -R "$partial_96_state" "$win_tamper_zip_state"
printf 'tampered-zip-bytes\n' >"$win_tamper_zip_state/assets/${win_base}.zip"
expect_failure "Windows harness rejects tampered .zip vs API digest" "does not match release API digest" \
	run_win_step "$steps_dir/upload_plan.sh" "$win_tamper_zip_state" "$win_cwd" \
	env TARGET="x86_64-pc-windows-msvc" DRY_RUN="false" \
	BASELINE_FILE="$win_base_file" GITHUB_OUTPUT="$work/win-tzip.out"

win_tamper_sha256_state="$work/state-win-tamper-sha256"
cp -R "$partial_96_state" "$win_tamper_sha256_state"
printf '%s *%s.tar.gz\r\n%s *%s.zip\r\n' \
	"$(printf 'f%.0s' {1..64})" "$win_base" \
	"$(sha256_file "$win_tamper_sha256_state/assets/${win_base}.zip")" "$win_base" \
	>"$win_tamper_sha256_state/assets/${win_base}.sha256"
update_asset_digest_in_json "$win_tamper_sha256_state" "${win_base}.sha256"
expect_failure "Windows harness rejects tampered .sha256 checksum" "Checksum mismatch (sha256)" \
	run_win_step "$steps_dir/upload_plan.sh" "$win_tamper_sha256_state" "$win_cwd" \
	env TARGET="x86_64-pc-windows-msvc" DRY_RUN="false" \
	BASELINE_FILE="$win_empty_base" GITHUB_OUTPUT="$work/win-ts256.out"

win_tamper_sha512_state="$work/state-win-tamper-sha512"
cp -R "$partial_96_state" "$win_tamper_sha512_state"
printf '%s *%s.tar.gz\r\n%s *%s.zip\r\n' \
	"$(sha512_file "$win_tamper_sha512_state/assets/${win_base}.tar.gz")" "$win_base" \
	"$(printf 'e%.0s' {1..128})" "$win_base" \
	>"$win_tamper_sha512_state/assets/${win_base}.sha512"
update_asset_digest_in_json "$win_tamper_sha512_state" "${win_base}.sha512"
expect_failure "Windows harness rejects tampered .sha512 checksum" "Checksum mismatch (sha512)" \
	run_win_step "$steps_dir/upload_plan.sh" "$win_tamper_sha512_state" "$win_cwd" \
	env TARGET="x86_64-pc-windows-msvc" DRY_RUN="false" \
	BASELINE_FILE="$win_empty_base" GITHUB_OUTPUT="$work/win-ts512.out"

win_missing_exe_state="$work/state-win-missing-exe"
cp -R "$partial_96_state" "$win_missing_exe_state"
make_archive_with_members zip "$win_missing_exe_state/assets/${win_base}.zip" "leptoskit.exe"
printf '%s *%s.tar.gz\r\n%s *%s.zip\r\n' \
	"$(sha256_file "$win_missing_exe_state/assets/${win_base}.tar.gz")" "$win_base" \
	"$(sha256_file "$win_missing_exe_state/assets/${win_base}.zip")" "$win_base" \
	>"$win_missing_exe_state/assets/${win_base}.sha256"
printf '%s *%s.tar.gz\r\n%s *%s.zip\r\n' \
	"$(sha512_file "$win_missing_exe_state/assets/${win_base}.tar.gz")" "$win_base" \
	"$(sha512_file "$win_missing_exe_state/assets/${win_base}.zip")" "$win_base" \
	>"$win_missing_exe_state/assets/${win_base}.sha512"
update_asset_digest_in_json "$win_missing_exe_state" "${win_base}.zip"
update_asset_digest_in_json "$win_missing_exe_state" "${win_base}.sha256"
update_asset_digest_in_json "$win_missing_exe_state" "${win_base}.sha512"
expect_failure "Windows harness rejects .zip missing lk.exe" "missing expected binary payload 'lk.exe'" \
	run_win_step "$steps_dir/upload_plan.sh" "$win_missing_exe_state" "$win_cwd" \
	env TARGET="x86_64-pc-windows-msvc" DRY_RUN="false" \
	BASELINE_FILE="$win_empty_base" GITHUB_OUTPUT="$work/win-noexe.out"

win_bad_len_256_state="$work/state-win-bad-len-256"
cp -R "$partial_96_state" "$win_bad_len_256_state"
printf '%s *%s.tar.gz\r\n%s *%s.zip\r\n' \
	"$(printf 'a%.0s' {1..63})" "$win_base" \
	"$(sha256_file "$win_bad_len_256_state/assets/${win_base}.zip")" "$win_base" \
	>"$win_bad_len_256_state/assets/${win_base}.sha256"
update_asset_digest_in_json "$win_bad_len_256_state" "${win_base}.sha256"
expect_failure "Windows harness rejects wrong-length digest in .sha256" "Malformed sha256 line" \
	run_win_step "$steps_dir/upload_plan.sh" "$win_bad_len_256_state" "$win_cwd" \
	env TARGET="x86_64-pc-windows-msvc" DRY_RUN="false" \
	BASELINE_FILE="$win_empty_base" GITHUB_OUTPUT="$work/win-badlen256.out"

win_bad_len_512_state="$work/state-win-bad-len-512"
cp -R "$partial_96_state" "$win_bad_len_512_state"
printf '%s *%s.tar.gz\r\n%s *%s.zip\r\n' \
	"$(sha512_file "$win_bad_len_512_state/assets/${win_base}.tar.gz")" "$win_base" \
	"$(printf 'b%.0s' {1..127})" "$win_base" \
	>"$win_bad_len_512_state/assets/${win_base}.sha512"
update_asset_digest_in_json "$win_bad_len_512_state" "${win_base}.sha512"
expect_failure "Windows harness rejects wrong-length digest in .sha512" "Malformed sha512 line" \
	run_win_step "$steps_dir/upload_plan.sh" "$win_bad_len_512_state" "$win_cwd" \
	env TARGET="x86_64-pc-windows-msvc" DRY_RUN="false" \
	BASELINE_FILE="$win_empty_base" GITHUB_OUTPUT="$work/win-badlen512.out"

# =========================================================================
# 3k. Parallel DevTools/admin build & acceptance-gated upload checks
# =========================================================================

# Planning from baseline (read-only, zero API calls): empty baseline builds; partial baseline with DevTools skips; dry-run builds.
dt_plan_fresh="$work/dt-plan-fresh.out"
: >"$dt_plan_fresh"
expect_success "devtools build plan builds archive when baseline has no DevTools assets" \
	run_step "$steps_dir/devtools_plan.sh" "$fresh_state" "$fresh_rt" \
	env DRY_RUN="false" BASELINE_FILE="$fresh_rt/release-baseline/baseline.json" GITHUB_OUTPUT="$dt_plan_fresh"
assert_contains "$dt_plan_fresh" "need_build=true" "fresh baseline plans devtools build"

dt_plan_reuse="$work/dt-plan-reuse.out"
: >"$dt_plan_reuse"
expect_success "devtools build plan skips archive rebuild when baseline carries verified DevTools assets" \
	run_step "$steps_dir/devtools_plan.sh" "$partial_state" "$partial_rt" \
	env DRY_RUN="false" BASELINE_FILE="$partial_rt/release-baseline/baseline.json" GITHUB_OUTPUT="$dt_plan_reuse"
assert_contains "$dt_plan_reuse" "need_build=false" "partial baseline with devtools skips rebuild"

dt_plan_dry="$work/dt-plan-dry.out"
: >"$dt_plan_dry"
expect_success "devtools build plan builds archive in dry-run without baseline" \
	run_step "$steps_dir/devtools_plan.sh" "$fresh_state" "$work/rt-dt-dry" \
	env DRY_RUN="true" BASELINE_FILE="$work/nonexistent-baseline.json" GITHUB_OUTPUT="$dt_plan_dry"
assert_contains "$dt_plan_dry" "need_build=true" "dry-run plans devtools build"

# Negative gate: check existing devtools archive refuses rogue asset that appeared after baseline when DEVTOOLS_BUILT=true
expect_failure "devtools check refuses post-baseline archive collision when DEVTOOLS_BUILT=true" "appeared on draft release" \
	run_step "$steps_dir/devtools_check.sh" "$race_dt_state" "$fresh_rt" \
	env BASELINE_FILE="$fresh_rt/release-baseline/baseline.json" DEVTOOLS_BUILT="true" GITHUB_OUTPUT="$work/dt-race-chk.out"

# Negative gate: staged devtools upload verifies checksum and expected sha256 before uploading
staged_rt="$work/rt-dt-staged"
cp -R "$fresh_rt" "$staged_rt"
mkdir -p "$staged_rt/devtools"
printf 'staged-devtools-archive-bytes\n' >"$staged_rt/devtools/leptoskit-devtools-${VERSION}.tar.gz"
staged_sha="$(sha256_file "$staged_rt/devtools/leptoskit-devtools-${VERSION}.tar.gz")"
printf '%s\n' "$staged_sha" >"$staged_rt/devtools/leptoskit-devtools-${VERSION}.tar.gz.sha256"

staged_upload_state="$work/state-dt-staged-ok"
cp -R "$fresh_state" "$staged_upload_state"
: >"$staged_upload_state/uploads.log"
expect_success "devtools upload succeeds when staged archive matches checksum and devtools-ui output" \
	run_step "$steps_dir/devtools_upload.sh" "$staged_upload_state" "$staged_rt" \
	env BASELINE_FILE="$staged_rt/release-baseline/baseline.json" EXPECTED_SHA256="$staged_sha"
assert_contains "$staged_upload_state/uploads.log" "leptoskit-devtools-${VERSION}.tar.gz" "staged devtools upload calls gh release upload"

staged_mismatch_state="$work/state-dt-staged-bad"
cp -R "$fresh_state" "$staged_mismatch_state"
: >"$staged_mismatch_state/uploads.log"
expect_failure "devtools upload refuses staged archive whose sha256 differs from devtools-ui output" "does not match devtools-ui output" \
	run_step "$steps_dir/devtools_upload.sh" "$staged_mismatch_state" "$staged_rt" \
	env BASELINE_FILE="$staged_rt/release-baseline/baseline.json" EXPECTED_SHA256="$(printf 'f%.0s' {1..64})"
[ ! -s "$staged_mismatch_state/uploads.log" ] || fail "mismatched staged devtools archive must not trigger gh release upload"

# Owning job window: when upload-devtools-ui exists in prior run, DevTools assets MUST fall in its window, NOT the read-only build job window.
split_owner_ok_state="$work/state-split-owner-ok"
cp -R "$partial_96_state" "$split_owner_ok_state"
cat >"$split_owner_ok_state/jobs-48987889355-1.json" <<'EOF'
{
  "jobs": [
    {"name": "validate", "conclusion": "success", "started_at": "2026-12-10T10:00:05Z", "completed_at": "2026-12-10T10:02:00Z"},
    {"name": "build the DevTools interface", "conclusion": "success", "started_at": "2026-12-10T10:02:05Z", "completed_at": "2026-12-10T10:03:00Z"},
    {"name": "upload the DevTools interface", "conclusion": "success", "started_at": "2026-12-10T10:04:00Z", "completed_at": "2026-12-10T10:08:00Z"},
    {"name": "build x86_64-unknown-linux-gnu", "conclusion": "success", "started_at": "2026-12-10T10:10:00Z", "completed_at": "2026-12-10T10:18:00Z"},
    {"name": "build x86_64-unknown-linux-musl", "conclusion": "success", "started_at": "2026-12-10T10:10:00Z", "completed_at": "2026-12-10T10:18:00Z"},
    {"name": "build x86_64-pc-windows-msvc", "conclusion": "success", "started_at": "2026-12-10T10:10:00Z", "completed_at": "2026-12-10T10:18:00Z"},
    {"name": "build aarch64-pc-windows-msvc", "conclusion": "success", "started_at": "2026-12-10T10:10:00Z", "completed_at": "2026-12-10T10:18:00Z"},
    {"name": "build x86_64-apple-darwin", "conclusion": "success", "started_at": "2026-12-10T10:18:00Z", "completed_at": "2026-12-10T10:25:00Z"},
    {"name": "build aarch64-apple-darwin", "conclusion": "success", "started_at": "2026-12-10T10:18:00Z", "completed_at": "2026-12-10T10:25:00Z"}
  ]
}
EOF
expect_success "validate baseline accepts DevTools assets in upload-devtools-ui window" \
	run_step "$steps_dir/validate_baseline.sh" "$split_owner_ok_state" "$work/rt-split-owner-ok"

split_owner_bad_state="$work/state-split-owner-bad"
cp -R "$split_owner_ok_state" "$split_owner_bad_state"
jq '
  .assets |= map(
    if .name == "leptoskit-devtools-0.5.0.tar.gz" then
      .createdAt = "2026-12-10T10:02:30Z" | .updatedAt = "2026-12-10T10:02:30Z"
    else . end
  )
' "$split_owner_bad_state/release.json" >"$split_owner_bad_state/release.json.tmp"
mv "$split_owner_bad_state/release.json.tmp" "$split_owner_bad_state/release.json"
expect_failure "validate baseline rejects DevTools asset created during read-only build window when upload job exists" \
	"outside every trusted run/job window" \
	run_step "$steps_dir/validate_baseline.sh" "$split_owner_bad_state" "$work/rt-split-owner-bad"

# =========================================================================
# 4. Workflow invariants and lint verification
# =========================================================================

# Structural negative gate checks on parallel DevTools/admin build and acceptance gates
extract_job_block() {
	awk -v job="$1" '
		$0 == ("  " job ":") { in_job = 1; print; next }
		in_job && /^  [A-Za-z0-9_-]+:/ { exit }
		in_job { print }
	' "$publish_workflow"
}

devtools_block="$(extract_job_block devtools-ui)"
upload_dt_block="$(extract_job_block upload-devtools-ui)"
upload_assets_block="$(extract_job_block upload-assets)"
validate_crates_block="$(extract_job_block validate-crates)"
attest_block="$(extract_job_block attest-assets)"
publish_crates_block="$(extract_job_block publish-crates)"
finalize_block="$(extract_job_block finalize-release)"

grep -Eq '^    needs: validate$' <<<"$devtools_block" ||
	fail "devtools-ui must depend only on validate so it runs in parallel with SDK/project acceptance"
grep -Eq '^      contents: read$' <<<"$devtools_block" ||
	fail "devtools-ui must keep read-only contents permission"
if grep -Eq 'contents: write|gh release upload' <<<"$devtools_block"; then
	fail "devtools-ui must never hold contents: write or upload to a draft release before acceptance"
fi
pass "devtools-ui builds in parallel after validate with read-only permissions and zero release writes"

extract_job_needs() {
	awk '
		/^    needs:/ { in_needs = 1; print; if ($0 ~ /\]$/ || $0 !~ /\[/) { if ($0 ~ /\[/) exit } next }
		in_needs {
			if (/^    [A-Za-z0-9_-]+:/) exit
			print
			if (/\]$/) exit
		}
	' <<<"$1" | tr '\n' ' '
}

for gated_pair in \
	"upload-devtools-ui:$upload_dt_block" \
	"upload-assets:$upload_assets_block" \
	"validate-crates:$validate_crates_block" \
	"attest-assets:$attest_block" \
	"publish-crates:$publish_crates_block" \
	"finalize-release:$finalize_block"; do
	job_name="${gated_pair%%:*}"
	job_body="${gated_pair#*:}"
	needs_line="$(extract_job_needs "$job_body")"
	grep -Fq "sdk-acceptance" <<<"$needs_line" ||
		fail "$job_name must be gated on sdk-acceptance (got: $needs_line)"
	grep -Fq "project-acceptance" <<<"$needs_line" ||
		fail "$job_name must be gated on project-acceptance (got: $needs_line)"
done
grep -Fq "devtools-ui" <<<"$(extract_job_needs "$upload_dt_block")" ||
	fail "upload-devtools-ui must depend on devtools-ui"
for downstream_pair in \
	"upload-assets:$upload_assets_block" \
	"validate-crates:$validate_crates_block" \
	"attest-assets:$attest_block" \
	"publish-crates:$publish_crates_block" \
	"finalize-release:$finalize_block"; do
	job_name="${downstream_pair%%:*}"
	job_body="${downstream_pair#*:}"
	needs_line="$(extract_job_needs "$job_body")"
	grep -Fq "upload-devtools-ui" <<<"$needs_line" ||
		fail "$job_name must depend on upload-devtools-ui (got: $needs_line)"
done
pass "all write, packaging, attestation, and publication jobs preserve both acceptance gates"

shipped_bins="$(grep -E '^[[:space:]]*bin:' "$publish_workflow" | sed -E 's/^[[:space:]]*bin:[[:space:]]*//' | tr ', ' '[\n*]' | sed '/^$/d' | sort | tr '\n' ' ')"
[ "$shipped_bins" = "leptoskit leptoskit-cloud-control leptoskit-cloud-notifications leptoskit-cloud-platform leptoskit-cloud-worker lk " ] ||
	fail "unexpected shipped bin: lines in publish.yml: '$shipped_bins'"
pass "bin: lines in upload-assets remain intact"

# Cargo rebuilds the CLI on every build while the hash its build script watches is missing, so the
# upload step would link both binaries again, side by side, after the pre-build had made them.
hash_line="$(grep -nF 'echo "$SHA256" > crates/leptoskit_cli/devtools-ui.sha256' <<<"$upload_assets_block" | cut -d: -f1)"
prebuild_line="$(grep -nF -- '- name: pre-build leptoskit binary' <<<"$upload_assets_block" | cut -d: -f1)"
[ -n "$hash_line" ] && [ -n "$prebuild_line" ] && [ "$hash_line" -lt "$prebuild_line" ] ||
	fail "upload-assets must write devtools-ui.sha256 before it pre-builds the CLI"
pass "upload-assets writes the interface hash before it builds the CLI"

# crates.io lets only a person create a crate, so with trusted publishing a crate it doesn't know
# has to stop the job while nothing is uploaded, not when its turn comes.
publish_step="$steps_dir/publish_crates.sh"
extract_step "publish in dependency order" "$publish_workflow" "$publish_step"
registry_bin="$work/registry-bin"
mkdir -p "$registry_bin"
cat >"$registry_bin/cargo" <<'EOF'
#!/usr/bin/env bash
if [ "$1" = metadata ]; then
	printf '{"packages":[{"name":"leptoskit_done","publish":null},{"name":"leptoskit_next","publish":null},{"name":"leptoskit_new","publish":null},{"name":"leptoskit_example","publish":[]}]}\n'
	exit 0
fi
printf '%s\n' "$*" >>"$CARGO_LOG"
EOF
cat >"$registry_bin/curl" <<'EOF'
#!/usr/bin/env bash
while [ "$#" -gt 1 ]; do
	[ "$1" != --output ] || output="$2"
	shift
done
case "$1" in
*/leptoskit_done) printf '{"vers":"1.1.0"}\n{"vers":"1.2.0"}\n' >"$output" && printf 200 ;;
*/leptoskit_next) printf '{"vers":"1.1.0"}\n' >"$output" && printf 200 ;;
*/leptoskit_new) printf '%s' "$NEW_CRATE_STATUS" ;;
*) exit 1 ;;
esac
EOF
chmod +x "$registry_bin/cargo" "$registry_bin/curl"
publish_with() {
	local auth_path="$1" new_crate_status="$2"
	: >"$work/cargo.log"
	env PATH="$registry_bin:$PATH" CARGO_LOG="$work/cargo.log" RUNNER_TEMP="$work" VERSION=1.2.0 \
		OIDC_TOKEN=fixture TOKEN_SECRET=fixture AUTH_PATH="$auth_path" \
		NEW_CRATE_STATUS="$new_crate_status" bash "$publish_step"
}
expect_failure "trusted publishing stops before it uploads when a crate isn't registered" \
	"Not on crates.io yet: leptoskit_new. Nothing was published." publish_with trusted 404
[ ! -s "$work/cargo.log" ] || fail "an unregistered crate must stop the job before cargo publish"
expect_failure "an unreadable index stops the job before it uploads" \
	"crates.io answered 503 for leptoskit_new" publish_with trusted 503
[ ! -s "$work/cargo.log" ] || fail "an unreadable index must stop the job before cargo publish"
expect_success "a person's token may create a crate" publish_with token 404
assert_contains "$work/cargo.log" "publish --workspace --locked --allow-dirty --no-verify --exclude leptoskit_done" \
	"a retry leaves out only the crates that are already published"
if grep -Eq -- '--exclude leptoskit_(new|next)' "$work/cargo.log"; then
	fail "crates that still need publishing must not be left out"
fi
pass "a retry leaves out only the crates that are already published"

if grep -Fq -- "--clobber" "$publish_workflow"; then
	fail "publish.yml must not use --clobber"
fi
pass "publish.yml contains zero --clobber flags"

if command -v shellcheck >/dev/null 2>&1; then
	shellcheck "$partial_rt/release-baseline/lib.sh" "$partial_rt/guard-upload.sh" ||
		fail "shellcheck rejected generated recovery helpers"
	pass "shellcheck accepts generated release-baseline/lib.sh and guard-upload.sh"
else
	printf 'SKIP: shellcheck is not installed\n'
fi

if command -v actionlint >/dev/null 2>&1; then
	(cd "$root" && actionlint .github/workflows/publish.yml) ||
		fail "actionlint rejected publish.yml"
	pass "actionlint accepts publish.yml"
else
	printf 'SKIP: actionlint is not installed\n'
fi

if command -v zizmor >/dev/null 2>&1; then
	(cd "$root" && zizmor --no-online-audits --no-progress .github) ||
		fail "zizmor rejected .github"
	pass "zizmor accepts .github"
else
	printf 'SKIP: zizmor is not installed\n'
fi

printf '\n%d publish recovery tests passed\n' "$passed"
