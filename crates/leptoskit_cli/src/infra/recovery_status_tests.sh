#!/usr/bin/env bash
# Run the generated recovery worker's status command without external services.

set -euo pipefail

WORKER="$(cd -- "$(dirname -- "$1")" && pwd -P)/$(basename -- "$1")"

LAST_RC=0
LAST_JSON=""

fail() {
	echo "FAIL: $*" >&2
	exit 1
}

iso_hours_ago() {
	local hours="$1"
	jq -rn --argjson h "$hours" '(now - ($h * 3600)) | floor | strftime("%Y-%m-%dT%H:%M:%S+00:00")'
}

completed_json() {
	local hours="$1"
	local verified="${2:-true}"
	local ts
	ts="$(iso_hours_ago "$hours")"
	jq -nc --arg ts "$ts" --argjson v "$verified" \
		'{verified: $v, snapshot: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", completed_at: $ts}'
}

invoke() {
	local status_json="${1:-}"
	local failure_json="${2:-}"
	local tmpdir
	tmpdir="$(mktemp -d "${TMPDIR:-/tmp}/lk-backup-status-XXXXXX")"
	cp -- "$WORKER" "${tmpdir}/recovery.sh"
	jq -nc --arg repo "${tmpdir}/repository" '{name: "fixture", repository: $repo, max_age_hours: 36}' >"${tmpdir}/recovery.json"
	printf '{}\n' >"${tmpdir}/backup-secrets.json"
	if [[ -n "$status_json" ]]; then
		printf '%s\n' "$status_json" >"${tmpdir}/backup-status.json"
	fi
	if [[ -n "$failure_json" ]]; then
		printf '%s\n' "$failure_json" >"${tmpdir}/backup-error.json"
	fi
	local out_file="${tmpdir}/out.json"
	LAST_RC=0
	bash "${tmpdir}/recovery.sh" status >"$out_file" 2>/dev/null || LAST_RC=$?
	LAST_JSON="$(cat "$out_file")"
	rm -rf -- "$tmpdir"
}

test_recent_verified_restore_check_is_healthy() {
	invoke "$(completed_json 1)"
	[[ "$LAST_RC" -eq 0 ]] || fail "recent check rc=${LAST_RC}: ${LAST_JSON}"
	jq -e '.healthy == true and .age_seconds >= 3599' <<<"$LAST_JSON" >/dev/null || fail "recent check: ${LAST_JSON}"
}

test_absent_check_is_not_healthy() {
	invoke
	[[ "$LAST_RC" -eq 0 ]] || fail "absent check rc=${LAST_RC}: ${LAST_JSON}"
	jq -e '.healthy == false and .age_seconds == null' <<<"$LAST_JSON" >/dev/null || fail "absent check: ${LAST_JSON}"
}

test_expired_check_is_not_healthy() {
	invoke "$(completed_json 37)"
	[[ "$LAST_RC" -eq 0 ]] || fail "expired check rc=${LAST_RC}: ${LAST_JSON}"
	jq -e '.healthy == false' <<<"$LAST_JSON" >/dev/null || fail "expired check: ${LAST_JSON}"
}

test_future_check_is_not_healthy() {
	invoke "$(completed_json -24)"
	[[ "$LAST_RC" -eq 0 ]] || fail "future check rc=${LAST_RC}: ${LAST_JSON}"
	jq -e '.healthy == false and .age_seconds < 0' <<<"$LAST_JSON" >/dev/null || fail "future check: ${LAST_JSON}"
}

test_unverified_timestamp_is_not_healthy() {
	invoke "$(completed_json 1 false)"
	[[ "$LAST_RC" -eq 0 ]] || fail "unverified check rc=${LAST_RC}: ${LAST_JSON}"
	jq -e '.healthy == false' <<<"$LAST_JSON" >/dev/null || fail "unverified check: ${LAST_JSON}"
}

test_later_failure_overrides_a_recent_success() {
	local failure
	failure="$(jq -nc --arg ts "$(iso_hours_ago 0)" '{failed_at: $ts, error: "verification failed"}')"
	invoke "$(completed_json 1)" "$failure"
	[[ "$LAST_RC" -eq 0 ]] || fail "failure override rc=${LAST_RC}: ${LAST_JSON}"
	jq -e --argjson f "$failure" '.healthy == false and .last_error == $f' <<<"$LAST_JSON" >/dev/null || fail "failure override: ${LAST_JSON}"
}

test_invalid_or_timezone_free_timestamp_fails_closed() {
	local ts payload
	for ts in "not a timestamp" "2026-11-07T12:00:00"; do
		payload="$(jq -nc --arg ts "$ts" '{verified: true, completed_at: $ts}')"
		invoke "$payload"
		[[ "$LAST_RC" -ne 0 ]] || fail "invalid timestamp '${ts}' succeeded: ${LAST_JSON}"
		jq -e 'has("error") and (has("healthy") | not)' <<<"$LAST_JSON" >/dev/null || fail "invalid timestamp '${ts}' output: ${LAST_JSON}"
	done
}

test_recent_verified_restore_check_is_healthy
test_absent_check_is_not_healthy
test_expired_check_is_not_healthy
test_future_check_is_not_healthy
test_unverified_timestamp_is_not_healthy
test_later_failure_overrides_a_recent_success
test_invalid_or_timezone_free_timestamp_fails_closed
