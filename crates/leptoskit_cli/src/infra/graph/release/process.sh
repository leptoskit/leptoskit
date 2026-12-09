#!/usr/bin/env bash
# Linux executable lifecycle. Concatenated into the pinned SSH worker, never root exec.
#
# The caller owns routing and durable operation intent. This adapter starts an
# immutable release instance without replacing or stopping an older instance.
# Readiness is a local observation, not runtime attestation.

# shellcheck disable=SC2034
PROC_MAX_ENV_ENTRIES=128
# shellcheck disable=SC2034
PROC_MAX_ENV_NAME=128
# shellcheck disable=SC2034
PROC_MAX_ENV_VALUE=8192
# shellcheck disable=SC2034
PROC_MAX_ENV_BYTES=32768

LK_ERR=""
LK_PROC_ROOT="${LK_PROC_ROOT:-/proc}"
LK_SYSTEMD_DIR="${LK_SYSTEMD_DIR:-/etc/systemd/system}"

lk_fail() {
	LK_ERR="$1"
	return 1
}

LK_SHA256_MODE="shasum"
if command -v sha256sum >/dev/null 2>&1; then
	LK_SHA256_MODE="sha256sum"
elif command -v openssl >/dev/null 2>&1; then
	LK_SHA256_MODE="openssl"
fi

lk_sha256_file() {
	local out
	case "$LK_SHA256_MODE" in
	sha256sum)
		out="$(sha256sum "$1")"
		printf '%s\n' "${out%% *}"
		;;
	openssl)
		out="$(openssl dgst -sha256 "$1")"
		printf '%s\n' "${out##* }"
		;;
	*)
		out="$(shasum -a 256 "$1")"
		printf '%s\n' "${out%% *}"
		;;
	esac
}

lk_sha256_str() {
	local out
	case "$LK_SHA256_MODE" in
	sha256sum)
		out="$(printf '%s' "$1" | sha256sum)"
		printf '%s\n' "${out%% *}"
		;;
	openssl)
		out="$(printf '%s' "$1" | openssl dgst -sha256)"
		printf '%s\n' "${out##* }"
		;;
	*)
		out="$(printf '%s' "$1" | shasum -a 256)"
		printf '%s\n' "${out%% *}"
		;;
	esac
}

