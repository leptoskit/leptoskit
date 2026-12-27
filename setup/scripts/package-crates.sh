#!/usr/bin/env bash
# Package every crate a release publishes, each from exactly the files it
# ships, and build it on its own from that package. Release pull requests and
# publication both run this, so a crate that only builds beside the rest of
# the workspace fails before its release is merged.
#
# Arguments go to `cargo package`: `--no-verify` packages without building.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo_root"

# `cargo package --workspace` also reaches the members that set
# `publish = false` (the example apps, test fixtures and setup crates), and
# refuses their path-only dependencies, because a packaged manifest has to
# name a registry version. Those packages never ship, so they're left out here
# instead of carrying versions nothing would resolve.
metadata="$(cargo metadata --no-deps --format-version 1)"
excludes=()
while IFS= read -r package; do
	excludes+=("--exclude" "$package")
done < <(jq -r '.packages[] | select(.publish == []) | .name' <<<"$metadata")

cargo package --workspace --locked --allow-dirty "${excludes[@]}" "$@"
