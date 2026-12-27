#!/usr/bin/env bash
# Focused regressions for release pull request detection and the stable
# release validation summary check. No Cargo build runs here.
set -euo pipefail

while IFS= read -r git_var; do
	unset "$git_var"
done < <(git rev-parse --local-env-vars)

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd -P)"
work="$(mktemp -d "${TMPDIR:-/tmp}/release-validation-test.XXXXXX")"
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

assert_eq() {
	[[ "$1" == "$2" ]] || fail "${3:-mismatch}: expected '$2', got '$1'"
}

assert_contains() {
	[[ "$1" == *"$2"* ]] || fail "${3:-missing text}: expected '$2' in: $1"
}

LAST_RC=0
LAST_OUT=""
run_capture() {
	set +e
	LAST_OUT="$("$@" 2>&1)"
	LAST_RC=$?
	set -e
}

# ---------------------------------------------------------------------------
# Detection on real merge commits
# ---------------------------------------------------------------------------
repo="$work/repo"
mkdir -p "$repo"
git_fixture() {
	git -C "$repo" -c user.email="fixture@example.invalid" -c user.name="fixture" -c commit.gpgsign=false "$@"
}
git_fixture init -q -b main
mkdir -p "$repo/.monochange/releases/existing"
printf 'base\n' >"$repo/README.md"
printf '{}\n' >"$repo/.monochange/releases/existing/release.json"
git_fixture add -A
git_fixture commit -qm "base"
base_sha="$(git_fixture rev-parse HEAD)"

branch_docs() {
	git_fixture checkout -q -b feature/docs "$base_sha"
	printf 'docs update\n' >>"$repo/README.md"
	git_fixture add README.md
	git_fixture commit -qm "docs"
}

branch_release_branch() {
	git_fixture checkout -q -b monochange/release/release "$base_sha"
	printf 'release preparation\n' >>"$repo/README.md"
	git_fixture add README.md
	git_fixture commit -qm "release branch"
}

branch_release_record() {
	git_fixture checkout -q -b feature/release-record "$base_sha"
	mkdir -p "$repo/.monochange/releases/new"
	printf '{"kind":"monochange.releaseRecord"}\n' >"$repo/.monochange/releases/new/release.json"
	git_fixture add .monochange/releases/new/release.json
	git_fixture commit -qm "add release record"
}

branch_edit_record() {
	git_fixture checkout -q -b feature/edit-existing-record "$base_sha"
	printf '{"edited":true}\n' >"$repo/.monochange/releases/existing/release.json"
	git_fixture add .monochange/releases/existing/release.json
	git_fixture commit -qm "edit existing record"
}

branch_docs
branch_release_branch
branch_release_record
branch_edit_record

merge_branch() {
	local branch="$1"
	git_fixture checkout -q main
	git_fixture reset -q --hard "$base_sha"
	git_fixture merge -q --no-ff --no-edit "$branch"
	git_fixture rev-parse HEAD
}

run_detection() {
	local label="$1"
	local base_ref="$2"
	local head_ref="$3"
	local base_commit="$4"
	local head_commit="$5"
	local output="$work/detect-$label.out"
	: >"$output"
	run_capture env \
		REPO_ROOT="$repo" \
		BASE_REF="$base_ref" \
		HEAD_REF="$head_ref" \
		BASE_SHA="$base_commit" \
		HEAD_SHA="$head_commit" \
		PR_AUTHOR=human-user \
		GITHUB_OUTPUT="$output" \
		bash "$root/setup/scripts/detect-release-pr.sh"
	[[ "$LAST_RC" -eq 0 ]] || fail "detection failed for ${label}: $LAST_OUT"
	LAST_RELEASE="$(sed -n 's/^release=//p' "$output")"
}

run_detection "ordinary" "main" "feature/docs" "$base_sha" "$(merge_branch feature/docs)"
assert_eq "$LAST_RELEASE" "false" "ordinary release"
pass "ordinary PR is not a release pull request"

