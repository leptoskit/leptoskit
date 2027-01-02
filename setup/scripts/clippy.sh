#!/usr/bin/env bash
# Runs clippy with every warning denied: rustc's, clippy's, and cargo's own,
# such as an unused dependency.
#
#   setup/scripts/clippy.sh                       the host, and the file routes example
#   setup/scripts/clippy.sh --shard <shard>       one workspace slice on the host
#   setup/scripts/clippy.sh --shard <shard> <target>
#   setup/scripts/clippy.sh aarch64-apple-ios     the workspace for another target
#   setup/scripts/clippy.sh wasm32-unknown-unknown
#
# Shards (disjoint partition of all workspace packages):
#
#   cloud-and-cli      the CLI, cloud crates, notifications, MCP, and docs/app tools
#   data-and-plugins   auth, db, admin, RPC, sensor, and every `leptoskit_plugin_*`
#   core-and-examples  every other workspace package (catch-all), plus standalone
#                      workspaces on host runs
#
# Code behind `cfg(target_os = …)` or `cfg(target_arch = "wasm32")` only
# compiles, and so only lints, for that target. CI runs this on each
# platform's runner with the targets it can check, so no platform's code goes
# unlinted.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo_root"

# Git for Windows puts its own MSYS perl first on the path, and that perl
# lacks the modules OpenSSL's Configure needs to build `openssl-sys` with the
# `vendored` feature. Strawberry Perl, which the Windows runner also has,
# does. This is a no-op elsewhere, where the directory does not exist.
if [ -d /c/Strawberry/perl/bin ]; then
	export PATH="/c/Strawberry/perl/bin:$PATH"
fi

# `build.warnings` fails the run on any warning without changing rustc's
# flags, so it reuses the build cache, unlike `-D warnings`.
# `--keep-going` lints every package even after one fails, so a run reports
# every warning at once.
deny=(--locked --keep-going --config 'build.warnings="deny"')

shard_cloud_and_cli=(
	admin_demo
	demo_pages
	demo_service
	leptoskit_apm
	leptoskit_app
	leptoskit_build
	leptoskit_cli
	leptoskit_cloud
	leptoskit_cloud_app
	leptoskit_cloud_notifications
	leptoskit_cloud_platform
	leptoskit_cloud_runtime
	leptoskit_cloud_worker
	leptoskit_deploy_console
	leptoskit_docs
	leptoskit_docs_site
	leptoskit_email
	leptoskit_mcp
	leptoskit_mcp_codegen
	leptoskit_mcp_macros
	leptoskit_mcp_ui
	leptoskit_notifications
	leptoskit_playground_server
	mcp_budget_example
)

shard_data_fixed=(
	analytics_app
	analytics_guest_probe
	analytics_service
	auth_pages_example
	harbor_example
	huddle
	huddle_api
	huddle_app
	huddle_db
	huddle_ios
	huddle_load
	huddle_macos
	leptoskit_admin
	leptoskit_admin_pages
	leptoskit_analytics
	leptoskit_analytics_macros
	leptoskit_auth
	leptoskit_auth_ui
	leptoskit_axum
	leptoskit_db
	leptoskit_db_client_fixture
	leptoskit_db_macros
	leptoskit_db_pack_fixture
	leptoskit_db_schema
	leptoskit_db_studio_fixture
	leptoskit_idp
	leptoskit_rpc
	leptoskit_rpc_codegen
	leptoskit_rpc_guest_fixture
	leptoskit_rpc_macros
	leptoskit_sensor
	services_echo
)

workspace_packages() {
	cargo metadata --locked --no-deps --format-version 1 |
		jq -r '.packages[].name' |
		tr -d '\r' |
		sort
}

