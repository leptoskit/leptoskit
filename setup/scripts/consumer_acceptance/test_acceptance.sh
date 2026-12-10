#!/usr/bin/env bash
# Acceptance-harness regressions; these tests do not run Cargo builds.

set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source-path=SCRIPTDIR
# shellcheck source=../packaged-consumers.sh
source "$SCRIPT_DIR/../packaged-consumers.sh"

TEST_TMP=""
TEST_COUNT=0

cleanup_tmp() {
	if [[ -n "$TEST_TMP" && -d "$TEST_TMP" ]]; then
		rm -rf -- "$TEST_TMP"
		TEST_TMP=""
	fi
}
trap cleanup_tmp EXIT

fail_test() {
	echo "FAIL: $*" >&2
	exit 1
}

assert_eq() {
	if [[ "$1" != "$2" ]]; then
		fail_test "${3:-mismatch}: expected '$2', got '$1'"
	fi
}

assert_contains() {
	if [[ "$1" != *"$2"* ]]; then
		fail_test "${3:-missing substring}: expected '$2' in '$1'"
	fi
}

# Build a POSIX USTAR .tar.gz archive directly in memory from JSON { "path": "content" }
# so traversal paths and case-colliding names work identically on Linux, macOS, and Windows.
make_crate_archive() {
	local dest="$1"
	shift
	perl -e '
		use strict;
		use warnings;
		my @pairs;
		while (@ARGV) {
			my $name = shift @ARGV;
			my $data = shift @ARGV;
			push @pairs, [$name, $data];
		}
		my $tar = "";
		for my $pair (@pairs) {
			my ($name, $data) = @$pair;
			my $size = length($data);
			my $hdr = pack("a100a8a8a8a12a12a8a1a100a6a2a32a32a8a8a155a12",
				$name,
				sprintf("%07o\0", 0644),
				sprintf("%07o\0", 0),
				sprintf("%07o\0", 0),
				sprintf("%011o\0", $size),
				sprintf("%011o\0", 0),
				"        ",
				"0",
				"",
				"ustar\0",
				"00",
				"",
				"",
				sprintf("%07o\0", 0),
				sprintf("%07o\0", 0),
				"",
				""
			);
			my $sum = 0;
			$sum += ord(substr($hdr, $_, 1)) for 0 .. 511;
			substr($hdr, 148, 8, sprintf("%06o\0 ", $sum));
			$tar .= $hdr . $data;
			my $rem = $size % 512;
			$tar .= "\0" x (512 - $rem) if $rem;
		}
		$tar .= "\0" x 1024;
		binmode STDOUT;
		print STDOUT $tar;
	' "$@" | gzip -n >"$dest"
}

new_sandbox() {
	cleanup_tmp
	TEST_TMP="$(mktemp -d "${TMPDIR:-/tmp}/ca-test-XXXXXX")"
	ROOT="$(ca_resolve_path "$TEST_TMP")"
	ARCHIVES="$ROOT/archives"
	mkdir -p "$ARCHIVES"
	METADATA="$ROOT/metadata.json"
	printf '{"packages":[{"name":"leptoskit","version":"1.0.0","publish":null}]}\n' >"$METADATA"
}

write_default_archive() {
	local revision="${1:-commit}"
	local version="${2:-1.0.0}"
	shift 2 || true
	local toml
	toml="$(printf '[package]\nname="leptoskit"\nversion="%s"\n' "$version")"
	local vcs
	vcs="$(ca_jq -nc --arg r "$revision" '{git: {sha1: $r}}')"
	make_crate_archive "$ARCHIVES/leptoskit-1.0.0.crate" \
		"leptoskit-1.0.0/Cargo.toml" "$toml" \
		"leptoskit-1.0.0/.cargo_vcs_info.json" "$vcs" \
		"leptoskit-1.0.0/src/lib.rs" "pub fn exported() {}" \
		"$@"
}

