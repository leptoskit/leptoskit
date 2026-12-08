#!/usr/bin/env bash
# Immutable application instances and derived, local-only edge bindings.
#
# These inputs are checked by the caller before use. Port allocation is a local
# observation, not authorization or proof of a running artifact. A race to claim
# an allocated port fails the process adapter's socket-bound readiness check.

INST_EFFECTIVE_JSON=""
INST_EDGE_ADDRS_JSON=""
INST_RENDERED_EDGE_JSON=""
INST_ALLOCATED_ADDR=""
INST_OBSERVATIONS_JSON=""

inst_effective_contract() {
	local requested_json="$1"
	local address="$2"
	local eff
	eff="$(jq -cS --arg addr "$address" '.address = $addr | .environment[.address_env] = $addr' <<<"$requested_json")" || {
		lk_fail "failed to construct effective contract"
		return 1
	}
	proc_validate "$eff" || return 1
	INST_EFFECTIVE_JSON="$eff"
}

inst_edge_addresses() {
	# Reject every template change except validated loopback destinations.
	local template_json="$1"
	local rendered_json="$2"
	local res
	# shellcheck disable=SC2016
	res="$(jq -rnS --argjson tmpl "$template_json" --argjson rend "$rendered_json" '
		def collect_slots:
			if type == "object" then
				(if .handler == "reverse_proxy" then
					if (.upstreams | type != "array" or length != 1)
						or (.upstreams[0] | type != "object" or (keys | sort) != ["dial"]) then
						error("unexpected proxy shape")
					else
						[.upstreams[0].dial]
					end
				else [] end)
				+ ([to_entries | sort_by(.key)[] | .value | collect_slots] | add // [])
			elif type == "array" then
				([.[] | collect_slots] | add // [])
			else
				[]
			end;

		def strip_dials:
			if type == "object" then
				(if .handler == "reverse_proxy" then
					.upstreams[0].dial = "__SLOT__"
				else . end)
				| with_entries(.value |= strip_dials)
			elif type == "array" then
				map(strip_dials)
			else
				.
			end;

		(try (
			($tmpl | collect_slots) as $before
			| ($rend | collect_slots) as $after
			| if ($before | length) != ($after | length) then
				{err: "edge proxy membership changed"}
			  elif ($tmpl | strip_dials) != ($rend | strip_dials) then
				{err: "edge changed beyond application address bindings"}
			  else
				reduce range(0; ($before | length)) as $i (
					{addrs: {}, err: null};
					if .err != null then .
					else
						($before[$i]) as $orig
						| ($after[$i]) as $addr
						| if ($addr | type != "string" or (test("^127\\.0\\.0\\.1:[0-9]+$") | not)) then
							.err = "invalid effective application port"
						  else
							($addr | split(":")[1] | tonumber) as $p
							| if ($p < 1024 or $p > 65535 or $p == 8088 or $p == 18088) then
								.err = "invalid effective application port"
							  elif (.addrs | has($orig)) and (.addrs[$orig] != $addr) then
								.err = "one declared address has conflicting effective bindings"
							  else
								.addrs[$orig] = $addr
							  end
						  end
					end
				)
			  end
		) catch {err: .})
		| if .err != null then "ERR\t" + (.err | tostring) else "OK\t" + (.addrs | tojson) end
	')" || {
		lk_fail "invalid edge configuration"
		return 1
	}

	if [[ "$res" == ERR$'\t'* ]]; then
		lk_fail "${res#ERR$'\t'}"
		return 1
	fi
	INST_EDGE_ADDRS_JSON="${res#OK$'\t'}"
}

inst_render_edge() {
	local template_json="$1"
	local previous_json="$2"
	local replacements_json="$3"
	local prev_addrs="{}"
	if [[ "$previous_json" != "null" && -n "$previous_json" ]]; then
		inst_edge_addresses "$template_json" "$previous_json" || return 1
		prev_addrs="$INST_EDGE_ADDRS_JSON"
	fi
	local merged
	merged="$(jq -nc --argjson a "$prev_addrs" --argjson b "$replacements_json" '$a + $b')"
	local rendered
	# shellcheck disable=SC2016
	rendered="$(jq -nc --argjson tmpl "$template_json" --argjson map "$merged" '
		def apply_slots:
			if type == "object" then
				(if .handler == "reverse_proxy" and (.upstreams | type == "array" and length == 1) then
					.upstreams[0].dial = ($map[.upstreams[0].dial] // .upstreams[0].dial)
				else . end)
				| with_entries(.value |= apply_slots)
			elif type == "array" then
				map(apply_slots)
			else
				.
			end;
		$tmpl | apply_slots
	')" || {
		lk_fail "failed to render edge configuration"
		return 1
	}
	inst_edge_addresses "$template_json" "$rendered" || return 1
	# shellcheck disable=SC2034
	INST_RENDERED_EDGE_JSON="$rendered"
}

inst_validate() {
	# Validate cross-field ownership before any release or unit is written.
	local host_json="$1"
	local err
	# shellcheck disable=SC2016
	err="$(jq -rn --argjson h "$host_json" '
		($h.executables // {}) as $contracts
		| ($h.units // {}) as $units
		| if ($contracts | type) != "object" or (($contracts | keys) - ($units | keys) | length) > 0 then
			"executable declarations must belong to selected units"
		  elif ($h.routes // {} | type) != "object" then
			"invalid route declarations"
		  elif ($h | has("unit_order")) then
			($h.unit_order) as $ord
			| if ($ord | type) != "array"
				or ($ord | all(type == "string") | not)
				or (($ord | length) != ($ord | unique | length))
				or (($ord | sort) != ($units | keys | sort)) then
				"unit_order must name every selected unit exactly once"
			  else "" end
		  else "" end
	')" || {
		lk_fail "invalid executable declarations"
		return 1
	}
	if [[ -n "$err" ]]; then
		lk_fail "$err"
		return 1
	fi

	# Extract all declared proxy dials in edge (if edge present).
	local edge_dials="[]"
	local edge_json
	edge_json="$(jq -c '.edge // null' <<<"$host_json")"
	if [[ "$edge_json" != "null" ]]; then
		# shellcheck disable=SC2016
		edge_dials="$(jq -nc --argjson e "$edge_json" '
			def collect_slots:
				if type == "object" then
					(if .handler == "reverse_proxy" then
						if (.upstreams | type != "array" or length != 1)
							or (.upstreams[0] | type != "object" or (keys | sort) != ["dial"]) then
							error("unexpected proxy shape")
						else
							[.upstreams[0].dial]
						end
					else [] end)
					+ ([to_entries[] | .value | collect_slots] | add // [])
				elif type == "array" then
					([.[] | collect_slots] | add // [])
				else
					[]
				end;
			$e | collect_slots
		' 2>/dev/null)" || {
			lk_fail "unexpected proxy shape"
			return 1
		}
	fi

	local seen_addrs=" "
	local unit contract addr has_route mount health ready
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		contract="$(jq -c --arg u "$unit" '.executables[$u]' <<<"$host_json")"
		proc_validate "$contract" || return 1
		addr="$(jq -r '.address' <<<"$contract")"
		if [[ "$seen_addrs" == *" ${addr} "* ]]; then
			lk_fail "selected application addresses collide"
			return 1
		fi
		seen_addrs="${seen_addrs}${addr} "

		has_route="$(jq -r --arg u "$unit" '(.routes // {}) | has($u)' <<<"$host_json")"
		if [[ "$has_route" == "true" ]]; then
			mount="$(jq -r --arg u "$unit" '.routes[$u].mount' <<<"$host_json")"
			health="$(jq -r '.health' <<<"$contract")"
			ready="$(jq -r '.ready' <<<"$contract")"
			if [[ "$health" != "${mount}"* || "$ready" != "${mount}"* ]]; then
				lk_fail "health/readiness endpoints are outside the public mount"
				return 1
			fi
			if ! jq -ne --argjson dials "$edge_dials" --arg addr "$addr" '$dials | index($addr) != null' >/dev/null; then
				lk_fail "application route has no declared upstream"
				return 1
			fi
		fi
	done < <(jq -r '(.executables // {}) | keys[]' <<<"$host_json")
	return 0
}

inst_ordered_executable_units() {
	local host_json="$1"
	jq -r '
		(.executables // {}) as $c
		| if has("unit_order") then
			[.unit_order[] | . as $u | select($c | has($u))]
		  else
			($c | keys)
		  end
		| .[]
	' <<<"$host_json"
}

inst_allocate() {
	local excluded_json="$1"
	local attempt port addr
	for ((attempt = 0; attempt < 32; attempt++)); do
		port="$(perl -MSocket -e '
			socket(my $s, PF_INET, SOCK_STREAM, 0) or exit 1;
			bind($s, pack_sockaddr_in(0, inet_aton("127.0.0.1"))) or exit 1;
			my ($p) = unpack_sockaddr_in(getsockname($s));
			close($s);
			print "$p\n";
		')" || continue
		addr="127.0.0.1:${port}"
		if [[ "$port" != "8088" && "$port" != "18088" ]]; then
			if ! jq -ne --argjson ex "$excluded_json" --arg a "$addr" '$ex | index($a) != null' >/dev/null; then
				INST_ALLOCATED_ADDR="$addr"
				return 0
			fi
		fi
	done
	lk_fail "no candidate application port available"
	return 1
}

inst_install() {
	local release="$1"
	local requested_json="$2"
	local payload_b64="$3"
	local excluded_json="$4"
	proc_validate "$requested_json" || return 1

	local tmp_bin
	tmp_bin="$(mktemp "${TMPDIR:-/tmp}/lk-inst-bin-XXXXXX")"
	if ! lk_b64_decode_file "$payload_b64" "$tmp_bin"; then
		rm -f -- "$tmp_bin"
		lk_fail "copied executable differs"
		return 1
	fi
	local actual_size actual_sha expected_size expected_sha
	actual_size="$(wc -c <"$tmp_bin" | tr -d '[:space:]')"
	actual_sha="$(lk_sha256_file "$tmp_bin")"
	expected_size="$(jq -r '.backend.size' <<<"$requested_json")"
	expected_sha="$(jq -r '.backend.sha256' <<<"$requested_json")"
	if [[ "$actual_size" != "$expected_size" || "$actual_sha" != "$expected_sha" ]]; then
		rm -f -- "$tmp_bin"
		lk_fail "copied executable differs"
		return 1
	fi

	inst_allocate "$excluded_json" || {
		rm -f -- "$tmp_bin"
		return 1
	}
	inst_effective_contract "$requested_json" "$INST_ALLOCATED_ADDR" || {
		rm -f -- "$tmp_bin"
		return 1
	}

	if ! host_atomic_file "${release}/backend" "$tmp_bin" "755"; then
		rm -f -- "$tmp_bin"
		return 1
	fi
	rm -f -- "$tmp_bin"
	host_atomic_str "${release}/process-request.json" "$(lk_canonical_json "$requested_json")" "600" || return 1
	host_atomic_str "${release}/process.json" "$(lk_canonical_json "$INST_EFFECTIVE_JSON")" "600" || return 1
	return 0
}

inst_check() {
	local release="$1"
	local requested_json="$2"

	local euid
	euid="$(lk_euid)"
	local meta
	# shellcheck disable=SC2016
	if ! meta="$(perl -e '
		use strict;
		use warnings;
		my ($rel, $euid) = @ARGV;
		my @out;
		for my $name ("process-request.json", "process.json", "backend") {
			my $p = "$rel/$name";
			my @st = lstat($p) or exit 1;
			my $m = $st[2];
			my $perm = $m & 07777;
			if (($m & 0170000) != 0100000 || $st[4] != $euid || $st[3] != 1 || ($perm & 0022) != 0 || $st[7] > 67108864) {
				exit 1;
			}
			push @out, $perm, $st[7];
		}
		print join("|", @out), "\n";
	' "$release" "$euid" 2>/dev/null)"; then
		# Validate contract first so invalid contracts still report contract error before missing file.
		proc_validate "$requested_json" || return 1
		lk_fail "unsafe runtime file"
		return 1
	fi

	local mode_req _size_req mode_eff _size_eff mode_bin actual_size
	IFS='|' read -r mode_req _size_req mode_eff _size_eff mode_bin actual_size <<<"$meta"
	local actual_sha
	actual_sha="$(lk_sha256_file "${release}/backend")"

	local res
	# shellcheck disable=SC2016
	if ! res="$(jq -rn \
		--argjson req "$requested_json" \
		--rawfile req_raw "${release}/process-request.json" \
		--rawfile eff_raw "${release}/process.json" \
		--argjson mode_req "$mode_req" \
		--argjson mode_eff "$mode_eff" \
		--argjson mode_bin "$mode_bin" \
		--argjson actual_size "$actual_size" \
		--arg actual_sha "$actual_sha" \
		'
		def printable_char:
			. >= 32
			and (. < 127 or . > 159)
			and (. < 55296 or . > 57343)
			and . != 65279
			and (. < 64976 or . > 65007)
			and ((. % 65536) < 65534);

		def sort_keys:
			if type == "object" then
				to_entries | sort_by(.key) | map(.value |= sort_keys) | from_entries
			elif type == "array" then
				map(sort_keys)
			else
				.
			end;

		def check_contract:
			. as $c
			| if ($c | type) != "object" or (($c | keys | sort) != ["account","address","address_env","backend","environment","health","ready","runtime"]) then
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
			  end;

		($req | check_contract) as $req_err
		| if $req_err != "" then
			"ERR:" + $req_err
		  elif ($req_raw | sub("\n+$"; "")) != ($req | sort_keys | tojson) then
			"ERR:installed process request differs"
		  else
			($eff_raw | try fromjson catch null) as $eff
			| if ($eff | type) != "object" or (($eff.address // "") | type != "string" or length == 0) then
				"ERR:installed process configuration differs"
			  else
				($req | .address = $eff.address | .environment[.address_env] = $eff.address) as $expected_eff
				| ($expected_eff | check_contract) as $eff_err
				| if $eff_err != "" then
					"ERR:installed process configuration differs"
				  elif ($eff | sort_keys) != ($expected_eff | sort_keys) then
					"ERR:installed process configuration differs"
				  elif ($mode_bin != $req.backend.mode) or ($actual_size != $req.backend.size) or ($actual_sha != $req.backend.sha256) then
					"ERR:installed executable differs"
				  elif ($mode_req != 384) or ($mode_eff != 384) then
					"ERR:process receipt mode differs"
				  else
					"OK:" + ($expected_eff | sort_keys | tojson)
				  end
			  end
		  end
	' 2>/dev/null)"; then
		lk_fail "incomplete executable contract"
		return 1
	fi

	if [[ "$res" == ERR:* ]]; then
		lk_fail "${res#ERR:}"
		return 1
	fi
	if [[ "$res" != OK:* ]]; then
		lk_fail "installed process configuration differs"
		return 1
	fi
	INST_EFFECTIVE_JSON="${res#OK:}"
	proc_check "$release" "$INST_EFFECTIVE_JSON" || return 1
	return 0
}

inst_start_all() {
	local host_json="$1"
	local releases_json="$2"
	local obs="{}"
	local unit release requested
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		release="$(jq -r --arg u "$unit" '.[$u]' <<<"$releases_json")"
		requested="$(jq -c --arg u "$unit" '.executables[$u]' <<<"$host_json")"
		inst_check "$release" "$requested" || return 1
		proc_start "$release" "$INST_EFFECTIVE_JSON" host_atomic_file || return 1
		obs="$(jq -nc --argjson o "$obs" --arg u "$unit" --argjson v "$PROC_OBSERVATION_JSON" '$o + {($u): $v}')"
	done < <(inst_ordered_executable_units "$host_json")
	INST_OBSERVATIONS_JSON="$obs"
}

inst_observe_all() {
	local host_json="$1"
	local releases_json="$2"
	local enable="${3:-0}"
	local obs="{}"
	local unit release requested
	while IFS= read -r unit; do
		[[ -n "$unit" ]] || continue
		release="$(jq -r --arg u "$unit" '.[$u]' <<<"$releases_json")"
		requested="$(jq -c --arg u "$unit" '.executables[$u]' <<<"$host_json")"
		inst_check "$release" "$requested" || return 1
		if [[ "$enable" == "1" ]]; then
			proc_enable "$release" "$INST_EFFECTIVE_JSON" || return 1
		else
			proc_observe "$release" "$INST_EFFECTIVE_JSON" || return 1
		fi
		obs="$(jq -nc --argjson o "$obs" --arg u "$unit" --argjson v "$PROC_OBSERVATION_JSON" '$o + {($u): $v}')"
	done < <(inst_ordered_executable_units "$host_json")
	# shellcheck disable=SC2034
	INST_OBSERVATIONS_JSON="$obs"
}

inst_stop_one() {
	local release="$1"
	local requested_json="$2"
	inst_check "$release" "$requested_json" || return 1
	proc_stop_if_installed "$release" "$INST_EFFECTIVE_JSON" || return 1
}