resolve_shard_packages() {
	local shard="$1"
	local all_plugins=()

	while IFS= read -r package; do
		[ -n "$package" ] && all_plugins+=("$package")
	done < <(workspace_packages | grep '^leptoskit_plugin_' || true)

	local data_and_plugins=("${shard_data_fixed[@]}" "${all_plugins[@]}")

	case "$shard" in
	cloud-and-cli)
		printf '%s\n' "${shard_cloud_and_cli[@]}"
		;;
	data-and-plugins)
		printf '%s\n' "${data_and_plugins[@]}" | sort -u
		;;
	core-and-examples)
		workspace_packages |
			grep -vxF -f <(printf '%s\n' "${shard_cloud_and_cli[@]}" "${data_and_plugins[@]}")
		;;
	*)
		echo "clippy: unknown shard '$shard' (expected cloud-and-cli|data-and-plugins|core-and-examples)" >&2
		exit 2
		;;
	esac
}

clippy_shard_args() {
	local shard="$1"
	local package
	shard_package_args=()

	while IFS= read -r package; do
		[ -n "$package" ] && shard_package_args+=(--package "$package")
	done < <(resolve_shard_packages "$shard")

	if [ "${#shard_package_args[@]}" -eq 0 ]; then
		echo "clippy: shard '$shard' resolved to zero packages" >&2
		exit 1
	fi
}

host_standalone() {
	echo "clippy: examples/file_routes"
	cargo clippy "${deny[@]}" --manifest-path examples/file_routes/Cargo.toml --all-targets
	echo "clippy: examples/dev_client"
	cargo clippy "${deny[@]}" --manifest-path examples/dev_client/Cargo.toml --all-targets
	echo "clippy: devtools"
	cargo clippy "${deny[@]}" --manifest-path devtools/Cargo.toml --all-targets
}

host() {
	if [ -n "$clippy_shard" ]; then
		clippy_shard_args "$clippy_shard"
		echo "clippy: host (shard: $clippy_shard)"
		cargo clippy "${deny[@]}" "${shard_package_args[@]}" --all-features --all-targets

		if [ "$clippy_shard" = "core-and-examples" ]; then
			host_standalone
		fi

		return
	fi
	echo "clippy: host"
	cargo clippy "${deny[@]}" --workspace --all-features --all-targets
	host_standalone
}

# The workspace with every feature on cannot build for wasm: features unify
# across packages and pull in host-only dependencies. The packages with
# browser or guest code are linted in groups instead, each with the widest
# set of features and targets that builds for wasm.
#
# Every feature, every target.
wasm_full=(
	gallery leptoskit_3d leptoskit_bench_counter leptoskit_bench_guest leptoskit_bench_screen leptoskit_bridge
	leptoskit_canvas leptoskit_canvist
	leptoskit_extension
	leptoskit_l10n
	leptoskit_plugin_age_range leptoskit_plugin_app_integrity leptoskit_plugin_asset leptoskit_plugin_diagnostics leptoskit_plugin_blob leptoskit_plugin_accelerometer leptoskit_plugin_accessibility leptoskit_plugin_android_alarm_manager leptoskit_plugin_android_intent leptoskit_plugin_application leptoskit_plugin_app_usage leptoskit_plugin_audio leptoskit_plugin_recorder
	leptoskit_plugin_autostart
	leptoskit_plugin_barometer leptoskit_plugin_background_task leptoskit_plugin_battery leptoskit_plugin_brightness
	leptoskit_plugin_calendar leptoskit_plugin_camera leptoskit_plugin_cellular leptoskit_plugin_contacts leptoskit_plugin_crypto leptoskit_plugin_device_keys leptoskit_plugin_device_motion leptoskit_plugin_dialog
	leptoskit_plugin_document_picker
	leptoskit_plugin_global_shortcut leptoskit_plugin_gyroscope leptoskit_plugin_health leptoskit_plugin_home_widgets
	leptoskit_plugin_http leptoskit_plugin_image_manipulator leptoskit_plugin_image_picker
	leptoskit_plugin_light_sensor
	leptoskit_plugin_local_authentication leptoskit_plugin_magnetometer leptoskit_plugin_maps leptoskit_plugin_media_library leptoskit_plugin_menu
	leptoskit_plugin_network_info
	leptoskit_plugin_os leptoskit_plugin_print leptoskit_plugin_passkeys leptoskit_plugin_pedometer
	leptoskit_plugin_screen_capture leptoskit_plugin_secure_store leptoskit_plugin_sensors
	leptoskit_plugin_sharing
	leptoskit_plugin_shell leptoskit_plugin_single_instance leptoskit_plugin_sqlite
	leptoskit_plugin_store_review leptoskit_plugin_thermal leptoskit_plugin_tracking_transparency leptoskit_plugin_tray
	leptoskit_plugin_web_auth leptoskit_plugin_websocket leptoskit_plugin_window_state leptoskit_query
	leptoskit_rive leptoskit_router leptoskit_testing_library plugin_guest_probe plugin_replies_probe
	sketchnote_example
	timer_guest_probe
)
# Every feature, the library only: their tests need the host.
wasm_library=(
	leptoskit_native leptoskit_plugin_arguments leptoskit_plugin_clipboard
	leptoskit_plugin_device leptoskit_plugin_filesystem leptoskit_plugin_haptics
	leptoskit_plugin_keep_awake leptoskit_plugin_linking leptoskit_plugin_live_photo leptoskit_plugin_localization
	leptoskit_plugin_location leptoskit_plugin_logging leptoskit_plugin_network
	leptoskit_plugin_notifications leptoskit_plugin_permissions
	leptoskit_plugin_screen_orientation leptoskit_plugin_speech leptoskit_sensor
	leptoskit_testing leptoskit_use leptoskit_xr
)
# Default features, the library only: some of their features need the host.
wasm_default_library=(
	hooks_guest_probe islands_example leptoskit leptoskit_analytics leptoskit_auth leptoskit_codepush leptoskit_db
	leptoskit_plugin_store leptoskit_reactive leptoskit_tui soundboard_example
)
# Default features, every target: posture's `guest` feature leaves out the
# browser module, and with it the only use of the browser dependencies, and
# opencode's features build its native runner.
wasm_default=(leptoskit_plugin_posture opencode_example)

