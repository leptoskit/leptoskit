#!/usr/bin/env bash
# Runs one shard of the test suite: `cargo test --locked --all-features` over
# the shard's packages, passing any further arguments to cargo.
#
#   setup/scripts/test-shard.sh workspace -- --test-threads=1
#   setup/scripts/test-shard.sh windows --no-run
#
# Shards:
#
#   compile-errors     the compile-fail tests of `view!` and the RPC macros
#   database           the Postgres-backed data layer
#   cli                the CLI
#   cloud-control      `leptoskit_cloud` authorization and control-plane suites
#   cloud-core         the rest of `leptoskit_cloud` (deployments, postgres, lib, etc.)
#   cloud-apps         the companion cloud crates (app, worker, platform, runtime, notifications) and `demo_service`
#   services           RPC, notifications, admin, analytics, MCP, docs, and server tooling
#   plugins            `leptoskit_sensor` and every `leptoskit_plugin_*` crate
#   examples           all other non-`crates/` workspace packages (examples, benchmarks, game, setup)
#   workspace          every other workspace package (catch-all)
#   windows            the packages whose code or tests depend on Windows
#   macos-core         macOS AppKit/bridge/testing/example packages
#   macos-plugins      macOS-specific `leptoskit_plugin_*` packages
#   macos              union of `macos-core` and `macos-plugins`
#   windows-cli,       the CLI, whose tests also change with the OS, in a
#   macos-cli          leg of its own beside the platform shard
#
# The workspace suite runs once, on Linux, across its parallel shards, so no CI
# job compiles and tests the whole workspace. `workspace` takes every package
# the other Linux shards don't name, so a new crate is tested without editing
# this file. Windows and macOS run only their own shards: a package belongs in
# them when its code or tests change with the OS, such as a widget backend or a
# plugin with a per-OS implementation.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo_root"

database=(
	leptoskit_auth
	leptoskit_db
	leptoskit_db_client_fixture
	leptoskit_db_macros
	leptoskit_db_pack_fixture
	leptoskit_db_schema
	leptoskit_db_studio_fixture
	leptoskit_idp
)
cli=(leptoskit_cli)
# `demo_service` links `leptoskit_cloud` through `admin_demo -> leptoskit_cli`,
# and its `schema_snapshot` pins the `--workspace --all-features` schema with
# `leptoskit_cloud/server` unified (matching `devenv shell test:all`), so it
# runs alongside `leptoskit_cloud_app`.
cloud_apps=(
	demo_service
	leptoskit_cloud_app
	leptoskit_cloud_notifications
	leptoskit_cloud_platform
	leptoskit_cloud_runtime
	leptoskit_cloud_worker
)
cloud_all=(
	leptoskit_cloud
	"${cloud_apps[@]}"
)
services=(
	leptoskit_admin
	leptoskit_admin_pages
	leptoskit_analytics
	leptoskit_analytics_macros
	leptoskit_apm
	leptoskit_app
	leptoskit_axum
	leptoskit_build
	leptoskit_deploy_console
	leptoskit_docs
	leptoskit_email
	leptoskit_mcp
	leptoskit_mcp_codegen
	leptoskit_mcp_macros
	leptoskit_mcp_ui
	leptoskit_notifications
	leptoskit_playground_server
	leptoskit_rpc
	leptoskit_rpc_codegen
	leptoskit_rpc_guest_fixture
	leptoskit_rpc_macros
)
# The trybuild tests compile every fixture against `leptoskit` with all of
# its features, the slowest single test in the suite.
compile_errors=(leptoskit leptoskit_rpc)
windows=(
	gallery
	leptoskit_plugin_accessibility
	leptoskit_plugin_arguments
	leptoskit_plugin_autostart
	leptoskit_plugin_dialog
	leptoskit_plugin_document_picker
	leptoskit_plugin_filesystem
	leptoskit_plugin_keep_awake
	leptoskit_plugin_logging
	leptoskit_plugin_menu
	leptoskit_plugin_network
	leptoskit_plugin_network_info
	leptoskit_plugin_power_monitor
	leptoskit_plugin_shell
	leptoskit_plugin_single_instance
	leptoskit_plugin_sqlite
	leptoskit_plugin_store
	leptoskit_plugin_tray
	leptoskit_windows
	platform_probe
)
macos_core=(
	gallery
	leptoskit_appkit
	leptoskit_bridge_ffi
	leptoskit_testing
	observatory_example
	platform_probe
	postcard_example
)
macos_plugins=(
	leptoskit_plugin_accessibility
	leptoskit_plugin_arguments
	leptoskit_plugin_autostart
	leptoskit_plugin_battery
	leptoskit_plugin_clipboard
	leptoskit_plugin_device
	leptoskit_plugin_dialog
	leptoskit_plugin_document_picker
	leptoskit_plugin_global_shortcut
	leptoskit_plugin_haptics
	leptoskit_plugin_keep_awake
	leptoskit_plugin_linking
	leptoskit_plugin_localization
	leptoskit_plugin_menu
	leptoskit_plugin_network
	leptoskit_plugin_network_info
	leptoskit_plugin_secure_store
	leptoskit_plugin_shell
	leptoskit_plugin_single_instance
	leptoskit_plugin_tray
	leptoskit_plugin_web_auth
	leptoskit_plugin_window_state
)
macos=(
	"${macos_core[@]}"
	"${macos_plugins[@]}"
)
# The CLI's tests change with the OS as much as any plugin's: Windows runs
# the codepush keygen ACL tests (tests/cli.rs) and the publish tests' OpenSSL
# key generation, macOS runs `doctor`'s macOS-only checks (tests/doctor.rs),
# and src/native, src/dev, and their kin carry per-OS branches under
# `cfg(test)`. Its test binaries are the largest in the workspace, so each
# desktop OS runs them in a leg of their own beside the platform shard
# rather than stretching that shard's build budget. `leptoskit_app`'s broker
# test stops its server through Windows' terminate-and-reap path (the
# `cfg(not(unix))` `stop` in tests/server.rs) and shares the CLI's server
# dependency graph, so it joins the Windows leg.
windows_cli=(
	leptoskit_app
	leptoskit_cli
)
macos_cli=(leptoskit_cli)

