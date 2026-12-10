#!/usr/bin/env bash
# Linux static-release state machine, also exercised with a deterministic runtime.
# Only the checked operator CLI sends requests. Root is the trusted installer;
# public Caddy processes use an existing dedicated unprivileged account.

if ! declare -F proc_validate >/dev/null 2>&1; then
	# shellcheck source=./process.sh
	source "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)/process.sh"
fi
if ! declare -F inst_validate >/dev/null 2>&1; then
	# shellcheck source=./instances.sh
	source "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)/instances.sh"
fi

HOST_REG_MODE=""
HOST_RESULT_JSON=""
HOST_EDGE_USER_SET=0
HOST_EDGE_UID=""
HOST_EDGE_GID=""
HOST_TMP_SEQ=0

host_atomic_file() {
	local path="$1"
	local src_file="$2"
	local mode="${3:-600}"
	local dir="${path%/*}"
	HOST_TMP_SEQ=$((HOST_TMP_SEQ + 1))
	local tmp="${dir}/.write-$$-${RANDOM}-${HOST_TMP_SEQ}"
	if ! (
		umask 077
		set -C
		cat <"$src_file" >"$tmp"
	) 2>/dev/null; then
		tmp="$(mktemp "${dir}/.write-XXXXXX")" || {
			lk_fail "failed to create temp file"
			return 1
		}
		if ! cp -- "$src_file" "$tmp"; then
			rm -f -- "$tmp"
			lk_fail "atomic file write failed"
			return 1
		fi
		chmod 600 "$tmp" || {
			rm -f -- "$tmp"
			lk_fail "atomic file write failed"
			return 1
		}
	fi
	if [[ "$mode" != "600" && "$mode" != "0600" ]]; then
		if ! chmod "$mode" "$tmp"; then
			rm -f -- "$tmp"
			lk_fail "atomic file write failed"
			return 1
		fi
	fi
	if ! mv -f -- "$tmp" "$path"; then
		rm -f -- "$tmp"
		lk_fail "atomic file write failed"
		return 1
	fi
	return 0
}

host_atomic_str() {
	local path="$1"
	local content="$2"
	local mode="${3:-600}"
	local dir="${path%/*}"
	HOST_TMP_SEQ=$((HOST_TMP_SEQ + 1))
	local tmp="${dir}/.write-$$-${RANDOM}-${HOST_TMP_SEQ}"
	if ! (
		umask 077
		set -C
		printf '%s' "$content" >"$tmp"
	) 2>/dev/null; then
		tmp="$(mktemp "${dir}/.write-XXXXXX")" || {
			lk_fail "failed to create temp file"
			return 1
		}
		if ! printf '%s' "$content" >"$tmp"; then
			rm -f -- "$tmp"
			lk_fail "atomic string write failed"
			return 1
		fi
		chmod 600 "$tmp" || {
			rm -f -- "$tmp"
			lk_fail "atomic string write failed"
			return 1
		}
	fi
	if [[ "$mode" != "600" && "$mode" != "0600" ]]; then
		if ! chmod "$mode" "$tmp"; then
			rm -f -- "$tmp"
			lk_fail "atomic string write failed"
			return 1
		fi
	fi
	if ! mv -f -- "$tmp" "$path"; then
		rm -f -- "$tmp"
		lk_fail "atomic string write failed"
		return 1
	fi
	return 0
}

host_safe_directory() {
	# All parents belong to the installer, with no writable aliases.
	local path="$1"
	local create="${2:-0}"
	local mode="${3:-755}"
	if [[ "$path" != /* ]]; then
		lk_fail "unsafe installation path"
		return 1
	fi
	case "/$path/" in
	*"/../"*)
		lk_fail "unsafe installation path"
		return 1
		;;
	esac
	# Strip trailing slashes except root.
	while [[ "$path" != "/" && "$path" == */ ]]; do
		path="${path%/}"
	done

	local euid="$LK_EUID"
	local err=""
	# shellcheck disable=SC2016
	if ! err="$(perl -e '
		use strict;
		use warnings;
		my ($path, $create, $mode_oct, $euid) = @ARGV;
		my $mode = oct($mode_oct);
		my @parts = grep { length($_) > 0 } split(m{/}, $path);
		my @ancestors = ("/");
		my $cur = "";
		for my $p (@parts) {
			$cur .= "/$p";
			push @ancestors, $cur;
		}
		for my $a (@ancestors) {
			my @st = lstat($a);
			if (!@st) {
				if ($create eq "1") {
					my $tm = ($a eq $path) ? $mode : 0755;
					mkdir($a, $tm) or do { print "failed to create directory\n"; exit 1; };
					chmod($tm, $a) or do { print "failed to chmod directory\n"; exit 1; };
					@st = lstat($a) or do { print "installation parent is not exclusively owned\n"; exit 1; };
				} else {
					print "installation parent is missing\n";
					exit 1;
				}
			}
			my $m = $st[2];
			if (($m & 0170000) != 0040000 || ($st[4] != 0 && $st[4] != $euid) || (($m & 0022) != 0)) {
				print "installation parent is not exclusively owned\n";
				exit 1;
			}
		}
		exit 0;
	' "$path" "$create" "$mode" "$euid")"; then
		lk_fail "${err:-installation parent is not exclusively owned}"
		return 1
	fi
	return 0
}

host_regular_to_file() {
	local path="$1"
	local dest="$2"
	local euid="$LK_EUID"
	if ! lk_lstat_fields "$path"; then
		lk_fail "unsafe runtime file"
		return 1
	fi
	if [[ "$ST_KIND" != "file" || "$ST_UID" != "$euid" || "$ST_NLINK" != "1" ]] || (((8#${ST_MODE_OCT} & 022) != 0)); then
		lk_fail "unsafe runtime file"
		return 1
	fi
	if [[ "$ST_SIZE" -gt 67108864 ]]; then
		lk_fail "unsafe runtime file"
		return 1
	fi
	cp -- "$path" "$dest" || {
		lk_fail "unsafe runtime file"
		return 1
	}
	HOST_REG_MODE="$ST_MODE_OCT"
	return 0
}

host_inventory() {
	local dir="$1"
	local expected_file="$2"
	host_safe_directory "$dir" 0 || return 1

	local euid="$LK_EUID"
	HOST_TMP_SEQ=$((HOST_TMP_SEQ + 1))
	local meta_file="${TMPDIR:-/tmp}/lk-inv-$$-${RANDOM}-${HOST_TMP_SEQ}.tsv"

	# Walk directory without following symlinks, verifying ownership, hardlink count,
	# permissions, size, and SHA-256 digest in a single in-process pass.
	local walk_err=""
	# shellcheck disable=SC2016
	if ! walk_err="$(perl -MDigest::SHA -e '
		use strict;
		use warnings;
		my ($root, $euid, $meta_path) = @ARGV;
		open my $mf, ">", $meta_path or die "open meta: $!\n";
		my @stack = ("");
		while (@stack) {
			my $rel = pop @stack;
			my $full = $rel eq "" ? $root : "$root/$rel";
			opendir my $dh, $full or die "opendir: $!\n";
			my @entries = sort grep { $_ ne "." && $_ ne ".." } readdir($dh);
			closedir $dh;
			for my $name (@entries) {
				my $child_rel = $rel eq "" ? $name : "$rel/$name";
				my $child_full = "$root/$child_rel";
				my @st = lstat($child_full) or die "lstat: $!\n";
				my $mode = $st[2];
				my $type = $mode & 0170000;
				if ($type == 0120000) {
					print "linked release member\n";
					exit 2;
				}
				my $perm = $mode & 07777;
				my $nlink = $st[3];
				my $uid = $st[4];
				my $size = $st[7];
				if ($type == 0040000) {
					print $mf "d\t$perm\t0\t\t$child_rel\n";
					push @stack, $child_rel;
				} elsif ($type == 0100000) {
					if ($uid != $euid || $nlink != 1 || ($perm & 022) != 0 || $size > 67108864) {
						print "unsafe runtime file\n";
						exit 2;
					}
					open my $fh, "<:raw", $child_full or do {
						print "unsafe runtime file\n";
						exit 2;
					};
					my $sha = Digest::SHA->new(256)->addfile($fh)->hexdigest;
					close $fh;
					print $mf "f\t$perm\t$size\t$sha\t$child_rel\n";
				} else {
					print "unsafe runtime file\n";
					exit 2;
				}
			}
		}
		close $mf;
		exit 0;
	' "$dir" "$euid" "$meta_file")"; then
		rm -f -- "$meta_file"
		lk_fail "${walk_err:-copied membership, mode or bytes differ}"
		return 1
	fi

	# Build found inventory JSON and compare against expected_file in one pass.
	local cmp_ok=0
	# shellcheck disable=SC2016
	if jq -ne \
		--rawfile meta "$meta_file" \
		--slurpfile exp "$expected_file" \
		'
		(
			$meta | split("\n") | map(select(length > 0)) | map(
				split("\t") as $f
				| if $f[0] == "d" then
					{key: $f[4], value: {kind: "directory", mode: ($f[1] | tonumber)}}
				  else
					{key: $f[4], value: {kind: "file", mode: ($f[1] | tonumber), size: ($f[2] | tonumber), sha256: $f[3]}}
				  end
			) | from_entries
		) as $found
		| $found == $exp[0]
		' >/dev/null 2>&1; then
		cmp_ok=1
	fi
	rm -f -- "$meta_file"
	if [[ "$cmp_ok" -ne 1 ]]; then
		lk_fail "copied membership, mode or bytes differ"
		return 1
	fi
	return 0
}

HOST_POINTER_VAL=""
host_pointer() {
	local path="$1"
	if [[ ! -L "$path" ]]; then
		if [[ -e "$path" ]]; then
			lk_fail "current pointer is not a link"
			return 1
		fi
		HOST_POINTER_VAL=""
		return 0
	fi
	local target
	target="$(readlink "$path")" || {
		lk_fail "unsafe current pointer"
		return 1
	}
	if [[ ! "$target" =~ ^releases/[A-Za-z0-9_-]+$ ]]; then
		lk_fail "unsafe current pointer"
		return 1
	fi
	HOST_POINTER_VAL="$target"
	return 0
}

host_switch() {
	local path="$1"
	local target="$2"
	if [[ -z "$target" ]]; then
		if [[ -L "$path" ]]; then
			rm -f -- "$path"
		fi
	else
		local dir="${path%/*}"
		local suffix
		suffix="$(openssl rand -hex 12 2>/dev/null || printf '%s%s' "$$" "$RANDOM")"
		local tmp="${dir}/.next-${suffix}"
		ln -s -- "$target" "$tmp" || {
			lk_fail "failed to stage pointer symlink"
			return 1
		}
		if ! perl -e 'rename($ARGV[0], $ARGV[1]) or exit 1' "$tmp" "$path"; then
			rm -f -- "$tmp"
			lk_fail "failed to switch pointer symlink"
			return 1
		fi
	fi
	return 0
}

# ---- Linux runtime adapter (overridable by deterministic tests) ----

linux_command() {
	proc_command "$@"
}

linux_pause() {
	sleep "$1"
}

linux_lookup_edge_user() {
	local uid gid
	uid="$(id -u leptoskit-edge 2>/dev/null)" || {
		lk_fail "create dedicated leptoskit-edge account first"
		return 1
	}
	gid="$(id -g leptoskit-edge 2>/dev/null)" || {
		lk_fail "create dedicated leptoskit-edge account first"
		return 1
	}
	if [[ "$uid" == "0" ]]; then
		lk_fail "create dedicated leptoskit-edge account first"
		return 1
	fi
	# shellcheck disable=SC2034
	HOST_EDGE_USER_SET=1
	HOST_EDGE_UID="$uid"
	HOST_EDGE_GID="$gid"
}

linux_service() {
	local host_file="$1"
	local root_path name
	root_path="$(jq -r '.root' "$host_file")"
	name="${root_path##*/}"
	if [[ ! "$name" =~ ^[a-zA-Z0-9_-]+$ ]]; then
		lk_fail "unsafe application name"
		return 1
	fi
	printf 'leptoskit-edge-%s.service' "$name"
}

linux_unit() {
	local host_file="$1"
	local root_path
	root_path="$(jq -r '.root' "$host_file")"
	printf '[Unit]\nDescription=leptoskit static edge\nAfter=network.target\n[Service]\nUser=leptoskit-edge\nGroup=leptoskit-edge\nExecStart=%s/edge/current/caddy run --config %s/edge/current/config.json\nRestart=on-failure\nNoNewPrivileges=true\nProtectSystem=strict\nProtectHome=true\nPrivateTmp=true\nAmbientCapabilities=CAP_NET_BIND_SERVICE\nCapabilityBoundingSet=CAP_NET_BIND_SERVICE\n[Install]\nWantedBy=multi-user.target\n' "$root_path" "$root_path"
}

linux_private_preflight() {
	# A private release cannot adopt or disable an existing public edge.
	local host_file="$1"
	local system_dir="${2:-$LK_SYSTEMD_DIR}"
	if ! jq -e '((.trust.prerequisites // {}) | length) == 0 and (.trust.tunnel // null) == null' "$host_file" >/dev/null 2>&1; then
		lk_fail "private host cannot consume edge prerequisites"
		return 1
	fi
	local svc
	svc="$(linux_service "$host_file")" || return 1
	if [[ -e "${system_dir}/${svc}" || -L "${system_dir}/${svc}" ]]; then
		lk_fail "private host has an existing edge unit"
		return 1
	fi
	local raw
	raw="$(linux_command systemctl show --property=LoadState,ActiveState,MainPID "$svc")" || {
		lk_fail "failed to inspect edge unit state"
		return 1
	}
	local load_state="" active_state="" main_pid="" line k v
	while IFS= read -r line; do
		[[ "$line" == *"="* ]] || continue
		k="${line%%=*}"
		v="${line#*=}"
		case "$k" in
		LoadState) load_state="$v" ;;
		ActiveState) active_state="$v" ;;
		MainPID) main_pid="$v" ;;
		esac
	done <<<"$raw"
	if [[ "$load_state" != "not-found" || "$active_state" != "inactive" || "$main_pid" != "0" ]]; then
		lk_fail "private host has a loaded or active edge unit"
		return 1
	fi
	return 0
}

