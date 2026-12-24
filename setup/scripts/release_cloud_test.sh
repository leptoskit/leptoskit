#!/usr/bin/env bash
# Checks setup/scripts/release_cloud.sh and update_cloud_platform.sh, offline:
# a fake `kubectl` plays the cluster, and a stub the rollout.
#
#   setup/scripts/release_cloud_test.sh
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd -P)"
command -v jq >/dev/null 2>&1 || {
	printf 'error: jq is required\n' >&2
	exit 1
}

umask 077
work="$(mktemp -d "${TMPDIR:-/tmp}/release-cloud-test.XXXXXX")"
trap 'rm -rf -- "$work"' EXIT INT TERM
mkdir "$work/bin"

# FAKE_CLUSTER: `old` has no template, `down` doesn't answer, `refuses` won't
# take the Job, `broken` fails the update, `busy` takes a while over it and
# `stuck` never ends it.
cat >"$work/bin/kubectl" <<'FAKE'
#!/usr/bin/env bash
set -euo pipefail
for name in LK_DEPLOY_KUBECONFIG LK_RUNTIME_AUTH_KEYS LK_RUNTIME_SMTP_URL OP_SERVICE_ACCOUNT_TOKEN; do
	[ -z "${!name+x}" ] || { printf 'leaked %s\n' "$name" >&2; exit 99; }
done
[ "$(stat -c '%a' "$KUBECONFIG" 2>/dev/null || stat -f '%Lp' "$KUBECONFIG")" = 600 ]
[ "$(cat "$KUBECONFIG")" = "a kubeconfig" ]
[ "$1" != -n ] || { [ "$2" = leptoskit-platform ]; shift 2; }
case "$*" in
"get cronjob platform-update -o json")
	case "$FAKE_CLUSTER" in
	old) printf 'Error from server (NotFound): cronjobs.batch "platform-update" not found\n' >&2; exit 1 ;;
	down) printf 'The connection to the server was refused\n' >&2; exit 1 ;;
	esac
	cat "$FAKE_DIR/template.json"
	;;
"create -f "*)
	[ "$FAKE_CLUSTER" != refuses ] || exit 1
	cp "$3" "$FAKE_DIR/created.json"
	;;
"get job "*)
	ticks="$FAKE_DIR/ticks"
	printf 'x' >>"$ticks"
	case "$FAKE_CLUSTER:$3" in
	broken:*-run) end=Failed ;;
	stuck:*) end=none ;;
	*) end=Complete ;;
	esac
	if [ "$FAKE_CLUSTER" = busy ]; then
		case "$(wc -c <"$ticks" | tr -d ' ')" in
		2 | 3) printf 'the server is currently unable to handle the request\n' >&2; exit 1 ;;
		1 | 4) end=none ;;
		esac
	fi
	jq -n --arg end "$end" '{status: {conditions: [{type: $end, status: "True"}]}}'
	;;
"logs job/"*-run)
	printf '::set-output name=x::y\nchanged deployment.apps/control\n'
	;;
"logs job/"*)
	printf 'v1.2.3 is starting\n'
	[ ! -s "$FAKE_DIR/ticks" ] || [ "$(wc -c <"$FAKE_DIR/ticks")" -lt 4 ] || printf 'a later line\n'
	;;
*) printf 'unexpected: kubectl %s\n' "$*" >&2; exit 97 ;;
esac
FAKE
chmod +x "$work/bin/kubectl"

cat >"$work/deploy.sh" <<'FAKE'
[ -n "$LK_DEPLOY_KUBECONFIG" ] && [ -n "$LK_RUNTIME_AUTH_KEYS" ] || exit 96
printf 'deploy preflight=%s created=%s\n' "${LK_DEPLOY_PREFLIGHT:-0}" "$([ -e "$FAKE_DIR/created.json" ] && echo yes || echo no)" >>"$FAKE_DIR/steps"
[ "${FAKE_DEPLOY_FAILS:-0}" = 0 ]
FAKE

digest() { printf 'sha256:%064d' "$1"; }

# release <name> [variable=value]...: runs a release in a directory of its own.
release() {
	local name="$1"
	shift
	dir="$work/$name"
	mkdir "$dir"
	jq -n '{spec: {suspend: true, jobTemplate: {spec: {backoffLimit: 0, template: {spec: {containers: [{name: "update", image: "worker@now"}]}}}}}}' >"$dir/template.json"
	status=0
	env PATH="$work/bin:$PATH" TMPDIR="$dir" FAKE_DIR="$dir" FAKE_CLUSTER=ready \
		CLOUD_RELEASE_DEPLOY="$work/deploy.sh" CLOUD_UPDATE_POLL_SECONDS=0 \
		LK_DEPLOY_KUBECONFIG="a kubeconfig" LK_RUNTIME_AUTH_KEYS=secret LK_RUNTIME_SMTP_URL=secret OP_SERVICE_ACCOUNT_TOKEN=secret \
		RELEASE_TAG=v1.2.3 RELEASE_SHA=0123456789abcdef0123456789abcdef01234567 \
		CONTROL_DIGEST="$(digest 1)" WORKER_DIGEST="$(digest 2)" BUILDER_DIGEST="$(digest 3)" NOTIFICATIONS_DIGEST="$(digest 4)" \
		"$@" bash "$root/setup/scripts/release_cloud.sh" >"$dir/out" 2>&1 || status=$?
}

