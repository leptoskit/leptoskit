#!/usr/bin/env bash
# Bounded SSH transport. No user SSH config, agent forwarding or raw errors.

set -euo pipefail

TRANSPORT_ERR=""
# shellcheck disable=SC2034
TRANSPORT_OUT_FILE=""

transport_fail() {
	# shellcheck disable=SC2034
	TRANSPORT_ERR="$1"
	return 1
}

transport_file_mode() {
	stat -c '%a' -- "$1" 2>/dev/null || stat -f '%Lp' -- "$1" 2>/dev/null
}

# transport_exchange <req_file> <out_file> <timeout_sec> <output_limit_bytes> -- <cmd...>
# Bounds output while it arrives, including while uploading a large request.
transport_exchange() {
	local req_file="$1"
	local out_file="$2"
	local timeout_sec="$3"
	local output_limit="$4"
	shift 4
	if [[ "${1:-}" == "--" ]]; then
		shift
	fi

	local rc=0
	# shellcheck disable=SC2016
	perl -e '
		use strict;
		use warnings;
		use Fcntl qw(F_GETFL F_SETFL O_NONBLOCK);
		use POSIX qw(:sys_wait_h);
		use Time::HiRes qw(time);

		my ($req_file, $out_file, $timeout_sec, $output_limit, @cmd) = @ARGV;
		pipe(my $r, my $w) or exit 2;

		my $pid = fork();
		defined $pid or exit 2;
		if ($pid == 0) {
			close $r;
			setpgrp(0, 0);
			open(STDIN, "<", $req_file) or POSIX::_exit(127);
			open(STDOUT, ">&", $w) or POSIX::_exit(127);
			open(STDERR, ">", "/dev/null") or POSIX::_exit(127);
			close $w;
			{ exec { $cmd[0] } @cmd; }
			POSIX::_exit(127);
		}
		close $w;

		my $flags = fcntl($r, F_GETFL, 0);
		fcntl($r, F_SETFL, $flags | O_NONBLOCK) if defined $flags;

		open(my $out_fh, ">", $out_file) or do {
			kill("KILL", -$pid);
			kill("KILL", $pid);
			waitpid($pid, 0);
			exit 2;
		};
		binmode $out_fh;

		my $deadline = time() + $timeout_sec;
		my $total = 0;
		my $rfd = fileno($r);
		my $eof = 0;

		while (!$eof) {
			my $rem = $deadline - time();
			if ($rem <= 0) {
				close $out_fh;
				close $r;
				kill("KILL", -$pid);
				kill("KILL", $pid);
				waitpid($pid, 0);
				exit 124;
			}
			my $rin = "";
			vec($rin, $rfd, 1) = 1;
			my $nfound = select($rin, undef, undef, $rem);
			next if !defined($nfound) || $nfound == 0;
			while (1) {
				my $buf = "";
				my $n = sysread($r, $buf, 65536);
				if (!defined $n) {
					last if $!{EAGAIN} || $!{EWOULDBLOCK} || $!{EINTR};
					$eof = 1;
					last;
				}
				if ($n == 0) {
					$eof = 1;
					last;
				}
				$total += $n;
				if ($total > $output_limit) {
					close $out_fh;
					close $r;
					kill("KILL", -$pid);
					kill("KILL", $pid);
					waitpid($pid, 0);
					exit 125;
				}
				print $out_fh $buf;
			}
		}

		close $out_fh;
		close $r;

		my $reaped = 0;
		while (1) {
			my $res = waitpid($pid, WNOHANG);
			if ($res == $pid || $res == -1) {
				$reaped = 1;
				last;
			}
			my $rem = $deadline - time();
			if ($rem <= 0) {
				kill("KILL", -$pid);
				kill("KILL", $pid);
				waitpid($pid, 0);
				exit 124;
			}
			select(undef, undef, undef, $rem < 0.02 ? $rem : 0.02);
		}
		exit($? == 0 ? 0 : 1);
	' "$req_file" "$out_file" "$timeout_sec" "$output_limit" "$@" || rc=$?

	if [[ "$rc" -eq 124 ]]; then
		transport_fail "SSH deadline exceeded"
		return 1
	fi
	if [[ "$rc" -eq 125 ]]; then
		transport_fail "remote output exceeds limit"
		return 1
	fi
	if [[ "$rc" -ne 0 ]]; then
		transport_fail "SSH failed; journal may describe an interrupted operation"
		return 1
	fi
	return 0
}

