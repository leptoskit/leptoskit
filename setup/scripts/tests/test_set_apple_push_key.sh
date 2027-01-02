#!/usr/bin/env bash
# Runs setup/scripts/set_apple_push_key.sh against the committed manifest, the
# real MonoSecret CLI, a stub `op` and a stub `curl`.
#
#   bash setup/scripts/tests/test_set_apple_push_key.sh
#
# No 1Password account, Apple key, Cloud or network is involved.
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd -P)"
script="$root/setup/scripts/set_apple_push_key.sh"

for tool in monosecret jq; do
	command -v "$tool" >/dev/null 2>&1 || {
		printf 'error: %s is required\n' "$tool" >&2
		exit 1
	}
done

umask 077
work="$(mktemp -d "${TMPDIR:-/tmp}/apple-push-key-test.XXXXXX")"
trap 'rm -rf -- "$work"' EXIT INT TERM
mkdir -p "$work/bin" "$work/home/.local/state/monosecret"
: >"$work/home/.local/state/monosecret/audit.log"

failures=0
fail() {
	failures=$((failures + 1))
	printf 'FAIL: %s\n' "$*" >&2
}

# Canaries, not credentials.
op_token="CANARY-OP-TOKEN"
cloud_token="CANARY-CLOUD-TOKEN"
key_id="CANARYKEY1"
team_id="CANARYTEAM"
key=$'-----BEGIN PRIVATE KEY-----\nCANARY-KEY-LINE-ONE\nCANARY-KEY-LINE-TWO\n-----END PRIVATE KEY-----\n'

jq -n --arg key "$key" --arg id "$key_id" --arg team "$team_id" '{
	id: "push", title: "leptoskit-cloud-push", fields: [
		{id: "auth_key", type: "CONCEALED", label: "auth_key", value: $key},
		{id: "key_id", type: "CONCEALED", label: "key_id", value: $id},
		{id: "team_id", type: "CONCEALED", label: "team_id", value: $team}
	]}' >"$work/item.json"

cat >"$work/bin/op" <<'STUB'
#!/bin/sh
set -eu
printf '%s\n' "$*" >>"$STUB_DIR/op.log"
[ "$STUB_OP" = serve ] || {
	printf 'error: rate limit exceeded\n' >&2
	exit 1
}
case "$1 $2" in
"vault list") printf '[]\n' ;;
"item get")
	[ "${3:-}" != "--vault" ] || cat >/dev/null
	cat "$STUB_DIR/item.json"
	;;
*) exit 1 ;;
esac
STUB

# Keeps what it was given where the test can read it, and answers as told.
cat >"$work/bin/curl" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$@" >"$STUB_DIR/curl.argv"
compgen -e | grep -x OP_SERVICE_ACCOUNT_TOKEN >"$STUB_DIR/curl.leaked" || true
while [ "$#" -gt 0 ]; do
	[ "$1" != --config ] || cat "$2" >"$STUB_DIR/curl.config"
	shift
done
cat >"$STUB_DIR/curl.body"
[ "$STUB_CLOUD_STATUS" != none ] || exit 7
printf '%s\n%s' "$STUB_CLOUD_REPLY" "$STUB_CLOUD_STATUS"
STUB
chmod 755 "$work/bin/op" "$work/bin/curl"

status=0

# run <op: serve|limited> <cloud status> <cloud reply> [NAME=value...]
run() {
	local op="$1" cloud_status="$2" cloud_reply="$3"
	shift 3
	: >"$work/op.log"
	find "$work" -maxdepth 1 -name 'curl.*' -delete
	set +e
	env -i "HOME=$work/home" "PATH=$work/bin:$PATH" "STUB_DIR=$work" \
		"STUB_OP=$op" "STUB_CLOUD_STATUS=$cloud_status" "STUB_CLOUD_REPLY=$cloud_reply" \
		"OP_SERVICE_ACCOUNT_TOKEN=$op_token" "LEPTOSKIT_CLOUD_TOKEN=$cloud_token" \
		"LEPTOSKIT_CLOUD_ORGANIZATION=acme" "MONOSECRET_PROVIDER=env" \
		"LK_APPLE_PUSH_KEY=stale" "$@" \
		bash "$script" >"$work/out" 2>&1
	status=$?
	set -e
}

