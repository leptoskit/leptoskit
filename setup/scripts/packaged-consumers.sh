#!/usr/bin/env bash
# Compile all supported consumer feature sets using only Cargo package payloads.

set -euo pipefail

CA_SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source-path=SCRIPTDIR
# shellcheck source=consumer_acceptance/model.sh
source "$CA_SCRIPT_DIR/consumer_acceptance/model.sh"
# shellcheck source=consumer_acceptance/packages.sh
source "$CA_SCRIPT_DIR/consumer_acceptance/packages.sh"

ca_which() {
	command -v -- "$1" >/dev/null 2>&1
}

ca_capture() {
	local directory="$1"
	shift
	local out
	out="$(cd -- "$directory" && "$@" | tr -d '\r')"
	printf '%s' "$out" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//'
}

ca_run_logged() {
	local directory="$1"
	local log_path="$2"
	shift 2
	(cd -- "$directory" && "$@" >"$log_path" 2>&1)
}

ca_compile_consumer() {
	local preset="$1"
	local packages_file="$2"
	local output_dir="$3"

	local directory="${output_dir}/${preset}"

	ca_write_consumer "$directory" "$preset" "$packages_file" || return 1
	ca_run_logged "$directory" "${directory}/resolve.log" cargo generate-lockfile || return 1

	local metadata_file="${directory}/metadata.json"

	(cd -- "$directory" && cargo metadata --locked --format-version 1 >"$metadata_file" 2>"${directory}/metadata.log") || return 1

	local graph_json

	graph_json="$(ca_inspect_graph "$metadata_file" "$packages_file" "$preset")" || return 1

	local target features_json
	target="$(ca_jq -r --arg p "$preset" '.[$p].target // ""' <<<"$CA_PRESETS_JSON")"
	features_json="$(ca_jq -c --arg p "$preset" '.[$p].features' <<<"$CA_PRESETS_JSON")"

	if [[ -n "$target" ]]; then
		ca_run_logged "$directory" "${directory}/check.log" cargo check --locked --lib --target "$target" || return 1
	else

		ca_run_logged "$directory" "${directory}/check.log" cargo check --locked --lib || return 1
	fi

	local lock_sha
	lock_sha="$(ca_sha256 "${directory}/Cargo.lock")"
	ca_jq -nc \
		--arg preset "$preset" \
		--arg target "${target:-host}" \
		--argjson features "$features_json" \
		--argjson graph "$graph_json" \
		--arg lock_sha "$lock_sha" \
		'{
			preset: $preset,
			target: $target,
			state: "passed",
			features: $features,
			resolved_features: $graph,
			lock_sha256: $lock_sha
		}'
}

ca_is_relative_to() {
	local path="$1"
	local root="$2"
	local p_clean="${path%/}"
	local r_clean="${root%/}"
	[[ "$p_clean" == "$r_clean" || "$p_clean" == "${r_clean}/"* ]]
}

ca_usage() {
	echo "usage: packaged-consumers.sh --archives <dir> (--output <dir> | --verify-report <file>)" >&2

	return 2
}