metadata_json() {
	cargo metadata --locked --no-deps --format-version 1
}

plugin_packages() {
	metadata_json |
		jq -r '.packages[].name | select(startswith("leptoskit_plugin_") or . == "leptoskit_sensor")' |
		tr -d '\r' |
		sort
}

example_packages() {
	local crates_prefix="$repo_root/crates/"
	metadata_json |
		jq -r --arg prefix "$crates_prefix" '.packages[] | select((.manifest_path | startswith($prefix) | not) and .name != "demo_service") | .name' |
		tr -d '\r' |
		sort
}

shard="${1:-}"
shift || true
targets=()
skip=()
run_doc=false
case "$shard" in
compile-errors)
	selected=("${compile_errors[@]}")
	targets=(--test ui)
	;;
database) selected=("${database[@]}") ;;
cli) selected=("${cli[@]}") ;;
cloud-control)
	selected=(leptoskit_cloud)
	targets=(--test authorization --test control)
	;;
cloud-core)
	selected=(leptoskit_cloud)
	targets=(--lib --bins)

	while IFS= read -r test_target; do
		[ -n "$test_target" ] && targets+=(--test "$test_target")
	done < <(
		metadata_json |
			jq -r '.packages[] | select(.name == "leptoskit_cloud") | .targets[] | select(.kind[] == "test") | .name | select(. != "authorization" and . != "control")' |
			tr -d '\r' |
			sort
	)
	run_doc=true
	;;
cloud-apps) selected=("${cloud_apps[@]}") ;;
services) selected=("${services[@]}") ;;
plugins)
	selected=()

	while IFS= read -r package; do
		[ -n "$package" ] && selected+=("$package")
	done < <(plugin_packages)
	;;
examples)
	selected=()

	while IFS= read -r package; do
		[ -n "$package" ] && selected+=("$package")
	done < <(example_packages)
	;;
workspace)
	excluded=()

	while IFS= read -r package; do
		[ -n "$package" ] && excluded+=("$package")
	done < <(
		printf '%s\n' "${database[@]}" "${cli[@]}" "${cloud_all[@]}" "${services[@]}"
		plugin_packages
		example_packages
	)
	selected=()

	while IFS= read -r package; do
		[ -n "$package" ] && selected+=("$package")
	done < <(
		metadata_json |
			jq -r '.packages[].name' |
			tr -d '\r' |
			grep -vxF -f <(printf '%s\n' "${excluded[@]}") |
			sort
	)
	# `compile-errors` runs these.
	skip=(--skip compile_errors)
	;;
windows) selected=("${windows[@]}") ;;
macos-core) selected=("${macos_core[@]}") ;;
macos-plugins) selected=("${macos_plugins[@]}") ;;
macos) selected=("${macos[@]}") ;;
windows-cli) selected=("${windows_cli[@]}") ;;
macos-cli) selected=("${macos_cli[@]}") ;;
*)
	echo "usage: $0 compile-errors|database|cli|cloud-control|cloud-core|cloud-apps|services|plugins|examples|workspace|windows|windows-cli|macos-core|macos-plugins|macos|macos-cli [cargo test arguments...]" >&2

	exit 2
	;;
esac

if [ "${#selected[@]}" -eq 0 ]; then
	echo "test-shard: shard '$shard' resolved to zero packages" >&2
	exit 1
fi

packages=()

for package in "${selected[@]}"; do
	packages+=(--package "$package")
done

arguments=("$@")
no_run=false

for argument in "${arguments[@]+"${arguments[@]}"}"; do
	if [ "$argument" = "--no-run" ]; then no_run=true; fi
done

if [ "${#skip[@]}" -gt 0 ]; then
	separated=false

	for argument in "${arguments[@]+"${arguments[@]}"}"; do
		if [ "$argument" = "--" ]; then separated=true; fi
	done

	if [ "$separated" = false ]; then arguments+=(--); fi
	arguments+=("${skip[@]}")
fi

set -x

if [ "$run_doc" = true ] && [ "$no_run" = false ]; then
	cargo test --locked --all-features "${packages[@]}" --doc "${arguments[@]+"${arguments[@]}"}"
fi
exec cargo test --locked --all-features "${packages[@]}" "${targets[@]+"${targets[@]}"}" "${arguments[@]+"${arguments[@]}"}"
