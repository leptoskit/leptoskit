#!/usr/bin/env bash
# Validate the pilot's real OpenTofu configuration without cloud credentials.

set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd -- "$SCRIPT_DIR/../.." && pwd -P)"
TMP_DIR=""

cleanup() {
	if [[ -n "$TMP_DIR" && -d "$TMP_DIR" ]]; then
		rm -rf -- "$TMP_DIR"
	fi
}
trap cleanup EXIT

run_with_timeout() {
	local seconds="$1"
	shift

	if command -v timeout >/dev/null 2>&1; then
		timeout "$seconds" "$@"
	else
		"$@"
	fi
}

resolve_executable() {
	local input="$1"
	local found
	found="$(command -v -- "$input" 2>/dev/null || true)"

	if [[ -z "$found" || ! -f "$found" || ! -x "$found" ]]; then
		return 1
	fi

	if [[ "$found" == */* ]]; then
		printf '%s/%s\n' "$(cd -- "$(dirname -- "$found")" && pwd -P)" "$(basename -- "$found")"
	else
		printf '%s\n' "$found"
	fi
}

scrub_cloud_env() {
	local name

	for name in ${!TF_@} ${!DIGITALOCEAN_@} ${!CLOUDFLARE_@} ${!STRIPE_@}; do
		unset "$name"
	done
}

usage() {
	echo "usage: check_hosted_pilot_infra.sh --cli <path> --tofu <path>" >&2
	exit 2
}

main() {
	local cli_arg=""
	local tofu_arg=""
	while [[ $# -gt 0 ]]; do
		case "$1" in
		--cli)
			[[ $# -ge 2 ]] || usage
			cli_arg="$2"
			shift 2
			;;
		--cli=*)
			cli_arg="${1#--cli=}"
			shift
			;;
		--tofu)
			[[ $# -ge 2 ]] || usage
			tofu_arg="$2"
			shift 2
			;;
		--tofu=*)
			tofu_arg="${1#--tofu=}"
			shift
			;;
		*)
			usage
			;;
		esac
	done

	[[ -n "$cli_arg" && -n "$tofu_arg" ]] || usage

	local cli tofu
	if ! cli="$(resolve_executable "$cli_arg")" || ! tofu="$(resolve_executable "$tofu_arg")"; then
		echo "provide installed LeptosKit and OpenTofu executable paths" >&2
		exit 1
	fi

	scrub_cloud_env

	TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/leptoskit-pilot-infra-XXXXXX")"
	local template="$REPO_ROOT/crates/leptoskit_app/deploy/pilot/leptoskit.toml.example"
	# A validation fixture, not approval to spend or provision these resources.
	sed \
		-e 's/ssh_key_ids = \[\]/ssh_key_ids = [123]/g' \
		-e 's/ssh_cidrs = \[\]/ssh_cidrs = ["192.0.2.1\/32"]/g' \
		-e 's/monthly_compute = 0/monthly_compute = 6/g' \
		"$template" >"$TMP_DIR/leptoskit.toml"

	(cd "$TMP_DIR" && run_with_timeout 30 "$cli" infra generate >/dev/null 2>&1)

	if [[ -e "$TMP_DIR/Dockerfile" ]]; then
		echo "external provisioning unexpectedly generated a container recipe" >&2
		exit 1
	fi

	local source_dir="$TMP_DIR/infra/leptoskit-pilot"
	if ! jq -e '.resource | type == "object" and ((has("hcloud_server") or has("cloudflare_r2_bucket")) | not)' \
		"$source_dir/main.tf.json" >/dev/null; then
		echo "the minimal DigitalOcean pilot contains unexpected resources" >&2
		exit 1
	fi

	local output
	if ! output="$(cd "$source_dir" && run_with_timeout 300 "$tofu" init -backend=false -input=false -no-color 2>&1)"; then
		printf '%s\n' "$output" >&2
		exit 1
	fi
	if ! output="$(cd "$source_dir" && run_with_timeout 300 "$tofu" validate -no-color 2>&1)"; then
		printf '%s\n' "$output" >&2
		exit 1
	fi

	local version_json
	version_json="$(cd "$source_dir" && "$tofu" version -json)"

	jq -n --argjson toolchain "$version_json" '{
		opentofu_configuration: "validated",
		compute: "digitalocean",
		toolchain: $toolchain,
		cloud_apply: "not run"
	}'
}

main "$@"
