#!/usr/bin/env bash
# Builds and tests a deterministic slice of the Apple Swift plugin packages
# (`crates/leptoskit_plugin_*/Package.swift` and `crates/leptoskit_sensor/Package.swift`)
# against the host `leptoskit_bridge_ffi` static library and the iOS simulator SDK.
#
#   setup/scripts/apple_swift_plugins.sh 1 6
#   setup/scripts/apple_swift_plugins.sh all
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo_root"

mode="${1:-}"
total="${2:-}"

if [ "$mode" = "all" ]; then
	shard=1
	total=1
elif [[ "$mode" =~ ^[1-9][0-9]*$ ]] && [[ "$total" =~ ^[1-9][0-9]*$ ]] && [ "$mode" -le "$total" ]; then
	shard="$mode"
else
	echo "usage: $0 <shard> <total> | all" >&2
	exit 2
fi

manifests=()
while IFS= read -r manifest; do
	[ -n "$manifest" ] && manifests+=("$manifest")
done < <(
	shopt -s nullglob
	printf '%s\n' crates/leptoskit_plugin_*/Package.swift crates/leptoskit_sensor/Package.swift | sort
)

selected=()
for index in "${!manifests[@]}"; do
	if [ $((index % total)) -eq $((shard - 1)) ]; then
		selected+=("${manifests[$index]}")
	fi
done

if [ "${#selected[@]}" -eq 0 ]; then
	echo "apple_swift_plugins: shard $shard/$total matched zero Swift packages" >&2
	exit 1
fi

echo "apple_swift_plugins: shard $shard/$total (${#selected[@]} of ${#manifests[@]} packages)"

rust_lib="$PWD/target/debug"
if [ "${SKIP_BRIDGE_BUILD:-0}" = "1" ] && [ -f "$rust_lib/libleptoskit_bridge_ffi.a" ]; then
	echo "apple_swift_plugins: reusing prebuilt $rust_lib/libleptoskit_bridge_ffi.a"
else
	cargo build --locked --package leptoskit_bridge_ffi --features async-host
fi
sim_sdk="$(xcrun --sdk iphonesimulator --show-sdk-path)"

count=0
for manifest in "${selected[@]}"; do
	count=$((count + 1))
	plugin="$(dirname "$manifest")"
	echo "[$count/${#selected[@]}] $plugin"
	if [ -d "$plugin/apple-tests" ] || [ -d "$plugin/tests/apple" ]; then
		swift test --package-path "$plugin" -Xlinker -L -Xlinker "$rust_lib"
	else
		swift build --package-path "$plugin" -Xlinker -L -Xlinker "$rust_lib"
	fi
	swift build --package-path "$plugin" \
		--triple arm64-apple-ios17.0-simulator \
		--sdk "$sim_sdk"
done