run_detection "release-branch" "main" "monochange/release/release" "$base_sha" "$(merge_branch monochange/release/release)"
assert_eq "$LAST_RELEASE" "true" "release branch release"
pass "release branch targeting main is detected without actor checks"

run_detection "release-record" "main" "feature/release-record" "$base_sha" "$(merge_branch feature/release-record)"
assert_eq "$LAST_RELEASE" "true" "added record release"
pass "newly added release record is detected independently of branch name"

run_detection "edited-record" "main" "feature/edit-existing-record" "$base_sha" "$(merge_branch feature/edit-existing-record)"
assert_eq "$LAST_RELEASE" "false" "edited record release"
pass "editing an existing release record is not a new release record"

run_detection "other-base-branch" "release/1.0" "monochange/release/release" "$base_sha" "$(merge_branch monochange/release/release)"
assert_eq "$LAST_RELEASE" "false" "other base branch release"
pass "release branch targeting another base is not a main release pull request"

git_fixture checkout -q main
git_fixture reset -q --hard "$base_sha"
git_fixture checkout -q -b feature/other-base-record "$base_sha"
mkdir -p "$repo/.monochange/releases/other"
printf '{}\n' >"$repo/.monochange/releases/other/release.json"
git_fixture add .monochange/releases/other/release.json
git_fixture commit -qm "add record on other base"
run_detection "other-base-record" "develop" "feature/other-base-record" "$base_sha" "$(merge_branch feature/other-base-record)"
assert_eq "$LAST_RELEASE" "false" "other base record release"
pass "added release record targeting another base is not a main release pull request"

error_output="$work/detect-error.out"
: >"$error_output"
run_capture env \
	REPO_ROOT="$repo" \
	BASE_REF=main \
	HEAD_REF=feature/docs \
	BASE_SHA=0000000000000000000000000000000000000000 \
	HEAD_SHA="$(merge_branch feature/docs)" \
	GITHUB_OUTPUT="$error_output" \
	bash "$root/setup/scripts/detect-release-pr.sh"
[[ "$LAST_RC" -ne 0 ]] || fail "detection error passed"
[[ ! -s "$error_output" ]] || fail "detection error wrote an output"
assert_contains "$LAST_OUT" "base commit" "detection error diagnostic"
pass "detection errors fail closed without classifying a release"

# ---------------------------------------------------------------------------
# Summary check
# ---------------------------------------------------------------------------
summary_script="$root/setup/scripts/release-validation-summary.sh"
run_summary() {
	local plan="$1"
	local release="$2"
	local package="$3"
	local sdk="$4"
	local project="$5"
	run_capture env \
		PLAN_RESULT="$plan" \
		RELEASE="$release" \
		PACKAGE_RESULT="$package" \
		SDK_RESULT="$sdk" \
		PROJECT_RESULT="$project" \
		bash "$summary_script"
}

run_summary success false skipped skipped skipped
[[ "$LAST_RC" -eq 0 ]] || fail "ordinary summary failed: $LAST_OUT"
assert_contains "$LAST_OUT" "Ordinary pull request" "ordinary summary message"
pass "summary passes ordinary PRs cheaply with skipped acceptance jobs"

run_summary success true success success success
[[ "$LAST_RC" -eq 0 ]] || fail "successful release summary failed: $LAST_OUT"
pass "summary passes when all three release acceptance jobs succeed"

for result in skipped failure cancelled; do
	run_summary success true "$result" success success
	[[ "$LAST_RC" -ne 0 ]] || fail "summary passed package=${result}"
	assert_contains "$LAST_OUT" "published crate acceptance did not succeed (result: ${result})" "package ${result} diagnostic"
	run_summary success true success "$result" success
	[[ "$LAST_RC" -ne 0 ]] || fail "summary passed sdk=${result}"
	run_summary success true success success "$result"
	[[ "$LAST_RC" -ne 0 ]] || fail "summary passed project=${result}"