expect_error() {
	local expected="$1"
	shift
	local err="" rc=0
	err="$("$@" 2>&1 >/dev/null)" || rc=$?
	if [[ "$rc" -eq 0 ]]; then
		fail_test "expected failure matching '${expected}', but command succeeded"
	fi
	assert_contains "$err" "$expected" "error text"
}

run_test() {
	local fn="$1"
	"$fn"
	TEST_COUNT=$((TEST_COUNT + 1))
	echo "PASS ${fn}"
}

# --- Packages tests (9) ---

test_extracts_package_identity_and_hash() {
	new_sandbox
	write_default_archive
	local pkgs
	pkgs="$(ca_load_packages "$METADATA" "$ARCHIVES" "$ROOT/payloads" "commit")"
	assert_eq "$(ca_jq -r '.leptoskit.version' <<<"$pkgs")" "1.0.0" "version"
	assert_eq "$(ca_jq -r '.leptoskit.sha256 | length' <<<"$pkgs")" "64" "sha256 len"
	local path
	path="$(ca_jq -r '.leptoskit.path' <<<"$pkgs")"
	[[ -f "$path/src/lib.rs" ]] || fail_test "missing extracted src/lib.rs"
}

test_missing_archive_cannot_fall_back_to_registry() {
	new_sandbox
	expect_error "missing package archive" ca_load_packages "$METADATA" "$ARCHIVES" "$ROOT/payloads" "commit"
}

test_version_mismatch_is_rejected() {
	new_sandbox
	write_default_archive "commit" "0.9.0"
	expect_error "identity mismatch" ca_load_packages "$METADATA" "$ARCHIVES" "$ROOT/payloads" "commit"
}

test_stale_revision_is_rejected() {
	new_sandbox
	write_default_archive "previous-commit" "1.0.0"
	expect_error "different source revision" ca_load_packages "$METADATA" "$ARCHIVES" "$ROOT/payloads" "commit"
}

test_archive_member_cannot_escape_output() {
	new_sandbox
	write_default_archive "commit" "1.0.0" "leptoskit-1.0.0/../../outside" "bad"
	expect_error "unsupported archive member" ca_load_packages "$METADATA" "$ARCHIVES" "$ROOT/payloads" "commit"
	[[ ! -e "$ROOT/outside" ]] || fail_test "traversal wrote outside output"
}

test_case_aliases_are_rejected_on_every_filesystem() {
	new_sandbox
	write_default_archive "commit" "1.0.0" "leptoskit-1.0.0/README.md" "upper" "leptoskit-1.0.0/readme.md" "lower"
	expect_error "case-insensitive path collision" ca_load_packages "$METADATA" "$ARCHIVES" "$ROOT/payloads" "commit"
}

test_directory_case_aliases_are_rejected() {
	new_sandbox
	write_default_archive "commit" "1.0.0" "leptoskit-1.0.0/Src/other.rs" "pub fn other() {}"
	expect_error "case-insensitive path collision" ca_load_packages "$METADATA" "$ARCHIVES" "$ROOT/payloads" "commit"
}

test_no_publishable_facade_fails() {
	new_sandbox
	printf '{"packages":[{"name":"leptoskit","version":"1.0.0","publish":[]}]}\n' >"$METADATA"
	expect_error "no publishable facade" ca_load_packages "$METADATA" "$ARCHIVES" "$ROOT/payloads" "commit"
}

