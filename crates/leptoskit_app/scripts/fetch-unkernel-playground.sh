#!/bin/sh
# Download the unkernel npm package and the Alpine image the playground's
# Linux guest boots. Both stay out of git: the kernel is GPL-2.0-only.
# Package them into a site artifact with LEPTOSKIT_PLAY_LINUX=1.
set -eu
cd "$(dirname "$0")/.."
dest="web/linux-vendor"
version="0.3.0-261130-3ef745b"
tarball_sha="5c1c7de2663a6ef5a66ac527c8e5eb6cbc2b815f0f5d8d08a0f6275dab77ee90"
wasm_sha="a0a4efd7c0d321fab7fb1d287659550586fc7aad0cd41c645fe0e3f090ba12ab"
alpine_sha="b7f5c84d35dbcb999a8b59e57928fc3411e5f153d7cbf8422dd8efee60da15af"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -fsSL -o "$tmp/unkernel.tgz" \
	"https://registry.npmjs.org/unkernel/-/unkernel-${version}.tgz"
echo "$tarball_sha  $tmp/unkernel.tgz" | sha256sum -c -
tar -xzf "$tmp/unkernel.tgz" -C "$tmp"
echo "$wasm_sha  $tmp/package/dist/unkernel.wasm" | sha256sum -c -
rm -rf "$dest"
mkdir -p "$dest"
cp -a "$tmp/package/dist" "$tmp/package/LICENSE" "$tmp/package/LICENSE-MIT" \
	"$tmp/package/THIRD-PARTY.md" "$dest/"
curl -fsSL -o "$dest/alpine.erofs" \
	"https://github.com/pithings/unkernel/releases/download/v${version}/alpine.erofs"
echo "$alpine_sha  $dest/alpine.erofs" | sha256sum -c -
echo "Fetched unkernel ${version} into ${dest}"
echo "Package the site with LEPTOSKIT_PLAY_LINUX=1 to copy these files into the artifact."