done
pass "summary fails on skipped, failed, and cancelled acceptance results"

for plan_result in failure cancelled skipped missing; do
	if [[ "$plan_result" == "missing" ]]; then
		run_capture env RELEASE=false PACKAGE_RESULT=skipped SDK_RESULT=skipped PROJECT_RESULT=skipped \
			bash "$summary_script"
	else
		run_summary "$plan_result" false skipped skipped skipped
	fi
	[[ "$LAST_RC" -ne 0 ]] || fail "summary passed plan_result=${plan_result}"
done
pass "summary fails closed when release detection fails, is cancelled, skipped, or missing"

run_summary success "" skipped skipped skipped
[[ "$LAST_RC" -ne 0 ]] || fail "summary passed missing release flag"
run_summary success maybe skipped skipped skipped
[[ "$LAST_RC" -ne 0 ]] || fail "summary passed invalid release flag"
pass "summary rejects missing or invalid release detection output"

# ---------------------------------------------------------------------------
# Workflow structure
# ---------------------------------------------------------------------------
ci_workflow="$root/.github/workflows/ci.yml"
extract_job() {
	awk -v job="$1" '
		$0 == ("  " job ":") { in_job = 1; print; next }
		in_job && /^  [A-Za-z0-9_-]+:/ { exit }
		in_job { print }
	' "$ci_workflow"
}

plan_block="$(extract_job release-validation-plan)"
summary_block="$(extract_job release-validation-summary)"
package_block="$(extract_job release-package-acceptance)"
sdk_block="$(extract_job release-sdk-acceptance)"
project_block="$(extract_job release-project-acceptance)"

grep -Fq "if: always() && github.event_name == 'pull_request'" <<<"$summary_block" ||
	fail "summary job must always run on pull requests"
grep -Fq "name: release validation summary" <<<"$summary_block" ||
	fail "summary job has the wrong stable name"
for need in release-validation-plan release-package-acceptance release-sdk-acceptance release-project-acceptance; do
	grep -Fq -- "- $need" <<<"$summary_block" ||
		fail "summary job must need $need"
done
grep -Fq "bash setup/scripts/release-validation-summary.sh" <<<"$summary_block" ||
	fail "summary job must run the shared summary script"
grep -Fq "bash setup/scripts/detect-release-pr.sh" <<<"$plan_block" ||
	fail "plan job must run the shared detection script"
grep -Fq "fetch-depth: 2" <<<"$plan_block" ||
	fail "plan job must check out the pull request merge tree with its base parent"
if grep -Fq "needs: gate" <<<"$plan_block" || grep -Fq "needs: gate" <<<"$summary_block"; then
	fail "detection and summary must not depend on the gatekeeper"
fi
for pair in \
	"package:$package_block" \
	"sdk:$sdk_block" \
	"project:$project_block"; do
	name="${pair%%:*}"
	body="${pair#*:}"
	grep -Fq "needs: release-validation-plan" <<<"$body" ||
		fail "${name} acceptance must depend on release detection"
	grep -Fq "needs.release-validation-plan.outputs.release == 'true'" <<<"$body" ||
		fail "${name} acceptance must use the detected release flag"
	if grep -Fq "needs: gate" <<<"$body" || grep -Fq "monochange[bot]" <<<"$body"; then
		fail "${name} acceptance must ignore the gatekeeper and actor"
	fi
	if grep -Fq "github.event.pull_request.head.sha" <<<"$body"; then
		fail "${name} acceptance must validate the pull request merge commit"
	fi
	grep -Fq "revision: \${{ github.sha }}" <<<"$body" ||
		fail "${name} acceptance must validate the pull request merge commit"
done
if grep -Fq "pull_request_target" "$ci_workflow"; then
	fail "ci.yml must not use pull_request_target"
fi
pass "workflow wires the three existing acceptance jobs and stable summary as required"

printf '\nOK: %d release validation regression test(s) passed\n' "$passed"
