#!/usr/bin/env bash
# Curated external consumers and checks on their resolved Cargo graphs.

set -euo pipefail

CA_PRESET_NAMES=(
	"minimal-host"
	"browser-csr"
	"browser-hydrate"
	"native-guest"
	"server-sqlite"
	"server-postgres"
	"auth-sqlite"
	"auth-postgres"
)

CA_PRESETS_JSON='{
	"minimal-host": {"features": [], "target": null},
	"browser-csr": {"features": ["web", "csr", "rpc", "db", "query"], "target": "wasm32-unknown-unknown"},
	"browser-hydrate": {"features": ["web", "hydrate", "rpc", "db", "query"], "target": "wasm32-unknown-unknown"},
	"native-guest": {"features": ["guest", "rpc", "db", "query"], "target": "wasm32-unknown-unknown"},
	"server-sqlite": {"features": ["server", "rpc-live", "db-sqlite"], "target": null},
	"server-postgres": {"features": ["server", "rpc-live", "db-postgres"], "target": null},
	"auth-sqlite": {"features": ["server", "rpc-live", "db-sqlite", "auth"], "target": null},
	"auth-postgres": {"features": ["server", "rpc-live", "db-postgres", "auth"], "target": null}
}'

ca_fail() {
	printf '%s\n' "$1" >&2
	return 1
}

ca_jq() {
	jq "$@" | tr -d '\r'
}

ca_resolve_path() {
	local raw="$1"
	local norm="$raw"
	if command -v cygpath >/dev/null 2>&1; then
		norm="$(cygpath -m "$norm")"
	fi
	norm="${norm//\\//}"

	if [[ -d "$raw" ]]; then
		local resolved
		resolved="$(cd -- "$raw" && pwd -P)"
		if command -v cygpath >/dev/null 2>&1; then
			resolved="$(cygpath -m "$resolved")"
		fi
		printf '%s\n' "${resolved//\\//}"
		return 0
	fi

	local parent base
	parent="$(dirname -- "$raw")"
	base="$(basename -- "$raw")"
	if [[ -d "$parent" ]]; then
		local resolved_parent
		resolved_parent="$(cd -- "$parent" && pwd -P)"
		if command -v cygpath >/dev/null 2>&1; then
			resolved_parent="$(cygpath -m "$resolved_parent")"
		fi
		resolved_parent="${resolved_parent//\\//}"
		if [[ "$resolved_parent" == "/" ]]; then
			printf '/%s\n' "$base"
		else
			printf '%s/%s\n' "${resolved_parent%/}" "$base"
		fi
		return 0
	fi

	# Lexical normalization for non-existent paths (including Windows drive paths).
	local base_pwd="$PWD"
	if command -v cygpath >/dev/null 2>&1; then
		base_pwd="$(cygpath -m "$base_pwd")"
	fi
	base_pwd="${base_pwd//\\//}"
	awk -v p="$norm" -v cwd="$base_pwd" '
		BEGIN {
			if (p !~ /^([A-Za-z]:\/|\/)/) {
				p = cwd "/" p
			}
			prefix = ""
			if (match(p, /^[A-Za-z]:\//)) {
				prefix = substr(p, 1, 3)
				rest = substr(p, 4)
			} else {
				prefix = "/"
				rest = substr(p, 2)
			}
			n = split(rest, parts, "/")
			depth = 0
			for (i = 1; i <= n; i++) {
				seg = parts[i]
				if (seg == "" || seg == ".") continue
				if (seg == "..") {
					if (depth > 0) depth--
				} else {
					stack[++depth] = seg
				}
			}
			out = prefix
			for (i = 1; i <= depth; i++) {
				out = out (i > 1 ? "/" : "") stack[i]
			}
			print out
		}
	'
}

ca_write_consumer() {
	local directory="$1"
	local preset="$2"
	local packages_file="$3"

	local features_json version
	features_json="$(ca_jq -ce --arg p "$preset" '.[$p].features' <<<"$CA_PRESETS_JSON")" ||
		ca_fail "unknown preset: $preset"
	version="$(ca_jq -er '.leptoskit.version' "$packages_file")"

	mkdir "$directory"
	mkdir "$directory/src"

	{
		printf '[package]\n'
		printf 'name = "consumer-%s"\n' "$preset"
		printf 'version = "0.0.0"\n'
		printf 'edition = "2024"\n'
		printf '[workspace]\n'
		printf 'resolver = "2"\n'
		printf '[dependencies]\n'
		printf 'leptoskit = { version = "=%s", default-features = false, features = %s }\n' "$version" "$features_json"
		printf '[patch.crates-io]\n'
		ca_jq -r 'to_entries | sort_by(.key)[] | "\(.key | tojson) = { path = \(.value.path | tojson) }"' "$packages_file"
	} >"$directory/Cargo.toml"

	{
		cat <<'EOF'
use leptoskit::prelude::*;
pub fn screen() -> Element {
    View().class("p-4").child(Text("External packaged consumer")).into_view()
}
EOF
		if ca_jq -e 'index("server") != null' <<<"$features_json" >/dev/null; then
			cat <<'EOF'
pub async fn server(url: &str) {
    let db = leptoskit::db::Db::connect(url).await.unwrap();
    let _server = leptoskit::rpc::server::Server::new(db);
    let _ = leptoskit::rpc::spec::export_if_requested;
}
EOF
		fi
		if ca_jq -e 'index("auth") != null' <<<"$features_json" >/dev/null; then
			cat <<'EOF'
pub fn auth_type() -> &'static str {
    std::any::type_name::<leptoskit::auth::Auth>()
}
EOF
		fi
		if ca_jq -e 'index("web") != null' <<<"$features_json" >/dev/null; then
			cat <<'EOF'
pub fn page() -> leptoskit::web::HtmlNode {
    leptoskit::web::render(screen())
}
EOF
		fi
		if ca_jq -e 'index("guest") != null' <<<"$features_json" >/dev/null; then
			cat <<'EOF'
pub fn mount() {
    leptoskit::guest::mount(screen);
}
EOF
		fi
	} >"$directory/src/lib.rs"
}