lk_canonical_json() {
	if [[ $# -ge 1 ]]; then
		jq -cS '.' <<<"$1"
	else
		jq -cS '.'
	fi
}

LK_B64_DEC_FLAG="-d"
if ! printf 'eA==' | base64 -d >/dev/null 2>&1; then
	LK_B64_DEC_FLAG="-D"
fi

lk_b64_decode_file() {
	local b64_str="$1"
	local dest="$2"
	# Strict base64 validation before decoding.
	local clean="${b64_str//$'\n'/}"
	clean="${clean//$'\r'/}"
	if [[ $((${#clean} % 4)) -ne 0 ]]; then
		lk_fail "invalid base64 payload"
		return 1
	fi
	if [[ -n "$clean" && ! "$clean" =~ ^[A-Za-z0-9+/]*={0,2}$ ]]; then
		lk_fail "invalid base64 payload"
		return 1
	fi
	if [[ "$clean" == *=* && ! "$clean" =~ ={1,2}$ ]]; then
		lk_fail "invalid base64 payload"
		return 1
	fi
	if [[ -z "$clean" ]]; then
		: >"$dest"
		return 0
	fi
	if printf '%s' "$clean" | base64 "$LK_B64_DEC_FLAG" >"$dest" 2>/dev/null; then
		return 0
	fi
	lk_fail "invalid base64 payload"
	return 1
}

lk_b64_encode_file() {
	base64 <"$1" | tr -d '\r\n'
}

LK_EUID="${EUID:-$(id -u)}"

lk_euid() {
	printf '%s\n' "$LK_EUID"
}

lk_platform() {
	uname -s | tr '[:upper:]' '[:lower:]'
}

lk_arch() {
	uname -m
}

LK_STAT_FLAVOR="bsd"
if stat -c '%u' / >/dev/null 2>&1; then
	LK_STAT_FLAVOR="gnu"
fi

ST_KIND=""
ST_UID=""
ST_GID=""
ST_NLINK=""
ST_MODE_OCT=""
ST_SIZE=""
ST_DEV=""
ST_INO=""

lk_lstat_fields() {
	local p="$1"
	local raw=""
	if [[ "$LK_STAT_FLAVOR" == "gnu" ]]; then
		raw="$(stat -c '%F|%u|%g|%h|%a|%s|%d|%i' -- "$p" 2>/dev/null)" || return 1
		local kind_raw="${raw%%|*}"
		local rest="${raw#*|}"
		ST_UID="${rest%%|*}"
		rest="${rest#*|}"
		ST_GID="${rest%%|*}"
		rest="${rest#*|}"
		ST_NLINK="${rest%%|*}"
		rest="${rest#*|}"
		ST_MODE_OCT="${rest%%|*}"
		rest="${rest#*|}"
		ST_SIZE="${rest%%|*}"
		rest="${rest#*|}"
		ST_DEV="${rest%%|*}"
		ST_INO="${rest#*|}"
		case "$kind_raw" in
		directory) ST_KIND="dir" ;;
		"regular file" | "regular empty file") ST_KIND="file" ;;
		"symbolic link") ST_KIND="link" ;;
		*) ST_KIND="other" ;;
		esac
		return 0
	else
		raw="$(stat -f '%HT|%u|%g|%l|%Lp|%z|%d|%i' -- "$p" 2>/dev/null)" || return 1
		local kind_raw="${raw%%|*}"
		local rest="${raw#*|}"
		ST_UID="${rest%%|*}"
		rest="${rest#*|}"
		ST_GID="${rest%%|*}"
		rest="${rest#*|}"
		ST_NLINK="${rest%%|*}"
		rest="${rest#*|}"
		ST_MODE_OCT="${rest%%|*}"
		rest="${rest#*|}"
		ST_SIZE="${rest%%|*}"
		rest="${rest#*|}"
		ST_DEV="${rest%%|*}"
		ST_INO="${rest#*|}"
		case "$kind_raw" in
		Directory) ST_KIND="dir" ;;
		"Regular File") ST_KIND="file" ;;
		"Symbolic Link") ST_KIND="link" ;;
		*) ST_KIND="other" ;;
		esac
		return 0
	fi
}

lk_stat_dev_ino() {
	if [[ "$LK_STAT_FLAVOR" == "gnu" ]]; then
		stat -L -c '%d:%i' -- "$1" 2>/dev/null
	else
		stat -L -f '%d:%i' -- "$1" 2>/dev/null
	fi
}

lk_stat_uid() {
	if [[ "$LK_STAT_FLAVOR" == "gnu" ]]; then
		stat -L -c '%u' -- "$1" 2>/dev/null
	else
		stat -L -f '%u' -- "$1" 2>/dev/null
	fi
}

