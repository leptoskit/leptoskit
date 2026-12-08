#!/usr/bin/env bash
# Fake SSH/engine for command routing tests, not Linux installer acceptance.

set -euo pipefail

root="$MOCK_REMOTE_ROOT"
script="$1"

local_path() {
	local p="$1"
	printf '%s/state/%s' "$root" "${p#/var/lib/leptoskit/}"
}

sha256_file() {
	if command -v sha256sum >/dev/null 2>&1; then
		sha256sum "$1" | awk '{print $1}'
	else
		shasum -a 256 "$1" | awk '{print $1}'
	fi
}

file_mode() {
	stat -c '%a' "$1" 2>/dev/null || stat -f '%Lp' "$1"
}

checked_file() {
	local p="$1"
	if [[ -L "$p" || ! -f "$p" ]]; then
		echo "expected regular non-symlink file: $p" >&2
		exit 1
	fi
	if [[ "$(file_mode "$p")" != "444" ]]; then
		echo "expected mode 444 for $p, got $(file_mode "$p")" >&2
		exit 1
	fi
	sha256_file "$p"
}

unquote_shell_word() {
	local v="$1"
	# Strip outer single quotes and restore embedded '\'' sequences.
	if [[ "$v" == \'*\' ]]; then
		v="${v#\'}"
		v="${v%\'}"
		v="${v//\'\\\'\'/\'}"
	fi
	printf '%s' "$v"
}

if [[ "$script" == *$'\ntemporary=$(mktemp'* ]]; then
	directory_val=""
	file_val=""
	pin_val=""
	while IFS= read -r line; do
		case "$line" in
		directory=*) directory_val="$(unquote_shell_word "${line#directory=}")" ;;
		file=*) file_val="$(unquote_shell_word "${line#file=}")" ;;
		pin=*) pin_val="$(unquote_shell_word "${line#pin=}")" ;;
		esac
	done <<<"$script"

	directory="$(local_path "$directory_val")"
	path="$(local_path "$file_val")"

	stdin_tmp="$(mktemp "${TMPDIR:-/tmp}/lk-window-stdin-XXXXXX")"
	trap 'rm -f -- "$stdin_tmp"' EXIT
	cat >"$stdin_tmp"

	actual_pin="$(sha256_file "$stdin_tmp")"
	if [[ "$actual_pin" != "$pin_val" ]]; then
		echo "stdin digest mismatch: $actual_pin != $pin_val" >&2
		exit 1
	fi

	if [[ -n "${MOCK_WINDOW_INSTALL_FAIL:-}" ]]; then
		exit 1
	fi

	mkdir -p "$directory"
	chmod 700 "$directory"
	staged="$(mktemp "${directory}/.lk-stage-XXXXXX")"
	cp -- "$stdin_tmp" "$staged"
	chmod 444 "$staged"
	ln "$staged" "$path" 2>/dev/null || true
	rm -f -- "$staged"

	installed_pin="$(checked_file "$path")"
	if [[ "$installed_pin" != "$pin_val" ]]; then
		echo "installed file digest mismatch" >&2
		exit 1
	fi

	if [[ -n "${MOCK_WINDOW_LOSE_RESERVATION:-}" ]]; then
		printf '%s' "another-owner" >"${directory%/*}/operation.lock"
	fi
	printf '%s' "$pin_val"
elif [[ "$script" == "docker inspect "* ]]; then
	container="${script##* }"
	container="$(unquote_shell_word "$container")"
	version="${container#notes-production-web-}"
	runtime="${root%/*}/infra/notes-production/boot-window-${version}.json"
	bad="${MOCK_WINDOW_OBSERVATION:-}"
	jq -c --arg bad "$bad" '
		((.env.clear // {}) | to_entries | map("\(.key)=\(.value)")) as $env0
		| ((.volumes // []) | map(
			split(":") | {Type: "bind", RW: (.[2] != "ro"), Source: .[0], Destination: .[1]}
		)) as $mounts0
		| (
			if $bad == "pin" then
				([$env0[] | select(startswith("LEPTOSKIT_MIGRATION_WINDOW_SHA256=") | not)]
				+ ["LEPTOSKIT_MIGRATION_WINDOW_SHA256=0000000000000000000000000000000000000000000000000000000000000000"])
			elif $bad == "missing-env" then
				[$env0[] | select(startswith("LEPTOSKIT_MIGRATION_WINDOW=") | not)]
			else
				$env0
			end
		) as $env
		| (
			if $bad == "missing-mount" then
				[]
			elif $bad == "source" then
				($mounts0 | .[0].Source += ".substituted")
			elif $bad == "mount" then
				($mounts0 | .[0].RW = true)
			else
				$mounts0
			end
		) as $mounts
		| [{State: {Running: true}, Config: {Env: $env}, Mounts: $mounts}]
	' "$runtime"
else
	extracted=""
	if [[ "$script" =~ \'(/var/lib/leptoskit/[^\']+/schema-windows/[^\']+)\' ]]; then
		extracted="${BASH_REMATCH[1]}"
	fi
	if [[ -z "$extracted" ]]; then
		echo "could not locate schema-windows path in script" >&2
		exit 1
	fi
	path="$(local_path "$extracted")"
	digest="$(checked_file "$path")"
	if [[ "${MOCK_WINDOW_OBSERVATION:-}" == "file" ]]; then
		printf '0000000000000000000000000000000000000000000000000000000000000000\n'
	else
		printf '%s\n' "$digest"
	fi
fi
