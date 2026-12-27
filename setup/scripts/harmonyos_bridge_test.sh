#!/usr/bin/env bash
# Runs the HarmonyOS bridge in Node, which shares HarmonyOS's Node-API: builds
# harmonyos/bridge.cpp with a Rust app that has a service, then tests how the
# page's calls, the service's wakes, and closing work together. Needs Node with
# its headers and a C++17 compiler.
set -euo pipefail
cd "$(dirname "$0")/../.."
bridge="crates/leptoskit_bridge_ffi"
headers="$(dirname "$(dirname "$(node -p process.execPath)")")/include/node"
test -f "$headers/node_api.h"
cargo build --locked -p leptoskit_bridge_ffi --example harmonyos_test_host --features app
target="$(cargo metadata --locked --format-version 1 --no-deps | node -p 'JSON.parse(require("fs").readFileSync(0)).target_directory')"
output="$target/harmonyos-bridge"
mkdir -p "$output"
"${CXX:-c++}" -std=c++17 -Wall -Wextra -Werror -fPIC -shared \
	-isystem "$headers" -I "$bridge/include" -I "$bridge/harmonyos/testing" \
	"$bridge/harmonyos/bridge.cpp" "$target/debug/examples/libharmonyos_test_host.a" \
	-ldl -lm -lpthread -o "$output/leptoskit.node"
LEPTOSKIT_BRIDGE_ADDON="$output/leptoskit.node" \
	node --expose-gc --test "$bridge/harmonyos/testing/bridge_test.mjs"
