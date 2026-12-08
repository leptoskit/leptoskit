#!/usr/bin/env bash
# Extract exact Cargo package payloads without using repository source paths.

set -euo pipefail

ca_sha256() {
	local path="$1"
	if command -v sha256sum >/dev/null 2>&1; then
		sha256sum -b <"$path" | awk '{print $1}' | tr -d '\r'
	else
		shasum -a 256 <"$path" | awk '{print $1}' | tr -d '\r'
	fi
}

ca_parse_manifest_identity() {
	local manifest="$1"
	awk '
		{
			sub(/\r$/, "")
			if ($0 ~ /^[[:space:]]*\[/) {
				in_pkg = ($0 ~ /^[[:space:]]*\[package\][[:space:]]*(#.*)?$/)
				next
			}
			if (!in_pkg) next
			if ($0 ~ /^[[:space:]]*name[[:space:]]*=[[:space:]]*"[^"]*"/) {
				v = $0
				sub(/^[[:space:]]*name[[:space:]]*=[[:space:]]*"/, "", v)
				sub(/".*$/, "", v)
				name = v
			} else if ($0 ~ /^[[:space:]]*version[[:space:]]*=[[:space:]]*"[^"]*"/) {
				v = $0
				sub(/^[[:space:]]*version[[:space:]]*=[[:space:]]*"/, "", v)
				sub(/".*$/, "", v)
				ver = v
			}
		}
		END {
			if (name == "" || ver == "") exit 1
			printf "%s\t%s\n", name, ver
		}
	' "$manifest"
}

ca_validate_tar_members() {
	local archive="$1"
	local archive_name="$2"
	local root_name="$3"

	# Stream via stdin so GNU tar on Windows does not treat `C:/...` as a remote host.
	local verbose_list names_list
	if ! verbose_list="$(tar -tvzf - <"$archive" | tr -d '\r')"; then
		ca_fail "${archive_name}: failed to inspect archive"
		return 1
	fi
	if ! names_list="$(tar -tzf - <"$archive" | tr -d '\r')"; then
		ca_fail "${archive_name}: failed to list archive"
		return 1
	fi

	# Check every tar entry type is strictly regular file (-) or directory (d).
	local bad_type
	bad_type="$(awk '
		{
			t = substr($1, 1, 1)
			if (t != "-" && t != "d") {
				print $0
				exit 0
			}
		}
	' <<<"$verbose_list")"
	if [[ -n "$bad_type" ]]; then
		ca_fail "${archive_name}: unsupported archive member ${bad_type}"
		return 1
	fi

	# Validate paths (no leading /, no .., rooted under root_name, no duplicate files, no case-insensitive collisions).
	local err=""
	err="$(
		ARCHIVE_NAME="$archive_name" ROOT_NAME="$root_name" awk '
			{
				orig = $0
				is_dir = (orig ~ /\/$/)
				p = orig
				while (p ~ /\/$/) sub(/\/$/, "", p)
				if (p == "" || substr(p, 1, 1) == "/") {
					printf "%s: unsupported archive member %s\n", ENVIRON["ARCHIVE_NAME"], orig
					exit 1
				}
				n = split(p, parts, "/")
				if (n == 0 || parts[1] != ENVIRON["ROOT_NAME"]) {
					printf "%s: unsupported archive member %s\n", ENVIRON["ARCHIVE_NAME"], orig
					exit 1
				}
				prefix = ""
				for (i = 1; i <= n; i++) {
					if (parts[i] == "" || parts[i] == "." || parts[i] == "..") {
						printf "%s: unsupported archive member %s\n", ENVIRON["ARCHIVE_NAME"], orig
						exit 1
					}
					prefix = (i == 1 ? parts[i] : prefix "/" parts[i])
					low = tolower(prefix)
					if (low in seen) {
						if (seen[low] != prefix) {
							printf "%s: case-insensitive path collision: %s and %s\n", ENVIRON["ARCHIVE_NAME"], seen[low], prefix
							exit 1
						}
					} else {
						seen[low] = prefix
					}
				}
				if (!is_dir) {
					if (p in files) {
						printf "%s: unsupported archive member %s\n", ENVIRON["ARCHIVE_NAME"], orig
						exit 1
					}
					files[p] = 1
				}
			}
		' <<<"$names_list"
	)" || {
		ca_fail "$err"
		return 1
	}
}

ca_extract_archive() {
	local archive="$1"
	local output="$2"
	local name="$3"
	local version="$4"
	local revision="$5"

	local archive_name root_name archive_hash
	archive_name="$(basename -- "$archive")"
	root_name="${name}-${version}"
	archive_hash="$(ca_sha256 "$archive")"

	ca_validate_tar_members "$archive" "$archive_name" "$root_name" || return 1

	mkdir -p "$output"
	if ! (cd -- "$output" && tar -xzf -) <"$archive"; then
		ca_fail "${archive_name}: failed to extract archive"
		return 1
	fi

	local directory
	directory="$(ca_resolve_path "${output}/${root_name}")"

	local identity pkg_name pkg_ver
	if ! identity="$(ca_parse_manifest_identity "${directory}/Cargo.toml")"; then
		ca_fail "${archive_name}: package identity mismatch"
		return 1
	fi
	IFS=$'\t' read -r pkg_name pkg_ver <<<"$identity"
	if [[ "$pkg_name" != "$name" || "$pkg_ver" != "$version" ]]; then
		ca_fail "${archive_name}: package identity mismatch"
		return 1
	fi

	local vcs_sha1=""
	vcs_sha1="$(ca_jq -er '.git.sha1' "${directory}/.cargo_vcs_info.json" 2>/dev/null)" || {
		ca_fail "${archive_name}: package records a different source revision"
		return 1
	}
	if [[ "$vcs_sha1" != "$revision" ]]; then
		ca_fail "${archive_name}: package records a different source revision"
		return 1
	fi

	if [[ "$(ca_sha256 "$archive")" != "$archive_hash" ]]; then
		ca_fail "${archive_name}: package archive changed during extraction"
		return 1
	fi

	ca_jq -nc \
		--arg version "$version" \
		--arg path "$directory" \
		--arg sha256 "$archive_hash" \
		'{version: $version, path: $path, sha256: $sha256}'
}

ca_load_packages() {
	local metadata_file="$1"
	local archives_dir="$2"
	local output_dir="$3"
	local revision="$4"

	local expected_lines
	expected_lines="$(ca_jq -r '
		[.packages[] | select(.publish != [])]
		| if length == 0 or (any(.name == "leptoskit") | not) then
			empty
		  else
			.[] | [.name, .version] | @tsv
		  end
	' "$metadata_file")"

	if [[ -z "$expected_lines" ]]; then
		ca_fail "no publishable facade in workspace metadata"
		return 1
	fi

	local entries_file
	entries_file="$(mktemp "${TMPDIR:-/tmp}/ca-pkgs-XXXXXX")"
	trap 'rm -f -- "'"$entries_file"'"; trap - RETURN' RETURN
	: >"$entries_file"

	local name version archive pkg_json
	while IFS=$'\t' read -r name version; do
		# The Solana Kit adapter keeps its crates.io name and releases with the group.
		if [[ "$name" != leptoskit* && "$name" != "solana_kit_leptoskit" ]]; then
			ca_fail "unexpected publishable package ${name}"
			return 1
		fi
		archive="${archives_dir}/${name}-${version}.crate"
		if [[ ! -f "$archive" ]]; then
			ca_fail "missing package archive ${name}-${version}.crate; run cargo package first"
			return 1
		fi
		pkg_json="$(ca_extract_archive "$archive" "$output_dir" "$name" "$version" "$revision")" || return 1
		ca_jq -nc --arg k "$name" --argjson v "$pkg_json" '{key: $k, value: $v}' >>"$entries_file"
	done <<<"$expected_lines"

	ca_jq -sc 'from_entries' "$entries_file"
}

ca_verify_report() {
	local report_file="$1"
	local metadata_file="$2"
	local archives_dir="$3"
	local revision="$4"

	if ! ca_jq -e --arg rev "$revision" '
		.format_version == 1
		and .state == "passed"
		and .source_revision == $rev
	' "$report_file" >/dev/null; then
		ca_fail "consumer report does not match this source revision"
		return 1
	fi

	if ! ca_jq -e --argjson presets "$CA_PRESETS_JSON" '
		(.consumers // []) as $c
		| ($presets | keys | sort) as $want
		| ($c | length) == ($want | length)
		and (($c | map(.preset) | unique | sort) == $want)
	' "$report_file" >/dev/null; then
		ca_fail "consumer report is missing required profiles or repeats one"
		return 1
	fi

	local bad_preset=""
	bad_preset="$(ca_jq -r --argjson presets "$CA_PRESETS_JSON" '
		[
			(.consumers // [])[]
			| .preset as $p
			| $presets[$p] as $spec
			| select(
				.state != "passed"
				or .features != $spec.features
				or .target != ($spec.target // "host")
			)
			| $p
		] | .[0] // ""
	' "$report_file")"
	if [[ -n "$bad_preset" ]]; then
		ca_fail "consumer report has incomplete evidence for ${bad_preset}"
		return 1
	fi

	local expected_json
	expected_json="$(ca_jq -c '
		[.packages[] | select(.publish != []) | {key: .name, value: .version}] | from_entries
	' "$metadata_file")"

	if ! ca_jq -e --argjson expected "$expected_json" '
		($expected | length) > 0
		and ($expected | has("leptoskit"))
		and (((.packages // {}) | keys | sort) == ($expected | keys | sort))
	' "$report_file" >/dev/null; then
		ca_fail "consumer report package set differs from the publication"
		return 1
	fi

	local name version archive tested_ver tested_sha actual_sha
	while IFS=$'\t' read -r name version; do
		archive="${archives_dir}/${name}-${version}.crate"
		tested_ver="$(ca_jq -r --arg n "$name" '.packages[$n].version // ""' "$report_file")"
		tested_sha="$(ca_jq -r --arg n "$name" '.packages[$n].sha256 // ""' "$report_file")"
		if [[ ! -f "$archive" ]]; then
			ca_fail "${name}: prepared archive differs from the tested payload"
			return 1
		fi
		actual_sha="$(ca_sha256 "$archive")"
		if [[ "$tested_ver" != "$version" || "$actual_sha" != "$tested_sha" ]]; then
			ca_fail "${name}: prepared archive differs from the tested payload"
			return 1
		fi
	done < <(ca_jq -r 'to_entries[] | [.key, .value] | @tsv' <<<"$expected_json")
}