linux_preflight() {
	local host_file="$1"
	local plat euid arch expected_arch
	plat="$(lk_platform)"
	euid="$(lk_euid)"
	if [[ "$plat" != "linux" || "$euid" != "0" ]]; then
		lk_fail "Linux root installer required"
		return 1
	fi
	arch="$(lk_arch)"
	expected_arch="$(jq -r '.trust.architecture // empty' "$host_file")"
	if [[ "$arch" != "$expected_arch" ]]; then
		lk_fail "host architecture differs"
		return 1
	fi

	if jq -e '.edge == null' "$host_file" >/dev/null 2>&1; then
		linux_private_preflight "$host_file" || return 1
		return 0
	fi

	linux_lookup_edge_user || return 1

	local p_path p_pin tmp_pre
	while IFS= read -r p_path && IFS= read -r p_pin; do
		[[ -n "$p_path" ]] || continue
		if [[ "$p_path" != /etc/leptoskit/* || "$p_path" == *.key ]]; then
			lk_fail "prerequisites must reference configured non-key inputs"
			return 1
		fi
		host_safe_directory "${p_path%/*}" 0 || return 1
		tmp_pre="$(mktemp "${TMPDIR:-/tmp}/lk-pre-XXXXXX")"
		if ! host_regular_to_file "$p_path" "$tmp_pre"; then
			rm -f -- "$tmp_pre"
			lk_fail "TLS/tunnel prerequisite changed or missing"
			return 1
		fi
		local actual_pin
		actual_pin="$(lk_sha256_file "$tmp_pre")"
		rm -f -- "$tmp_pre"
		if [[ "$actual_pin" != "$p_pin" ]]; then
			lk_fail "TLS/tunnel prerequisite changed or missing"
			return 1
		fi
	done < <(jq -r '(.trust.prerequisites // {}) | to_entries[] | .key, .value' "$host_file")

	if jq -e '(.trust.tunnel // null) != null' "$host_file" >/dev/null 2>&1; then
		local tun_unit tun_frag tun_sha
		tun_unit="$(jq -r '.trust.tunnel.unit' "$host_file")"
		tun_frag="$(jq -r '.trust.tunnel.fragment' "$host_file")"
		tun_sha="$(jq -r '.trust.tunnel.sha256' "$host_file")"
		if [[ ! "$tun_unit" =~ ^[a-zA-Z0-9_-]+\.service$ ]]; then
			lk_fail "unsafe tunnel unit"
			return 1
		fi
		linux_command systemctl is-active --quiet "$tun_unit" >/dev/null || {
			lk_fail "tunnel unit is not active"
			return 1
		}
		local frag tmp_drops tmp_frag frag_sha
		frag="$(linux_command systemctl show -p FragmentPath --value "$tun_unit" | tr -d '\r\n')" || {
			lk_fail "tunnel runtime differs"
			return 1
		}
		tmp_drops="$(mktemp "${TMPDIR:-/tmp}/lk-tun-drops-XXXXXX")"
		linux_command systemctl show -p DropInPaths --value "$tun_unit" >"$tmp_drops" || {
			rm -f -- "$tmp_drops"
			lk_fail "tunnel runtime differs"
			return 1
		}
		if ! proc_masked_dropins_file "$tmp_drops" || [[ "$frag" != "$tun_frag" ]]; then
			rm -f -- "$tmp_drops"
			lk_fail "tunnel runtime differs"
			return 1
		fi
		rm -f -- "$tmp_drops"
		tmp_frag="$(mktemp "${TMPDIR:-/tmp}/lk-tun-frag-XXXXXX")"
		if ! host_regular_to_file "$frag" "$tmp_frag"; then
			rm -f -- "$tmp_frag"
			lk_fail "tunnel runtime differs"
			return 1
		fi
		frag_sha="$(lk_sha256_file "$tmp_frag")"
		rm -f -- "$tmp_frag"
		if [[ "$frag_sha" != "$tun_sha" ]]; then
			lk_fail "tunnel runtime differs"
			return 1
		fi
		if ! jq -e '((.trust.prerequisites // {}) | length) > 0' "$host_file" >/dev/null 2>&1; then
			lk_fail "pin the configured tunnel input"
			return 1
		fi
	fi

	local svc svc_path
	svc="$(linux_service "$host_file")" || return 1
	svc_path="${LK_SYSTEMD_DIR}/${svc}"
	if [[ -e "$svc_path" || -L "$svc_path" ]]; then
		local tmp_svc exp_svc tmp_drops
		tmp_svc="$(mktemp "${TMPDIR:-/tmp}/lk-esvc-read-XXXXXX")"
		exp_svc="$(mktemp "${TMPDIR:-/tmp}/lk-esvc-exp-XXXXXX")"
		if ! host_regular_to_file "$svc_path" "$tmp_svc"; then
			rm -f -- "$tmp_svc" "$exp_svc"
			lk_fail "existing edge service differs"
			return 1
		fi
		linux_unit "$host_file" >"$exp_svc"
		if ! cmp -s "$tmp_svc" "$exp_svc"; then
			rm -f -- "$tmp_svc" "$exp_svc"
			lk_fail "existing edge service differs"
			return 1
		fi
		rm -f -- "$tmp_svc" "$exp_svc"
		tmp_drops="$(mktemp "${TMPDIR:-/tmp}/lk-esvc-drops-XXXXXX")"
		linux_command systemctl show -p DropInPaths --value "$svc" >"$tmp_drops" || {
			rm -f -- "$tmp_drops"
			lk_fail "edge service drop-ins are unsupported"
			return 1
		}
		if ! proc_masked_dropins_file "$tmp_drops"; then
			rm -f -- "$tmp_drops"
			lk_fail "edge service drop-ins are unsupported"
			return 1
		fi
		rm -f -- "$tmp_drops"
	fi
	return 0
}

linux_install_service() {
	local host_file="$1"
	local svc svc_path
	svc="$(linux_service "$host_file")" || return 1
	svc_path="${LK_SYSTEMD_DIR}/${svc}"
	local exp_svc
	exp_svc="$(mktemp "${TMPDIR:-/tmp}/lk-inst-esvc-XXXXXX")"
	linux_unit "$host_file" >"$exp_svc"
	if [[ -e "$svc_path" || -L "$svc_path" ]]; then
		local tmp_svc
		tmp_svc="$(mktemp "${TMPDIR:-/tmp}/lk-inst-read-XXXXXX")"
		if ! host_regular_to_file "$svc_path" "$tmp_svc" || ! cmp -s "$tmp_svc" "$exp_svc"; then
			rm -f -- "$tmp_svc" "$exp_svc"
			lk_fail "existing edge service differs"
			return 1
		fi
		rm -f -- "$tmp_svc"
	else
		if ! host_atomic_file "$svc_path" "$exp_svc" "644"; then
			rm -f -- "$exp_svc"
			return 1
		fi
	fi
	rm -f -- "$exp_svc"
	linux_command systemctl daemon-reload >/dev/null || {
		lk_fail "systemctl daemon-reload failed"
		return 1
	}
	local tmp_drops
	tmp_drops="$(mktemp "${TMPDIR:-/tmp}/lk-inst-drops-XXXXXX")"
	linux_command systemctl show -p DropInPaths --value "$svc" >"$tmp_drops" || {
		rm -f -- "$tmp_drops"
		lk_fail "edge service drop-ins are unsupported"
		return 1
	}
	if ! proc_masked_dropins_file "$tmp_drops"; then
		rm -f -- "$tmp_drops"
		lk_fail "edge service drop-ins are unsupported"
		return 1
	fi
	rm -f -- "$tmp_drops"
	return 0
}

linux_owns_listener() {
	local pid="$1"
	local port="$2"
	local fd_dir="${LK_PROC_ROOT}/${pid}/fd"
	[[ -d "$fd_dir" ]] || return 1
	local port_hex
	port_hex="$(printf '%04X' "$port")"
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
	local tbl
	for tbl in tcp tcp6; do
		local tcp_file="${LK_PROC_ROOT}/net/${tbl}"
		[[ -r "$tcp_file" ]] || continue
		if awk -v phex="$port_hex" -v inodes="$inodes" '
			NR > 1 && $4 == "0A" {
				n = split($2, parts, ":")
				if (toupper(parts[n]) == phex && index(inodes, " " $10 " ") > 0) {
					found = 1
					exit
				}
			}
			END { exit(found ? 0 : 1) }
		' "$tcp_file"; then
			return 0
		fi
	done
	return 1
}

linux_probe() {
	local host_file="$1"
	local releases_json="$2"
	local port="$3"
	local tls="${4:-0}"

	local unit release domain mount has_contract health ready
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		if ! jq -e --arg u "$unit" '(.routes // {}) | has($u)' "$host_file" >/dev/null 2>&1; then
			continue
		fi
		release="$(jq -r --arg u "$unit" '.[$u]' <<<"$releases_json")"
		domain="$(jq -r --arg u "$unit" '.routes[$u].domain' "$host_file")"
		mount="$(jq -r --arg u "$unit" '.routes[$u].mount' "$host_file")"
		has_contract="$(jq -r --arg u "$unit" '(.executables // {}) | has($u)' "$host_file")"

		local spki_pin=""
		if [[ "$tls" == "1" ]]; then
			# Trust the independently pinned configured leaf certificate,
			# without system CA/network dependencies for origin-only TLS.
			local cert_path
			cert_path="$(jq -r --arg suffix "/${domain}.crt" '
				[.edge.apps.tls.certificates.load_files[] | select(.certificate | endswith($suffix)) | .certificate] | first // empty
			' "$host_file")"
			[[ -n "$cert_path" ]] || {
				lk_fail "missing configured TLS certificate"
				return 1
			}
			local tmp_cert
			tmp_cert="$(mktemp "${TMPDIR:-/tmp}/lk-cert-XXXXXX")"
			if ! host_regular_to_file "$cert_path" "$tmp_cert"; then
				rm -f -- "$tmp_cert"
				return 1
			fi
			local expected_der_sha peer_der_sha
			expected_der_sha="$(openssl x509 -in "$tmp_cert" -outform der 2>/dev/null | (sha256sum 2>/dev/null || shasum -a 256) | awk '{print $1}')"
			spki_pin="$(openssl x509 -in "$tmp_cert" -pubkey -noout 2>/dev/null | openssl pkey -pubin -outform der 2>/dev/null | openssl dgst -sha256 -binary | base64 | tr -d '\r\n')"
			rm -f -- "$tmp_cert"
			peer_der_sha="$(openssl s_client -connect "127.0.0.1:${port}" -servername "$domain" </dev/null 2>/dev/null | openssl x509 -outform der 2>/dev/null | (sha256sum 2>/dev/null || shasum -a 256) | awk '{print $1}')"
			if [[ -z "$expected_der_sha" || "$peer_der_sha" != "$expected_der_sha" ]]; then
				lk_fail "active TLS certificate differs"
				return 1
			fi
		fi

		local endpoints=()
		local limit=67108864
		if [[ "$has_contract" == "true" ]]; then
			health="$(jq -r --arg u "$unit" '.executables[$u].health' "$host_file")"
			ready="$(jq -r --arg u "$unit" '.executables[$u].ready' "$host_file")"
			endpoints=("$health" "$ready")
			limit=65536
		else
			endpoints=("$mount")
		fi

		local ep tmp_body code size
		for ep in "${endpoints[@]}"; do
			tmp_body="$(mktemp "${TMPDIR:-/tmp}/lk-edge-probe-XXXXXX")"
			local curl_args=(-sS --max-time 2 --connect-timeout 2 -o "$tmp_body" -w '%{http_code}' -H "Host: ${domain}")
			local url="http://127.0.0.1:${port}${ep}"
			if [[ "$tls" == "1" ]]; then
				curl_args+=(-k --pinnedpubkey "sha256//${spki_pin}" --resolve "${domain}:${port}:127.0.0.1")
				url="https://${domain}:${port}${ep}"
			fi
			if ! code="$(curl "${curl_args[@]}" "$url" 2>/dev/null)"; then
				rm -f -- "$tmp_body"
				lk_fail "candidate route probe failed"
				return 1
			fi
			size="$(wc -c <"$tmp_body" | tr -d '[:space:]')"
			if [[ "$code" != "200" || "$size" -gt "$limit" ]]; then
				rm -f -- "$tmp_body"
				lk_fail "candidate route probe failed"
				return 1
			fi
			if [[ "$has_contract" != "true" ]]; then
				local tmp_idx
				tmp_idx="$(mktemp "${TMPDIR:-/tmp}/lk-edge-idx-XXXXXX")"
				if ! host_regular_to_file "${release}/assets/index.html" "$tmp_idx" || ! cmp -s "$tmp_body" "$tmp_idx"; then
					rm -f -- "$tmp_body" "$tmp_idx"
					lk_fail "candidate route did not serve selected index bytes"
					return 1
				fi
				rm -f -- "$tmp_idx"
			fi
			rm -f -- "$tmp_body"
		done
	done < <(jq -r 'keys[]' <<<"$releases_json")
	return 0
}

linux_candidate() {
	local host_file="$1"
	local edge_dir="$2"
	local releases_json="$3"
	if jq -e '.edge == null' "$host_file" >/dev/null 2>&1; then
		return 0
	fi

	local binary="${edge_dir}/caddy"
	local expected_ver actual_ver
	expected_ver="v$(jq -r '.caddy_version' "$host_file")"
	actual_ver="$(linux_command setpriv --reuid="$HOST_EDGE_UID" --regid="$HOST_EDGE_GID" --clear-groups -- "$binary" version)" || {
		lk_fail "Caddy version check failed"
		return 1
	}
	if [[ "${actual_ver%% *}" != "$expected_ver" ]]; then
		lk_fail "Caddy version differs"
		return 1
	fi
	linux_command setpriv --reuid="$HOST_EDGE_UID" --regid="$HOST_EDGE_GID" --clear-groups -- "$binary" validate --config "${edge_dir}/config.json" >/dev/null || {
		lk_fail "Caddy config validation failed"
		return 1
	}

	local tmp_cfg tmp_cand host_root
	tmp_cfg="$(mktemp "${TMPDIR:-/tmp}/lk-cand-cfg-XXXXXX")"
	tmp_cand="$(mktemp "${TMPDIR:-/tmp}/lk-cand-out-XXXXXX")"
	if ! host_regular_to_file "${edge_dir}/config.json" "$tmp_cfg"; then
		rm -f -- "$tmp_cfg" "$tmp_cand"
		return 1
	fi
	host_root="$(jq -r '.root' "$host_file")"
	# Candidate checks use the same generated route tree, replacing only
	# selected static roots and listener/TLS for a private HTTP probe.
	# shellcheck disable=SC2016
	jq -cS --arg root "$host_root" --argjson rels "$releases_json" '
		def replace_roots:
			if type == "object" then
				with_entries(
					if .key == "root" and (.value | type == "string") then
						.value as $v
						| ([($rels | to_entries[]) | select($v == ($root + "/units/" + .key + "/current/assets")) | (.value + "/assets")] | first // $v) as $nv
						| .value = $nv
					else
						.value |= replace_roots
					end
				)
			elif type == "array" then
				map(replace_roots)
			else
				.
			end;
		replace_roots
		| del(.apps.tls)
		| .apps.http.servers.edge.listen = ["127.0.0.1:18088"]
		| del(.apps.http.servers.edge.tls_connection_policies)
		| del(.apps.http.servers.edge.strict_sni_host)
	' "$tmp_cfg" >"$tmp_cand"
	rm -f -- "$tmp_cfg"

	local cand_path="${edge_dir}/candidate.json"
	if ! host_atomic_file "$cand_path" "$tmp_cand" "644"; then
		rm -f -- "$tmp_cand"
		return 1
	fi
	rm -f -- "$tmp_cand"

	setpriv --reuid="$HOST_EDGE_UID" --regid="$HOST_EDGE_GID" --clear-groups -- "$binary" run --config "$cand_path" >/dev/null 2>&1 &
	local cand_pid=$!

	local ready=0 attempt
	for ((attempt = 0; attempt < 30; attempt++)); do
		if ! kill -0 "$cand_pid" 2>/dev/null; then
			wait "$cand_pid" 2>/dev/null || true
			lk_fail "candidate exited"
			return 1
		fi
		if ! linux_owns_listener "$cand_pid" 18088; then
			linux_pause 0.1
			continue
		fi
		if linux_probe "$host_file" "$releases_json" 18088 0; then
			if ! kill -0 "$cand_pid" 2>/dev/null; then
				wait "$cand_pid" 2>/dev/null || true
				lk_fail "candidate exited during probe"
				return 1
			fi
			ready=1
			break
		fi
		linux_pause 0.1
	done

	kill "$cand_pid" 2>/dev/null || true
	local w
	for ((w = 0; w < 50; w++)); do
		kill -0 "$cand_pid" 2>/dev/null || break
		sleep 0.1
	done
	kill -9 "$cand_pid" 2>/dev/null || true
	wait "$cand_pid" 2>/dev/null || true

	if [[ "$ready" -ne 1 ]]; then
		lk_fail "candidate not ready"
		return 1
	fi
	return 0
}

linux_restart() {
	local host_file="$1"
	if jq -e '.edge == null' "$host_file" >/dev/null 2>&1; then
		return 0
	fi
	linux_install_service "$host_file" || return 1
	local svc
	svc="$(linux_service "$host_file")" || return 1
	linux_command systemctl enable "$svc" >/dev/null || {
		lk_fail "systemctl enable edge failed"
		return 1
	}
	linux_command systemctl restart "$svc" >/dev/null || {
		lk_fail "systemctl restart edge failed"
		return 1
	}
	linux_command systemctl is-active --quiet "$svc" >/dev/null || {
		lk_fail "edge service is not active"
		return 1
	}
	return 0
}

LINUX_ACTIVE_PID=""
LINUX_ACTIVE_START=""

linux_active_identity() {
	local host_file="$1"
	local svc pid
	svc="$(linux_service "$host_file")" || return 1
	pid="$(linux_command systemctl show -p MainPID --value "$svc" | tr -d '[:space:]')" || {
		lk_fail "edge service has no main process"
		return 1
	}
	if [[ ! "$pid" =~ ^[0-9]+$ || "$pid" -le 0 ]]; then
		lk_fail "edge service has no main process"
		return 1
	fi
	local pdir="${LK_PROC_ROOT}/${pid}"
	local root_path exe_id inst_id puid
	root_path="$(jq -r '.root' "$host_file")"
	exe_id="$(lk_stat_dev_ino "${pdir}/exe" 2>/dev/null)" || {
		lk_fail "active process differs from installed binary or dedicated UID"
		return 1
	}
	inst_id="$(lk_stat_dev_ino "${root_path}/edge/current/caddy" 2>/dev/null)" || {
		lk_fail "active process differs from installed binary or dedicated UID"
		return 1
	}
	puid="$(lk_stat_uid "$pdir" 2>/dev/null)" || {
		lk_fail "active process differs from installed binary or dedicated UID"
		return 1
	}
	if [[ "$exe_id" != "$inst_id" || "$puid" != "$HOST_EDGE_UID" ]]; then
		lk_fail "active process differs from installed binary or dedicated UID"
		return 1
	fi
	local stat_raw after_comm started
	stat_raw="$(cat "${pdir}/stat" 2>/dev/null)" || {
		lk_fail "active process stat unreadable"
		return 1
	}
	after_comm="${stat_raw##*)}"
	started="$(awk '{print $20}' <<<"$after_comm")"
	[[ -n "$started" ]] || {
		lk_fail "active process starttime missing"
		return 1
	}
	LINUX_ACTIVE_PID="$pid"
	LINUX_ACTIVE_START="$started"
	return 0
}

linux_active() {
	local host_file="$1"
	local releases_json="$2"
	if jq -e '.edge == null' "$host_file" >/dev/null 2>&1; then
		return 0
	fi
	local tls=0 port=8088
	if jq -e '(.edge.apps // {}) | has("tls")' "$host_file" >/dev/null 2>&1; then
		tls=1
		port=443
	fi
	# Type=simple can report an active systemd executor before exec and
	# credential setup finish. Wait for our binary and account as well
	# as readiness; repeat their identity checks after probing.
	local attempt pid1 start1 pid2 start2
	for ((attempt = 0; attempt < 30; attempt++)); do
		local ok=1
		if ! linux_active_identity "$host_file"; then
			ok=0
		fi
		pid1="$LINUX_ACTIVE_PID"
		start1="$LINUX_ACTIVE_START"
		if [[ "$ok" -eq 1 ]] && ! linux_owns_listener "$pid1" "$port"; then
			ok=0
		fi
		if [[ "$ok" -eq 1 ]] && ! linux_probe "$host_file" "$releases_json" "$port" "$tls"; then
			ok=0
		fi
		if [[ "$ok" -eq 1 ]]; then
			if ! linux_active_identity "$host_file"; then
				ok=0
			fi
			pid2="$LINUX_ACTIVE_PID"
			start2="$LINUX_ACTIVE_START"
			if [[ "$ok" -eq 1 ]] && { [[ "$pid2" != "$pid1" || "$start2" != "$start1" ]] || ! linux_owns_listener "$pid1" "$port"; }; then
				ok=0
			fi
		fi
		if [[ "$ok" -eq 1 ]]; then
			return 0
		fi
		if [[ "$attempt" -eq 29 ]]; then
			lk_fail "active edge did not become ready"
			return 1
		fi
		linux_pause 0.1
	done
}

linux_stop() {
	local host_file="$1"
	local system_dir="${2:-$LK_SYSTEMD_DIR}"
	if jq -e '.edge == null' "$host_file" >/dev/null 2>&1; then
		return 0
	fi
	# First activation can fail before the edge unit is installed. There
	# is then nothing owned by this operation to stop or disable.
	local svc path
	svc="$(linux_service "$host_file")" || return 1
	path="${system_dir}/${svc}"
	if [[ ! -e "$path" && ! -L "$path" ]]; then
		return 0
	fi
	local tmp_svc exp_svc
	tmp_svc="$(mktemp "${TMPDIR:-/tmp}/lk-stop-read-XXXXXX")"
	exp_svc="$(mktemp "${TMPDIR:-/tmp}/lk-stop-exp-XXXXXX")"
	if ! host_regular_to_file "$path" "$tmp_svc"; then
		rm -f -- "$tmp_svc" "$exp_svc"
		lk_fail "retiring edge service differs"
		return 1
	fi
	linux_unit "$host_file" >"$exp_svc"
	if ! cmp -s "$tmp_svc" "$exp_svc"; then
		rm -f -- "$tmp_svc" "$exp_svc"
		lk_fail "retiring edge service differs"
		return 1
	fi
	rm -f -- "$tmp_svc" "$exp_svc"

	local tmp_drops
	tmp_drops="$(mktemp "${TMPDIR:-/tmp}/lk-stop-drops-XXXXXX")"
	linux_command systemctl show -p DropInPaths --value "$svc" >"$tmp_drops" || {
		rm -f -- "$tmp_drops"
		lk_fail "retiring edge service has drop-ins"
		return 1
	}
	if ! proc_masked_dropins_file "$tmp_drops"; then
		rm -f -- "$tmp_drops"
		lk_fail "retiring edge service has drop-ins"
		return 1
	fi
	rm -f -- "$tmp_drops"

	linux_command systemctl stop "$svc" >/dev/null || {
		lk_fail "systemctl stop edge failed"
		return 1
	}
	linux_command systemctl disable "$svc" >/dev/null || {
		lk_fail "systemctl disable edge failed"
		return 1
	}
	return 0
}

# Overridable runtime delegation hooks (tests replace these).
runtime_preflight() { linux_preflight "$@"; }
runtime_candidate() { linux_candidate "$@"; }
runtime_restart() { linux_restart "$@"; }
runtime_active() { linux_active "$@"; }
runtime_stop() { linux_stop "$@"; }
machine_fault() { return 0; }

# ---- Host Release State Machine ----

machine_validate_private() {
	local req_file="$1"
	local host_file="$2"
	if jq -e '.edge != null' "$host_file" >/dev/null 2>&1; then
		return 0
	fi
	local err
	# shellcheck disable=SC2016
	err="$(jq -rn --slurpfile h "$host_file" --slurpfile r "$req_file" '
		$h[0] as $host
		| $r[0] as $req
		| ($host.units // {}) as $units
		| ($host.executables // {}) as $execs
		| if ($units | length) == 0 or (($execs | keys | sort) != ($units | keys | sort)) then
			"private host requires an executable for every selected unit"
		  elif ($host.routes // null) != {}
			or ($host.edge_sha256 // null) != null
			or ($host.caddy_sha256 // null) != null
			or ($host.caddy_version // null) != null
			or ($req.caddy // null) != null then
			"private host cannot consume an edge runtime"
		  elif (($host.trust.prerequisites // {}) | length) > 0
			or ($host.trust.tunnel // null) != null then
			"private host cannot consume edge prerequisites"
		  else
			""
		  end
	')" || {
		lk_fail "private host validation failed"
		return 1
	}
	if [[ -n "$err" ]]; then
		lk_fail "$err"
		return 1
	fi
	return 0
}

machine_validate_request() {
	# Reject malformed declarations before locks or release state are touched.
	local req_file="$1"
	local host_file="$2"
	local err
	# shellcheck disable=SC2016
	err="$(jq -rn --slurpfile r "$req_file" '
		$r[0] as $req
		| if ($req.action | . != "prepare" and . != "activate" and . != "status") then
			"unsupported release action"
		  elif (($req | has("rollback")) and ($req.rollback | type != "boolean")) then
			"invalid rollback intent"
		  elif (($req | has("recovery")) and ($req.recovery | type != "boolean")) then
			"invalid recovery intent"
		  else
			""
		  end
	')" || {
		lk_fail "unsupported release action"
		return 1
	}
	if [[ -n "$err" ]]; then
		lk_fail "$err"
		return 1
	fi

	# Validate executable contracts (extract without huge units map).
	local host_meta
	host_meta="$(jq -c '{units: (.units | map_values({})), executables: (.executables // {}), routes: (.routes // {}), edge: (.edge // null)} + (if has("unit_order") then {unit_order: .unit_order} else {} end)' "$host_file")"
	inst_validate "$host_meta" || return 1
	machine_validate_private "$req_file" "$host_file" || return 1

	# shellcheck disable=SC2016
	err="$(jq -rn --slurpfile r "$req_file" --slurpfile h "$host_file" '
		$r[0] as $req
		| $h[0] as $host
		| if ($req.operation | type != "string" or (test("^[a-f0-9]{64}$") | not)) then
			"invalid operation"
		  elif ($req.version | type != "string" or (test("^[A-Za-z0-9_-]{1,80}$") | not)) then
			"invalid version"
		  else
			(
				[($host.units // {}) | to_entries[] |
					.key as $u | .value as $tree
					| if ($u | test("^(frontends|services)\\.[A-Za-z0-9_-]+$") | not) then
						"unsupported unit"
					  elif ($u | startswith("services.")) and ((($host.executables // {}) | has($u)) | not) then
						"service requires an executable contract"
					  elif ([$tree | keys[] | select(. == "" or startswith("/") or (split("/") | any(. == "" or . == "." or . == "..")))] | length) > 0 then
						"unsafe artifact path"
					  else
						empty
					  end
				] | first // ""
			)
		  end
	')" || {
		lk_fail "invalid request"
		return 1
	}
	if [[ -n "$err" ]]; then
		lk_fail "$err"
		return 1
	fi
	return 0
}

machine_public_result_file() {
	# Keep recovery inventories on-host instead of filling bounded SSH replies.
	local src_file="$1"
	# shellcheck disable=SC2016
	jq -c '
		def pub:
			if type != "object" then .
			elif has("journal") then
				. + {journal: (if .journal == null then null else (.journal | pub) end)}
			else
				with_entries(select(.key == "operation" or .key == "transaction" or .key == "version" or .key == "phase" or .key == "rollback" or .key == "observations" or .key == "legacy_recovery" or .key == "legacy_phase"))
			end;
		pub
	' "$src_file"
}

machine_record() {
	local root="$1"
	local journal="$2"
	local state_file="$3"
	HOST_TMP_SEQ=$((HOST_TMP_SEQ + 1))
	local canon_tmp="${TMPDIR:-/tmp}/lk-rec-$$-${RANDOM}-${HOST_TMP_SEQ}.json"
	if ! jq -cS '.' "$state_file" >"$canon_tmp"; then
		rm -f -- "$canon_tmp"
		lk_fail "failed to canonicalize journal state"
		return 1
	fi

	local meta
	meta="$(jq -r '(.operation // ""), (.transaction // ""), ((.previous // {}) | keys[])' "$canon_tmp")" || {
		rm -f -- "$canon_tmp"
		lk_fail "failed to read journal metadata"
		return 1
	}

	local op_id="" tx_id=""
	local units=()
	local idx=0 line
	while IFS= read -r line; do
		if [[ "$idx" -eq 0 ]]; then
			op_id="$line"
		elif [[ "$idx" -eq 1 ]]; then
			tx_id="$line"
		elif [[ -n "$line" ]]; then
			units+=("$line")
		fi
		idx=$((idx + 1))
	done <<<"$meta"

	local err=""
	# shellcheck disable=SC2016
	if ! err="$(perl -e '
		use strict;
		use warnings;
		use Fcntl qw(O_WRONLY O_CREAT O_EXCL);
		my ($canon_path, $root, $journal, $op_id, $tx_id, $euid, @units) = @ARGV;

		open my $sf, "<:raw", $canon_path or do { print "atomic file write failed\n"; exit 1; };
		local $/;
		my $bytes = <$sf>;
		close $sf;

		sub safe_dir {
			my ($path, $mode) = @_;
			$path =~ s{/+}{/}g;
			$path =~ s{/$}{} if $path ne "/";
			if ($path !~ m{^/} || "/$path/" =~ m{/\.\./}) {
				print "unsafe installation path\n";
				exit 1;
			}
			my @parts = grep { length($_) > 0 } split(m{/}, $path);
			my @anc = ("/");
			my $cur = "";
			for my $p (@parts) {
				$cur .= "/$p";
				push @anc, $cur;
			}
			for my $a (@anc) {
				my @st = lstat($a);
				if (!@st) {
					my $tm = ($a eq $path) ? $mode : 0755;
					mkdir($a, $tm) or do { print "failed to create directory\n"; exit 1; };
					chmod($tm, $a) or do { print "failed to chmod directory\n"; exit 1; };
					@st = lstat($a) or do { print "installation parent is not exclusively owned\n"; exit 1; };
				}
				my $m = $st[2];
				if (($m & 0170000) != 0040000 || ($st[4] != 0 && $st[4] != $euid) || (($m & 0022) != 0)) {
					print "installation parent is not exclusively owned\n";
					exit 1;
				}
			}
		}

		my $seq = 0;
		sub atomic_write {
			my ($dest) = @_;
			(my $dir = $dest) =~ s{/[^/]+$}{};
			my ($tmp, $fh);
			for (1..16) {
				$seq++;
				$tmp = sprintf("%s/.write-%d-%d-%d", $dir, $$, int(rand(1000000)), $seq);
				last if sysopen($fh, $tmp, O_WRONLY | O_CREAT | O_EXCL, 0600);
			}
			if (!$fh) {
				print "failed to create temp file\n";
				exit 1;
			}
			binmode $fh;
			if (!print($fh $bytes) || !close($fh) || !chmod(0600, $tmp) || !rename($tmp, $dest)) {
				unlink $tmp;
				print "atomic file write failed\n";
				exit 1;
			}
		}

		atomic_write($journal);
		safe_dir("$root/operations", 0700);
		atomic_write("$root/operations/$op_id.json");
		if (length($tx_id) > 0) {
			safe_dir("$root/transactions", 0700);
			atomic_write("$root/transactions/$tx_id.json");
		}
		for my $u (@units) {
			atomic_write("$root/units/$u/journal.json");
		}
		exit 0;
	' "$canon_tmp" "$root" "$journal" "$op_id" "$tx_id" "$LK_EUID" "${units[@]+"${units[@]}"}")"; then
		rm -f -- "$canon_tmp"
		lk_fail "${err:-atomic file write failed}"
		return 1
	fi

	rm -f -- "$canon_tmp"
	return 0
}

machine_validate_context() {
	local state_file="$1"
	local has_state="$2"
	local req_file="$3"
	local host_binding="$4"

	local req_recovery req_op req_action req_rollback req_version
	IFS=$'\t' read -r req_recovery req_op req_action req_rollback req_version < <(
		jq -r '[(.recovery // false | tostring), (.operation // ""), (.action // ""), (.rollback // false | tostring), (.version // "")] | @tsv' "$req_file"
	)

	local st_phase="" st_op="" st_has_rb="false" st_has_tx="false" st_rb="false" st_ver="" st_bind=""
	if [[ "$has_state" == "1" ]]; then
		IFS=$'\t' read -r st_phase st_op st_has_rb st_has_tx st_rb st_ver st_bind < <(
			jq -r '[(.phase // ""), (.operation // ""), (has("rollback") | tostring), (has("transaction") | tostring), (.rollback // false | tostring), (.version // ""), (.binding // "")] | @tsv' "$state_file"
		)
	fi

	if [[ "$req_recovery" == "true" ]]; then
		if [[ "$has_state" != "1" || "$st_op" != "$req_op" ]]; then
			lk_fail "recovery requires the original journal operation"
			return 1
		fi
	fi

	if [[ "$has_state" == "1" ]]; then
		if [[ "$st_phase" != "complete" && "$st_phase" != "reverted" ]]; then
			if [[ "$st_op" != "$req_op" ]]; then
				lk_fail "another operation owns interrupted/prepared state"
				return 1
			fi
			if [[ "$req_action" != "status" ]] && [[ "$st_has_rb" == "true" || "$st_has_tx" == "true" ]]; then
				if [[ "$st_rb" != "$req_rollback" ]]; then
					lk_fail "prepared rollback intent differs"
					return 1
				fi
			fi
		fi

		# Validate before entering cleanup handling: a rejected request
		# must never acquire ownership of an earlier prepared candidate.
		if [[ "$st_op" == "$req_op" ]]; then
			if [[ "$st_ver" != "$req_version" || "$st_bind" != "$host_binding" ]]; then
				lk_fail "operation context differs"
				return 1
			fi
		fi
	fi
	return 0
}

machine_is_legacy_context() {
	local state_file="$1"
	local has_state="$2"
	if [[ "$has_state" != "1" ]]; then
		return 1
	fi
	jq -e '
		(.phase != "complete" and .phase != "reverted")
		and (has("transaction") | not)
		and ((has("rollback") | not) or (.legacy_recovery == true))
	' "$state_file" >/dev/null 2>&1
}

machine_verify_release() {
	local host_file="$1"
	local unit="$2"
	local release_dir="$3"
	host_safe_directory "$release_dir" 0 || return 1

	local has_contract
	has_contract="$(jq -r --arg u "$unit" '(.executables // {}) | has($u)' "$host_file")"
	local expected_names="assets inventory.json"
	if [[ "$has_contract" == "true" ]]; then
		expected_names="assets backend inventory.json process-request.json process.json"
	fi
	local actual_names
	actual_names="$(
		for entry in "$release_dir"/* "$release_dir"/.*; do
			local bn="${entry##*/}"
			[[ "$bn" == "." || "$bn" == ".." ]] && continue
			[[ -e "$entry" || -L "$entry" ]] || continue
			printf '%s\n' "$bn"
		done | LC_ALL=C sort | tr '\n' ' '
	)"
	actual_names="${actual_names% }"
	if [[ "$actual_names" != "$expected_names" ]]; then
		lk_fail "unexpected release member"
		return 1
	fi

	local tmp_inv exp_inv
	tmp_inv="$(mktemp "${TMPDIR:-/tmp}/lk-vrel-inv-XXXXXX")"
	exp_inv="$(mktemp "${TMPDIR:-/tmp}/lk-vrel-exp-XXXXXX")"
	if ! host_regular_to_file "${release_dir}/inventory.json" "$tmp_inv"; then
		rm -f -- "$tmp_inv" "$exp_inv"
		return 1
	fi
	jq -cS --arg u "$unit" '.units[$u]' "$host_file" >"$exp_inv"
	# Strip trailing newline from jq output to compare exact canonical bytes.
	local actual_inv expected_inv
	actual_inv="$(cat "$tmp_inv")"
	expected_inv="$(cat "$exp_inv")"
	rm -f -- "$tmp_inv"
	if [[ "$actual_inv" != "$expected_inv" ]]; then
		rm -f -- "$exp_inv"
		lk_fail "installed inventory differs"
		return 1
	fi
	if ! host_inventory "${release_dir}/assets" "$exp_inv"; then
		rm -f -- "$exp_inv"
		return 1
	fi
	rm -f -- "$exp_inv"

	if [[ "$has_contract" == "true" ]]; then
		local contract
		contract="$(jq -c --arg u "$unit" '.executables[$u]' "$host_file")"
		inst_check "$release_dir" "$contract" || return 1
	fi
	return 0
}