says() {
	grep -qF -- "$2" "$work/out" || fail "$1: expected '$2', got: $(cat "$work/out")"
}

prints_no_value() {
	local value

	for value in "$op_token" "$cloud_token" "$key_id" "$team_id" CANARY-KEY-LINE; do
		! grep -qF -- "$value" "$work/out" || fail "$1: the output shows $value"
		[ ! -f "$work/curl.argv" ] || ! grep -qF -- "$value" "$work/curl.argv" ||
			fail "$1: the process list shows $value"
	done
}

reads_nothing() {
	[ "$status" -ne 0 ] || fail "$1: must fail"
	[ ! -s "$work/op.log" ] || fail "$1: must fail before reading 1Password"
	[ ! -f "$work/curl.argv" ] || fail "$1: must not call the Cloud"
}

accepted="{\"team_id\":\"$team_id\",\"key_id\":\"$key_id\",\"set_at\":\"2026-12-31T00:00:00Z\"}"

run serve 200 "$accepted"
[ "$status" -eq 0 ] || fail "accepted: exit $status: $(cat "$work/out")"
says accepted "The Cloud has the key."
prints_no_value accepted
grep -qxF 'https://cloud.leptoskit.dev/rpc/set_apple_push_key' "$work/curl.argv" || fail "accepted: wrong address"
grep -qxF "header = \"Authorization: Bearer $cloud_token\"" "$work/curl.config" || fail "accepted: no token sent"
[ ! -s "$work/curl.leaked" ] || fail "accepted: curl inherits the 1Password token"
jq -e --arg key "$key" --arg id "$key_id" --arg team "$team_id" \
	'. == {organization: "acme", team_id: $team, key_id: $id, key: $key}' "$work/curl.body" >/dev/null ||
	fail "accepted: the body isn't the organisation and its three values"

run serve 403 "Forbidden|forbidden: $cloud_token may not set $key_id"
[ "$status" -ne 0 ] || fail "refused: must fail"
says refused "the Cloud refused with HTTP 403 (forbidden)"
prints_no_value refused

run serve 502 "<html>$key_id</html>"
[ "$status" -ne 0 ] || fail "broken gateway: must fail"
says "broken gateway" "HTTP 502 (no code)"
prints_no_value "broken gateway"

run serve none ""
[ "$status" -ne 0 ] || fail "no answer: must fail"
says "no answer" "the Cloud didn't answer"
prints_no_value "no answer"

run limited 200 "$accepted"
[ "$status" -ne 0 ] || fail "rate limited: must fail"
[ ! -f "$work/curl.argv" ] || fail "rate limited: must not call the Cloud"
prints_no_value "rate limited"

run serve 200 "$accepted" OP_SERVICE_ACCOUNT_TOKEN=
reads_nothing "no 1Password token"
run serve 200 "$accepted" LEPTOSKIT_CLOUD_TOKEN=
reads_nothing "no Cloud token"
run serve 200 "$accepted" 'LEPTOSKIT_CLOUD_TOKEN=a"b'
reads_nothing "a token that would break curl's settings"
run serve 200 "$accepted" LEPTOSKIT_CLOUD_ORGANIZATION=
reads_nothing "no organisation"
run serve 200 "$accepted" LEPTOSKIT_CLOUD_URL=http://cloud.example.com
reads_nothing "an address without TLS"

[ "$failures" -eq 0 ] || {
	printf '%s checks failed\n' "$failures" >&2
	exit 1
}
printf 'set_apple_push_key: all checks passed\n'
