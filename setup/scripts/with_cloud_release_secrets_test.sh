#!/usr/bin/env bash
# Runs the Cloud release wrapper against the committed manifest, the pinned
# MonoSecret CLI and a stub `op` that serves two dummy items.
#
#   setup/scripts/with_cloud_release_secrets_test.sh
#
# No 1Password account, service-account token, network call or cluster is
# involved. MonoSecret 0.5.0 and jq must be on PATH.
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd -P)"
wrapper="$root/setup/scripts/with_cloud_release_secrets.sh"
manifest="$root/deploy/cloud/monosecret.toml"

for tool in monosecret jq; do
	command -v "$tool" >/dev/null 2>&1 || {
		printf 'error: %s is required; run this from devenv shell\n' "$tool" >&2
		exit 1
	}
done
version="$(monosecret --version 2>/dev/null | awk '{print $NF}')"
if [ "$version" != "0.5.0" ]; then
	printf 'error: this fixture is pinned to MonoSecret 0.5.0; found %s\n' "${version:-nothing}" >&2
	exit 1
fi

umask 077
work="$(mktemp -d "${TMPDIR:-/tmp}/cloud-release-secrets.XXXXXX")"
trap 'rm -rf "$work"' EXIT INT TERM
mkdir -p "$work/bin" "$work/items" "$work/home/.local/state/monosecret"
# A warm audit log keeps MonoSecret's one-time first-run note out of the
# success assertion; the operator guide explains that note.
: >"$work/home/.local/state/monosecret/audit.log"

failures=0
fail() {
	failures=$((failures + 1))
	printf 'FAIL: %s\n' "$*" >&2
}

# Canaries, not credentials. The kubeconfig keeps trailing newlines on purpose.
vault="LeptosKit"
token="CANARY-OP-SERVICE-ACCOUNT-TOKEN"
kubeconfig='apiVersion: v1
kind: Config
clusters:
- name: release
  cluster:
    server: https://203.0.113.10:6443
    certificate-authority-data: CANARY-CA-CERTIFICATE
users:
- name: leptoskit-release
  user:
    token: CANARY-KUBECONFIG-TOKEN
'
auth_keys="2026-11:AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8"
vault_keys="2026-11:ICEiIyQlJicoKSorLC0uLzAxMjM0NTY3ODk6Ozw9Pj8"
s3_access_key_id="CANARY-S3-ACCESS-KEY-ID"
s3_secret_access_key="CANARY-S3-SECRET-ACCESS-KEY"
smtp_url="smtps://cloud:CANARY-SMTP-PASSWORD@smtp.example.com:465"
mail_from="LeptosKit Cloud <canary-mail-from@example.com>"

# The stub logs every call and answers the batched item read the way
# MonoSecret 0.5.0 asks for it: item names on stdin, one JSON document back per
# name. The per-item retry lets a missing item be attributed without `op read`.
cat >"$work/bin/op" <<'STUB'
#!/bin/sh
set -eu
items="$OP_STUB_ITEMS"
log="$OP_STUB_LOG"
printf 'argv:%s\n' "$*" >>"$log"

emit() {
	case "$1" in
	Deployment) file="$items/deployment.json" ;;
	Runtime) file="$items/runtime.json" ;;
	*) file= ;;
	esac
	if [ -z "$file" ] || [ ! -f "$file" ]; then
		printf "error: '%s' isn't an item in this vault\n" "$1" >&2
		exit 1
	fi
	cat "$file"
}

case "$1 $2" in
"vault list")
	[ "${OP_STUB_MODE:-serve}" != unsigned ] || {
		printf 'error: account is not signed in\n' >&2
		exit 1
	}
	printf '[]\n'
	;;
"item get")
	if [ "${3:-}" = "--vault" ]; then
		while IFS= read -r item; do
			[ -z "$item" ] || {
				printf 'stdin:%s\n' "$item" >>"$log"
				emit "$item"
			}
		done
	else
		emit "$3"
	fi
	;;
*)
	printf 'error: unexpected op call: %s\n' "$*" >&2
	exit 1
	;;
esac
STUB
chmod 755 "$work/bin/op"

cat >"$work/child.sh" <<'CHILD'
#!/usr/bin/env bash
set -euo pipefail
capture="$1"
shift
: >"$capture.env"
while IFS= read -r name; do
	printf '%s\0%s\0' "$name" "${!name}" >>"$capture.env"
done < <(compgen -e)
: >"$capture.argv"
for argument in "$@"; do printf '%s\0' "$argument" >>"$capture.argv"; done
exit "${CHILD_EXIT:-0}"
CHILD
chmod 755 "$work/child.sh"