transport_run_envelope() {
	local envelope_file="$1"
	local result_file="$2"

	local identity endpoint port host_key
	identity="$(jq -r '.host.trust.identity // empty' "$envelope_file")" || {
		transport_fail "invalid envelope"
		return 1
	}
	endpoint="$(jq -r '.host.trust.ipv4 // empty' "$envelope_file")"
	port="$(jq -r '.host.trust.port // empty' "$envelope_file")"
	host_key="$(jq -r '.host.trust.host_key // empty' "$envelope_file")"

	if [[ -z "$identity" || -L "$identity" || ! -f "$identity" ]]; then
		transport_fail "identity must be a private regular file"
		return 1
	fi
	local id_mode
	id_mode="$(transport_file_mode "$identity")" || {
		transport_fail "identity must be a private regular file"
		return 1
	}
	if (((8#${id_mode} & 077) != 0)); then
		transport_fail "identity must be a private regular file"
		return 1
	fi

	local private_dir
	private_dir="$(mktemp -d "${TMPDIR:-/tmp}/lk-ssh-XXXXXX")"
	chmod 700 "$private_dir"

	local known="${private_dir}/known_hosts"
	printf '[%s]:%s %s\n%s %s\n' "$endpoint" "$port" "$host_key" "$endpoint" "$host_key" >"$known"
	chmod 600 "$known"

	local worker_gz_b64
	worker_gz_b64="$(jq -j '.worker' "$envelope_file" | gzip -c | base64 | tr -d '\r\n')"
	# Compressed worker stays well within Linux MAX_ARG_STRLEN while preserving stdin.
	local remote="bash -c 'if printf eA== | base64 -d >/dev/null 2>&1; then d=-d; else d=-D; fi; eval \"\$(printf %s '\\''${worker_gz_b64}'\\'' | base64 \"\$d\" | gzip -dc)\"'"

	local req_file="${private_dir}/request.json"
	local out_file="${private_dir}/response.json"
	umask 077
	jq -c '{host: .host} + .request' "$envelope_file" >"$req_file"
	chmod 600 "$req_file"

	local req_size
	req_size="$(wc -c <"$req_file" | tr -d '[:space:]')"
	if [[ "$req_size" -gt 100663296 ]]; then
		rm -rf -- "$private_dir"
		transport_fail "remote request exceeds limit"
		return 1
	fi

	local cmd=(
		ssh -F /dev/null
		-o BatchMode=yes
		-o StrictHostKeyChecking=yes
		-o "UserKnownHostsFile=${known}"
		-o GlobalKnownHostsFile=/dev/null
		-o IdentitiesOnly=yes
		-o IdentityAgent=none
		-o ForwardAgent=no
		-o ClearAllForwardings=yes
		-o ConnectionAttempts=1
		-o ConnectTimeout=10
		-o ServerAliveInterval=10
		-o ServerAliveCountMax=2
		-i "$identity"
		-p "$port"
		--
		"root@${endpoint}"
		"$remote"
	)

	if ! transport_exchange "$req_file" "$out_file" 180 1048576 -- "${cmd[@]}"; then
		rm -rf -- "$private_dir"
		return 1
	fi

	local action operation
	action="$(jq -r '.request.action // empty' "$envelope_file")"
	operation="$(jq -r '.request.operation // empty' "$envelope_file")"

	if ! jq -e 'type == "object" and ((.error // null) | not)' "$out_file" >/dev/null 2>&1; then
		rm -rf -- "$private_dir"
		transport_fail "remote operation failed"
		return 1
	fi

	if [[ "$action" == "prepare" ]]; then
		if ! jq -e --arg op "$operation" '(.phase == "prepared" or .phase == "complete") and .operation == $op' "$out_file" >/dev/null 2>&1; then
			rm -rf -- "$private_dir"
			transport_fail "remote operation did not reach the requested state"
			return 1
		fi
	elif [[ "$action" == "activate" ]]; then
		if ! jq -e --arg op "$operation" '.phase == "complete" and .operation == $op' "$out_file" >/dev/null 2>&1; then
			rm -rf -- "$private_dir"
			transport_fail "remote operation did not reach the requested state"
			return 1
		fi
	fi

	jq -c '.' "$out_file" >"$result_file"
	rm -rf -- "$private_dir"
	return 0
}

transport_main() {
	local tmp_env tmp_res
	tmp_env="$(mktemp "${TMPDIR:-/tmp}/lk-env-XXXXXX")"
	tmp_res="$(mktemp "${TMPDIR:-/tmp}/lk-res-XXXXXX")"
	chmod 600 "$tmp_env" "$tmp_res"
	cat >"$tmp_env"
	if transport_run_envelope "$tmp_env" "$tmp_res"; then
		cat "$tmp_res"
		rm -f -- "$tmp_env" "$tmp_res"
		return 0
	fi
	rm -f -- "$tmp_env" "$tmp_res"
	echo "Graph transport failed; inspect host journal and retry the same checked plan." >&2
	exit 1
}

if [[ "${LK_GRAPH_TRANSPORT_LIB_ONLY:-0}" != "1" ]]; then
	transport_main
fi