wasm() {
	wasm_group "every feature, every target" "${wasm_full[@]/#/--package=}" --all-features --all-targets
	wasm_group "every feature, library" "${wasm_library[@]/#/--package=}" --all-features --lib
	wasm_group "default features, library" "${wasm_default_library[@]/#/--package=}" --lib
	wasm_group "default features, every target" "${wasm_default[@]/#/--package=}" --all-targets
	# The DevTools interface is its own workspace: a browser client (`web`),
	# the browser DevTools panel (`extension`), and the standalone desktop
	# debugger guest (`native`).
	wasm_group "the DevTools interface" --manifest-path devtools/Cargo.toml --lib --features web
	wasm_group "the DevTools panel" --manifest-path devtools/Cargo.toml --lib --features extension
	wasm_group "the DevTools desktop guest" --manifest-path devtools/Cargo.toml --lib --features native
	# The DevTools web agent and its hooks; the `host` agent is native only.
	wasm_group "the DevTools web agent" --package=leptoskit_devtools --no-default-features --features web,query,form --lib
	# The RPC client, once per way it reaches the server: its server features
	# can't build for wasm, and `web` and `guest` pick different sockets.
	wasm_group "leptoskit_rpc in the browser" --package=leptoskit_rpc --no-default-features --features web --lib
	wasm_group "leptoskit_rpc in a guest" --package=leptoskit_rpc --no-default-features --features guest --lib
	wasm_group "leptoskit_wire no_std" --package=leptoskit_wire --no-default-features --lib
	# Huddle's app, once in the browser and once as the native apps' guest:
	# its `web` and `native` features pick different clients.
	wasm_group "huddle in the browser" --package=huddle_app --features csr --lib
	wasm_group "huddle in a guest" --package=huddle_app --features native --lib
	# The deployment app shares screens, with separate browser and guest clients.
	wasm_group "the deployment app in the browser" --package=leptoskit_app --features csr --lib
	wasm_group "the deployment app in a guest" --package=leptoskit_app --features native --lib
	wasm_group "the deployment console" --package=leptoskit_deploy_console --features csr --lib
	wasm_group "the generated auth pages" --package=auth_pages_example --features web --all-targets
	# Field is a standalone workspace. Its browser tests must not pull in the
	# native fixtures' interpreter and threaded timer host.
	wasm_group "the Field browser example" --manifest-path examples/file_routes/Cargo.toml --features web --all-targets
	# Its other tests draw without a window, which only the host can.
	wasm_group "games in the browser" --package=leptoskit_game --features web --lib --test browser
	# Audio's guest feature replaces its web implementation; lint the browser
	# engine separately so enabling every feature cannot hide it.
	wasm_group "the browser audio engine" --package=leptoskit_plugin_audio --no-default-features --features browser --all-targets
	# The notifications browser client: its service feature needs the host,
	# so lint exactly the client build an app compiles.
	wasm_group "the notifications browser client" --package=leptoskit_notifications --no-default-features --features browser --lib
	# The Solana adapter uses separate browser and interpreted wallet clients.
	wasm_group "the Solana wallet in a guest" --package=solana_kit_leptoskit --features wallet-session,wallet-ui --lib
	wasm_group "the Solana wallet in a browser" --package=solana_kit_leptoskit --features wallet-browser-ui --lib
}