write_items() {
	rm -rf "$work/items"
	mkdir -p "$work/items"
	jq -n --arg value "$kubeconfig" \
		'{id: "deployment-item", title: "Deployment", fields: [{id: "kubeconfig", type: "CONCEALED", label: "kubeconfig", value: $value}]}' \
		>"$work/items/deployment.json"
	jq -n \
		--arg auth "$auth_keys" --arg vault "$vault_keys" \
		--arg access "$s3_access_key_id" --arg secret "$s3_secret_access_key" \
		--arg smtp "$smtp_url" --arg from "$mail_from" \
		'{id: "runtime-item", title: "Runtime", fields: [
			{id: "auth-keys", type: "CONCEALED", label: "auth-keys", value: $auth},
			{id: "vault-keys", type: "CONCEALED", label: "vault-keys", value: $vault},
			{id: "s3-access-key-id", type: "CONCEALED", label: "s3-access-key-id", value: $access},
			{id: "s3-secret-access-key", type: "CONCEALED", label: "s3-secret-access-key", value: $secret},
			{id: "smtp-url", type: "CONCEALED", label: "smtp-url", value: $smtp},
			{id: "mail-from", type: "CONCEALED", label: "mail-from", value: $from}
		]}' >"$work/items/runtime.json"
	case "$1" in
	missing-item) rm "$work/items/runtime.json" ;;
	missing-field)
		jq 'del(.fields[] | select(.id == "vault-keys"))' "$work/items/runtime.json" >"$work/items/next"
		mv "$work/items/next" "$work/items/runtime.json"
		;;
	esac
}

status=0
run_wrapper() {
	local mode="$1" token_state="$2" child_exit="$3" path_prefix="$4"
	shift 4
	write_items "$mode"
	: >"$work/stdout"
	: >"$work/stderr"
	: >"$work/op.log"
	rm -f "$work/capture.env" "$work/capture.argv"
	local environment=(
		"HOME=$work/home"
		"PATH=$path_prefix$work/bin:$PATH"
		"OP_STUB_ITEMS=$work/items"
		"OP_STUB_LOG=$work/op.log"
		"OP_STUB_MODE=$mode"
		"CHILD_EXIT=$child_exit"
		"MONOSECRET_FILE=/nonexistent/shared.toml"
		"MONOSECRET_PROFILE=shared"
		"MONOSECRET_PROVIDER=env"
		"MONOSECRET_SCOPE=shared"
		"SECRETSPEC_FILE=/nonexistent/shared.toml"
		"SECRETSPEC_PROFILE=shared"
		"RELEASE_TAG=v0.4.0"
		"RELEASE_SHA=0123456789abcdef0123456789abcdef01234567"
	)
	local name
	for name in LK_DEPLOY_KUBECONFIG LK_RUNTIME_AUTH_KEYS LK_RUNTIME_VAULT_KEYS \
		LK_RUNTIME_S3_ACCESS_KEY_ID LK_RUNTIME_S3_SECRET_ACCESS_KEY \
		LK_RUNTIME_SMTP_URL LK_RUNTIME_MAIL_FROM; do
		environment+=("$name=stale-value")
	done
	[ "$token_state" = absent ] || environment+=("OP_SERVICE_ACCOUNT_TOKEN=$token")
	set +e
	env -i "${environment[@]}" "$wrapper" "$work/child.sh" "$work/capture" "$@" >"$work/stdout" 2>"$work/stderr"
	status=$?
	set -e
}

assert_contains() {
	grep -a -q -F -- "$2" "$1" || fail "$3: expected '$2'"
}

assert_token_free() {
	local file
	for file in "$@"; do
		if grep -a -q -F -- "$token" "$file"; then
			fail "$(basename "$file") contains the service-account token"
		fi
	done
}

assert_clean_failure() {
	[ "$status" -ne 0 ] || fail "$1: the wrapper must fail"
	[ ! -e "$work/capture.env" ] || fail "$1: the command must not start"
	assert_token_free "$work/stdout" "$work/stderr" "$work/op.log"
}

assert_child_value() {
	local name="$1" expected="$2" key value
	while IFS= read -r -d '' key && IFS= read -r -d '' value; do
		if [ "$key" = "$name" ]; then
			printf '%s' "$value" >"$work/actual"
			printf '%s' "$expected" | cmp -s - "$work/actual" || fail "child $name differs"
			return 0
		fi
	done <"$work/capture.env"
	fail "child environment is missing $name"
}

assert_child_absent() {
	local key value
	while IFS= read -r -d '' key && IFS= read -r -d '' value; do
		[ "$key" != "$1" ] || {
			fail "child environment must not contain $1"
			return 0
		}
	done <"$work/capture.env"
}

