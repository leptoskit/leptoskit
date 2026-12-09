#!/usr/bin/env bash
# Build on Linux; the resulting archive contains no credentials or state.
set -euo pipefail
umask 022

if [[ $# != 2 ]]; then
	echo "usage: $0 HTTPS_ORIGIN OUTPUT_DIRECTORY" >&2
	exit 2
fi
pilot_origin="$1"
pilot_output="$(realpath -ms "$2")"
if [[ "$pilot_origin" =~ [[:space:]@?#] ]] ||
	[[ ! "$pilot_origin" =~ ^[Hh][Tt][Tt][Pp][Ss]://([^/:@?#]+|\[[0-9A-Fa-f:.]+\])(:443)?/?$ ]]; then
	echo "use a public HTTPS origin without credentials, path, query or fragment" >&2
	exit 1
fi
if [[ "$(uname -s)" != Linux ]]; then
	echo "Build the hosted pilot on Linux so its broker runs on the deployment host." >&2
	exit 2
fi
if [[ -e "$pilot_output" || -L "$pilot_output" || -e "$pilot_output.tar.gz" || -L "$pilot_output.tar.gz" ]]; then
	echo "Choose a new output directory; existing releases are never overwritten." >&2
	exit 2
fi

pilot_root="$(git rev-parse --show-toplevel)"
cd "$pilot_root"
if [[ -n "$(git status --porcelain)" ]]; then
	echo "Commit the candidate first so release.json identifies the complete source." >&2
	exit 2
fi
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
pilot_target="$(rustc -vV | sed -n 's/^host: //p')"
pilot_target_dir="$(cargo metadata --locked --no-deps --format-version 1 | jq -er '.target_directory')"
pilot_revision="$(git rev-parse HEAD)"
mkdir -p "$(dirname "$pilot_output")"
pilot_stage="$(mktemp -d "${pilot_output}.tmp.XXXXXX")"
trap 'rm -rf "$pilot_stage"' EXIT
chmod 0755 "$pilot_stage"

cargo build --locked --release --target "$pilot_target" -p leptoskit_cli --bin leptoskit
cargo build --locked --release --target "$pilot_target" -p leptoskit_app --features site --bins
"$pilot_target_dir/$pilot_target/release/leptoskit-site" \
	--url "$pilot_origin" \
	--cli "$pilot_target_dir/$pilot_target/release/leptoskit" \
	--out "$pilot_stage/site" --release
install -m 0755 "$pilot_target_dir/$pilot_target/release/leptoskit-cloud" "$pilot_stage/leptoskit-cloud"
mkdir "$pilot_stage/systemd"
install -m 0644 crates/leptoskit_app/deploy/leptoskit-cloud.service "$pilot_stage/systemd/"
install -m 0644 crates/leptoskit_app/deploy/leptoskit-cloud.sysusers "$pilot_stage/systemd/"
install -m 0644 crates/leptoskit_app/deploy/broker.env.example "$pilot_stage/"

elf_magic="$(head -c 4 "$pilot_stage/leptoskit-cloud" | od -An -tx1 | tr -d ' \n')"
if [[ "$elf_magic" != "7f454c46" ]]; then
	echo "the deployment broker must be a Linux ELF executable" >&2
	exit 1
fi
linkage="$(readelf -l -d "$pilot_stage/leptoskit-cloud")"
if grep -qF '/nix/store/' <<<"$linkage"; then
	echo "the broker requires the Nix store; build with the system Linux compiler" >&2
	exit 1
fi

os_release=""
if [[ -f /etc/os-release ]]; then
	os_release="/etc/os-release"
elif [[ -f /usr/lib/os-release ]]; then
	os_release="/usr/lib/os-release"
fi
build_os_id=""
build_os_version=""
if [[ -n "$os_release" ]]; then
	build_os_id="$(awk -F= '/^ID=/{sub(/^ID=/,""); gsub(/^["'\'']|["'\'']$/,""); v=$0} END{printf "%s", v}' "$os_release")"
	build_os_version="$(awk -F= '/^VERSION_ID=/{sub(/^VERSION_ID=/,""); gsub(/^["'\'']|["'\'']$/,""); v=$0} END{printf "%s", v}' "$os_release")"
fi

jq -n \
	--arg revision "$pilot_revision" \
	--arg origin "${pilot_origin%/}" \
	--arg target "$pilot_target" \
	--arg os_id "$build_os_id" \
	--arg os_ver "$build_os_version" \
	'{
		revision: $revision,
		origin: $origin,
		target: $target,
		build_os: {
			id: (if $os_id == "" then null else $os_id end),
			version: (if $os_ver == "" then null else $os_ver end)
		}
	}' >"$pilot_stage/release.json"

(
	cd "$pilot_stage"
	find . -type f ! -path './SHA256SUMS' | sed 's|^\./||' | LC_ALL=C sort | while IFS= read -r rel; do
		digest="$(sha256sum "$rel" | awk '{print $1}')"
		printf '%s  %s\n' "$digest" "$rel"
	done >SHA256SUMS
)
mv "$pilot_stage" "$pilot_output"
tar -C "$pilot_output" -czf "$pilot_output.tar.gz" .
echo "Hosted pilot bundle: $pilot_output.tar.gz"