ca_inspect_graph() {
	local metadata_file="$1"
	local packages_file="$2"
	local preset="$3"

	local expected_features_json
	expected_features_json="$(ca_jq -ce --arg p "$preset" '.[$p].features' <<<"$CA_PRESETS_JSON")" ||
		ca_fail "unknown preset: $preset"

	local tmp_rows
	tmp_rows="$(mktemp "${TMPDIR:-/tmp}/ca-graph-XXXXXX")"
	trap 'rm -f -- "'"$tmp_rows"'"; trap - RETURN' RETURN

	# Resolve both sides (handles Windows drive prefixes and symlinks identically to Path.resolve()).
	local _pkg_id pkg_name pkg_ver pkg_source pkg_manifest pkg_features
	local exp_ver exp_path res_manifest res_expected
	: >"$tmp_rows"
	while IFS=$'\t' read -r _pkg_id pkg_name pkg_ver pkg_source pkg_manifest pkg_features; do
		if [[ "$pkg_name" != leptoskit* ]]; then
			continue
		fi
		if ! ca_jq -e --arg n "$pkg_name" 'has($n)' "$packages_file" >/dev/null; then
			ca_fail "${preset}: ${pkg_name} has no checked package archive"
			return 1
		fi
		exp_ver="$(ca_jq -r --arg n "$pkg_name" '.[$n].version' "$packages_file")"
		exp_path="$(ca_jq -r --arg n "$pkg_name" '.[$n].path' "$packages_file")"
		res_manifest="$(ca_resolve_path "$pkg_manifest")"
		res_expected="$(ca_resolve_path "${exp_path}/Cargo.toml")"
		if [[ "$pkg_source" != "null" || "$pkg_ver" != "$exp_ver" || "$res_manifest" != "$res_expected" ]]; then
			ca_fail "${preset}: ${pkg_name} did not resolve from its package archive"
			return 1
		fi
		printf '%s\t%s\n' "$pkg_name" "$pkg_features" >>"$tmp_rows"
	done < <(ca_jq -r '
		(.resolve.nodes | map({key: .id, value: (.features | sort)}) | from_entries) as $nodes
		| .packages[]
		| [.id, .name, .version, (if .source == null then "null" else .source end), .manifest_path, (($nodes[.id] // []) | tojson)]
		| @tsv
	' "$metadata_file")

	local resolved_json
	resolved_json="$(
		awk -F'\t' '{ printf "{\"key\":%s,\"value\":%s}\n", "\"" $1 "\"", $2 }' "$tmp_rows" |
			ca_jq -sc 'from_entries'
	)"

	if ! ca_jq -e 'has("leptoskit")' <<<"$resolved_json" >/dev/null; then
		ca_fail "${preset}: no facade in resolved graph"
		return 1
	fi

	if ! ca_jq -e --argjson req "$expected_features_json" '
		(.leptoskit // []) as $have
		| all($req[]; . as $f | ($have | index($f)) != null)
	' <<<"$resolved_json" >/dev/null; then
		ca_fail "${preset}: requested facade features are missing"
		return 1
	fi

	if ! ca_jq -e 'index("server") != null' <<<"$expected_features_json" >/dev/null; then
		local leaked=""
		leaked="$(ca_jq -r '
			{
				"leptoskit": ["server", "db-server", "db-sqlite", "db-postgres"],
				"leptoskit_db": ["server", "sqlite", "postgres"],
				"leptoskit_rpc": ["server", "sqlite", "postgres"]
			} as $forb
			| . as $res
			| [
				$forb | to_entries[]
				| .key as $name
				| .value as $bad
				| select(($res[$name] // []) | any(. as $f | ($bad | index($f)) != null))
				| $name
			] | .[0] // ""
		' <<<"$resolved_json")"
		if [[ -n "$leaked" ]]; then
			ca_fail "${preset}: server features leaked into ${leaked}"
			return 1
		fi
	fi

	printf '%s\n' "$resolved_json"
}