test_each_consumer_has_its_own_workspace_and_explicit_features() {
	new_sandbox
	write_default_archive
	local pkgs_file="$ROOT/packages.json"
	ca_load_packages "$METADATA" "$ARCHIVES" "$ROOT/payloads" "commit" >"$pkgs_file"
	local pkg_path
	pkg_path="$(ca_jq -r '.leptoskit.path' "$pkgs_file")"

	local preset
	for preset in "${CA_PRESET_NAMES[@]}"; do
		local dir="$ROOT/$preset"
		ca_write_consumer "$dir" "$preset" "$pkgs_file"
		local manifest source features_json
		manifest="$(cat "$dir/Cargo.toml")"
		source="$(cat "$dir/src/lib.rs")"
		features_json="$(ca_jq -c --arg p "$preset" '.[$p].features' <<<"$CA_PRESETS_JSON")"

		assert_contains "$manifest" $'[workspace]\nresolver = "2"' "$preset workspace"
		assert_contains "$manifest" "leptoskit = { version = \"=1.0.0\", default-features = false, features = ${features_json} }" "$preset dep"
		[[ ! -e "$dir/Cargo.lock" ]] || fail_test "$preset should not create Cargo.lock"
		assert_contains "$manifest" "\"leptoskit\" = { path = $(ca_jq -Rn --arg p "$pkg_path" '$p') }" "$preset patch"
		[[ "$source" != *"leptoskit::leptos"* ]] || fail_test "$preset source referenced leptoskit::leptos"
		if ca_jq -e 'index("web") != null' <<<"$features_json" >/dev/null; then
			assert_contains "$source" "pub fn page() -> leptoskit::web::HtmlNode" "$preset web page"
			assert_contains "$source" "leptoskit::web::render(screen())" "$preset web render"
		fi
	done
}

# --- Graph tests (5) ---

setup_graph_fixture() {
	new_sandbox
	GRAPH_PATH="/fixture/payloads/leptoskit-1.0.0"
	GRAPH_PKGS="$ROOT/graph-pkgs.json"
	GRAPH_META="$ROOT/graph-meta.json"
	ca_jq -nc --arg p "$GRAPH_PATH" '{leptoskit: {version: "1.0.0", path: $p}}' >"$GRAPH_PKGS"
	ca_jq -nc --arg mp "${GRAPH_PATH}/Cargo.toml" '{
		packages: [{id: "kit", name: "leptoskit", version: "1.0.0", source: null, manifest_path: $mp}],
		resolve: {nodes: [{id: "kit", features: []}]}
	}' >"$GRAPH_META"
}

test_exact_payload_resolves() {
	setup_graph_fixture
	local out
	out="$(ca_inspect_graph "$GRAPH_META" "$GRAPH_PKGS" "minimal-host")"
	assert_eq "$out" '{"leptoskit":[]}' "graph resolved"
}

test_registry_and_repository_fallbacks_fail() {
	setup_graph_fixture
	ca_jq '.packages[0].source = "registry+https://index.crates.io/"' "$GRAPH_META" >"$GRAPH_META.tmp"
	expect_error "did not resolve" ca_inspect_graph "$GRAPH_META.tmp" "$GRAPH_PKGS" "minimal-host"

	ca_jq '.packages[0].manifest_path = "/repository/crates/leptoskit/Cargo.toml"' "$GRAPH_META" >"$GRAPH_META.tmp"
	expect_error "did not resolve" ca_inspect_graph "$GRAPH_META.tmp" "$GRAPH_PKGS" "minimal-host"
}

test_server_feature_leak_is_rejected() {
	setup_graph_fixture
	ca_jq '.resolve.nodes[0].features = ["server"]' "$GRAPH_META" >"$GRAPH_META.tmp"
	expect_error "server features leaked" ca_inspect_graph "$GRAPH_META.tmp" "$GRAPH_PKGS" "minimal-host"
}

test_missing_requested_features_cannot_pass() {
	setup_graph_fixture
	expect_error "requested facade features" ca_inspect_graph "$GRAPH_META" "$GRAPH_PKGS" "native-guest"
}

test_empty_graph_cannot_pass() {
	setup_graph_fixture
	ca_jq '.packages = []' "$GRAPH_META" >"$GRAPH_META.tmp"
	expect_error "no facade" ca_inspect_graph "$GRAPH_META.tmp" "$GRAPH_PKGS" "minimal-host"
}

# --- Orchestration tests (4) ---