check() {
	local what="$1"
	shift
	if "$@"; then
		printf 'ok   %s\n' "$what"
	else
		printf 'FAIL %s\n--- output\n' "$what" >&2
		cat "$dir/out" >&2
		exit 1
	fi
}
ended() { [ "$status" -eq "$1" ]; }
failed() { [ "$status" -ne 0 ]; }
said() { grep -qF -- "$1" "$dir/out"; }
never_said() { ! grep -q -- "$1" "$dir/out"; }
steps() { [ "$(cat "$dir/steps")" = "$(printf '%s\n' "$@")" ]; }
created() { jq -e "$1" "$dir/created.json" >/dev/null; }
nothing_created() { [ ! -e "$dir/created.json" ]; }
nothing_left() { ! compgen -G "$dir/leptoskit-cloud-update.*" >/dev/null; }

release whole
check "a release checks, updates the cluster, then rolls out" ended 0
check "in that order" steps "deploy preflight=1 created=no" "deploy preflight=0 created=yes"
check "the Job is a copy of the template" created '.spec == {backoffLimit: 0, template: {spec: {containers: [{name: "update", image: "worker@now"}]}}}'
check "that says which release it wants" created '
	.metadata.annotations == {
		"leptoskit.dev/release": "v1.2.3",
		"leptoskit.dev/revision": "0123456789abcdef0123456789abcdef01234567",
		"leptoskit.dev/deploy-channel": "release",
		"leptoskit.dev/control-digest": ("sha256:" + ("0" * 63) + "1"),
		"leptoskit.dev/worker-digest": ("sha256:" + ("0" * 63) + "2"),
		"leptoskit.dev/builder-digest": ("sha256:" + ("0" * 63) + "3"),
		"leptoskit.dev/notifications-digest": ("sha256:" + ("0" * 63) + "4"),
		"leptoskit.dev/update-mode": "apply"
	} and (.metadata.name | test("^platform-update-0123456789ab-[0-9a-f]{8}$"))'
check "what the cluster says is shown" said '  | changed deployment.apps/control'
check "and can't be taken for a workflow command" never_said '^::'
check "the kubeconfig is gone afterwards" nothing_left

release candidate LK_DEPLOY_MODE=candidate
check "a candidate says it is one" created '.metadata.annotations["leptoskit.dev/deploy-channel"] == "candidate"'

release busy FAKE_CLUSTER=busy
check "a cluster that is silent for a while is waited for" ended 0
check "each line is shown once" test "$(grep -c 'v1.2.3 is starting' "$dir/out")" -eq 1
check "later lines too" said '  | a later line'

release preflight LK_DEPLOY_PREFLIGHT=1
check "a preflight ends well" ended 0
check "it only asks whether the cluster could" created '.metadata.annotations["leptoskit.dev/update-mode"] == "check"'
check "and rolls nothing out" steps "deploy preflight=1 created=no"

release refused FAKE_DEPLOY_FAILS=1
check "a release the rollout refuses fails" failed
check "before it reaches the cluster" nothing_created

release broken FAKE_CLUSTER=broken
check "an update that fails, fails the release" failed
check "and rolls nothing out" steps "deploy preflight=1 created=no"
check "after showing what went on" said '  | changed deployment.apps/control'

release refuses FAKE_CLUSTER=refuses
check "a Job the cluster refuses fails the release" failed

release slow FAKE_CLUSTER=stuck CLOUD_UPDATE_TIMEOUT_SECONDS=0
check "an update that takes too long fails the release" failed
check "and says that it goes on" said "it goes on in the cluster"

release old FAKE_CLUSTER=old GITHUB_STEP_SUMMARY="$work/summary"
check "a cluster without the template still gets the images" steps "deploy preflight=1 created=no" "deploy preflight=0 created=no"
check "with a warning" said '::warning title=Cluster settings were not updated::'
check "on the summary too" grep -q "can't update itself yet" "$work/summary"

release down FAKE_CLUSTER=down
check "a cluster that can't be read fails the release" failed

release rollback LK_DEPLOY_MODE=candidate LK_DEPLOY_ALLOW_ROLLBACK=1
check "a rollback is of the images alone" steps "deploy preflight=0 created=no"
check "and leaves the cluster's settings" nothing_created

printf 'all good\n'