proc_masked_dropins_file() {
	# systemd reports /dev/null masks too; only installer-owned masks are inert.
	local file="$1"
	if ! iconv -f UTF-8 -t UTF-8 <"$file" >/dev/null 2>&1; then
		return 1
	fi
	local raw
	raw="$(cat "$file")"
	local euid
	euid="$(lk_euid)"
	local token
	for token in $raw; do
		if [[ "$token" != /* ]]; then
			return 1
		fi
		case "/$token/" in
		*"/../"*) return 1 ;;
		esac
		local parent="${token%/*}"
		[[ -n "$parent" ]] || parent="/"
		# Walk ancestors from / down to parent.
		local cur="/"
		local rem="${parent#/}"
		local part
		while true; do
			if ! lk_lstat_fields "$cur"; then
				return 1
			fi
			if [[ "$ST_KIND" != "dir" ]]; then
				return 1
			fi
			if [[ "$ST_UID" != "0" && "$ST_UID" != "$euid" ]]; then
				return 1
			fi
			if (((8#${ST_MODE_OCT} & 022) != 0)); then
				return 1
			fi
			[[ -n "$rem" ]] || break
			part="${rem%%/*}"
			if [[ "$rem" == "$part" ]]; then
				rem=""
			else
				rem="${rem#*/}"
			fi
			[[ -n "$part" ]] || continue
			if [[ "$cur" == "/" ]]; then
				cur="/${part}"
			else
				cur="${cur}/${part}"
			fi
		done
		if ! lk_lstat_fields "$token"; then
			return 1
		fi
		if [[ "$ST_KIND" != "link" || "$ST_UID" != "$euid" ]]; then
			return 1
		fi
		local target
		target="$(readlink "$token" 2>/dev/null)" || return 1
		if [[ "$target" != "/dev/null" ]]; then
			return 1
		fi
	done
	return 0
}

proc_masked_dropins() {
	local tmp
	tmp="$(mktemp "${TMPDIR:-/tmp}/lk-dropins-XXXXXX")"
	printf '%s' "$1" >"$tmp"
	local rc=0
	proc_masked_dropins_file "$tmp" || rc=$?
	rm -f -- "$tmp"
	return "$rc"
}

proc_read_owned() {
	local path="$1"
	local out_file="$2"
	local expected_mode="${3:-}"
	if ! lk_lstat_fields "$path"; then
		lk_fail "runtime input missing"
		return 1
	fi
	if [[ "$ST_KIND" != "file" || "$ST_UID" != "0" || "$ST_NLINK" != "1" ]] || (((8#${ST_MODE_OCT} & 022) != 0)); then
		lk_fail "runtime input must be an exclusively root-owned regular file"
		return 1
	fi
	if [[ -n "$expected_mode" ]] && (((8#${ST_MODE_OCT}) != (8#${expected_mode}))); then
		lk_fail "runtime input mode differs"
		return 1
	fi
	if [[ "$ST_SIZE" -gt 67108864 ]]; then
		lk_fail "runtime input too large"
		return 1
	fi
	cp -- "$path" "$out_file" || {
		lk_fail "failed to read runtime input"
		return 1
	}
}

proc_environment_valid() {
	local env_json="$1"
	# Reject lone UTF-16 surrogates in raw JSON escapes before jq decodes them.
	if perl -e '
		local $/;
		my $s = <STDIN>;
		while ($s =~ /\\u([dD][89aAbBcCdDeEfF][0-9a-fA-F]{2})/g) {
			my $code = hex($1);
			if ($code >= 0xD800 && $code <= 0xDBFF) {
				if (substr($s, pos($s)) !~ /\A\\u[dD][cCdDeEfF][0-9a-fA-F]{2}/) {
					exit 1;
				}
				pos($s) += 6;
			} else {
				exit 1;
			}
		}
		exit 0;
	' <<<"$env_json"; then
		:
	else
		lk_fail "environment values must be printable Unicode"
		return 1
	fi

	local err_out
	# shellcheck disable=SC2016
	if ! err_out="$(jq -rn --argjson vals "$env_json" '
		def printable_char:
			. >= 32
			and (. < 127 or . > 159)
			and (. < 55296 or . > 57343)
			and . != 65279
			and (. < 64976 or . > 65007)
			and ((. % 65536) < 65534);

		if ($vals | type) != "object" or ($vals | length) > 128 then
			"invalid environment entry count"
		else
			($vals | to_entries) as $entries
			| (
				[ $entries[] |
					if (.key | type != "string" or length > 128 or (test("^[A-Z_][A-Z0-9_]*$") | not)) then
						"invalid environment variable name"
					elif (.value | type != "string" or ((explode | all(printable_char)) | not)) then
						"environment values must be printable Unicode"
					elif (.value | utf8bytelength) > 8192 then
						"environment value exceeds 8192 bytes"
					else
						empty
					end
				] | first
			) as $item_err
			| if $item_err != null then
				$item_err
			  elif ([$entries[] | (.key | length) + (.value | utf8bytelength) + 2] | add // 0) > 32768 then
				"environment exceeds 32768 bytes"
			  else
				""
			  end
		end
	' 2>/dev/null)"; then
		lk_fail "invalid environment entry count"
		return 1
	fi
	if [[ -n "$err_out" ]]; then
		lk_fail "$err_out"
		return 1
	fi
	return 0
}

proc_environment_line() {
	local name="$1"
	local value="$2"
	# Keep existing simple units byte-identical for recovery. systemd.syntax
	# unquotes C escapes; systemd.exec then expands % specifiers, never $.
	# shellcheck disable=SC2016
	jq -rn --arg name "$name" --arg val "$value" '
		if ($val | length) > 0 and ($val | test("^[A-Za-z0-9_./:@,-]+$")) then
			"Environment=" + $name + "=" + $val
		else
			"Environment=\"" + $name + "=" + ($val | gsub("\\\\"; "\\\\") | gsub("\""; "\\\"") | gsub("%"; "%%")) + "\""
		end
	'
}

proc_validate() {
	local contract_json="$1"
	local err_out
	# shellcheck disable=SC2016
	if ! err_out="$(jq -rn --argjson c "$contract_json" '
		def printable_char:
			. >= 32
			and (. < 127 or . > 159)
			and (. < 55296 or . > 57343)
			and . != 65279
			and (. < 64976 or . > 65007)
			and ((. % 65536) < 65534);

		if ($c | type) != "object" or (($c | keys | sort) != ["account","address","address_env","backend","environment","health","ready","runtime"]) then
			"incomplete executable contract"
		elif ($c.account | type != "string" or (test("^[a-z_][a-z0-9_-]{0,30}$") | not) or . == "leptoskit-edge") then
			"application requires a separate account"
		elif ($c.address_env | type != "string" or (test("^[A-Z_][A-Z0-9_]*$") | not)) then
			"declare a valid application listen environment variable"
		elif ($c.address | type != "string" or (test("^127\\.0\\.0\\.1:[0-9]+$") | not)) then
			"application must use a nonreserved private loopback port"
		else
			($c.address | split(":")[1] | tonumber) as $port
			| if ($port < 1024 or $port > 65535 or $port == 8088 or $port == 18088) then
				"application must use a nonreserved private loopback port"
			  elif ($c.health | type != "string" or (test("^/[A-Za-z0-9_/-]+$") | not)) or ($c.ready | type != "string" or (test("^/[A-Za-z0-9_/-]+$") | not)) then
				"unsafe readiness endpoint"
			  elif ($c.backend | type != "object" or ((keys | sort) != ["mode","sha256","size"]))
				or ($c.backend.mode != 493)
				or ($c.backend.size | type != "number" or floor != . or . <= 0 or . > 67108864)
				or ($c.backend.sha256 | type != "string" or (test("^[a-f0-9]{64}$") | not)) then
				"invalid executable pin"
			  elif $c.runtime != null then
				"rootless runtime consumption is not implemented"
			  elif ($c.environment | type) != "object" or ($c.environment | length) > 128 then
				"invalid environment entry count"
			  else
				($c.environment | to_entries) as $entries
				| (
					[ $entries[] |
						if (.key | type != "string" or length > 128 or (test("^[A-Z_][A-Z0-9_]*$") | not)) then
							"invalid environment variable name"
						elif (.value | type != "string" or ((explode | all(printable_char)) | not)) then
							"environment values must be printable Unicode"
						elif (.value | utf8bytelength) > 8192 then
							"environment value exceeds 8192 bytes"
						else
							empty
						end
					] | first
				) as $item_err
				| if $item_err != null then
					$item_err
				  elif ([$entries[] | (.key | length) + (.value | utf8bytelength) + 2] | add // 0) > 32768 then
					"environment exceeds 32768 bytes"
				  elif $c.environment[$c.address_env] != $c.address then
					"application listen environment differs from declared socket"
				  else
					""
				  end
			  end
		end
	' 2>/dev/null)"; then
		lk_fail "incomplete executable contract"
		return 1
	fi
	if [[ -n "$err_out" ]]; then
		lk_fail "$err_out"
		return 1
	fi
	return 0
}

proc_command() {
	if command -v timeout >/dev/null 2>&1; then
		timeout 30 "$@" 2>/dev/null
	elif command -v gtimeout >/dev/null 2>&1; then
		gtimeout 30 "$@" 2>/dev/null
	else
		"$@" 2>/dev/null
	fi
}

proc_pause() {
	sleep "$1"
}

PROC_ACCT_UID=""
PROC_ACCT_GID=""

proc_lookup_account() {
	local acct="$1"
	local uid gid
	uid="$(id -u "$acct" 2>/dev/null)" || {
		lk_fail "application account missing"
		return 1
	}
	gid="$(id -g "$acct" 2>/dev/null)" || {
		lk_fail "application account missing"
		return 1
	}
	PROC_ACCT_UID="$uid"
	PROC_ACCT_GID="$gid"
}

proc_name() {
	local release="$1"
	local h
	h="$(lk_sha256_str "$release")"
	printf 'leptoskit-app-%s.service' "$h"
}

proc_unit() {
	local release="$1"
	local contract_json="$2"
	proc_validate "$contract_json" || return 1
	if [[ "$release" != /* || ! "$release" =~ ^/[A-Za-z0-9_./-]+$ ]]; then
		lk_fail "unsafe executable directory"
		return 1
	fi
	case "/$release/" in
	*"/../"*)
		lk_fail "unsafe executable directory"
		return 1
		;;
	esac

	# shellcheck disable=SC2016
	jq -rn --arg release "$release" --argjson c "$contract_json" '
		def env_line($name; $val):
			if ($val | length) > 0 and ($val | test("^[A-Za-z0-9_./:@,-]+$")) then
				"Environment=" + $name + "=" + $val + "\n"
			else
				"Environment=\"" + $name + "=" + ($val | gsub("\\\\"; "\\\\") | gsub("\""; "\\\"") | gsub("%"; "%%")) + "\"\n"
			end;
		"[Unit]\nAfter=network.target\n[Service]\n"
		+ "User=" + $c.account + "\nGroup=" + $c.account + "\n"
		+ "ExecStart=" + $release + "/backend\nWorkingDirectory=" + $release + "\n"
		+ ([($c.environment | to_entries | sort_by(.key))[] | env_line(.key; .value)] | join(""))
		+ "Restart=on-failure\nNoNewPrivileges=true\nProtectSystem=strict\n"
		+ "ProtectHome=true\nPrivateTmp=true\nCapabilityBoundingSet=\n"
		+ "RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX\n"
		+ "[Install]\nWantedBy=multi-user.target"
	'
}

proc_check() {
	local release="$1"
	local contract_json="$2"
	proc_validate "$contract_json" || return 1
	local acct
	acct="$(jq -r '.account' <<<"$contract_json")"
	proc_lookup_account "$acct" || return 1
	if [[ "$PROC_ACCT_UID" == "0" || "$PROC_ACCT_GID" == "0" ]]; then
		lk_fail "application account must not be root"
		return 1
	fi

	local tmp_bin tmp_cfg
	tmp_bin="$(mktemp "${TMPDIR:-/tmp}/lk-proc-bin-XXXXXX")"
	tmp_cfg="$(mktemp "${TMPDIR:-/tmp}/lk-proc-cfg-XXXXXX")"

	if ! proc_read_owned "${release}/backend" "$tmp_bin" "755"; then
		rm -f -- "$tmp_bin" "$tmp_cfg"
		return 1
	fi
	local actual_size actual_sha expected_size expected_sha
	actual_size="$(wc -c <"$tmp_bin" | tr -d '[:space:]')"
	actual_sha="$(lk_sha256_file "$tmp_bin")"
	expected_size="$(jq -r '.backend.size' <<<"$contract_json")"
	expected_sha="$(jq -r '.backend.sha256' <<<"$contract_json")"
	if [[ "$actual_size" != "$expected_size" || "$actual_sha" != "$expected_sha" ]]; then
		rm -f -- "$tmp_bin" "$tmp_cfg"
		lk_fail "installed executable bytes differ"
		return 1
	fi

	if ! proc_read_owned "${release}/process.json" "$tmp_cfg" "600"; then
		rm -f -- "$tmp_bin" "$tmp_cfg"
		return 1
	fi
	local stored_canon expected_canon
	stored_canon="$(jq -cS '.' "$tmp_cfg" 2>/dev/null || true)"
	expected_canon="$(jq -cS '.' <<<"$contract_json")"
	rm -f -- "$tmp_bin" "$tmp_cfg"
	if [[ "$stored_canon" != "$expected_canon" ]]; then
		lk_fail "installed process contract differs"
		return 1
	fi
	return 0
}

proc_check_port_free() {
	local port="$1"
	perl -MSocket -e '
		socket(my $s, PF_INET, SOCK_STREAM, 0) or exit 1;
		bind($s, pack_sockaddr_in($ARGV[0], inet_aton("127.0.0.1"))) or exit 1;
		close($s);
		exit 0;
	' "$port"
}

proc_preflight() {
	local release="$1"
	local contract_json="$2"
	local system_dir="${3:-$LK_SYSTEMD_DIR}"
	proc_check "$release" "$contract_json" || return 1
	local name
	name="$(proc_name "$release")"
	local path="${system_dir}/${name}"

	if [[ -e "$path" || -L "$path" ]]; then
		local tmp_unit expected_unit
		tmp_unit="$(mktemp "${TMPDIR:-/tmp}/lk-unit-read-XXXXXX")"
		expected_unit="$(mktemp "${TMPDIR:-/tmp}/lk-unit-exp-XXXXXX")"
		if ! proc_read_owned "$path" "$tmp_unit" "644"; then
			rm -f -- "$tmp_unit" "$expected_unit"
			return 1
		fi
		if ! proc_unit "$release" "$contract_json" >"$expected_unit"; then
			rm -f -- "$tmp_unit" "$expected_unit"
			return 1
		fi
		if ! cmp -s "$tmp_unit" "$expected_unit"; then
			rm -f -- "$tmp_unit" "$expected_unit"
			lk_fail "existing application unit differs"
			return 1
		fi
		rm -f -- "$tmp_unit" "$expected_unit"

		local tmp_drops
		tmp_drops="$(mktemp "${TMPDIR:-/tmp}/lk-drops-XXXXXX")"
		if ! proc_command systemctl show -p DropInPaths --value "$name" >"$tmp_drops"; then
			rm -f -- "$tmp_drops"
			lk_fail "failed to inspect application unit drop-ins"
			return 1
		fi
		if ! proc_masked_dropins_file "$tmp_drops"; then
			rm -f -- "$tmp_drops"
			lk_fail "application unit has unsupported drop-ins"
			return 1
		fi
		rm -f -- "$tmp_drops"
	else
		local port
		port="$(jq -r '.address | split(":")[1]' <<<"$contract_json")"
		if ! proc_check_port_free "$port"; then
			lk_fail "candidate port is occupied; keep the previous release and select a free port"
			return 1
		fi
	fi
	return 0
}

PROC_OBSERVATION_JSON=""

proc_start() {
	local release="$1"
	local contract_json="$2"
	local write_fn="${3:-host_atomic_file}"
	local system_dir="${4:-$LK_SYSTEMD_DIR}"
	proc_preflight "$release" "$contract_json" "$system_dir" || return 1
	local name
	name="$(proc_name "$release")"
	local path="${system_dir}/${name}"
	if [[ ! -e "$path" && ! -L "$path" ]]; then
		local tmp_unit
		tmp_unit="$(mktemp "${TMPDIR:-/tmp}/lk-unit-new-XXXXXX")"
		if ! proc_unit "$release" "$contract_json" >"$tmp_unit"; then
			rm -f -- "$tmp_unit"
			return 1
		fi
		if ! "$write_fn" "$path" "$tmp_unit" "644"; then
			rm -f -- "$tmp_unit"
			return 1
		fi
		rm -f -- "$tmp_unit"
	fi
	proc_command systemctl daemon-reload >/dev/null || {
		lk_fail "systemctl daemon-reload failed"
		return 1
	}
	proc_preflight "$release" "$contract_json" "$system_dir" || return 1
	proc_command systemctl start "$name" >/dev/null || {
		lk_fail "systemctl start failed"
		return 1
	}
	proc_observe "$release" "$contract_json"
}

PROC_STARTTIME=""
proc_process_identity() {
	local pid="$1"
	local release="$2"
	local uid="$3"
	if [[ ! "$pid" =~ ^[0-9]+$ || "$pid" -le 0 ]]; then
		lk_fail "candidate process does not match executable/account"
		return 1
	fi
	local pdir="${LK_PROC_ROOT}/${pid}"
	local puid exe_id bin_id
	puid="$(lk_stat_uid "$pdir" 2>/dev/null)" || {
		lk_fail "candidate process does not match executable/account"
		return 1
	}
	exe_id="$(lk_stat_dev_ino "${pdir}/exe" 2>/dev/null)" || {
		lk_fail "candidate process does not match executable/account"
		return 1
	}
	bin_id="$(lk_stat_dev_ino "${release}/backend" 2>/dev/null)" || {
		lk_fail "candidate process does not match executable/account"
		return 1
	}
	if [[ "$puid" != "$uid" || "$exe_id" != "$bin_id" ]]; then
		lk_fail "candidate process does not match executable/account"
		return 1
	fi
	# comm may contain spaces or parentheses. starttime is field 22 (20th after last ')').
	local stat_raw after_comm starttime
	stat_raw="$(cat "${pdir}/stat" 2>/dev/null)" || {
		lk_fail "candidate process stat unreadable"
		return 1
	}
	after_comm="${stat_raw##*)}"
	starttime="$(awk '{print $20}' <<<"$after_comm")"
	if [[ -z "$starttime" ]]; then
		lk_fail "candidate process starttime missing"
		return 1
	fi
	PROC_STARTTIME="$starttime"
}

PROC_SOCKET_INODE=""
proc_owns_listener() {
	local pid="$1"
	local port="$2"
	local fd_dir="${LK_PROC_ROOT}/${pid}/fd"
	[[ -d "$fd_dir" ]] || {
		lk_fail "candidate does not own the exact loopback listening socket"
		return 1
	}
	local target_hex
	target_hex="$(printf '0100007F:%04X' "$port")"
	local inodes=" "
	local entry link inode
	for entry in "$fd_dir"/*; do
		[[ -e "$entry" || -L "$entry" ]] || continue
		link="$(readlink "$entry" 2>/dev/null || true)"
		if [[ "$link" == socket:\[*\] ]]; then
			inode="${link#socket:\[}"
			inode="${inode%\]}"
			inodes="${inodes}${inode} "
		fi
	done
	local tcp_file="${LK_PROC_ROOT}/net/tcp"
	[[ -r "$tcp_file" ]] || {
		lk_fail "candidate does not own the exact loopback listening socket"
		return 1
	}
	local found
	found="$(awk -v target="$target_hex" -v inodes="$inodes" '
		NR > 1 && $2 == target && $4 == "0A" {
			if (index(inodes, " " $10 " ") > 0) {
				print $10
				exit
			}
		}
	' "$tcp_file")"
	if [[ -z "$found" ]]; then
		lk_fail "candidate does not own the exact loopback listening socket"
		return 1
	fi
	PROC_SOCKET_INODE="$found"
}

proc_probe() {
	local port="$1"
	local endpoint="$2"
	local tmp_body
	tmp_body="$(mktemp "${TMPDIR:-/tmp}/lk-probe-XXXXXX")"
	local code=""
	if ! code="$(curl -sS --max-time 2 --connect-timeout 2 -o "$tmp_body" -w '%{http_code}' "http://127.0.0.1:${port}${endpoint}" 2>/dev/null)"; then
		rm -f -- "$tmp_body"
		lk_fail "candidate health/readiness response failed"
		return 1
	fi
	local size
	size="$(wc -c <"$tmp_body" | tr -d '[:space:]')"
	rm -f -- "$tmp_body"
	if [[ "$code" != "200" || "$size" -gt 65536 ]]; then
		lk_fail "candidate health/readiness response failed"
		return 1
	fi
	return 0
}

proc_observe() {
	local release="$1"
	local contract_json="$2"
	proc_check "$release" "$contract_json" || return 1
	local uid="$PROC_ACCT_UID"
	local name port health ready sha
	name="$(proc_name "$release")"
	port="$(jq -r '.address | split(":")[1]' <<<"$contract_json")"
	health="$(jq -r '.health' <<<"$contract_json")"
	ready="$(jq -r '.ready' <<<"$contract_json")"
	sha="$(jq -r '.backend.sha256' <<<"$contract_json")"

	local attempt pid started inode pid2 started2 inode2
	for ((attempt = 0; attempt < 30; attempt++)); do
		local ok=1
		pid="$(proc_command systemctl show -p MainPID --value "$name" 2>/dev/null | tr -d '[:space:]' || true)"
		if [[ ! "$pid" =~ ^[0-9]+$ || "$pid" -le 0 ]]; then
			ok=0
		fi
		if [[ "$ok" -eq 1 ]]; then
			proc_process_identity "$pid" "$release" "$uid" || ok=0
			started="$PROC_STARTTIME"
		fi
		if [[ "$ok" -eq 1 ]]; then
			proc_owns_listener "$pid" "$port" || ok=0
			inode="$PROC_SOCKET_INODE"
		fi
		if [[ "$ok" -eq 1 ]]; then
			proc_probe "$port" "$health" || ok=0
		fi
		if [[ "$ok" -eq 1 ]]; then
			proc_probe "$port" "$ready" || ok=0
		fi
		if [[ "$ok" -eq 1 ]]; then
			proc_process_identity "$pid" "$release" "$uid" || ok=0
			started2="$PROC_STARTTIME"
			if [[ "$ok" -eq 1 ]]; then
				proc_owns_listener "$pid" "$port" || ok=0
				inode2="$PROC_SOCKET_INODE"
			fi
			pid2="$(proc_command systemctl show -p MainPID --value "$name" 2>/dev/null | tr -d '[:space:]' || true)"
			if [[ "$ok" -eq 1 && ("$started2" != "$started" || "$inode2" != "$inode" || "$pid2" != "$pid") ]]; then
				ok=0
			fi
		fi
		if [[ "$ok" -eq 1 ]]; then
			proc_check "$release" "$contract_json" || ok=0
		fi
		if [[ "$ok" -eq 1 ]]; then
			PROC_OBSERVATION_JSON="$(jq -nc \
				--argjson pid "$pid" \
				--arg starttime "$started" \
				--arg socket_inode "$inode" \
				--arg sha "$sha" \
				'{
					kind: "local_readiness_observation",
					pid: $pid,
					starttime: $starttime,
					socket_inode: $socket_inode,
					executable_sha256: $sha,
					attestation: "absent"
				}')"
			return 0
		fi
		if [[ "$attempt" -eq 29 ]]; then
			lk_fail "candidate not ready: verify listen contract, loader, libraries and systemd status"
			return 1
		fi
		proc_pause 0.1
	done
}

proc_enable() {
	local release="$1"
	local contract_json="$2"
	proc_observe "$release" "$contract_json" || return 1
	local name
	name="$(proc_name "$release")"
	proc_command systemctl enable "$name" >/dev/null || {
		lk_fail "systemctl enable failed"
		return 1
	}
	return 0
}

proc_stop() {
	local release="$1"
	# Only the exact journal-owned release instance is eligible for cleanup.
	local name
	name="$(proc_name "$release")"
	proc_command systemctl stop "$name" >/dev/null || {
		lk_fail "systemctl stop failed"
		return 1
	}
	proc_command systemctl disable "$name" >/dev/null || {
		lk_fail "systemctl disable failed"
		return 1
	}
	return 0
}

proc_stop_if_installed() {
	local release="$1"
	local contract_json="$2"
	local system_dir="${3:-$LK_SYSTEMD_DIR}"
	# A failed start may have written no unit; never stop a foreign unit.
	proc_check "$release" "$contract_json" || return 1
	local name path
	name="$(proc_name "$release")"
	path="${system_dir}/${name}"
	if [[ -e "$path" || -L "$path" ]]; then
		local tmp_unit expected_unit
		tmp_unit="$(mktemp "${TMPDIR:-/tmp}/lk-retire-read-XXXXXX")"
		expected_unit="$(mktemp "${TMPDIR:-/tmp}/lk-retire-exp-XXXXXX")"
		if ! proc_read_owned "$path" "$tmp_unit" "644"; then
			rm -f -- "$tmp_unit" "$expected_unit"
			return 1
		fi
		if ! proc_unit "$release" "$contract_json" >"$expected_unit"; then
			rm -f -- "$tmp_unit" "$expected_unit"
			return 1
		fi
		if ! cmp -s "$tmp_unit" "$expected_unit"; then
			rm -f -- "$tmp_unit" "$expected_unit"
			lk_fail "retiring application unit differs"
			return 1
		fi
		rm -f -- "$tmp_unit" "$expected_unit"

		local tmp_drops
		tmp_drops="$(mktemp "${TMPDIR:-/tmp}/lk-retire-drops-XXXXXX")"
		if ! proc_command systemctl show -p DropInPaths --value "$name" >"$tmp_drops"; then
			rm -f -- "$tmp_drops"
			lk_fail "failed to inspect retiring application drop-ins"
			return 1
		fi
		if ! proc_masked_dropins_file "$tmp_drops"; then
			rm -f -- "$tmp_drops"
			lk_fail "retiring application has drop-ins"
			return 1
		fi
		rm -f -- "$tmp_drops"

		proc_stop "$release" || return 1
	fi
	return 0
}