test_a_failed_consumer_never_writes_success_evidence() {
	new_sandbox
	local output="$ROOT/fresh-output"
	local cap_file="$ROOT/cap.count"
	local comp_file="$ROOT/comp.count"
	echo 0 >"$cap_file"
	echo 0 >"$comp_file"
	local err="" rc=0
	err="$(
		(
			ca_which() { return 0; }
			ca_capture() {
				local n
				n=$(($(cat "$cap_file") + 1))
				echo "$n" >"$cap_file"
				case "$n" in
				1) echo "nightly (override)" ;;
				2) echo "wasm32-unknown-unknown" ;;
				3) echo "commit" ;;
				4) echo '{"packages": []}' ;;
				*) return 1 ;;
				esac
			}
			ca_load_packages() { echo '{}'; }
			ca_compile_consumer() {
				local n
				n=$(($(cat "$comp_file") + 1))
				echo "$n" >"$comp_file"
				if [[ "$n" -eq 8 ]]; then
					ca_fail "compile failed"
					return 1
				fi
				ca_jq -nc --arg p "$1" '{preset: $p, state: "passed"}'
			}
			ca_main --archives "$ROOT" --output "$output"
		) 2>&1 >/dev/null
	)" || rc=$?
	[[ "$rc" -ne 0 ]] || fail_test "expected compile failure"
	assert_contains "$err" "compile failed" "compile error"
	[[ ! -e "$output/acceptance.json" ]] || fail_test "acceptance.json written after failure"
}

test_missing_tool_cannot_be_skipped() {
	new_sandbox
	local output="$ROOT/output"
	local missing
	for missing in cargo rustc rustup; do
		local err="" rc=0
		err="$(
			(
				ca_which() { [[ "$1" != "$missing" ]]; }
				ca_main --archives "$ROOT" --output "$output"
			) 2>&1 >/dev/null
		)" || rc=$?
		[[ "$rc" -ne 0 ]] || fail_test "expected missing ${missing} to fail"
		assert_contains "$err" "required tool missing: ${missing}" "missing tool error"
		[[ ! -e "$output" ]] || fail_test "output created when ${missing} missing"
	done
}

test_missing_wasm_target_cannot_pass_host_only() {
	new_sandbox
	local output="$ROOT/output"
	local cap_file="$ROOT/cap.count"
	echo 0 >"$cap_file"
	local err="" rc=0
	err="$(
		(
			ca_which() { return 0; }
			ca_capture() {
				local n
				n=$(($(cat "$cap_file") + 1))
				echo "$n" >"$cap_file"
				if [[ "$n" -eq 1 ]]; then
					echo "nightly"
				else
					echo "aarch64-apple-darwin"
				fi
			}
			ca_main --archives "$ROOT" --output "$output"
		) 2>&1 >/dev/null
	)" || rc=$?
	[[ "$rc" -ne 0 ]] || fail_test "expected missing wasm target to fail"
	assert_contains "$err" "required target missing" "missing target error"
	[[ ! -e "$output" ]] || fail_test "output created when wasm target missing"
}

test_all_supported_consumers_are_mandatory() {
	local actual expected
	actual="$(ca_jq -c 'keys | sort' <<<"$CA_PRESETS_JSON")"
	expected='["auth-postgres","auth-sqlite","browser-csr","browser-hydrate","minimal-host","native-guest","server-postgres","server-sqlite"]'
	assert_eq "$actual" "$expected" "mandatory presets"
}

# --- PublicationReport tests (7) ---

