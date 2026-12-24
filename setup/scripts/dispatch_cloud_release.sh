#!/usr/bin/env bash
# shellcheck disable=SC2016 # the summary's Markdown backticks are literal text.
# Dispatches the protected cloud production workflow at main and waits for the
# exact run GitHub created for it.
#
# `publish.yml` runs on the release tag and has no production credential. This
# script is its last step: it hands the tag, revision, and four digests to a
# workflow that only exists on main, records the positive workflow run id the
# dispatch endpoint returns, writes the run link to the job summary immediately,
# and follows that id to a terminal conclusion.
#
# Queued is not success. The only success exit is a completed run whose
# conclusion is `success`; every other conclusion, an unreadable run, and the
# bounded wait expiring all fail this job.
set -euo pipefail

gh_cmd="${CLOUD_RELEASE_GH:-gh}"
workflow="deploy-cloud-release.yml"
ref="main"
poll_interval="${CLOUD_RELEASE_POLL_INTERVAL_SECONDS:-10}"
poll_timeout="${CLOUD_RELEASE_POLL_TIMEOUT_SECONDS:-13800}"
read_retries=6

fail() {
	printf 'cloud release dispatch: %s\n' "$*" >&2
	exit 1
}

summary() {
	if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
		printf '%s\n' "$*" >>"$GITHUB_STEP_SUMMARY"
	fi
}

[ -n "${GITHUB_REPOSITORY:-}" ] || fail "GITHUB_REPOSITORY is required"
[[ "${RELEASE_TAG:-}" =~ ^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] ||
	fail "RELEASE_TAG must be a canonical vMAJOR.MINOR.PATCH release tag"

[[ "${RELEASE_SHA:-}" =~ ^[0-9a-f]{40}$ ]] || fail "RELEASE_SHA must be a full lowercase commit id"
for name in CONTROL_DIGEST WORKER_DIGEST BUILDER_DIGEST NOTIFICATIONS_DIGEST; do
	[[ "${!name:-}" =~ ^sha256:[a-f0-9]{64}$ ]] || fail "$name must be a sha256 digest"
done
[ -n "${GH_TOKEN:-}" ] || fail "GH_TOKEN is required"
command -v "$gh_cmd" >/dev/null 2>&1 || fail "$gh_cmd is not installed"

[[ "$poll_interval" =~ ^[1-9][0-9]*$ ]] || fail "CLOUD_RELEASE_POLL_INTERVAL_SECONDS must be positive"
[[ "$poll_timeout" =~ ^[0-9]+$ ]] || fail "CLOUD_RELEASE_POLL_TIMEOUT_SECONDS must not be negative"

payload="$(jq -nc \
	--arg ref "$ref" \
	--arg release_tag "$RELEASE_TAG" \
	--arg release_sha "$RELEASE_SHA" \
	--arg control_digest "$CONTROL_DIGEST" \
	--arg worker_digest "$WORKER_DIGEST" \
	--arg builder_digest "$BUILDER_DIGEST" \
	--arg notifications_digest "$NOTIFICATIONS_DIGEST" '
		{
			ref: $ref,
			inputs: {
				release_tag: $release_tag,
				release_sha: $release_sha,
				control_digest: $control_digest,
				worker_digest: $worker_digest,
				builder_digest: $builder_digest,
				notifications_digest: $notifications_digest
			}
		}
	')"

response="$(printf '%s' "$payload" | "$gh_cmd" api --method POST \
	-H "X-GitHub-Api-Version: 2026-03-10" \
	"repos/${GITHUB_REPOSITORY}/actions/workflows/${workflow}/dispatches" --input -)"

[ -n "$response" ] ||
	fail "GitHub returned an empty dispatch response; the 2026-03-10 API returns workflow_run_id"
workflow_run_id="$(jq -r '.workflow_run_id // empty' <<<"$response" 2>/dev/null)" ||
	fail "GitHub returned a dispatch response that is not JSON: ${response}"
[[ "$workflow_run_id" =~ ^[1-9][0-9]*$ ]] ||
	fail "GitHub accepted the dispatch but returned no positive workflow_run_id: ${response:-<empty>}"

run_url="https://github.com/${GITHUB_REPOSITORY}/actions/runs/${workflow_run_id}"
summary "### Cloud production release dispatched"
summary ""
summary "| | |"
summary "| --- | --- |"
summary "| Release | \`${RELEASE_TAG}\` |"
summary "| Revision | \`${RELEASE_SHA}\` |"
summary "| Control | \`${CONTROL_DIGEST}\` |"

summary "| Worker | \`${WORKER_DIGEST}\` |"
summary "| Builder | \`${BUILDER_DIGEST}\` |"
summary "| Notifications | \`${NOTIFICATIONS_DIGEST}\` |"
summary "| Run | ${run_url} |"
summary "| Status | queued |"
summary ""
summary "Waiting for run ${workflow_run_id} to finish."
printf 'cloud release dispatch: %s is queued at %s\n' "$RELEASE_TAG" "$run_url"

finish() {
	local conclusion="$1" attempt="$2"
	summary ""
	summary "Run ${workflow_run_id} finished: \`${conclusion}\` (attempt ${attempt})."
}

deadline=$((SECONDS + poll_timeout))
read_failures=0

while :; do
	if run_json="$("$gh_cmd" api "repos/${GITHUB_REPOSITORY}/actions/runs/${workflow_run_id}" 2>/dev/null)"; then
		read_failures=0
		status="$(jq -r '.status // empty' <<<"$run_json" 2>/dev/null)" ||
			status=""
		[ -n "$status" ] || {
			printf 'cloud release dispatch: GitHub returned an unreadable run for %s\n' "$workflow_run_id" >&2
			finish "unreadable" "unknown"
			exit 1
		}
		conclusion="$(jq -r '.conclusion // empty' <<<"$run_json" 2>/dev/null || true)"

		attempt="$(jq -r '.run_attempt // 1' <<<"$run_json" 2>/dev/null || echo unknown)"
		reported_url="$(jq -r '.html_url // empty' <<<"$run_json" 2>/dev/null || true)"
		[ -z "$reported_url" ] || run_url="$reported_url"

		if [ "$status" = "completed" ]; then
			if [ "$conclusion" = "success" ]; then
				finish "$conclusion" "$attempt"
				printf 'cloud release dispatch: %s deployed successfully at %s\n' "$RELEASE_TAG" "$run_url"
				exit 0
			fi
			finish "${conclusion:-no conclusion}" "$attempt"
			printf '::error::cloud production run %s finished without success (conclusion %s): %s\n' \
				"$workflow_run_id" "${conclusion:-none}" "$run_url" >&2

			exit 1
		fi
	else
		read_failures=$((read_failures + 1))

		if [ "$read_failures" -ge "$read_retries" ]; then
			finish "unreadable" "unknown"
			fail "cannot read run ${workflow_run_id} after ${read_retries} attempts; the token needs actions: read: ${run_url}"
		fi
	fi

	if [ "$SECONDS" -ge "$deadline" ]; then
		finish "timed out waiting" "unknown"
		fail "run ${workflow_run_id} did not finish within ${poll_timeout}s: ${run_url}"
	fi

	remaining=$((deadline - SECONDS))
	sleep_for="$poll_interval"
	[ "$sleep_for" -le "$remaining" ] || sleep_for="$remaining"
	sleep "$sleep_for"
done