machine_check_template() {
	local host_file="$1"
	local edge_dir="$2"
	local tmpl_path="${edge_dir}/template.json"
	if [[ ! -e "$tmpl_path" && ! -L "$tmpl_path" ]]; then
		# Legacy static releases had no derived process addresses.
		tmpl_path="${edge_dir}/config.json"
	fi
	local tmp_tmpl tmp_cfg
	tmp_tmpl="$(mktemp "${TMPDIR:-/tmp}/lk-ctmpl-XXXXXX")"
	tmp_cfg="$(mktemp "${TMPDIR:-/tmp}/lk-ccfg-XXXXXX")"
	if ! host_regular_to_file "$tmpl_path" "$tmp_tmpl"; then
		rm -f -- "$tmp_tmpl" "$tmp_cfg"
		return 1
	fi
	local expected_edge actual_tmpl
	expected_edge="$(jq -cS '.edge' "$host_file")"
	actual_tmpl="$(cat "$tmp_tmpl")"
	rm -f -- "$tmp_tmpl"
	if [[ "$actual_tmpl" != "$expected_edge" ]]; then
		rm -f -- "$tmp_cfg"
		lk_fail "release cannot change shared edge routes"
		return 1
	fi
	if ! host_regular_to_file "${edge_dir}/config.json" "$tmp_cfg"; then
		rm -f -- "$tmp_cfg"
		return 1
	fi
	local cfg_json
	cfg_json="$(cat "$tmp_cfg")"
	rm -f -- "$tmp_cfg"
	inst_edge_addresses "$expected_edge" "$cfg_json" || return 1
	return 0
}