assert_count() {
	local actual
	actual="$(grep -Ec "$1" "$manifest" || true)"
	[ "$actual" -eq "$2" ] || fail "$3 (found $actual)"
}

# Two top-level items in one vault, seven references, no section.
assert_count 'onepassword[+]token://LeptosKit' 1 "the manifest must name only the LeptosKit vault"
assert_count '^ref = ' 7 "the manifest must resolve seven values"
assert_count 'item = "Deployment"' 1 "the deployment value must read Deployment once"
assert_count 'item = "Runtime"' 6 "the six runtime values must read Runtime"
assert_count '^section[[:space:]]*=' 0 "no field may live in a section"

# One run: seven values through the exact items, stale environment replaced,
# multiline kubeconfig intact, release environment kept, token scrubbed.
run_wrapper serve present 0 "" --reason release --include literal
[ "$status" -eq 0 ] || fail "the acceptance run exited $status"
[ ! -s "$work/stdout" ] && [ ! -s "$work/stderr" ] || fail "the wrapper must print nothing on success"
[ -e "$work/capture.env" ] || fail "the command must run"
expected=(
	LK_DEPLOY_KUBECONFIG "$kubeconfig"
	LK_RUNTIME_AUTH_KEYS "$auth_keys"
	LK_RUNTIME_VAULT_KEYS "$vault_keys"
	LK_RUNTIME_S3_ACCESS_KEY_ID "$s3_access_key_id"
	LK_RUNTIME_S3_SECRET_ACCESS_KEY "$s3_secret_access_key"
	LK_RUNTIME_SMTP_URL "$smtp_url"
	LK_RUNTIME_MAIL_FROM "$mail_from"
	RELEASE_TAG "v0.4.0"
)
for ((index = 0; index < ${#expected[@]}; index += 2)); do
	assert_child_value "${expected[index]}" "${expected[index + 1]}"
done
assert_child_absent OP_SERVICE_ACCOUNT_TOKEN
assert_token_free "$work/capture.env" "$work/capture.argv" "$work/stdout" "$work/stderr" "$work/op.log"
printf '%s\n' \
	'argv:vault list --format json' \
	"argv:item get --vault $vault --format json" \
	'stdin:Deployment' \
	'stdin:Runtime' >"$work/expected"
cmp -s "$work/expected" "$work/op.log" || fail "the provider must see one auth probe and one batched read of the two items"
printf '%s\0' --reason release --include literal >"$work/expected"
cmp -s "$work/expected" "$work/capture.argv" || fail "the wrapper must pass the command arguments through unchanged"

# The command's exit status is the wrapper's exit status.
run_wrapper serve present 7 ""
[ "$status" -eq 7 ] || fail "the wrapper must propagate exit 7, got $status"

# A missing item, missing field and refused provider stop before the command.
run_wrapper missing-item present 0 ""
assert_clean_failure "missing item"
assert_contains "$work/stderr" "LK_RUNTIME_AUTH_KEYS" "missing item"
run_wrapper missing-field present 0 ""
assert_clean_failure "missing field"
assert_contains "$work/stderr" "LK_RUNTIME_VAULT_KEYS" "missing field"
assert_contains "$work/stderr" "is required but not set" "missing field"
run_wrapper unsigned present 0 ""
assert_clean_failure "provider refusal"
assert_contains "$work/stderr" "authentication required" "provider refusal"
printf 'argv:vault list --format json\n' >"$work/expected"
cmp -s "$work/expected" "$work/op.log" || fail "a refused provider must stop before the item read"

# Without the reader token nothing reaches the provider.
run_wrapper serve absent 0 ""
assert_clean_failure "missing token"
assert_contains "$work/stderr" "OP_SERVICE_ACCOUNT_TOKEN" "missing token"
[ ! -s "$work/op.log" ] || fail "a missing token must stop before the provider"

# The version gate refuses an older CLI before reading anything.
mkdir -p "$work/old-bin"
printf '#!/bin/sh\nprintf "monosecret 0.4.9\\n"\n' >"$work/old-bin/monosecret"
chmod 755 "$work/old-bin/monosecret"
run_wrapper serve present 0 "$work/old-bin:"
assert_clean_failure "old MonoSecret"
assert_contains "$work/stderr" "older than 0.5.0" "old MonoSecret"
[ ! -s "$work/op.log" ] || fail "an old MonoSecret must stop before the provider"

[ "$failures" -eq 0 ] || {
	printf '%d check(s) failed\n' "$failures" >&2
	exit 1
}
printf 'with_cloud_release_secrets_test: all checks passed (MonoSecret 0.5.0, stub provider)\n'