ca_main() {
	local archives_arg=""
	local output_arg=""
	local verify_arg=""

	while [[ $# -gt 0 ]]; do
		case "$1" in
		--archives)
			[[ $# -ge 2 ]] || {
				ca_usage
				return $?
			}
			archives_arg="$2"
			shift 2
			;;
		--archives=*)
			archives_arg="${1#--archives=}"
			shift
			;;
		--output)
			[[ $# -ge 2 ]] || {
				ca_usage
				return $?
			}
			output_arg="$2"
			shift 2
			;;
		--output=*)
			output_arg="${1#--output=}"
			shift
			;;
		--verify-report)
			[[ $# -ge 2 ]] || {
				ca_usage
				return $?
			}
			verify_arg="$2"
			shift 2
			;;
		--verify-report=*)
			verify_arg="${1#--verify-report=}"
			shift
			;;
		*)
			ca_usage
			return $?
			;;
		esac
	done

	if [[ -z "$archives_arg" ]] || [[ -n "$output_arg" && -n "$verify_arg" ]] || [[ -z "$output_arg" && -z "$verify_arg" ]]; then
		ca_usage
		return $?
	fi

	local root output=""
	root="$(ca_resolve_path "$CA_SCRIPT_DIR/../..")"
	if [[ -n "$output_arg" ]]; then
		output="$(ca_resolve_path "$output_arg")"
		if ca_is_relative_to "$output" "$root"; then
			ca_fail "consumer output must be outside the repository"
			return 1
		fi
	fi

	local tool
	for tool in cargo rustc rustup; do
		if ! ca_which "$tool"; then
			ca_fail "required tool missing: ${tool}"
			return 1
		fi
	done

	unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS
	# Each consumer is a fresh workspace. Let mbx manage its target instead
	# of creating a separate unmanaged build tree under the report directory.
	unset CARGO_TARGET_DIR

	local toolchain_line
	toolchain_line="$(ca_capture "$root" rustup show active-toolchain)" || return 1
	export RUSTUP_TOOLCHAIN="${toolchain_line%%[[:space:]]*}"

	if [[ -n "$output" ]]; then
		local installed_targets
		installed_targets="$(ca_capture "$root" rustup target list --installed)" || return 1
		if ! grep -qxF "wasm32-unknown-unknown" <<<"$installed_targets"; then
			ca_fail "required target missing: wasm32-unknown-unknown"
			return 1
		fi
		# Reusing a previous directory could leave stale successful evidence.
		mkdir -p "$(dirname -- "$output")"
		mkdir "$output" || return 1
	fi

	local tmp_dir
	tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/ca-run-XXXXXX")"
	trap 'rm -rf -- "'"$tmp_dir"'"; trap - RETURN' RETURN

	local revision metadata_file archives_dir
	revision="$(ca_capture "$root" git rev-parse HEAD)" || return 1
	metadata_file="${tmp_dir}/workspace-metadata.json"
	ca_capture "$root" cargo metadata --locked --no-deps --format-version 1 >"$metadata_file" || return 1
	archives_dir="$(ca_resolve_path "$archives_arg")"

	if [[ -n "$verify_arg" ]]; then
		ca_verify_report "$verify_arg" "$metadata_file" "$archives_dir" "$revision" || return 1
		echo "Prepared archives match all tested consumer payloads"
		return 0
	fi

	local packages_file="${tmp_dir}/packages.json"
	ca_load_packages "$metadata_file" "$archives_dir" "${output}/packages" "$revision" >"$packages_file" || return 1

	local results_file="${tmp_dir}/results.ndjson"
	: >"$results_file"
	local preset
	for preset in "${CA_PRESET_NAMES[@]}"; do
		echo "Checking packaged consumer: ${preset}"
		ca_compile_consumer "$preset" "$packages_file" "$output" >>"$results_file" || return 1
	done

	local toolchain_verbose results_json
	toolchain_verbose="$(ca_capture "$root" rustc --version --verbose)" || return 1
	results_json="$(ca_jq -sc '.' "$results_file")"

	ca_jq -n \
		--arg revision "$revision" \
		--arg toolchain "$toolchain_verbose" \
		--slurpfile pkgs "$packages_file" \
		--argjson consumers "$results_json" \
		'{
			format_version: 1,
			state: "passed",
			source_revision: $revision,
			toolchain: $toolchain,
			packages: ($pkgs[0] | with_entries(.value |= del(.path))),
			consumers: $consumers,
			scope: "packaged source compilation and feature isolation; not registry delivery or runtime behavior"
		}' >"${output}/acceptance.json"

	local count
	count="$(ca_jq -r 'length' <<<"$results_json")"
	echo "All ${count} packaged consumers passed; evidence: ${output}/acceptance.json"
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
	err_file="$(mktemp "${TMPDIR:-/tmp}/ca-err-XXXXXX")"
	trap 'rm -f -- "$err_file"' EXIT
	rc=0
	ca_main "$@" 2>"$err_file" || rc=$?
	if [[ "$rc" -ne 0 ]]; then
		err_msg="$(cat "$err_file" 2>/dev/null || true)"
		echo "Packaged consumer acceptance failed: ${err_msg}" >&2
		exit 1
	fi
fi