machine_verify() {
	local host_file="$1"
	local releases_json="$2"
	local edge_dir="$3"
	local unit release_dir
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		release_dir="$(jq -r --arg u "$unit" '.[$u]' <<<"$releases_json")"
		machine_verify_release "$host_file" "$unit" "$release_dir" || return 1
	done < <(jq -r 'keys[]' <<<"$releases_json")

	if jq -e '.edge == null' "$host_file" >/dev/null 2>&1; then
		local actual_edge_members
		actual_edge_members="$(
			for entry in "$edge_dir"/* "$edge_dir"/.*; do
				local bn="${entry##*/}"
				[[ "$bn" == "." || "$bn" == ".." ]] && continue
				[[ -e "$entry" || -L "$entry" ]] || continue
				printf '%s\n' "$bn"
			done | LC_ALL=C sort | tr '\n' ' '
		)"
		actual_edge_members="${actual_edge_members% }"
		if [[ "$actual_edge_members" != "config.json template.json" ]]; then
			lk_fail "private transaction contains an edge runtime"
			return 1
		fi
		local fn tmp_m
		for fn in config.json template.json; do
			tmp_m="$(mktemp "${TMPDIR:-/tmp}/lk-priv-m-XXXXXX")"
			if ! host_regular_to_file "${edge_dir}/${fn}" "$tmp_m"; then
				rm -f -- "$tmp_m"
				lk_fail "private transaction routing metadata differs"
				return 1
			fi
			if [[ "$(cat "$tmp_m")" != "null" ]] || ((8#${HOST_REG_MODE} != 8#644)); then
				rm -f -- "$tmp_m"
				lk_fail "private transaction routing metadata differs"
				return 1
			fi
			rm -f -- "$tmp_m"
		done
	else
		local tmp_caddy caddy_sha expected_caddy_sha
		tmp_caddy="$(mktemp "${TMPDIR:-/tmp}/lk-vcaddy-XXXXXX")"
		if ! host_regular_to_file "${edge_dir}/caddy" "$tmp_caddy"; then
			rm -f -- "$tmp_caddy"
			lk_fail "installed edge differs"
			return 1
		fi
		caddy_sha="$(lk_sha256_file "$tmp_caddy")"
		rm -f -- "$tmp_caddy"
		expected_caddy_sha="$(jq -r '.caddy_sha256' "$host_file")"
		if [[ "$caddy_sha" != "$expected_caddy_sha" ]] || ((8#${HOST_REG_MODE} != 8#755)); then
			lk_fail "installed edge differs"
			return 1
		fi
	fi

	machine_check_template "$host_file" "$edge_dir" || return 1
	local addresses="$INST_EDGE_ADDRS_JSON"

	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		if jq -e --arg u "$unit" '(.routes // {}) | has($u)' "$host_file" >/dev/null 2>&1; then
			local contract decl_addr eff_addr mapped_addr
			contract="$(jq -c --arg u "$unit" '.executables[$u]' "$host_file")"
			release_dir="$(jq -r --arg u "$unit" '.[$u]' <<<"$releases_json")"
			inst_check "$release_dir" "$contract" || return 1
			decl_addr="$(jq -r '.address' <<<"$contract")"
			eff_addr="$(jq -r '.address' <<<"$INST_EFFECTIVE_JSON")"
			mapped_addr="$(jq -r --arg a "$decl_addr" '.[$a] // empty' <<<"$addresses")"
			if [[ "$mapped_addr" != "$eff_addr" ]]; then
				lk_fail "edge does not route to selected executable instance"
				return 1
			fi
		fi
	done < <(jq -r '(.executables // {}) | keys[]' "$host_file")
	return 0
}

machine_check_installed_state() {
	local host_file="$1"
	local releases_json="$2"
	local edge_dir="$3"
	local state_file="$4"

	local current_procs="{}"
	local unit release_dir contract
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		release_dir="$(jq -r --arg u "$unit" '.[$u]' <<<"$releases_json")"
		contract="$(jq -c --arg u "$unit" '.executables[$u]' "$host_file")"
		inst_check "$release_dir" "$contract" || return 1
		current_procs="$(jq -ncS --argjson p "$current_procs" --arg u "$unit" --argjson v "$INST_EFFECTIVE_JSON" '$p + {($u): $v}')"
	done < <(jq -r '(.executables // {}) | keys[]' "$host_file")

	if ! jq -e --argjson cur "$current_procs" '(.installed_processes // {}) == $cur' "$state_file" >/dev/null 2>&1; then
		lk_fail "installed process changed after preparation"
		return 1
	fi

	local tmp_cfg cfg_sha
	tmp_cfg="$(mktemp "${TMPDIR:-/tmp}/lk-cis-cfg-XXXXXX")"
	if ! host_regular_to_file "${edge_dir}/config.json" "$tmp_cfg"; then
		rm -f -- "$tmp_cfg"
		return 1
	fi
	cfg_sha="$(lk_sha256_file "$tmp_cfg")"
	rm -f -- "$tmp_cfg"

	if ! jq -e --arg sha "$cfg_sha" '(.rendered_edge_sha256 // "") == $sha' "$state_file" >/dev/null 2>&1; then
		lk_fail "rendered edge changed after preparation"
		return 1
	fi
	return 0
}

machine_stop_candidates() {
	local host_file="$1"
	local root="$2"
	local state_file="$3"
	local version unit prev_target release_dir contract
	version="$(jq -r '.version' "$state_file")"
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		prev_target="$(jq -r --arg u "$unit" '.previous[$u] // ""' "$state_file")"
		if [[ "$prev_target" != "releases/${version}" ]]; then
			release_dir="${root}/units/${unit}/releases/${version}"
			if [[ -e "$release_dir" ]]; then
				contract="$(jq -c --arg u "$unit" '.executables[$u]' "$host_file")"
				inst_stop_one "$release_dir" "$contract" || return 1
			fi
		fi
	done < <(jq -r '(.executables // {}) | keys[]' "$host_file")
	return 0
}

machine_retire_previous() {
	local root="$1"
	local state_file="$2"
	local version unit prev_target requested
	version="$(jq -r '.version' "$state_file")"
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		prev_target="$(jq -r --arg u "$unit" '.previous[$u] // ""' "$state_file")"
		if [[ "$prev_target" != "releases/${version}" ]]; then
			requested="$(jq -c --arg u "$unit" '.previous_processes[$u].requested' "$state_file")"
			inst_stop_one "${root}/units/${unit}/${prev_target}" "$requested" || return 1
		fi
	done < <(jq -r '(.previous_processes // {}) | keys[]' "$state_file")
	return 0
}

RESTORED_HOST_FILE=""
RESTORED_RELEASES_JSON=""

machine_restoration_inputs() {
	# Check all prior release pins before recovery can change a process.
	local host_file="$1"
	local root="$2"
	local state_file="$3"
	local work_dir="$4"

	local unit target old exp_pin_file
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		target="$(jq -r --arg u "$unit" '.previous[$u] // empty' "$state_file")"
		if [[ -n "$target" ]]; then
			old="${root}/units/${unit}/${target}"
			exp_pin_file="${work_dir}/pin-${unit}.json"
			jq -cS --arg u "$unit" '.previous_pins[$u]' "$state_file" >"$exp_pin_file"
			host_inventory "${old}/assets" "$exp_pin_file" || return 1
		fi
	done < <(jq -r '(.previous // {}) | keys[]' "$state_file")

	local prev_edge
	prev_edge="$(jq -r '.previous_edge // empty' "$state_file")"
	if [[ -n "$prev_edge" ]]; then
		local old_edge="${root}/edge/${prev_edge}"
		local name pin tmp_e actual_e
		while IFS= read -r name && IFS= read -r pin; do
			[[ -n "$name" ]] || continue
			tmp_e="$(mktemp "${TMPDIR:-/tmp}/lk-rest-e-XXXXXX")"
			if ! host_regular_to_file "${old_edge}/${name}" "$tmp_e"; then
				rm -f -- "$tmp_e"
				lk_fail "previous edge changed; recovery blocked"
				return 1
			fi
			actual_e="$(lk_sha256_file "$tmp_e")"
			rm -f -- "$tmp_e"
			if [[ "$actual_e" != "$pin" ]]; then
				lk_fail "previous edge changed; recovery blocked"
				return 1
			fi
		done < <(jq -r '(.previous_edge_pins // {}) | to_entries[] | .key, .value' "$state_file")
	fi

	local restored_execs="{}"
	local requested expected_eff
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		target="$(jq -r --arg u "$unit" '.previous[$u]' "$state_file")"
		old="${root}/units/${unit}/${target}"
		requested="$(jq -c --arg u "$unit" '.previous_processes[$u].requested' "$state_file")"
		expected_eff="$(jq -cS --arg u "$unit" '.previous_processes[$u].effective' "$state_file")"
		if ! inst_check "$old" "$requested"; then
			lk_fail "previous process contract changed; recovery blocked"
			return 1
		fi
		if [[ "$INST_EFFECTIVE_JSON" != "$expected_eff" ]]; then
			lk_fail "previous process contract changed; recovery blocked"
			return 1
		fi
		restored_execs="$(jq -ncS --argjson r "$restored_execs" --arg u "$unit" --argjson v "$requested" '$r + {($u): $v}')"
	done < <(jq -r '(.previous_processes // {}) | keys[]' "$state_file")

	local prev_rels="{}"
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		target="$(jq -r --arg u "$unit" '.previous[$u] // empty' "$state_file")"
		if [[ -n "$target" ]]; then
			prev_rels="$(jq -ncS --argjson r "$prev_rels" --arg u "$unit" --arg v "${root}/units/${unit}/${target}" '$r + {($u): $v}')"
		fi
	done < <(jq -r '(.previous // {}) | keys[]' "$state_file")

	RESTORED_HOST_FILE="${work_dir}/restored-host.json"
	jq -cS --argjson execs "$restored_execs" --slurpfile st "$state_file" \
		'.executables = $execs | .units = ($st[0].previous_pins // {})' \
		"$host_file" >"$RESTORED_HOST_FILE"
	RESTORED_RELEASES_JSON="$prev_rels"

	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		local rel
		rel="$(jq -r --arg u "$unit" '.[$u]' <<<"$prev_rels")"
		machine_verify_release "$RESTORED_HOST_FILE" "$unit" "$rel" || return 1
	done < <(jq -r 'keys[]' <<<"$prev_rels")
	return 0
}

machine_restore() {
	# A failed restoration retains exclusive ownership for an explicit retry.
	local host_file="$1"
	local root="$2"
	local state_file="$3"
	local work_dir
	work_dir="$(mktemp -d "${TMPDIR:-/tmp}/lk-restore-w-XXXXXX")"

	if ! machine_restoration_inputs "$host_file" "$root" "$state_file" "$work_dir"; then
		rm -rf -- "$work_dir"
		return 1
	fi
	local restored_host_meta
	restored_host_meta="$(jq -c '{executables: (.executables // {})} + (if has("unit_order") then {unit_order: .unit_order} else {} end)' "$RESTORED_HOST_FILE")"

	# Old instances may have been retired just before interruption. Start
	# and observe them before pointing any route back at them.
	if ! inst_start_all "$restored_host_meta" "$RESTORED_RELEASES_JSON" || ! inst_observe_all "$restored_host_meta" "$RESTORED_RELEASES_JSON" 1; then
		rm -rf -- "$work_dir"
		return 1
	fi

	local unit target
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		target="$(jq -r --arg u "$unit" '.previous[$u] // empty' "$state_file")"
		host_switch "${root}/units/${unit}/current" "$target" || {
			rm -rf -- "$work_dir"
			return 1
		}
	done < <(jq -r '(.previous // {}) | keys[]' "$state_file")

	local prev_edge
	prev_edge="$(jq -r '.previous_edge // empty' "$state_file")"
	host_switch "${root}/edge/current" "$prev_edge" || {
		rm -rf -- "$work_dir"
		return 1
	}

	if [[ -n "$prev_edge" ]]; then
		local tmp_prev_cfg="${work_dir}/prev-edge-cfg.json"
		if ! host_regular_to_file "${root}/edge/${prev_edge}/config.json" "$tmp_prev_cfg"; then
			rm -rf -- "$work_dir"
			return 1
		fi
		local restored_with_edge="${work_dir}/restored-with-edge.json"
		jq -cS --slurpfile e "$tmp_prev_cfg" '.edge = $e[0]' "$RESTORED_HOST_FILE" >"$restored_with_edge"
		if ! runtime_restart "$restored_with_edge" || ! runtime_active "$restored_with_edge" "$RESTORED_RELEASES_JSON"; then
			rm -rf -- "$work_dir"
			return 1
		fi
	else
		if ! runtime_stop "$host_file"; then
			rm -rf -- "$work_dir"
			return 1
		fi
	fi

	if ! machine_stop_candidates "$host_file" "$root" "$state_file"; then
		rm -rf -- "$work_dir"
		return 1
	fi
	rm -rf -- "$work_dir"
	return 0
}

machine_check_legacy_installed_state() {
	local host_file="$1"
	local releases_json="$2"
	local edge_dir="$3"
	local state_file="$4"
	if jq -e 'has("rendered_edge_sha256") or has("installed_processes") or has("previous_processes")' "$state_file" >/dev/null 2>&1; then
		machine_check_installed_state "$host_file" "$releases_json" "$edge_dir" "$state_file" || return 1
		return 0
	fi
	if ! jq -e '((.executables // {}) | length) == 0 and ((.linux_formats // {}) | length) == 0 and ((.units // {}) | keys | all(startswith("frontends.")))' "$host_file" >/dev/null 2>&1; then
		lk_fail "legacy static journal cannot authorize executable recovery"
		return 1
	fi
	local tmp_cfg
	tmp_cfg="$(mktemp "${TMPDIR:-/tmp}/lk-leg-cfg-XXXXXX")"
	if ! host_regular_to_file "${edge_dir}/config.json" "$tmp_cfg"; then
		rm -f -- "$tmp_cfg"
		return 1
	fi
	local actual_cfg expected_cfg
	actual_cfg="$(cat "$tmp_cfg")"
	expected_cfg="$(jq -cS '.edge' "$host_file")"
	rm -f -- "$tmp_cfg"
	if [[ "$actual_cfg" != "$expected_cfg" ]] || ((8#${HOST_REG_MODE} != 8#644)); then
		lk_fail "legacy static configuration differs from pinned host"
		return 1
	fi
	return 0
}

machine_setup_op() {
	local req_file="$1"
	local host_file="$2"
	local root="$3"
	local state_file="$4"
	local has_state="$5"
	local host_binding="$6"

	OP_ID="$(jq -r '.operation' "$req_file")"
	OP_VERSION="$(jq -r '.version' "$req_file")"
	OP_BINDING="$host_binding"
	OP_RELEASES_JSON="{}"

	local unit udir
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		udir="${root}/units/${unit}/releases"
		host_safe_directory "$udir" 1 "755" || return 1
		OP_RELEASES_JSON="$(jq -ncS --argjson r "$OP_RELEASES_JSON" --arg u "$unit" --arg v "${udir}/${OP_VERSION}" '$r + {($u): $v}')"
	done < <(jq -r '.units | keys[]' "$host_file")

	host_safe_directory "${root}/edge/releases" 1 "755" || return 1

	local tx="$OP_ID"
	if [[ "$has_state" == "1" ]] && [[ "$(jq -r '.operation // empty' "$state_file")" == "$OP_ID" ]]; then
		local st_tx st_bind
		st_tx="$(jq -r '.transaction // empty' "$state_file")"
		[[ -n "$st_tx" ]] && tx="$st_tx"
		st_bind="$(jq -r '.binding // empty' "$state_file")"
		if [[ "$st_bind" != "$OP_BINDING" ]]; then
			lk_fail "operation binding differs"
			return 1
		fi
	fi
	if [[ ! "$tx" =~ ^[a-f0-9]{64}$ ]]; then
		lk_fail "invalid transaction identity"
		return 1
	fi
	OP_EDGE_DIR="${root}/edge/releases/${tx}"
	OP_EDGE_NAME="$tx"
	return 0
}

machine_recover_legacy() {
	# Retire an owned old-worker attempt; never promote its reused edge.
	local req_file="$1"
	local host_file="$2"
	local root="$3"
	local journal="$4"
	local state_file="$5"
	local host_binding="$6"

	machine_setup_op "$req_file" "$host_file" "$root" "$state_file" 1 "$host_binding" || return 1
	local phase
	phase="$(jq -r '.legacy_phase // .phase' "$state_file")"
	case "$phase" in
	installing | prepared | promoting | units_promoted | retiring) ;;
	*)
		lk_fail "unsupported legacy recovery phase"
		return 1
		;;
	esac

	if ! jq -e --argjson rels "$OP_RELEASES_JSON" '(.previous | keys | sort) == ($rels | keys | sort)' "$state_file" >/dev/null 2>&1; then
		lk_fail "legacy selection differs"
		return 1
	fi

	host_pointer "${root}/edge/current" || return 1
	local cur_edge="$HOST_POINTER_VAL"
	local prev_edge
	prev_edge="$(jq -r '.previous_edge // ""' "$state_file")"
	if [[ "$cur_edge" != "$prev_edge" && "$cur_edge" != "releases/${OP_EDGE_NAME}" ]]; then
		lk_fail "legacy pointers changed"
		return 1
	fi

	local unit old_ptr
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		old_ptr="$(jq -r --arg u "$unit" '.previous[$u] // ""' "$state_file")"
		host_pointer "${root}/units/${unit}/current" || return 1
		if [[ "$HOST_POINTER_VAL" != "$old_ptr" && "$HOST_POINTER_VAL" != "releases/${OP_VERSION}" ]]; then
			lk_fail "legacy pointers changed"
			return 1
		fi
	done < <(jq -r '.previous | keys[]' "$state_file")

	if [[ "$phase" != "installing" ]]; then
		machine_verify "$host_file" "$OP_RELEASES_JSON" "$OP_EDGE_DIR" || return 1
		machine_check_legacy_installed_state "$host_file" "$OP_RELEASES_JSON" "$OP_EDGE_DIR" "$state_file" || return 1
	fi

	local check_work
	check_work="$(mktemp -d "${TMPDIR:-/tmp}/lk-leg-chk-XXXXXX")"
	if ! machine_restoration_inputs "$host_file" "$root" "$state_file" "$check_work"; then
		rm -rf -- "$check_work"
		return 1
	fi
	rm -rf -- "$check_work"

	# Persist the newly supplied intent before any process is changed.
	local req_rb
	req_rb="$(jq -r '.rollback // false' "$req_file")"
	local tmp_st
	tmp_st="$(mktemp "${TMPDIR:-/tmp}/lk-leg-st-XXXXXX")"
	jq -cS --arg lp "$phase" --argjson rb "$req_rb" '.legacy_recovery = true | .legacy_phase = $lp | .rollback = $rb' "$state_file" >"$tmp_st"
	mv -f -- "$tmp_st" "$state_file"
	machine_record "$root" "$journal" "$state_file" || return 1
	machine_fault "legacy_recovery" || return $?
	machine_restore "$host_file" "$root" "$state_file" || return 1
	machine_fault "legacy_restored" || return $?

	tmp_st="$(mktemp "${TMPDIR:-/tmp}/lk-leg-st-XXXXXX")"
	jq -cS '.phase = "reverted"' "$state_file" >"$tmp_st"
	mv -f -- "$tmp_st" "$state_file"
	machine_record "$root" "$journal" "$state_file" || return 1
	return 0
}

machine_cleanup_failed() {
	# Release a rejected preparation only after its own candidates stop.
	local req_file="$1"
	local host_file="$2"
	local root="$3"
	local journal="$4"
	local host_binding="$5"

	[[ -e "$journal" ]] || return 0
	local failed_file
	failed_file="$(mktemp "${TMPDIR:-/tmp}/lk-fail-j-XXXXXX")"
	if ! host_regular_to_file "$journal" "$failed_file"; then
		rm -f -- "$failed_file"
		return 1
	fi
	local phase
	phase="$(jq -r '.phase // empty' "$failed_file")"
	if [[ "$phase" != "installing" && "$phase" != "prepared" ]]; then
		rm -f -- "$failed_file"
		return 0
	fi
	if ! machine_validate_context "$failed_file" 1 "$req_file" "$host_binding"; then
		rm -f -- "$failed_file"
		return 1
	fi

	host_pointer "${root}/edge/current" || {
		rm -f -- "$failed_file"
		return 1
	}
	local prev_edge
	prev_edge="$(jq -r '.previous_edge // ""' "$failed_file")"
	if [[ "$HOST_POINTER_VAL" != "$prev_edge" ]]; then
		rm -f -- "$failed_file"
		return 0
	fi

	local unit prev_u
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		prev_u="$(jq -r --arg u "$unit" '.previous[$u] // ""' "$failed_file")"
		host_pointer "${root}/units/${unit}/current" || {
			rm -f -- "$failed_file"
			return 1
		}
		if [[ "$HOST_POINTER_VAL" != "$prev_u" ]]; then
			rm -f -- "$failed_file"
			return 0
		fi
	done < <(jq -r '(.previous // {}) | keys[]' "$failed_file")

	# Cleanup failure keeps this nonterminal journal exclusively owned.
	if ! machine_stop_candidates "$host_file" "$root" "$failed_file"; then
		rm -f -- "$failed_file"
		return 1
	fi
	local tmp_st
	tmp_st="$(mktemp "${TMPDIR:-/tmp}/lk-fail-st-XXXXXX")"
	jq -cS '.phase = "reverted"' "$failed_file" >"$tmp_st"
	mv -f -- "$tmp_st" "$failed_file"
	machine_record "$root" "$journal" "$failed_file" || {
		rm -f -- "$failed_file"
		return 1
	}
	rm -f -- "$failed_file"
	return 0
}

machine_check_preserved_routes() {
	# A rollback selects old binaries, never an old unrelated route table.
	local host_file="$1"
	local root="$2"
	local state_file="$3"

	host_pointer "${root}/edge/current" || return 1
	local prev_edge
	prev_edge="$(jq -r '.previous_edge // ""' "$state_file")"
	if [[ "$HOST_POINTER_VAL" != "$prev_edge" ]]; then
		lk_fail "current release changed during preparation"
		return 1
	fi
	local unit prev_u
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		prev_u="$(jq -r --arg u "$unit" '.previous[$u] // ""' "$state_file")"
		host_pointer "${root}/units/${unit}/current" || return 1
		if [[ "$HOST_POINTER_VAL" != "$prev_u" ]]; then
			lk_fail "current release changed during preparation"
			return 1
		fi
	done < <(jq -r '(.previous // {}) | keys[]' "$state_file")

	local prev_cfg_json="null"
	if [[ -n "$prev_edge" ]]; then
		local old="${root}/edge/${prev_edge}"
		local name pin tmp_e actual_e
		while IFS= read -r name && IFS= read -r pin; do
			[[ -n "$name" ]] || continue
			tmp_e="$(mktemp "${TMPDIR:-/tmp}/lk-cpr-e-XXXXXX")"
			if ! host_regular_to_file "${old}/${name}" "$tmp_e"; then
				rm -f -- "$tmp_e"
				lk_fail "previous edge changed during preparation"
				return 1
			fi
			actual_e="$(lk_sha256_file "$tmp_e")"
			rm -f -- "$tmp_e"
			if [[ "$actual_e" != "$pin" ]]; then
				lk_fail "previous edge changed during preparation"
				return 1
			fi
		done < <(jq -r '(.previous_edge_pins // {}) | to_entries[] | .key, .value' "$state_file")

		local tmp_prev
		tmp_prev="$(mktemp "${TMPDIR:-/tmp}/lk-cpr-prev-XXXXXX")"
		host_regular_to_file "${old}/config.json" "$tmp_prev" || {
			rm -f -- "$tmp_prev"
			return 1
		}
		prev_cfg_json="$(cat "$tmp_prev")"
		rm -f -- "$tmp_prev"
	fi

	local replacements="{}"
	local contract release_dir decl_addr eff_addr
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		contract="$(jq -c --arg u "$unit" '.executables[$u]' "$host_file")"
		release_dir="$(jq -r --arg u "$unit" '.[$u]' <<<"$OP_RELEASES_JSON")"
		inst_check "$release_dir" "$contract" || return 1
		decl_addr="$(jq -r '.address' <<<"$contract")"
		eff_addr="$(jq -r '.address' <<<"$INST_EFFECTIVE_JSON")"
		replacements="$(jq -nc --argjson r "$replacements" --arg k "$decl_addr" --arg v "$eff_addr" '$r + {($k): $v}')"
	done < <(jq -r '(.executables // {}) | keys[]' "$host_file")

	local edge_tmpl
	edge_tmpl="$(jq -cS '.edge' "$host_file")"
	inst_render_edge "$edge_tmpl" "$prev_cfg_json" "$replacements" || return 1
	local expected_rendered
	expected_rendered="$(jq -cS '.' <<<"$INST_RENDERED_EDGE_JSON")"

	local tmp_cand_cfg actual_cand_cfg
	tmp_cand_cfg="$(mktemp "${TMPDIR:-/tmp}/lk-cpr-cand-XXXXXX")"
	host_regular_to_file "${OP_EDGE_DIR}/config.json" "$tmp_cand_cfg" || {
		rm -f -- "$tmp_cand_cfg"
		return 1
	}
	actual_cand_cfg="$(cat "$tmp_cand_cfg")"
	rm -f -- "$tmp_cand_cfg"

	if [[ "$actual_cand_cfg" != "$expected_rendered" ]]; then
		lk_fail "candidate changes an unselected route binding"
		return 1
	fi
	return 0
}

machine_begin_installation() {
	# Pin previous release inputs before publishing any installation intent.
	local req_file="$1"
	local host_file="$2"
	local root="$3"
	local journal="$4"
	local state_file="$5"

	local rand_hex tx
	rand_hex="$(openssl rand -hex 16 2>/dev/null || printf '%016x%016x' "$$" "$RANDOM")"
	tx="$(lk_sha256_str "$(jq -nc --arg op "$OP_ID" --arg r "$rand_hex" '[$op, $r]')")"
	OP_EDGE_NAME="$tx"
	OP_EDGE_DIR="${root}/edge/releases/${tx}"

	local previous_map="{}"
	local unit
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		host_pointer "${root}/units/${unit}/current" || return 1
		if [[ -n "$HOST_POINTER_VAL" ]]; then
			previous_map="$(jq -nc --argjson p "$previous_map" --arg u "$unit" --arg v "$HOST_POINTER_VAL" '$p + {($u): $v}')"
		else
			previous_map="$(jq -nc --argjson p "$previous_map" --arg u "$unit" '$p + {($u): null}')"
		fi
	done < <(jq -r 'keys[]' <<<"$OP_RELEASES_JSON")

	host_pointer "${root}/edge/current" || return 1
	local prev_edge_json="null"
	local prev_edge="$HOST_POINTER_VAL"
	if [[ -n "$prev_edge" ]]; then
		prev_edge_json="$(jq -nc --arg v "$prev_edge" '$v')"
	fi

	local pins_file
	pins_file="$(mktemp "${TMPDIR:-/tmp}/lk-prev-pins-XXXXXX")"
	printf '{}' >"$pins_file"
	local prev_procs="{}"

	local target old tmp_tree tmp_req_p
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		target="$(jq -r --arg u "$unit" '.[$u] // empty' <<<"$previous_map")"
		if [[ -n "$target" ]]; then
			old="${root}/units/${unit}/${target}"
			tmp_tree="$(mktemp "${TMPDIR:-/tmp}/lk-ptree-XXXXXX")"
			if ! host_regular_to_file "${old}/inventory.json" "$tmp_tree"; then
				rm -f -- "$tmp_tree" "$pins_file"
				return 1
			fi
			if ! host_inventory "${old}/assets" "$tmp_tree"; then
				rm -f -- "$tmp_tree" "$pins_file"
				return 1
			fi
			local next_pins
			next_pins="$(mktemp "${TMPDIR:-/tmp}/lk-npins-XXXXXX")"
			jq -cS --arg u "$unit" --slurpfile t "$tmp_tree" '. + {($u): $t[0]}' "$pins_file" >"$next_pins"
			mv -f -- "$next_pins" "$pins_file"
			rm -f -- "$tmp_tree"

			if [[ -e "${old}/process-request.json" ]]; then
				tmp_req_p="$(mktemp "${TMPDIR:-/tmp}/lk-preqp-XXXXXX")"
				if ! host_regular_to_file "${old}/process-request.json" "$tmp_req_p"; then
					rm -f -- "$tmp_req_p" "$pins_file"
					return 1
				fi
				local requested_p
				requested_p="$(cat "$tmp_req_p")"
				rm -f -- "$tmp_req_p"
				if ! inst_check "$old" "$requested_p"; then
					rm -f -- "$pins_file"
					return 1
				fi
				prev_procs="$(jq -ncS --argjson pp "$prev_procs" --arg u "$unit" --argjson r "$requested_p" --argjson e "$INST_EFFECTIVE_JSON" \
					'$pp + {($u): {requested: $r, effective: $e}}')"
			else
				if jq -e --arg u "$unit" '(.executables // {}) | has($u)' "$host_file" >/dev/null 2>&1; then
					rm -f -- "$pins_file"
					lk_fail "cannot replace a static unit with an executable in place"
					return 1
				fi
			fi
		fi
	done < <(jq -r 'keys[]' <<<"$previous_map")

	local has_prev_edge_pins=0
	local prev_edge_pins="{}"
	if [[ -n "$prev_edge" ]]; then
		has_prev_edge_pins=1
		local old_edge="${root}/edge/${prev_edge}"
		local fn tmp_f sha_f
		for fn in caddy config.json template.json; do
			if [[ -e "${old_edge}/${fn}" ]]; then
				tmp_f="$(mktemp "${TMPDIR:-/tmp}/lk-pef-XXXXXX")"
				if ! host_regular_to_file "${old_edge}/${fn}" "$tmp_f"; then
					rm -f -- "$tmp_f" "$pins_file"
					return 1
				fi
				sha_f="$(lk_sha256_file "$tmp_f")"
				rm -f -- "$tmp_f"
				prev_edge_pins="$(jq -nc --argjson m "$prev_edge_pins" --arg k "$fn" --arg v "$sha_f" '$m + {($k): $v}')"
			fi
		done
	fi

	local req_rb
	req_rb="$(jq -r '.rollback // false' "$req_file")"
	jq -ncS \
		--arg op "$OP_ID" \
		--arg tx "$tx" \
		--arg bind "$OP_BINDING" \
		--arg ver "$OP_VERSION" \
		--argjson rb "$req_rb" \
		--argjson prev "$previous_map" \
		--argjson prev_edge "$prev_edge_json" \
		--slurpfile prev_pins "$pins_file" \
		--argjson prev_procs "$prev_procs" \
		--argjson has_ep "$has_prev_edge_pins" \
		--argjson ep "$prev_edge_pins" \
		'
		{
			operation: $op,
			transaction: $tx,
			binding: $bind,
			version: $ver,
			phase: "installing",
			rollback: $rb,
			previous: $prev,
			previous_edge: $prev_edge,
			previous_pins: $prev_pins[0],
			previous_processes: $prev_procs
		} + (if $has_ep == 1 then {previous_edge_pins: $ep} else {} end)
		' >"$state_file"
	rm -f -- "$pins_file"

	machine_record "$root" "$journal" "$state_file" || return 1
	machine_fault "installing" || return $?
	return 0
}

machine_install_release() {
	# Copy one unit privately; an existing version must match its exact inputs.
	local req_file="$1"
	local host_file="$2"
	local unit="$3"
	local target="$4"
	local excluded_file="$5"

	if [[ -e "$target" ]]; then
		machine_verify_release "$host_file" "$unit" "$target" || return 1
		if jq -e --arg u "$unit" '(.executables // {}) | has($u)' "$host_file" >/dev/null 2>&1; then
			local contract
			contract="$(jq -c --arg u "$unit" '.executables[$u]' "$host_file")"
			inst_check "$target" "$contract" || return 1
			local eff_addr tmp_ex
			eff_addr="$(jq -r '.address' <<<"$INST_EFFECTIVE_JSON")"
			tmp_ex="$(mktemp "${TMPDIR:-/tmp}/lk-ex-XXXXXX")"
			jq -c --arg a "$eff_addr" '. + [$a] | unique' "$excluded_file" >"$tmp_ex"
			mv -f -- "$tmp_ex" "$excluded_file"
		fi
		return 0
	fi

	if [[ "$(jq -r '.rollback // false' "$req_file")" == "true" ]]; then
		lk_fail "rollback release is not installed"
		return 1
	fi

	local parent="${target%/*}"
	local temporary
	temporary="$(mktemp -d "${parent}/.stage-XXXXXX")"
	chmod 700 "$temporary"
	local assets="${temporary}/assets"
	mkdir "$assets"
	chmod 755 "$assets"

	# Validate modes and stream directories + files in one batch (handles 10,000+ files cleanly).
	local stage_err=""
	local unit_tree_file="${temporary}/.expected-tree.json"
	jq -cS --arg u "$unit" '.units[$u]' "$host_file" >"$unit_tree_file"

	# Create declared directories first (sorted by path).
	local rel_dir
	while IFS= read -r rel_dir; do
		[[ -n "$rel_dir" ]] || continue
		mkdir -p -- "${assets}/${rel_dir}" || {
			rm -rf -- "$temporary"
			lk_fail "failed to create asset directory"
			return 1
		}
		chmod 755 "${assets}/${rel_dir}" || {
			rm -rf -- "$temporary"
			lk_fail "failed to chmod asset directory"
			return 1
		}
	done < <(jq -r 'to_entries | sort_by(.key)[] | select(.value.kind == "directory") | .key' "$unit_tree_file")

	# Decode all regular files in a single pass with strict base64, mode == 0644, and exact size checks.
	# shellcheck disable=SC2016
	if ! stage_err="$(
		jq -j --arg u "$unit" --slurpfile req "$req_file" '
			to_entries | sort_by(.key)[]
			| select(.value.kind != "directory")
			| ($u + "/" + .key) as $fk
			| (if .value.mode != 420 then
				error("copied bytes differ")
			  elif (($req[0].files // {}) | has($fk) | not) then
				error("copied bytes differ")
			  else
				(.key, "\u0000", (.value.size | tostring), "\u0000", $req[0].files[$fk], "\u0000")
			  end)
		' "$unit_tree_file" 2>/dev/null | perl -e '
			use strict;
			use warnings;
			my ($assets) = @ARGV;
			local $/ = "\0";
			my %b64map;
			my @alphabet = ("A".."Z", "a".."z", "0".."9", "+", "/");
			for my $i (0..63) { $b64map{$alphabet[$i]} = $i; }
			while (defined(my $rel = <STDIN>)) {
				chomp $rel;
				my $size_str = <STDIN>;
				my $b64 = <STDIN>;
				if (!defined($size_str) || !defined($b64)) {
					print "copied bytes differ\n";
					exit 2;
				}
				chomp $size_str;
				chomp $b64;
				$b64 =~ tr/\r\n//d;
				if ((length($b64) % 4) != 0 || $b64 !~ /\A[A-Za-z0-9+\/]*={0,2}\z/) {
					print "copied bytes differ\n";
					exit 2;
				}
				my $pad = 0;
				if ($b64 =~ s/(={1,2})\z//) {
					$pad = length($1);
				}
				my $raw = "";
				if (length($b64) > 0) {
					my $bits = "";
					for my $ch (split //, $b64) {
						$bits .= sprintf("%06b", $b64map{$ch});
					}
					if ($pad == 1) {
						$bits = substr($bits, 0, length($bits) - 2);
					} elsif ($pad == 2) {
						$bits = substr($bits, 0, length($bits) - 4);
					}
					$raw = pack("B*", $bits);
				}
				if (length($raw) != int($size_str)) {
					print "copied bytes differ\n";
					exit 2;
				}
				my $dest = "$assets/$rel";
				open my $out, ">:raw", $dest or do {
					print "copied bytes differ\n";
					exit 2;
				};
				print $out $raw;
				close $out;
				chmod 0644, $dest or do {
					print "copied bytes differ\n";
					exit 2;
				};
			}
			exit 0;
		' "$assets"
	)"; then
		rm -rf -- "$temporary"
		lk_fail "${stage_err:-copied bytes differ}"
		return 1
	fi

	if ! host_inventory "$assets" "$unit_tree_file"; then
		rm -rf -- "$temporary"
		return 1
	fi
	if ! host_atomic_str "${temporary}/inventory.json" "$(cat "$unit_tree_file")" "600"; then
		rm -rf -- "$temporary"
		return 1
	fi
	rm -f -- "$unit_tree_file"

	if jq -e --arg u "$unit" '(.executables // {}) | has($u)' "$host_file" >/dev/null 2>&1; then
		local contract payload_b64 excluded_json
		contract="$(jq -c --arg u "$unit" '.executables[$u]' "$host_file")"
		payload_b64="$(jq -r --arg u "$unit" '.backends[$u] // empty' "$req_file")"
		excluded_json="$(cat "$excluded_file")"
		if ! inst_install "$temporary" "$contract" "$payload_b64" "$excluded_json"; then
			rm -rf -- "$temporary"
			return 1
		fi
		local eff_addr tmp_ex
		eff_addr="$(jq -r '.address' <<<"$INST_EFFECTIVE_JSON")"
		tmp_ex="$(mktemp "${TMPDIR:-/tmp}/lk-ex-XXXXXX")"
		jq -c --arg a "$eff_addr" '. + [$a] | unique' "$excluded_file" >"$tmp_ex"
		mv -f -- "$tmp_ex" "$excluded_file"
	fi

	# Receipts stay root-only; public data must be traversable by Caddy.
	chmod 755 "$temporary"
	mv -- "$temporary" "$target" || {
		rm -rf -- "$temporary"
		lk_fail "failed to finalize release directory"
		return 1
	}
	machine_fault "installed:${unit}" || return $?
	return 0
}

machine_install_edge() {
	# Keep shared route policy unchanged while materializing selected addresses.
	local req_file="$1"
	local host_file="$2"
	local root="$3"
	local state_file="$4"

	local parent="${OP_EDGE_DIR%/*}"
	local temporary
	temporary="$(mktemp -d "${parent}/.stage-XXXXXX")"

	if jq -e '.edge != null' "$host_file" >/dev/null 2>&1; then
		local caddy_b64 tmp_caddy actual_sha expected_sha
		caddy_b64="$(jq -r '.caddy // empty' "$req_file")"
		tmp_caddy="${temporary}/.caddy-tmp"
		if ! lk_b64_decode_file "$caddy_b64" "$tmp_caddy"; then
			rm -rf -- "$temporary"
			lk_fail "Caddy bytes differ"
			return 1
		fi
		actual_sha="$(lk_sha256_file "$tmp_caddy")"
		expected_sha="$(jq -r '.caddy_sha256 // empty' "$host_file")"
		if [[ "$actual_sha" != "$expected_sha" ]]; then
			rm -rf -- "$temporary"
			lk_fail "Caddy bytes differ"
			return 1
		fi
		if ! host_atomic_file "${temporary}/caddy" "$tmp_caddy" "755"; then
			rm -rf -- "$temporary"
			return 1
		fi
		rm -f -- "$tmp_caddy"
	fi

	local prev_edge prev_cfg_json="null"
	prev_edge="$(jq -r '.previous_edge // empty' "$state_file")"
	if [[ -n "$prev_edge" ]]; then
		local tmp_prev="${temporary}/.prev-cfg"
		if ! host_regular_to_file "${root}/edge/${prev_edge}/config.json" "$tmp_prev"; then
			rm -rf -- "$temporary"
			return 1
		fi
		prev_cfg_json="$(cat "$tmp_prev")"
		rm -f -- "$tmp_prev"
	fi

	local replacements="{}"
	local unit contract release_dir decl_addr eff_addr
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		contract="$(jq -c --arg u "$unit" '.executables[$u]' "$host_file")"
		release_dir="$(jq -r --arg u "$unit" '.[$u]' <<<"$OP_RELEASES_JSON")"
		if ! inst_check "$release_dir" "$contract"; then
			rm -rf -- "$temporary"
			return 1
		fi
		decl_addr="$(jq -r '.address' <<<"$contract")"
		eff_addr="$(jq -r '.address' <<<"$INST_EFFECTIVE_JSON")"
		replacements="$(jq -nc --argjson r "$replacements" --arg k "$decl_addr" --arg v "$eff_addr" '$r + {($k): $v}')"
	done < <(jq -r '(.executables // {}) | keys[]' "$host_file")

	local edge_tmpl
	edge_tmpl="$(jq -cS '.edge' "$host_file")"
	if ! inst_render_edge "$edge_tmpl" "$prev_cfg_json" "$replacements"; then
		rm -rf -- "$temporary"
		return 1
	fi
	host_atomic_str "${temporary}/config.json" "$(jq -cS '.' <<<"$INST_RENDERED_EDGE_JSON")" "644" || {
		rm -rf -- "$temporary"
		return 1
	}
	host_atomic_str "${temporary}/template.json" "$edge_tmpl" "644" || {
		rm -rf -- "$temporary"
		return 1
	}
	chmod 755 "$temporary"
	mv -- "$temporary" "$OP_EDGE_DIR" || {
		rm -rf -- "$temporary"
		lk_fail "failed to finalize edge directory"
		return 1
	}
	return 0
}

machine_finish_preparation() {
	# Pin derived inputs before starting candidates or reporting preparation.
	local host_file="$1"
	local root="$2"
	local journal="$3"
	local state_file="$4"

	host_pointer "${root}/edge/current" || return 1
	if [[ -n "$HOST_POINTER_VAL" ]]; then
		machine_check_template "$host_file" "${root}/edge/${HOST_POINTER_VAL}" || return 1
	fi
	machine_verify "$host_file" "$OP_RELEASES_JSON" "$OP_EDGE_DIR" || return 1

	if ! jq -e 'has("installed_processes")' "$state_file" >/dev/null 2>&1; then
		local installed_procs="{}"
		local unit release_dir contract
		while IFS= read -r unit; do
			[[ -n "$unit" ]] || continue
			release_dir="$(jq -r --arg u "$unit" '.[$u]' <<<"$OP_RELEASES_JSON")"
			contract="$(jq -c --arg u "$unit" '.executables[$u]' "$host_file")"
			inst_check "$release_dir" "$contract" || return 1
			installed_procs="$(jq -ncS --argjson ip "$installed_procs" --arg u "$unit" --argjson v "$INST_EFFECTIVE_JSON" '$ip + {($u): $v}')"
		done < <(jq -r '(.executables // {}) | keys[]' "$host_file")

		local tmp_cfg rendered_sha tmp_st
		tmp_cfg="$(mktemp "${TMPDIR:-/tmp}/lk-fp-cfg-XXXXXX")"
		host_regular_to_file "${OP_EDGE_DIR}/config.json" "$tmp_cfg" || {
			rm -f -- "$tmp_cfg"
			return 1
		}
		rendered_sha="$(lk_sha256_file "$tmp_cfg")"
		rm -f -- "$tmp_cfg"

		tmp_st="$(mktemp "${TMPDIR:-/tmp}/lk-fp-st-XXXXXX")"
		jq -cS --argjson ip "$installed_procs" --arg sha "$rendered_sha" \
			'.installed_processes = $ip | .rendered_edge_sha256 = $sha' "$state_file" >"$tmp_st"
		mv -f -- "$tmp_st" "$state_file"
		machine_record "$root" "$journal" "$state_file" || return 1
	fi

	machine_check_installed_state "$host_file" "$OP_RELEASES_JSON" "$OP_EDGE_DIR" "$state_file" || return 1

	if [[ "$(jq -r '.phase' "$state_file")" != "complete" ]]; then
		machine_check_preserved_routes "$host_file" "$root" "$state_file" || return 1
	fi

	local host_meta
	host_meta="$(jq -c '{executables: (.executables // {})} + (if has("unit_order") then {unit_order: .unit_order} else {} end)' "$host_file")"
	inst_start_all "$host_meta" "$OP_RELEASES_JSON" || return 1

	local tmp_st
	tmp_st="$(mktemp "${TMPDIR:-/tmp}/lk-fp-obs-XXXXXX")"
	jq -cS --argjson obs "$INST_OBSERVATIONS_JSON" '.observations = $obs' "$state_file" >"$tmp_st"
	mv -f -- "$tmp_st" "$state_file"
	machine_record "$root" "$journal" "$state_file" || return 1
	machine_fault "candidates_started" || return $?

	runtime_candidate "$host_file" "$OP_EDGE_DIR" "$OP_RELEASES_JSON" || return 1

	if [[ "$(jq -r '.operation' "$state_file")" == "$OP_ID" && "$(jq -r '.phase' "$state_file")" == "complete" ]]; then
		return 0
	fi
	tmp_st="$(mktemp "${TMPDIR:-/tmp}/lk-fp-ph-XXXXXX")"
	jq -cS '.phase = "prepared"' "$state_file" >"$tmp_st"
	mv -f -- "$tmp_st" "$state_file"
	machine_record "$root" "$journal" "$state_file" || return 1
	machine_fault "prepared" || return $?
	return 0
}

machine_prepare() {
	local req_file="$1"
	local host_file="$2"
	local root="$3"
	local journal="$4"
	local state_file="$5"
	local has_state="$6"

	# Permanent conflicts must not reserve an operation that cannot ever complete.
	local unit target
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		target="$(jq -r --arg u "$unit" '.[$u]' <<<"$OP_RELEASES_JSON")"
		if [[ -e "$target" ]]; then
			local tmp_inv exp_inv
			tmp_inv="$(mktemp "${TMPDIR:-/tmp}/lk-pr-inv-XXXXXX")"
			exp_inv="$(mktemp "${TMPDIR:-/tmp}/lk-pr-exp-XXXXXX")"
			if ! host_regular_to_file "${target}/inventory.json" "$tmp_inv"; then
				rm -f -- "$tmp_inv" "$exp_inv"
				return 1
			fi
			jq -cS --arg u "$unit" '.units[$u]' "$host_file" >"$exp_inv"
			local a_inv e_inv
			a_inv="$(cat "$tmp_inv")"
			e_inv="$(cat "$exp_inv")"
			rm -f -- "$tmp_inv" "$exp_inv"
			if [[ "$a_inv" != "$e_inv" ]]; then
				lk_fail "release identifier already names different bytes"
				return 1
			fi
			machine_verify_release "$host_file" "$unit" "$target" || return 1
		else
			if [[ "$(jq -r '.rollback // false' "$req_file")" == "true" ]]; then
				lk_fail "rollback release is not installed"
				return 1
			fi
		fi
	done < <(jq -r 'keys[]' <<<"$OP_RELEASES_JSON")

	host_pointer "${root}/edge/current" || return 1
	if [[ -n "$HOST_POINTER_VAL" ]]; then
		machine_check_template "$host_file" "${root}/edge/${HOST_POINTER_VAL}" || return 1
	fi

	if [[ "$has_state" == "1" ]] && [[ "$(jq -r '.operation // empty' "$state_file")" == "$OP_ID" ]]; then
		local st_phase
		st_phase="$(jq -r '.phase // empty' "$state_file")"
		if [[ "$st_phase" != "complete" && "$st_phase" != "reverted" && "$st_phase" != "prepared" ]]; then
			if [[ "$st_phase" != "installing" ]]; then
				machine_restore "$host_file" "$root" "$state_file" || return 1
			fi
			local tmp_st
			tmp_st="$(mktemp "${TMPDIR:-/tmp}/lk-pr-rev-XXXXXX")"
			jq -cS '.phase = "reverted"' "$state_file" >"$tmp_st"
			mv -f -- "$tmp_st" "$state_file"
			machine_record "$root" "$journal" "$state_file" || return 1
		fi
	fi

	local reuse_existing=0
	if [[ "$has_state" == "1" ]] && [[ "$(jq -r '.operation // empty' "$state_file")" == "$OP_ID" ]]; then
		local ph
		ph="$(jq -r '.phase // empty' "$state_file")"
		if [[ "$ph" == "complete" || "$ph" == "prepared" ]]; then
			reuse_existing=1
		fi
	fi
	if [[ "$reuse_existing" -ne 1 ]]; then
		machine_begin_installation "$req_file" "$host_file" "$root" "$journal" "$state_file" || return $?
	fi

	local excluded_file
	excluded_file="$(mktemp "${TMPDIR:-/tmp}/lk-excl-XXXXXX")"
	jq -c '[(.previous_processes // {})[] | .effective.address]' "$state_file" >"$excluded_file"

	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		target="$(jq -r --arg u "$unit" '.[$u]' <<<"$OP_RELEASES_JSON")"
		local irc=0
		machine_install_release "$req_file" "$host_file" "$unit" "$target" "$excluded_file" || irc=$?
		if [[ "$irc" -ne 0 ]]; then
			rm -f -- "$excluded_file"
			return "$irc"
		fi
	done < <(jq -r 'keys[]' <<<"$OP_RELEASES_JSON")
	rm -f -- "$excluded_file"

	if [[ ! -e "$OP_EDGE_DIR" ]]; then
		machine_install_edge "$req_file" "$host_file" "$root" "$state_file" || return 1
	fi

	machine_finish_preparation "$host_file" "$root" "$journal" "$state_file" || return $?
	return 0
}

machine_promote_body() {
	local host_file="$1"
	local root="$2"
	local journal="$3"
	local state_file="$4"

	local unit
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		host_switch "${root}/units/${unit}/current" "releases/${OP_VERSION}" || return 1
		machine_fault "switched:${unit}" || return $?
	done < <(jq -r 'keys[]' <<<"$OP_RELEASES_JSON")

	local tmp_st
	tmp_st="$(mktemp "${TMPDIR:-/tmp}/lk-prom-st-XXXXXX")"
	jq -cS '.phase = "units_promoted"' "$state_file" >"$tmp_st"
	mv -f -- "$tmp_st" "$state_file"
	machine_record "$root" "$journal" "$state_file" || return 1

	machine_fault "before_edge" || return $?
	host_switch "${root}/edge/current" "releases/${OP_EDGE_NAME}" || return 1
	machine_fault "after_edge" || return $?
	runtime_restart "$host_file" || return 1
	machine_fault "after_restart" || return $?
	runtime_active "$host_file" "$OP_RELEASES_JSON" || return 1

	local host_meta
	host_meta="$(jq -c '{executables: (.executables // {})} + (if has("unit_order") then {unit_order: .unit_order} else {} end)' "$host_file")"
	inst_observe_all "$host_meta" "$OP_RELEASES_JSON" 1 || return 1

	tmp_st="$(mktemp "${TMPDIR:-/tmp}/lk-prom-obs-XXXXXX")"
	jq -cS --argjson obs "$INST_OBSERVATIONS_JSON" '.observations = $obs' "$state_file" >"$tmp_st"
	mv -f -- "$tmp_st" "$state_file"

	runtime_preflight "$host_file" || return 1
	machine_verify "$host_file" "$OP_RELEASES_JSON" "$OP_EDGE_DIR" || return 1
	machine_check_installed_state "$host_file" "$OP_RELEASES_JSON" "$OP_EDGE_DIR" "$state_file" || return 1

	tmp_st="$(mktemp "${TMPDIR:-/tmp}/lk-prom-ret-XXXXXX")"
	jq -cS '.phase = "retiring"' "$state_file" >"$tmp_st"
	mv -f -- "$tmp_st" "$state_file"
	machine_record "$root" "$journal" "$state_file" || return 1
	machine_fault "before_retirement" || return $?
	machine_retire_previous "$root" "$state_file" || return 1
	machine_fault "after_retirement" || return $?

	tmp_st="$(mktemp "${TMPDIR:-/tmp}/lk-prom-done-XXXXXX")"
	jq -cS '.phase = "complete"' "$state_file" >"$tmp_st"
	mv -f -- "$tmp_st" "$state_file"
	machine_record "$root" "$journal" "$state_file" || return 1
	machine_fault "complete" || return $?

	# Per-unit journals are derived from the committed host journal.
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		host_atomic_file "${root}/units/${unit}/journal.json" "$state_file" "600" || return 1
	done < <(jq -r 'keys[]' <<<"$OP_RELEASES_JSON")
	return 0
}

machine_promote() {
	local host_file="$1"
	local root="$2"
	local journal="$3"
	local state_file="$4"

	local tmp_st
	tmp_st="$(mktemp "${TMPDIR:-/tmp}/lk-prom-begin-XXXXXX")"
	jq -cS '.phase = "promoting"' "$state_file" >"$tmp_st"
	mv -f -- "$tmp_st" "$state_file"
	machine_record "$root" "$journal" "$state_file" || return 1
	machine_fault "before_units" || return $?

	local rc=0
	machine_promote_body "$host_file" "$root" "$journal" "$state_file" || rc=$?
	if [[ "$rc" -ne 0 ]]; then
		if [[ "$rc" -ne 99 ]]; then
			local saved_err="$LK_ERR"
			if ! machine_restore "$host_file" "$root" "$state_file"; then
				return 1
			fi
			tmp_st="$(mktemp "${TMPDIR:-/tmp}/lk-prom-rev-XXXXXX")"
			jq -cS '.phase = "reverted"' "$state_file" >"$tmp_st"
			mv -f -- "$tmp_st" "$state_file"
			machine_record "$root" "$journal" "$state_file" || return 1
			LK_ERR="$saved_err"
		fi
		return "$rc"
	fi
	return 0
}

machine_activate() {
	local req_file="$1"
	local host_file="$2"
	local root="$3"
	local journal="$4"
	local state_file="$5"
	local has_state="$6"

	if [[ "$has_state" != "1" ]] ||
		[[ "$(jq -r '.action' "$req_file")" != "activate" ]] ||
		[[ "$(jq -r '.operation // empty' "$state_file")" != "$OP_ID" ]] ||
		[[ "$(jq -r '.binding // empty' "$state_file")" != "$OP_BINDING" ]]; then
		lk_fail "no matching prepared operation"
		return 1
	fi

	machine_verify "$host_file" "$OP_RELEASES_JSON" "$OP_EDGE_DIR" || return 1
	machine_check_installed_state "$host_file" "$OP_RELEASES_JSON" "$OP_EDGE_DIR" "$state_file" || return 1

	local st_phase
	st_phase="$(jq -r '.phase' "$state_file")"
	local host_meta
	host_meta="$(jq -c '{executables: (.executables // {})} + (if has("unit_order") then {unit_order: .unit_order} else {} end)' "$host_file")"

	if [[ "$st_phase" == "complete" ]]; then
		local unit
		while IFS= read -r unit; do
			[[ -n "$unit" ]] || continue
			host_pointer "${root}/units/${unit}/current" || return 1
			if [[ "$HOST_POINTER_VAL" != "releases/${OP_VERSION}" ]]; then
				lk_fail "completed pointers differ"
				return 1
			fi
		done < <(jq -r 'keys[]' <<<"$OP_RELEASES_JSON")
		host_pointer "${root}/edge/current" || return 1
		if [[ "$HOST_POINTER_VAL" != "releases/${OP_EDGE_NAME}" ]]; then
			lk_fail "completed pointers differ"
			return 1
		fi
		runtime_candidate "$host_file" "$OP_EDGE_DIR" "$OP_RELEASES_JSON" || return 1
		inst_observe_all "$host_meta" "$OP_RELEASES_JSON" 1 || return 1
		local tmp_st
		tmp_st="$(mktemp "${TMPDIR:-/tmp}/lk-act-obs-XXXXXX")"
		jq -cS --argjson obs "$INST_OBSERVATIONS_JSON" '.observations = $obs' "$state_file" >"$tmp_st"
		mv -f -- "$tmp_st" "$state_file"
		runtime_active "$host_file" "$OP_RELEASES_JSON" || return 1
		machine_retire_previous "$root" "$state_file" || return 1
		machine_record "$root" "$journal" "$state_file" || return 1
		return 0
	fi

	if [[ "$st_phase" != "prepared" ]]; then
		machine_restore "$host_file" "$root" "$state_file" || return 1
		local tmp_st
		tmp_st="$(mktemp "${TMPDIR:-/tmp}/lk-act-rev-XXXXXX")"
		jq -cS '.phase = "reverted"' "$state_file" >"$tmp_st"
		mv -f -- "$tmp_st" "$state_file"
		machine_record "$root" "$journal" "$state_file" || return 1
		return 0
	fi

	machine_check_preserved_routes "$host_file" "$root" "$state_file" || return 1
	inst_start_all "$host_meta" "$OP_RELEASES_JSON" || return 1
	local tmp_st
	tmp_st="$(mktemp "${TMPDIR:-/tmp}/lk-act-s-XXXXXX")"
	jq -cS --argjson obs "$INST_OBSERVATIONS_JSON" '.observations = $obs' "$state_file" >"$tmp_st"
	mv -f -- "$tmp_st" "$state_file"

	runtime_candidate "$host_file" "$OP_EDGE_DIR" "$OP_RELEASES_JSON" || return 1
	machine_verify "$host_file" "$OP_RELEASES_JSON" "$OP_EDGE_DIR" || return 1
	machine_check_preserved_routes "$host_file" "$root" "$state_file" || return 1
	runtime_preflight "$host_file" || return 1

	machine_promote "$host_file" "$root" "$journal" "$state_file" || return $?
	return 0
}

machine_operation() {
	local req_file="$1"
	local host_file="$2"
	local root="$3"
	local journal="$4"
	local state_file="$5"
	local has_state="$6"
	local host_binding="$7"

	machine_setup_op "$req_file" "$host_file" "$root" "$state_file" "$has_state" "$host_binding" || return 1
	if [[ "$(jq -r '.action' "$req_file")" == "prepare" ]]; then
		machine_prepare "$req_file" "$host_file" "$root" "$journal" "$state_file" "$has_state" || return $?
	else
		machine_activate "$req_file" "$host_file" "$root" "$journal" "$state_file" "$has_state" || return $?
	fi
	return 0
}

machine_locked() {
	# A context must own the journal before it can enter failure cleanup.
	local req_file="$1"
	local host_file="$2"
	local root="$3"
	local host_binding="$4"
	local out_state_file="$5"

	local journal="${root}/journal.json"
	local has_state=0
	if [[ -e "$journal" || -L "$journal" ]]; then
		host_regular_to_file "$journal" "$out_state_file" || return 1
		has_state=1
	fi

	local action
	action="$(jq -r '.action' "$req_file")"
	if [[ "$action" == "status" ]]; then
		if [[ "$(jq -r '.recovery // false' "$req_file")" == "true" ]]; then
			machine_validate_context "$out_state_file" "$has_state" "$req_file" "$host_binding" || return 1
		fi
		local current_map="{}"
		local unit
		while IFS= read -r unit; do
			[[ -n "$unit" ]] || continue
			host_pointer "${root}/units/${unit}/current" || return 1
			if [[ -n "$HOST_POINTER_VAL" ]]; then
				current_map="$(jq -nc --argjson m "$current_map" --arg u "$unit" --arg v "$HOST_POINTER_VAL" '$m + {($u): $v}')"
			else
				current_map="$(jq -nc --argjson m "$current_map" --arg u "$unit" '$m + {($u): null}')"
			fi
		done < <(jq -r '.units | keys[]' "$host_file")

		local res_tmp
		res_tmp="$(mktemp "${TMPDIR:-/tmp}/lk-stat-res-XXXXXX")"
		if [[ "$has_state" == "1" ]]; then
			jq -nc --slurpfile j "$out_state_file" --argjson cur "$current_map" \
				'{journal: $j[0], current: $cur, runtime: "not_observed"}' >"$res_tmp"
		else
			jq -nc --argjson cur "$current_map" \
				'{journal: null, current: $cur, runtime: "not_observed"}' >"$res_tmp"
		fi
		mv -f -- "$res_tmp" "$out_state_file"
		return 0
	fi

	machine_validate_context "$out_state_file" "$has_state" "$req_file" "$host_binding" || return 1

	local legacy=0
	if machine_is_legacy_context "$out_state_file" "$has_state"; then
		legacy=1
		machine_recover_legacy "$req_file" "$host_file" "$root" "$journal" "$out_state_file" "$host_binding" || return $?
		has_state=1
	fi

	local rc=0
	if [[ "$legacy" -eq 1 && "$action" == "activate" ]]; then
		# Activation must not reuse the old operation's route table.
		local op_id edge_legacy tmp_caddy caddy_sha expected_sha caddy_b64 prep_req
		op_id="$(jq -r '.operation' "$req_file")"
		edge_legacy="${root}/edge/releases/${op_id}"
		tmp_caddy="$(mktemp "${TMPDIR:-/tmp}/lk-leg-cad-XXXXXX")"
		if host_regular_to_file "${edge_legacy}/caddy" "$tmp_caddy"; then
			caddy_sha="$(lk_sha256_file "$tmp_caddy")"
			expected_sha="$(jq -r '.caddy_sha256 // empty' "$host_file")"
			if [[ "$caddy_sha" != "$expected_sha" ]]; then
				rm -f -- "$tmp_caddy"
				lk_fail "legacy Caddy changed"
				rc=1
			else
				caddy_b64="$(lk_b64_encode_file "$tmp_caddy")"
				rm -f -- "$tmp_caddy"
				prep_req="$(mktemp "${TMPDIR:-/tmp}/lk-leg-prep-XXXXXX")"
				jq -c --arg cad "$caddy_b64" '.action = "prepare" | .caddy = $cad' "$req_file" >"$prep_req"
				machine_operation "$prep_req" "$host_file" "$root" "$journal" "$out_state_file" "$has_state" "$host_binding" || rc=$?
				rm -f -- "$prep_req"
				if [[ "$rc" -eq 0 ]]; then
					host_regular_to_file "$journal" "$out_state_file" || rc=$?
				fi
			fi
		else
			rm -f -- "$tmp_caddy"
			rc=1
		fi
	fi

	if [[ "$rc" -eq 0 ]]; then
		machine_operation "$req_file" "$host_file" "$root" "$journal" "$out_state_file" "$has_state" "$host_binding" || rc=$?
	fi

	if [[ "$rc" -ne 0 ]]; then
		if [[ "$rc" -ne 99 ]]; then
			local saved_err="$LK_ERR"
			machine_cleanup_failed "$req_file" "$host_file" "$root" "$journal" "$host_binding" || true
			LK_ERR="$saved_err"
		fi
		return "$rc"
	fi
	return 0
}

machine_run_file() {
	local req_file="$1"
	LK_ERR=""
	HOST_RESULT_JSON=""

	local work_dir
	work_dir="$(mktemp -d "${TMPDIR:-/tmp}/lk-mrun-XXXXXX")"
	local host_file="${work_dir}/host.json"
	if ! jq -cS '.host' "$req_file" >"$host_file" 2>/dev/null; then
		rm -rf -- "$work_dir"
		lk_fail "invalid host declaration"
		return 1
	fi
	# Strip trailing newline from host_file so lk_sha256_file matches canonical bytes.
	local host_binding
	host_binding="$(jq -cS '.' "$host_file" | tr -d '\n' | (sha256sum 2>/dev/null || shasum -a 256) | awk '{print $1}')"

	if ! machine_validate_request "$req_file" "$host_file"; then
		rm -rf -- "$work_dir"
		return 1
	fi

	local action root
	action="$(jq -r '.action' "$req_file")"
	root="$(jq -r '.root' "$host_file")"

	if [[ "$action" == "status" && ! -e "$root" ]]; then
		rm -rf -- "$work_dir"
		HOST_RESULT_JSON='{"state":"absent","runtime":"not_observed"}'
		return 0
	fi

	if [[ "$action" != "status" ]]; then
		if [[ "$(jq -r '.recovery // false' "$req_file")" == "true" && ! -e "$root" ]]; then
			rm -rf -- "$work_dir"
			lk_fail "no historical operation to recover"
			return 1
		fi
		if ! runtime_preflight "$host_file"; then
			rm -rf -- "$work_dir"
			return 1
		fi
	fi

	local create_root=0
	[[ "$action" != "status" ]] && create_root=1
	if ! host_safe_directory "$root" "$create_root" "755"; then
		rm -rf -- "$work_dir"
		return 1
	fi

	local lock_path="${root}/operation.lock"
	if [[ -L "$lock_path" ]]; then
		rm -rf -- "$work_dir"
		lk_fail "unsafe operation lock"
		return 1
	fi
	if [[ ! -e "$lock_path" ]]; then
		(
			umask 077
			: >"$lock_path"
		)
	fi
	if ! lk_lstat_fields "$lock_path" || [[ "$ST_KIND" != "file" || "$ST_NLINK" != "1" ]]; then
		rm -rf -- "$work_dir"
		lk_fail "unsafe operation lock"
		return 1
	fi

	local out_state="${work_dir}/result.json"
	local rc=0

	if command -v flock >/dev/null 2>&1; then
		exec 9>>"$lock_path"
		if ! flock -n 9; then
			exec 9>&-
			rm -rf -- "$work_dir"
			lk_fail "operation lock is already held"
			return 1
		fi
		machine_locked "$req_file" "$host_file" "$root" "$host_binding" "$out_state" || rc=$?
		exec 9>&-
	else
		# macOS fallback using real OS flock(2) held by a background perl process.
		# Avoid holding an extra open FD in the parent shell so child processes
		# cannot inherit it and deadlock wait() on unlock.
		local lock_ready="${work_dir}/lock.ready"
		mkfifo "$lock_ready"
		perl -MFcntl=:flock -e '
			$| = 1;
			open my $fh, "+>>", $ARGV[0] or exit 2;
			flock($fh, LOCK_EX | LOCK_NB) or exit 75;
			print "OK\n";
			close STDOUT;
			$SIG{TERM} = sub { exit 0 };
			while (1) {
				select(undef, undef, undef, 0.25);
				exit 0 if getppid() == 1;
			}
		' "$lock_path" </dev/null >"$lock_ready" 2>/dev/null &
		local lock_pid=$!
		local lock_line=""
		IFS= read -r lock_line <"$lock_ready" || true
		if [[ "$lock_line" != "OK" ]]; then
			kill "$lock_pid" 2>/dev/null || true
			wait "$lock_pid" 2>/dev/null || true
			rm -rf -- "$work_dir"
			lk_fail "operation lock is already held"
			return 1
		fi
		machine_locked "$req_file" "$host_file" "$root" "$host_binding" "$out_state" || rc=$?
		kill "$lock_pid" 2>/dev/null || true
		wait "$lock_pid" 2>/dev/null || true
	fi

	if [[ "$rc" -ne 0 ]]; then
		rm -rf -- "$work_dir"
		return "$rc"
	fi

	HOST_RESULT_JSON="$(machine_public_result_file "$out_state")"
	rm -rf -- "$work_dir"
	return 0
}

machine_run() {
	local req_json="$1"
	local tmp_req
	tmp_req="$(mktemp "${TMPDIR:-/tmp}/lk-req-in-XXXXXX")"
	printf '%s' "$req_json" >"$tmp_req"
	local rc=0
	machine_run_file "$tmp_req" || rc=$?
	rm -f -- "$tmp_req"
	return "$rc"
}

host_main() {
	set -euo pipefail
	local tmp_in
	tmp_in="$(mktemp "${TMPDIR:-/tmp}/lk-host-in-XXXXXX")"
	chmod 600 "$tmp_in"
	# Bound input at 96 MiB + 1 byte.
	head -c 100663297 >"$tmp_in"
	local in_size
	in_size="$(wc -c <"$tmp_in" | tr -d '[:space:]')"
	if [[ "$in_size" -gt 100663296 ]]; then
		rm -f -- "$tmp_in"
		printf '{"error":"host operation failed; retained journal requires inspection"}\n'
		exit 1
	fi
	if machine_run_file "$tmp_in"; then
		rm -f -- "$tmp_in"
		printf '%s\n' "$HOST_RESULT_JSON"
		exit 0
	fi
	rm -f -- "$tmp_in"
	printf '{"error":"host operation failed; retained journal requires inspection"}\n'
	exit 1
}

if [[ "${LK_GRAPH_HOST_LIB_ONLY:-0}" != "1" ]]; then
	host_main
fi
