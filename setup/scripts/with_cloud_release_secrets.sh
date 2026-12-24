#!/usr/bin/env bash
# Runs one command with the Cloud release credentials in its environment.
#
#   with_cloud_release_secrets.sh <command> [args...]
#
# The child receives exactly the seven LK_* values resolved in one batch from
# the dedicated 1Password vault `LeptosKit` by `deploy/cloud/monosecret.toml`:
# `Deployment/kubeconfig` and six fields of `Runtime`. The service-account token
# is removed from the child environment, no value is printed, and no value
# reaches an argument, `$GITHUB_ENV`, an output or a file. When a required value
# is absent the command never starts.
#
# Operator setup, exact item fields and ownership:
#   docs/agents/cloud-release-secrets.md
set -euo pipefail

readonly profile="cloud-release"
readonly minimum_monosecret="0.5.4"
readonly reason="Resolve the LeptosKit Cloud release credentials for one command."
readonly release_variables=(
	LK_DEPLOY_KUBECONFIG
	LK_RUNTIME_AUTH_KEYS
	LK_RUNTIME_VAULT_KEYS
	LK_RUNTIME_S3_ACCESS_KEY_ID
	LK_RUNTIME_S3_SECRET_ACCESS_KEY
	LK_RUNTIME_SMTP_URL
	LK_RUNTIME_MAIL_FROM
)

fail() {
	printf 'with_cloud_release_secrets: %s\n' "$*" >&2
	exit 1
}

usage() {
	printf 'usage: with_cloud_release_secrets.sh <command> [args...]\n' >&2
}

if [ "$#" -eq 0 ]; then
	usage
	exit 64
fi

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
readonly script_dir
repository="$(cd -- "$script_dir/../.." && pwd -P)"
readonly repository
readonly config="$repository/deploy/cloud/monosecret.toml"

[ -f "$config" ] || fail "missing $config; run from a complete checkout of this repository"

command -v monosecret >/dev/null 2>&1 ||
	fail "monosecret is not on PATH; install $minimum_monosecret (docs/agents/cloud-release-secrets.md)"

version="$(monosecret --version 2>/dev/null | awk '{print $NF}')" ||
	fail "could not run \`monosecret --version\`; $minimum_monosecret is required"
[[ "$version" =~ ^([0-9]+)\.([0-9]+)\.([0-9]+) ]] ||
	fail "could not read a version from \`monosecret --version\`; $minimum_monosecret is required"
major="${BASH_REMATCH[1]}"
minor="${BASH_REMATCH[2]}"
patch="${BASH_REMATCH[3]}"
if ((major == 0 && (minor < 5 || (minor == 5 && patch < 4)))); then

	fail "monosecret $version is older than $minimum_monosecret; upgrade before releasing"
fi

[ -n "${OP_SERVICE_ACCOUNT_TOKEN:-}" ] ||
	fail "OP_SERVICE_ACCOUNT_TOKEN is not set; take the read-only service-account token from the cloud-production environment"

# A shared checkout's MonoSecret overrides must not stand in for the dedicated
# vault: `MONOSECRET_PROVIDER` would let another store answer these names, and
# the file/profile overrides would pick another manifest. Only the two flags
# below choose what this invocation reads.
unset MONOSECRET_FILE MONOSECRET_PROFILE MONOSECRET_PROVIDER MONOSECRET_SCOPE
unset SECRETSPEC_FILE SECRETSPEC_PROFILE SECRETSPEC_PROVIDER SECRETSPEC_SCOPE

arguments=(--file "$config" --reason "$reason" run --profile "$profile")

for name in "${release_variables[@]}"; do
	arguments+=(--include "$name")
done

exec monosecret "${arguments[@]}" -- "$@"
