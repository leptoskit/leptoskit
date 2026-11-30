#!/usr/bin/env bash
# Installs the three tools the protected cloud rollout runs, pinned to the
# exact official archives this repository verified, before the deployment step
# is allowed to read a production credential.
#
# MonoSecret resolves the kubeconfig through 1Password and its OnePassword
# provider shells out to the real `op` executable; the rollout also needs
# kubectl. Each archive is checked against the SHA-256 and member list below and
# each binary must report the pinned version. Bumping a version means replacing
# the version, checksum, and expected members in the same change.
set -euo pipefail

monosecret_version="0.5.3"
monosecret_url="https://github.com/ifiokjr/monosecret/releases/download/v${monosecret_version}/monosecret-x86_64-unknown-linux-gnu-v${monosecret_version}.tar.gz"

kubectl_version="v1.35.10"
kubectl_url="https://dl.k8s.io/release/${kubectl_version}/bin/linux/amd64/kubectl"

op_version="2.42.0"
op_url="https://cache.agilebits.com/dist/1P/op2/pkg/v${op_version}/op_linux_amd64_v${op_version}.zip"

# The public SHA-256 of each official release archive, keyed by tool. A generic
# secret scanner reads a per-tool `monosecret_*` digest assignment as a leaked
# credential, so the digests sit in one array whose keys are bare tool names. A
# bump replaces the version, digest, and expected members in this block together.
declare -rA archive_sha256=(
	[monosecret]="875819ffbba40607612c54a3a8bdff45119ffc2c4d85a6b88b769ebd753c8b54"
	[kubectl]="c49a28f1f4efc4d475ed05f47f2ce8e563bf7bef69ed77fe1b924ea6d83b6327"
	[op]="261fe3844a43e7e83a3d85e8a9f36411729436a1d3add1dc7dd46cbbceebe9e5"
)

tools_dir="${CLOUD_RELEASE_TOOLS_DIR:-${RUNNER_TEMP:-/tmp}/cloud-release-tools}"

fail() {
	printf 'cloud release tools: %s\n' "$*" >&2
	exit 1
}

sha256_of() {
	if command -v sha256sum >/dev/null 2>&1; then
		sha256sum "$1" | awk '{print $1}'
	else
		shasum -a 256 "$1" | awk '{print $1}'
	fi
}

verify_sha256() {
	local file="$1" expected="$2" actual
	actual="$(sha256_of "$file")"
	[ "$actual" = "$expected" ] ||
		fail "checksum mismatch for $file: expected $expected, got $actual"
}

# fetch <url-or-path> <destination>
fetch() {
	local source="$1" destination="$2"
	case "$source" in
	http://* | https://*)
		curl --fail --location --proto '=https' --retry 3 --silent --show-error --output "$destination" "$source"
		;;
	file://*)
		cp "${source#file://}" "$destination"
		;;
	*)
		cp "$source" "$destination"
		;;
	esac
}

# require_members <archive> <member>...
require_members() {
	local archive="$1" actual expected
	shift
	case "$archive" in
	*.zip) actual="$(unzip -Z1 "$archive")" ;;
	*) actual="$(tar -tzf "$archive")" ;;
	esac
	actual="$(printf '%s\n' "$actual" | LC_ALL=C sort)"
	expected="$(printf '%s\n' "$@" | LC_ALL=C sort)"
	[ "$actual" = "$expected" ] ||
		fail "$archive contains '$(tr '\n' ' ' <<<"$actual")', expected '$(tr '\n' ' ' <<<"$expected")'"
}

# install_monosecret <url-or-path> <sha256> <version>
install_monosecret() {
	local source="$1" expected="$2" version="$3" archive binary output
	local bin="$tools_dir/bin"
	mkdir -p "$bin"
	archive="$tools_dir/.monosecret.tar.gz"
	binary="$bin/monosecret"

	fetch "$source" "$archive"
	verify_sha256 "$archive" "$expected"
	require_members "$archive" monosecret
	tar -xzf "$archive" -C "$bin" monosecret
	rm -f "$archive"
	chmod 0755 "$binary"

	output="$("$binary" --version)"
	[ "$output" = "monosecret $version" ] ||
		fail "installed MonoSecret reports '$output', expected 'monosecret $version'"
}

# install_kubectl <url-or-path> <sha256> <version>
install_kubectl() {
	local source="$1" expected="$2" version="$3" binary archive output
	local bin="$tools_dir/bin"
	mkdir -p "$bin"
	archive="$tools_dir/.kubectl"
	binary="$bin/kubectl"

	fetch "$source" "$archive"
	verify_sha256 "$archive" "$expected"
	mv "$archive" "$binary"
	chmod 0755 "$binary"

	output="$("$binary" version --client)"
	case "$output" in
	*"$version"*) ;;
	*) fail "installed kubectl reports '$output', expected $version" ;;
	esac
}

# install_op <url-or-path> <sha256> <version>
install_op() {
	local source="$1" expected="$2" version="$3" binary archive output
	local bin="$tools_dir/bin"
	mkdir -p "$bin"
	archive="$tools_dir/.op.zip"
	binary="$bin/op"
	command -v unzip >/dev/null 2>&1 || fail "unzip is not installed"

	fetch "$source" "$archive"
	verify_sha256 "$archive" "$expected"
	require_members "$archive" op op.sig
	unzip -q -o "$archive" op -d "$bin"
	rm -f "$archive"
	chmod 0755 "$binary"

	output="$("$binary" --version)"
	[ "$output" = "$version" ] ||
		fail "installed 1Password CLI reports '$output', expected $version"
}

main() {
	[ "$(uname -s)" = "Linux" ] || fail "the pinned tools target Linux"
	[ "$(uname -m)" = "x86_64" ] || fail "the pinned tools target x86_64"

	install_monosecret "$monosecret_url" "${archive_sha256[monosecret]}" "$monosecret_version"
	install_kubectl "$kubectl_url" "${archive_sha256[kubectl]}" "$kubectl_version"
	install_op "$op_url" "${archive_sha256[op]}" "$op_version"

	if [ -n "${GITHUB_PATH:-}" ]; then
		printf '%s\n' "$tools_dir/bin" >>"$GITHUB_PATH"
	fi
	printf 'cloud release tools: MonoSecret %s, kubectl %s, and 1Password CLI %s verified in %s\n' \
		"$monosecret_version" "$kubectl_version" "$op_version" "$tools_dir/bin"
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
	main "$@"
fi
