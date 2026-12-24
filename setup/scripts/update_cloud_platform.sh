#!/usr/bin/env bash
# Has the production cluster bring its own settings and nodes to a release.
#
# The release's identity can't change those itself. It can start a copy of
# `CronJob/platform-update`, which the cluster keeps for this, and say which
# release it wants in the copy's annotations. The cluster checks that, and does
# the work under an identity that never leaves it.
#
# Inputs come from environment variables only:
#   LK_DEPLOY_KUBECONFIG   raw kubeconfig YAML; deploy_cloud_release.sh checks it
#   RELEASE_TAG, RELEASE_SHA, CONTROL_DIGEST, WORKER_DIGEST, BUILDER_DIGEST, NOTIFICATIONS_DIGEST
#   LK_DEPLOY_MODE         optional release|candidate (default: release)
#   LK_DEPLOY_PREFLIGHT    optional 0|1 (1 = only find out if it could be done)
#
# A cluster that has no such CronJob yet is left as it is, with a warning.
#
# Operator contract: docs/agents/cloud-release-rollouts.md
set -euo pipefail
umask 077

readonly NAMESPACE="leptoskit-platform"
readonly TEMPLATE="platform-update"
# Leaves the rollout after it some of the 90 minutes the workflow has. The
# update goes on in the cluster when this gives up on it.
readonly TIMEOUT_SECONDS="${CLOUD_UPDATE_TIMEOUT_SECONDS:-3600}"
readonly POLL_SECONDS="${CLOUD_UPDATE_POLL_SECONDS:-5}"

work=""
# shellcheck disable=SC2329 # the trap runs it
cleanup() {
	local status=$?
	[ -n "$work" ] && [ -d "$work" ] && rm -rf -- "$work"
	exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP

fail() {
	printf 'FAIL [cluster] %s\n' "$*" >&2
	exit 1
}

[ "$#" -eq 0 ] || fail "inputs must be supplied via environment variables, never CLI arguments"

for name in LK_DEPLOY_KUBECONFIG RELEASE_TAG RELEASE_SHA \
	CONTROL_DIGEST WORKER_DIGEST BUILDER_DIGEST NOTIFICATIONS_DIGEST; do
	[ -n "${!name:-}" ] || fail "$name is required in the environment"
done

work="$(mktemp -d "${TMPDIR:-/tmp}/leptoskit-cloud-update.XXXXXXXX")"
printf '%s\n' "$LK_DEPLOY_KUBECONFIG" >"$work/kubeconfig"
export KUBECONFIG="$work/kubeconfig"
unset LK_DEPLOY_KUBECONFIG LK_RUNTIME_AUTH_KEYS LK_RUNTIME_VAULT_KEYS \
	LK_RUNTIME_S3_ACCESS_KEY_ID LK_RUNTIME_S3_SECRET_ACCESS_KEY \
	LK_RUNTIME_SMTP_URL LK_RUNTIME_MAIL_FROM OP_SERVICE_ACCOUNT_TOKEN

case "${LK_DEPLOY_PREFLIGHT:-0}" in
0) update_mode="apply" ;;
1) update_mode="check" ;;
*) fail "LK_DEPLOY_PREFLIGHT must be 0 or 1" ;;
esac

if ! kubectl -n "$NAMESPACE" get cronjob "$TEMPLATE" -o json >"$work/template.json" 2>"$work/error"; then
	if grep -qE '\((NotFound|Forbidden)\)' "$work/error"; then
		message="this cluster can't update itself yet, so only its images follow the release; see docs/agents/cloud-release-rollouts.md"
		printf '::warning title=Cluster settings were not updated::%s\n' "$message"
		if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
			printf '> [!WARNING]\n> %s\n' "$message" >>"$GITHUB_STEP_SUMMARY"
		fi
		exit 0
	fi
	fail "cannot read CronJob/$NAMESPACE/$TEMPLATE"
fi

job="$TEMPLATE-${RELEASE_SHA:0:12}-$(od -An -N4 -tx1 /dev/urandom | tr -d ' \n')"
jq \
	--arg job "$job" --arg namespace "$NAMESPACE" \
	--arg release "$RELEASE_TAG" --arg revision "$RELEASE_SHA" --arg channel "${LK_DEPLOY_MODE:-release}" \
	--arg control "$CONTROL_DIGEST" --arg worker "$WORKER_DIGEST" \
	--arg builder "$BUILDER_DIGEST" --arg notifications "$NOTIFICATIONS_DIGEST" \
	--arg mode "$update_mode" '{
		apiVersion: "batch/v1",
		kind: "Job",
		metadata: {name: $job, namespace: $namespace, annotations: {
			"leptoskit.dev/release": $release,
			"leptoskit.dev/revision": $revision,
			"leptoskit.dev/deploy-channel": $channel,
			"leptoskit.dev/control-digest": $control,
			"leptoskit.dev/worker-digest": $worker,
			"leptoskit.dev/builder-digest": $builder,
			"leptoskit.dev/notifications-digest": $notifications,
			"leptoskit.dev/update-mode": $mode
		}},
		spec: .spec.jobTemplate.spec
	}' "$work/template.json" >"$work/job.json"
kubectl create -f "$work/job.json" >/dev/null || fail "the cluster refused Job/$NAMESPACE/$job"

# Prints what a Job said since the last time. The marks keep the log's reader
# from taking a line for one of its own commands.
say_more() {
	local name="$1" said="$work/$1.said"
	[ -e "$said" ] || : >"$said"
	kubectl -n "$NAMESPACE" logs "job/$name" >"$work/log" 2>/dev/null || return 0
	tail -n "+$(($(wc -l <"$said") + 1))" "$work/log" | sed 's/^/  | /'
	cp "$work/log" "$said"
}

# `running`, `complete`, `failed`, or `unknown` while nobody answers: a node's
# setup restarts what does.
state_of() {
	kubectl -n "$NAMESPACE" get job "$1" -o json 2>/dev/null | jq -er '
		(.status.conditions // []) as $conditions
		| if any($conditions[]; .type == "Complete" and .status == "True") then "complete"
		  elif any($conditions[]; .type == "Failed" and .status == "True") then "failed"
		  else "running" end
	' 2>/dev/null || printf 'unknown\n'
}

deadline=$((SECONDS + TIMEOUT_SECONDS))
follow() {
	local name="$1" state
	while :; do
		state="$(state_of "$name")"
		say_more "$name"
		case "$state" in
		complete) return 0 ;;
		failed) fail "Job/$NAMESPACE/$name failed" ;;
		esac
		[ "$SECONDS" -lt "$deadline" ] ||
			fail "Job/$NAMESPACE/$name isn't done after $((TIMEOUT_SECONDS / 60)) minutes; it goes on in the cluster"
		sleep "$POLL_SECONDS"
	done
}

printf 'cluster settings and nodes (%s): Job/%s/%s\n' "$update_mode" "$NAMESPACE" "$job"
# The first one checks what is asked for, in the image the cluster has now. It
# starts the second in the release's own.
follow "$job"
follow "$job-run"
printf 'PASS cluster settings and nodes (%s) for %s\n' "$update_mode" "$RELEASE_TAG"
