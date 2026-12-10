#!/usr/bin/env bash
# Exercise generated graph edges using local HTTP/TLS, without cloud access.
#
# Only deployment bindings are substituted: listener/upstream ports, public
# tree roots and ephemeral certificate paths. Routing/header rules are unchanged.

set -euo pipefail

CADDY="$1"
SOURCE="$2"

SCRATCH=""
BACKEND_PID=""
CADDY_PID=""
CADDY_LOG=""
PASSED=0
CADDY_VERSION=""

fail() {
	echo "FAIL: $*" >&2
	exit 1
}

sha256_file() {
	if command -v sha256sum >/dev/null 2>&1; then
		sha256sum "$1" | awk '{print $1}'
	else
		shasum -a 256 "$1" | awk '{print $1}'
	fi
}

stop_caddy() {
	if [[ -n "$CADDY_PID" ]]; then
		kill "$CADDY_PID" 2>/dev/null || true
		local i
		for ((i = 0; i < 40; i++)); do
			if ! kill -0 "$CADDY_PID" 2>/dev/null; then
				break
			fi
			sleep 0.1
		done
		kill -9 "$CADDY_PID" 2>/dev/null || true
		wait "$CADDY_PID" 2>/dev/null || true
		CADDY_PID=""
	fi
}

retain_evidence() {
	local evidence="${LEPTOSKIT_EDGE_EVIDENCE:-}"
	[[ -n "$evidence" && -n "$SCRATCH" && -d "$SCRATCH" ]] || return 0
	mkdir -p "$evidence"
	local p
	for p in "$SCRATCH"/*; do
		[[ -f "$p" ]] || continue
		case "$p" in
		*.log | *.json | *.crt)
			cp -- "$p" "${evidence}/$(basename -- "$p")"
			;;
		esac
	done
	# No ephemeral private key is retained.
	cp -- "$SOURCE" "${evidence}/generated.json"
	local result_word="failed"
	[[ "$PASSED" -eq 1 ]] && result_word="passed"
	jq -n \
		--arg caddy "$CADDY_VERSION" \
		--arg binary_sha256 "$(sha256_file "$CADDY")" \
		--arg source_sha256 "$(sha256_file "$SOURCE")" \
		--arg result "$result_word" \
		'{
			caddy: $caddy,
			binary_sha256: $binary_sha256,
			source_sha256: $source_sha256,
			result: $result,
			providers: "not_checked",
			runtime_attestation: "absent"
		}' >"${evidence}/result.json"
}

cleanup() {
	set +e
	stop_caddy
	if [[ -n "$BACKEND_PID" ]]; then
		kill "$BACKEND_PID" 2>/dev/null || true
		wait "$BACKEND_PID" 2>/dev/null || true
		BACKEND_PID=""
	fi
	retain_evidence
	if [[ -n "$SCRATCH" && -d "$SCRATCH" ]]; then
		rm -rf -- "$SCRATCH"
	fi
}
trap cleanup EXIT

pick_port() {
	node -e '
		const net = require("node:net");
		const s = net.createServer();
		s.listen(0, "127.0.0.1", () => {
			console.log(s.address().port);
			s.close();
		});
	'
}

start_backend() {
	local port_file="${SCRATCH}/backend.port"
	node -e '
		const fs = require("node:fs");
		const http = require("node:http");
		const portFile = process.argv[1];
		const server = http.createServer((req, res) => {
			const headers = {};
			for (let i = 0; i < req.rawHeaders.length; i += 2) {
				headers[req.rawHeaders[i]] = req.rawHeaders[i + 1];
			}
			const body = Buffer.from(JSON.stringify({ path: req.url, headers }));
			res.writeHead(200, {
				"Content-Type": "application/json",
				"Content-Length": String(body.length),
				"Set-Cookie": "upstream=private; Path=/"
			});
			res.end(body);
		});
		server.listen(0, "127.0.0.1", () => {
			fs.writeFileSync(portFile, String(server.address().port));
		});
	' "$port_file" &
	BACKEND_PID=$!
	local i
	for ((i = 0; i < 100; i++)); do
		if [[ -s "$port_file" ]]; then
			cat "$port_file"
			return 0
		fi
		sleep 0.05
	done
	fail "backend did not start"
}

write_assets() {
	local dir="$1"
	mkdir -p \
		"${dir}/frontends.site/docs" \
		"${dir}/frontends.site/Docs" \
		"${dir}/frontends.docs/guide" \
		"${dir}/frontends.docs/pkg" \
		"${dir}/frontends.play"
	printf '%s' "landing" >"${dir}/frontends.site/index.html"
	printf '%s' "forbidden root fallback" >"${dir}/frontends.site/docs/sentinel.html"
	printf '%s' "root segment" >"${dir}/frontends.site/docs2"
	printf '%s' "root case" >"${dir}/frontends.site/Docs/index.html"
	printf '%s' "docs" >"${dir}/frontends.docs/index.html"
	printf '%s' "nested guide" >"${dir}/frontends.docs/guide/index.html"
	printf '%s' "wasm payload" >"${dir}/frontends.docs/pkg/app.wasm"
	printf '%s' "unicode asset" >"${dir}/frontends.docs/café.txt"
	printf '%s' "play" >"${dir}/frontends.play/index.html"
}

make_certificate() {
	local dir="$1"
	openssl req -x509 -newkey rsa:2048 -nodes -days 1 \
		-subj "/CN=leptoskit.dev" \
		-addext "subjectAltName=DNS:leptoskit.dev,DNS:play-api.leptoskit.dev" \
		-keyout "${dir}/origin.key" \
		-out "${dir}/origin.crt" >/dev/null 2>&1
	chmod 600 "${dir}/origin.key"
}

bind_config() {
	local cfg_json="$1"
	local dir="$2"
	local upstream="$3"
	local listener="$4"
	# shellcheck disable=SC2016
	jq -c \
		--arg dir "$dir" \
		--arg upstream "$upstream" \
		--arg listener "$listener" \
		'
		.apps.http.servers.edge.listen = ["127.0.0.1:" + $listener]
		| walk(
			if type == "object" then
				(if .handler == "file_server" and (.root | type == "string") then
					.root = ($dir + "/" + ((.root | split("/units/")[1]) | split("/")[0]))
				else . end)
				| (if has("dial") then
					if (.dial == "127.0.0.1:4702" or .dial == "127.0.0.1:3000" or .dial == "127.0.0.1:3001") then
						.dial = ("127.0.0.1:" + $upstream)
					else
						error("unexpected production upstream: " + (.dial | tostring))
					end
				else . end)
				| (if (has("certificate") and has("key")) then
					.certificate = ($dir + "/origin.crt")
					| .key = ($dir + "/origin.key")
				else . end)
			else . end
		)
		' <<<"$cfg_json"
}

start_caddy() {
	local cfg_json="$1"
	local label="$2"
	local cfg_path="${SCRATCH}/${label}.json"
	CADDY_LOG="${SCRATCH}/${label}.log"
	printf '%s\n' "$cfg_json" >"$cfg_path"
	if ! "$CADDY" validate --config "$cfg_path" >"$CADDY_LOG" 2>&1; then
		fail "$(cat "$CADDY_LOG")"
	fi
	"$CADDY" run --config "$cfg_path" >>"$CADDY_LOG" 2>&1 &
	CADDY_PID=$!

	local listener
	listener="$(jq -r '.apps.http.servers.edge.listen[0] | split(":") | last' <<<"$cfg_json")"
	local i
	for ((i = 0; i < 200; i++)); do
		if ! kill -0 "$CADDY_PID" 2>/dev/null; then
			fail "$(cat "$CADDY_LOG")"
		fi
		if (exec 3<>"/dev/tcp/127.0.0.1/${listener}") 2>/dev/null; then
			return 0
		fi
		sleep 0.05
	done
	fail "edge did not bind on port ${listener}"
}

REQ_STATUS=""
REQ_HEADERS=""
REQ_BODY=""

do_request() {
	local port="$1"
	local host="$2"
	local path="$3"
	local method="${4:-GET}"
	local tls="${5:-0}"
	local ca="${6:-}"
	local sni="${7:-}"
	shift $(($# >= 7 ? 7 : $#))

	local hdr_file="${SCRATCH}/req.headers"
	local body_file="${SCRATCH}/req.body"
	rm -f -- "$hdr_file" "$body_file"

	local url_host="127.0.0.1"
	local scheme="http"
	local curl_args=(--http1.1 --path-as-is -sS --max-time 5 -D "$hdr_file" -o "$body_file" -w '%{http_code}')
	if [[ "$method" == "HEAD" ]]; then
		curl_args+=(--head)
	elif [[ "$method" != "GET" ]]; then
		curl_args+=(-X "$method")
	fi
	if [[ "$tls" == "1" ]]; then
		scheme="https"
		url_host="${sni:-$host}"
		curl_args+=(--cacert "$ca" --resolve "${url_host}:${port}:127.0.0.1")
	fi
	curl_args+=(-H "Host: ${host}" -H "Connection: close")
	local h
	for h in "$@"; do
		curl_args+=(-H "$h")
	done

	REQ_STATUS="$(curl "${curl_args[@]}" "${scheme}://${url_host}:${port}${path}")"
	REQ_HEADERS="$(cat "$hdr_file")"
	REQ_BODY="$(cat "$body_file")"
}

header_value() {
	local target_lower
	target_lower="$(printf '%s' "$1" | tr '[:upper:]' '[:lower:]')"
	awk -v key="$target_lower" '
		{
			sub(/\r$/, "")
			idx = index($0, ":")
			if (idx > 0) {
				k = tolower(substr($0, 1, idx - 1))
				if (k == key) {
					v = substr($0, idx + 1)
					sub(/^[[:space:]]+/, "", v)
					print v
					exit
				}
			}
		}
	' <<<"$REQ_HEADERS"
}

static_checks() {
	local listener="$1"
	local spec path expected
	local pairs=(
		"/|landing"
		"/docs/|docs"
		"/docs2|root segment"
		"/Docs/|root case"
		"/play/|play"
		"/docs/guide/|nested guide"
		"/docs/caf%C3%A9.txt|unicode asset"
	)
	for spec in "${pairs[@]}"; do
		path="${spec%%|*}"
		expected="${spec#*|}"
		do_request "$listener" "leptoskit.dev" "$path"
		[[ "$REQ_STATUS" == "200" && "$REQ_BODY" == "$expected" ]] || fail "ownership: ${path}: ${REQ_STATUS} '${REQ_BODY}'"
	done

	for path in "/docs/sentinel.html" "/docs/missing" "/play/missing"; do
		do_request "$listener" "leptoskit.dev" "$path"
		[[ "$REQ_STATUS" == "404" ]] || fail "cross-owner fallback: ${path} -> ${REQ_STATUS}"
	done

	do_request "$listener" "unknown.example" "/"
	[[ "$REQ_STATUS" == "404" ]] || fail "unknown host leaked a site"

	local host
	for host in "LEPTOSKIT.DEV" "leptoskit.dev." "leptoskit.dev:443"; do
		do_request "$listener" "$host" "/docs/"
		[[ "$REQ_STATUS" == "200" && "$REQ_BODY" == "docs" ]] || fail "host normalization: ${host}"
	done

	for path in "/docs//guide" "/docs/../index.html" "/docs/%2e%2e/index.html" "/docs%2findex.html" "/docs%5cindex.html" "/docs/%00" "/docs/./index.html"; do
		do_request "$listener" "leptoskit.dev" "$path"
		[[ "$REQ_STATUS" == "400" ]] || fail "noncanonical path accepted: ${path} -> ${REQ_STATUS}"
	done

	local redirs=(
		"/docs?next=a%2Fb|/docs/?next=a%2Fb"
		"/docs/guide?q=1|/docs/guide/?q=1"
	)
	for spec in "${redirs[@]}"; do
		path="${spec%%|*}"
		expected="${spec#*|}"
		do_request "$listener" "leptoskit.dev" "$path"
		[[ "$REQ_STATUS" == "308" && "$(header_value Location)" == "$expected" ]] || fail "mount redirect: ${path} -> ${REQ_STATUS} $(header_value Location)"
	done

	do_request "$listener" "leptoskit.dev" "/docs/pkg/app.wasm" "HEAD"
	[[ "$REQ_STATUS" == "200" && -z "$REQ_BODY" && "$(header_value Content-Type)" == "application/wasm" ]] || fail "Wasm HEAD/MIME"

	do_request "$listener" "leptoskit.dev" "/docs/" "POST"
	[[ "$REQ_STATUS" == "405" && "$(header_value Allow)" == "GET, HEAD" ]] || fail "static method contract"

	do_request "$listener" "leptoskit.dev" "/docs/pkg/app.wasm" "GET" 0 "" "" "Range: bytes=0-3"
	[[ "$REQ_STATUS" == "206" && "$REQ_BODY" == "wasm" ]] || fail "asset range request"
}

proxy_checks() {
	local listener="$1"
	local tls="${2:-0}"
	local ca="${3:-}"
	do_request "$listener" "play-api.leptoskit.dev" "/compile/status?q=1" "GET" "$tls" "$ca" "" \
		"Authorization: Bearer local-test" \
		"Cookie: app=private" \
		"X-Forwarded-For: 192.0.2.200" \
		"X-Forwarded-Host: evil.example" \
		"X-Forwarded-Proto: http" \
		"Forwarded: for=192.0.2.201" \
		"CF-Connecting-IP: 198.51.100.7"
	[[ "$REQ_STATUS" == "200" ]] || fail "proxy status ${REQ_STATUS}"

	local expected_ip="198.51.100.7"
	[[ "$tls" == "1" ]] && expected_ip="127.0.0.1"
	[[ -z "$(header_value Set-Cookie)" ]] || fail "isolated service leaked Set-Cookie"

	jq -e --arg ip "$expected_ip" '
		(.path == "/compile/status?q=1")
		and ((.headers | with_entries(.key |= ascii_downcase)) as $h
			| $h.host == "play-api.leptoskit.dev"
			and $h["x-forwarded-host"] == "play-api.leptoskit.dev"
			and $h["x-forwarded-proto"] == "https"
			and $h["x-forwarded-for"] == $ip
			and ($h | has("cookie") | not)
			and ($h | has("forwarded") | not)
			and ($h | has("cf-connecting-ip") | not)
			and $h.authorization == "Bearer local-test"
		)
	' <<<"$REQ_BODY" >/dev/null || fail "proxy header contract mismatch: ${REQ_BODY}"
}

ssr_checks() {
	local listener="$1"
	local path
	for path in "/dynamic?q=1" "/play/dynamic?q=2"; do
		do_request "$listener" "leptoskit.dev" "$path" "GET" 0 "" "" "Cookie: app=session"
		[[ "$REQ_STATUS" == "200" ]] || fail "SSR proxy failed for ${path}"
		[[ -n "$(header_value Set-Cookie)" ]] || fail "SSR own Set-Cookie was stripped"
		jq -e --arg p "$path" '
			.path == $p
			and ((.headers | with_entries(.key |= ascii_downcase))["cookie"] == "app=session")
		' <<<"$REQ_BODY" >/dev/null || fail "SSR mount/query/cookie mismatch: ${REQ_BODY}"
	done

	do_request "$listener" "leptoskit.dev" "/docs/"
	[[ "$REQ_STATUS" == "200" && "$REQ_BODY" == "docs" ]] || fail "SSR swallowed a static sibling"
	do_request "$listener" "leptoskit.dev" "/docs/missing"
	[[ "$REQ_STATUS" == "404" ]] || fail "missing docs fell through to SSR"
}

main() {
	CADDY_VERSION="$("$CADDY" version | tr -d '\r')"
	local caddy_short="${CADDY_VERSION%% *}"
	local expected_version
	expected_version="v$(jq -r '.caddy_version' "$SOURCE")"
	[[ "$caddy_short" == "$expected_version" ]] || fail "acceptance requires the recorded Caddy version (${expected_version}, got ${caddy_short})"

	SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/lk-edge-XXXXXX")"
	write_assets "$SCRATCH"
	make_certificate "$SCRATCH"
	local backend_port
	backend_port="$(start_backend)"

	local host listener cfg
	for host in web compiler; do
		listener="$(pick_port)"
		cfg="$(bind_config "$(jq -c --arg h "$host" '.tunnel[$h]' "$SOURCE")" "$SCRATCH" "$backend_port" "$listener")"
		start_caddy "$cfg" "tunnel-${host}"
		if [[ "$host" == "web" ]]; then
			static_checks "$listener"
		else
			proxy_checks "$listener" 0 ""
		fi
		stop_caddy
	done

	for host in web compiler; do
		listener="$(pick_port)"
		cfg="$(bind_config "$(jq -c --arg h "$host" '.https[$h]' "$SOURCE")" "$SCRATCH" "$backend_port" "$listener")"
		start_caddy "$cfg" "https-${host}"
		if [[ "$host" == "compiler" ]]; then
			proxy_checks "$listener" 1 "${SCRATCH}/origin.crt"
		else
			do_request "$listener" "leptoskit.dev" "/docs/" "GET" 1 "${SCRATCH}/origin.crt" ""
			[[ "$REQ_STATUS" == "200" && "$REQ_BODY" == "docs" ]] || fail "HTTPS static ownership"
			do_request "$listener" "play-api.leptoskit.dev" "/" "GET" 1 "${SCRATCH}/origin.crt" "leptoskit.dev"
			[[ "$REQ_STATUS" == "421" ]] || fail "TLS Host/SNI mismatch accepted (${REQ_STATUS})"
		fi
		stop_caddy
	done

	listener="$(pick_port)"
	cfg="$(bind_config "$(jq -c '.ssr.web' "$SOURCE")" "$SCRATCH" "$backend_port" "$listener")"
	start_caddy "$cfg" "ssr"
	ssr_checks "$listener"
	stop_caddy

	listener="$(pick_port)"
	cfg="$(bind_config "$(jq -c '.tunnel.web' "$SOURCE")" "$SCRATCH" "$backend_port" "$listener")"
	cfg="$(jq -c '.apps.http.servers.edge.routes |= map(select(((.match // []) | tojson | contains("/docs")) | not))' <<<"$cfg")"
	start_caddy "$cfg" "negative-owner"
	do_request "$listener" "leptoskit.dev" "/docs/sentinel.html"
	[[ "$REQ_STATUS" == "200" && "$REQ_BODY" == "forbidden root fallback" ]] || fail "ownership negative control did not reproduce"
	stop_caddy

	PASSED=1
	echo "real generated edge ownership, HTTP/TLS, proxy identity and negative control passed"
}

main "$@"