setup_report_fixture() {
	new_sandbox
	REPORT_ARCHIVE="$ROOT/leptoskit-1.0.0.crate"
	printf 'tested package bytes' >"$REPORT_ARCHIVE"
	REPORT_FILE="$ROOT/report.json"
	local sha
	sha="$(ca_sha256 "$REPORT_ARCHIVE")"
	ca_jq -nc --arg sha "$sha" --argjson presets "$CA_PRESETS_JSON" '{
		format_version: 1,
		state: "passed",
		source_revision: "commit",
		packages: {leptoskit: {version: "1.0.0", sha256: $sha}},
		consumers: [
			$presets | to_entries[]
			| {preset: .key, state: "passed", features: .value.features, target: (.value.target // "host")}
		]
	}' >"$REPORT_FILE"
}

test_exact_tested_archives_pass() {
	setup_report_fixture
	ca_verify_report "$REPORT_FILE" "$METADATA" "$ROOT" "commit"
}

test_changed_archive_fails() {
	setup_report_fixture
	printf 'different prepared upload' >"$REPORT_ARCHIVE"
	expect_error "differs from the tested payload" ca_verify_report "$REPORT_FILE" "$METADATA" "$ROOT" "commit"
}

test_different_revision_fails() {
	setup_report_fixture
	ca_jq '.source_revision = "different"' "$REPORT_FILE" >"$REPORT_FILE.tmp"
	expect_error "source revision" ca_verify_report "$REPORT_FILE.tmp" "$METADATA" "$ROOT" "commit"
}

test_partial_or_repeated_profiles_fail() {
	setup_report_fixture
	ca_jq '.consumers = .consumers[:-1]' "$REPORT_FILE" >"$REPORT_FILE.tmp"
	expect_error "required profiles" ca_verify_report "$REPORT_FILE.tmp" "$METADATA" "$ROOT" "commit"

	ca_jq '.consumers as $c | .consumers = [range($c | length) | $c[0]]' "$REPORT_FILE" >"$REPORT_FILE.tmp"
	expect_error "required profiles" ca_verify_report "$REPORT_FILE.tmp" "$METADATA" "$ROOT" "commit"
}

test_wrong_features_or_target_or_failed_profile_fails() {
	setup_report_fixture
	ca_jq '.consumers[0].features = ["server"]' "$REPORT_FILE" >"$REPORT_FILE.tmp"
	expect_error "incomplete evidence" ca_verify_report "$REPORT_FILE.tmp" "$METADATA" "$ROOT" "commit"

	ca_jq '.consumers[0].target = "different"' "$REPORT_FILE" >"$REPORT_FILE.tmp"
	expect_error "incomplete evidence" ca_verify_report "$REPORT_FILE.tmp" "$METADATA" "$ROOT" "commit"

	ca_jq '.consumers[0].state = "failed"' "$REPORT_FILE" >"$REPORT_FILE.tmp"
	expect_error "incomplete evidence" ca_verify_report "$REPORT_FILE.tmp" "$METADATA" "$ROOT" "commit"
}

test_missing_package_fails() {
	setup_report_fixture
	ca_jq '.packages = {}' "$REPORT_FILE" >"$REPORT_FILE.tmp"
	expect_error "package set" ca_verify_report "$REPORT_FILE.tmp" "$METADATA" "$ROOT" "commit"
}

test_untested_package_fails() {
	setup_report_fixture
	ca_jq '.packages.leptoskit_extra = {version: "1.0.0", sha256: ("0" * 64)}' "$REPORT_FILE" >"$REPORT_FILE.tmp"
	expect_error "package set" ca_verify_report "$REPORT_FILE.tmp" "$METADATA" "$ROOT" "commit"
}

main() {
	for fn in \
		test_extracts_package_identity_and_hash \
		test_missing_archive_cannot_fall_back_to_registry \
		test_version_mismatch_is_rejected \
		test_stale_revision_is_rejected \
		test_archive_member_cannot_escape_output \
		test_case_aliases_are_rejected_on_every_filesystem \
		test_directory_case_aliases_are_rejected \
		test_no_publishable_facade_fails \
		test_each_consumer_has_its_own_workspace_and_explicit_features \
		test_exact_payload_resolves \
		test_registry_and_repository_fallbacks_fail \
		test_server_feature_leak_is_rejected \
		test_missing_requested_features_cannot_pass \
		test_empty_graph_cannot_pass \
		test_a_failed_consumer_never_writes_success_evidence \
		test_missing_tool_cannot_be_skipped \
		test_missing_wasm_target_cannot_pass_host_only \
		test_all_supported_consumers_are_mandatory \
		test_exact_tested_archives_pass \
		test_changed_archive_fails \
		test_different_revision_fails \
		test_partial_or_repeated_profiles_fail \
		test_wrong_features_or_target_or_failed_profile_fails \
		test_missing_package_fails \
		test_untested_package_fails; do
		run_test "$fn"
	done
	echo "OK: ${TEST_COUNT} packaged consumer tests passed"
}

main "$@"