wasm_group() {
	local description="$1"
	shift
	echo "clippy: wasm32-unknown-unknown, $description"
	cargo clippy "${deny[@]}" --target wasm32-unknown-unknown "$@"
}

clippy_shard=""
if [ "${1:-}" = "--shard" ]; then
	if [ "$#" -lt 2 ]; then
		echo "clippy: --shard requires a shard name" >&2
		exit 2
	fi
	clippy_shard="$2"
	shift 2
fi

if [ "$#" -eq 0 ]; then
	host
	exit 0
fi

# Dependencies with C sources (SQLite, ring, the tree-sitter grammars) need a
# C compiler for the target. The NDK's clang is Android's.
android_compiler() {
	local target="$1"
	# GitHub's Ubuntu runners name their newest NDK ANDROID_NDK_LATEST_HOME.
	ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-${ANDROID_NDK_LATEST_HOME:-}}"
	if [ -z "$ANDROID_NDK_HOME" ]; then
		echo "clippy: set ANDROID_NDK_HOME to lint $target" >&2
		exit 1
	fi
	local host
	case "$(uname -s)" in
	Darwin) host=darwin-x86_64 ;;
	*) host=linux-x86_64 ;;
	esac
	local toolchain="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$host"
	local variable="${target//-/_}"
	local api_target="${target}24"
	export "CC_$variable=$toolchain/bin/$api_target-clang"
	# The native Rive runtime builds C++.
	export "CXX_$variable=$toolchain/bin/$api_target-clang++"
	# A compiler cache can hide the API suffix from cc-rs, which then adds an
	# unversioned --target. NDK 30 rejects that; keep the API explicit in the
	# flags appended after cc-rs's defaults.
	local flags flag_variable
	for flags in CFLAGS CXXFLAGS; do
		flag_variable="${flags}_$variable"
		export "$flag_variable=${!flag_variable:-${!flags:-}} --target=$api_target"
	done
	export "AR_$variable=$toolchain/bin/llvm-ar"
	# OpenSSL archives its static libraries with the toolchain's ranlib, and
	# derives the command from the target triple unless this is set, which names
	# a binary the runner does not have.
	export "RANLIB_$variable=$toolchain/bin/llvm-ranlib"
	# bindgen (QuickJS, in the native benchmark) reads the headers too.
	export "BINDGEN_EXTRA_CLANG_ARGS_$variable=--sysroot=$toolchain/sysroot --target=$api_target"
}

run_target_clippy() {
	local target="$1"
	if [ -n "$clippy_shard" ]; then
		clippy_shard_args "$clippy_shard"
		echo "clippy: $target (shard: $clippy_shard)"
		cargo clippy "${deny[@]}" "${shard_package_args[@]}" --all-features --all-targets --target "$target"
	else
		echo "clippy: $target"
		cargo clippy "${deny[@]}" --workspace --all-features --all-targets --target "$target"
	fi
}

for target in "$@"; do
	case "$target" in
	wasm32-unknown-unknown)

		if [ -n "$clippy_shard" ]; then
			echo "clippy: --shard is not supported with wasm32-unknown-unknown" >&2
			exit 2
		fi
		wasm
		;;
	*-linux-android)
		android_compiler "$target"
		run_target_clippy "$target"
		;;
	*)

		run_target_clippy "$target"
		;;
	esac
done
