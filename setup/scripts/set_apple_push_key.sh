#!/usr/bin/env bash
# Gives one LeptosKit Cloud organisation the Apple push key that
# `deploy/cloud/apple-push-key.monosecret.toml` names.
#
#   set_apple_push_key.sh
#
# Reads the three values once, in one batch, and sends them to the Cloud in the
# body of one request. No value, and neither Apple ID, is printed or reaches an
# argument, a file, an output or `$GITHUB_ENV`. A failed read is never retried:
# the 1Password account is rate-limited and shared.
#
# Needs OP_SERVICE_ACCOUNT_TOKEN, LEPTOSKIT_CLOUD_TOKEN (scope `shared_keys`) and
# LEPTOSKIT_CLOUD_ORGANIZATION. LEPTOSKIT_CLOUD_URL names another Cloud.
#
# Operator setup: docs/agents/cloud-apple-push-key.md
set -euo pipefail

readonly profile="apple-push-key"
readonly reason="Give LeptosKit Cloud the Apple push key for its owner's apps."
readonly values=(LK_APPLE_PUSH_KEY LK_APPLE_PUSH_KEY_ID LK_APPLE_PUSH_TEAM_ID)

fail() {
	printf 'set_apple_push_key: %s\n' "$*" >&2
	exit 1
}

script="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)/$(basename -- "${BASH_SOURCE[0]}")"
readonly script
readonly config="${script%/setup/scripts/*}/deploy/cloud/apple-push-key.monosecret.toml"
readonly cloud="${LEPTOSKIT_CLOUD_URL:-https://cloud.leptoskit.dev}"

# Checked before the values are read, so a missing setting costs no read.
check() {
	local tool

	for tool in monosecret jq curl; do
		command -v "$tool" >/dev/null 2>&1 || fail "$tool is not on PATH"
	done

	[ -n "${OP_SERVICE_ACCOUNT_TOKEN:-}" ] || fail "OP_SERVICE_ACCOUNT_TOKEN is not set"
	[[ "${LEPTOSKIT_CLOUD_TOKEN:-}" =~ ^[A-Za-z0-9._~-]+$ ]] ||
		fail "LEPTOSKIT_CLOUD_TOKEN is not set, or is not an API token"
	[[ "${LEPTOSKIT_CLOUD_ORGANIZATION:-}" =~ ^[a-z0-9-]+$ ]] ||
		fail "LEPTOSKIT_CLOUD_ORGANIZATION must be an organisation's slug"
	[[ "$cloud" =~ ^https://[A-Za-z0-9.-]+(:[0-9]+)?$ ]] ||
		fail "LEPTOSKIT_CLOUD_URL must be an https origin, with no path"
}

resolve() {
	local name arguments

	# A shared checkout's overrides must not let another store answer.
	unset MONOSECRET_FILE MONOSECRET_PROFILE MONOSECRET_PROVIDER MONOSECRET_SCOPE
	unset SECRETSPEC_FILE SECRETSPEC_PROFILE SECRETSPEC_PROVIDER SECRETSPEC_SCOPE

	arguments=(--file "$config" --reason "$reason" run --profile "$profile")

	for name in "${values[@]}"; do
		arguments+=(--include "$name")
	done

	exec monosecret "${arguments[@]}" -- bash "$script" send
}

# curl gets the token through a descriptor and the body on its input, so
# neither is in the process list.
send() {
	local name reply status code

	for name in "${values[@]}"; do
		[ -n "${!name:-}" ] || fail "$name is empty"
	done

	reply="$(
		jq -nc '{
			organization: $ENV.LEPTOSKIT_CLOUD_ORGANIZATION,
			team_id: $ENV.LK_APPLE_PUSH_TEAM_ID,
			key_id: $ENV.LK_APPLE_PUSH_KEY_ID,
			key: $ENV.LK_APPLE_PUSH_KEY
		}' | curl --silent --max-time 30 --proto '=https' --request POST \
			--config <(printf 'header = "Authorization: Bearer %s"\n' "$LEPTOSKIT_CLOUD_TOKEN") \
			--header 'Content-Type: application/json' --data-binary @- \
			--write-out '\n%{http_code}' "$cloud/rpc/set_apple_push_key"
	)" || fail "the Cloud didn't answer; nothing says whether it kept the key, and running this again is safe"

	status="${reply##*$'\n'}"

	if [ "$status" = 200 ]; then
		printf 'The Cloud has the key.\n'

		return
	fi

	# A refusal is `kind|code: message`. Only a code is printed: a message may
	# repeat what was sent.
	code="${reply%%:*}"
	code="${code##*|}"
	[[ "$code" =~ ^[a-z_]{1,64}$ ]] || code="no code"
	fail "the Cloud refused with HTTP $status ($code)"
}

case "${1:-}" in
"") check && resolve ;;
send) send ;;
*) fail "takes no arguments" ;;
esac
