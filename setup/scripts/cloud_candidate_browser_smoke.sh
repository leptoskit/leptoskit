#!/usr/bin/env bash
# Runs the packaged Cloud console browser smoke against an immutable control
# image digest before any production credential is read.
#
# Coordination with `crates/leptoskit_cloud_app/tests/console_image_browser.mjs`:
#   When the full end-to-end console browser suite is present in the checkout,
#   this script delegates directly to it with the exact immutable image digest.
#   Otherwise it runs the lightweight loopback browser smoke in
#   `setup/scripts/cloud_candidate_browser_smoke.mjs`, which boots a disposable
#   SQLite control container on loopback (zero production credentials), checks
#   `/readyz`, verifies `/_leptoskit/pkg/leptoskit_cloud_app.{js,_bg.wasm}`,
#   and drives headless Chrome to confirm Wasm hydration and interactive
#   controls with zero asset/page errors.
#
#   A rollback (`ROLLBACK=1`) always runs the lightweight smoke. The full suite
#   describes the console on `main`, and an older image fails it for bugs that
#   were fixed since, which would block the rollback when it is needed.
set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo_root="$(cd -- "$script_dir/../.." && pwd -P)"

docker_cmd="${CLOUD_SMOKE_DOCKER:-docker}"
deno_cmd="${CLOUD_SMOKE_DENO:-deno}"
skip_pull="${CLOUD_SMOKE_SKIP_PULL:-0}"
console_test="${CLOUD_SMOKE_CONSOLE_TEST:-$repo_root/crates/leptoskit_cloud_app/tests/console_image_browser.mjs}"
fallback_test="${CLOUD_SMOKE_FALLBACK_TEST:-$script_dir/cloud_candidate_browser_smoke.mjs}"

fail() {
	printf 'cloud candidate browser smoke: %s\n' "$*" >&2
	exit 1
}

image="${CONTROL_IMAGE:-}"
if [ -z "$image" ]; then
	repo="${GITHUB_REPOSITORY:-}"
	digest="${CONTROL_DIGEST:-}"
	[ -n "$repo" ] || fail "CONTROL_IMAGE or GITHUB_REPOSITORY + CONTROL_DIGEST is required"
	[[ "$repo" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] ||
		fail "GITHUB_REPOSITORY '${repo}' is not an owner/repository pair"
	[[ "$digest" =~ ^sha256:[a-f0-9]{64}$ ]] ||
		fail "CONTROL_DIGEST must be a lowercase sha256:<64 hex> digest, got '${digest}'"
	image="ghcr.io/${repo,,}/leptoskit-cloud-control@${digest}"
fi

# Strictly refuse mutable tags (including `:tag@sha256:...` hybrid refs).
[[ "$image" =~ ^ghcr\.io/[a-z0-9._-]+/[a-z0-9._-]+/leptoskit-cloud-control@sha256:[a-f0-9]{64}$ ]] ||
	fail "CONTROL_IMAGE must be a tagless immutable ghcr.io/.../leptoskit-cloud-control@sha256:<64 hex> reference, got '${image}'"

command -v "$docker_cmd" >/dev/null 2>&1 || fail "required command not found: ${docker_cmd}"
command -v "$deno_cmd" >/dev/null 2>&1 || fail "required command not found: ${deno_cmd}"

if [ "$skip_pull" != "1" ]; then
	"$docker_cmd" pull "$image"
fi

if [ "${ROLLBACK:-0}" != "1" ] && [ -f "$console_test" ]; then
	printf 'cloud candidate browser smoke: delegating to %s for %s\n' "$console_test" "$image"
	LEPTOSKIT_CLOUD_CONTROL_IMAGE="$image" \
		"$deno_cmd" test \
		--allow-env --allow-read --allow-net --allow-run --allow-write \
		"$console_test"
else
	[ -f "$fallback_test" ] || fail "fallback smoke script not found: ${fallback_test}"
	printf 'cloud candidate browser smoke: running loopback smoke %s for %s\n' "$fallback_test" "$image"
	LEPTOSKIT_CLOUD_CONTROL_IMAGE="$image" \
		"$deno_cmd" test \
		--allow-env --allow-read --allow-net --allow-run --allow-write \
		"$fallback_test"
fi
