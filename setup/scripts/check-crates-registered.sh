#!/usr/bin/env bash
# Check that every crate a release publishes already has its name on crates.io.
#
# `publish.yml` signs in to crates.io with trusted publishing, and crates.io
# only lets a person create a new crate. A release that adds one would publish
# the crates before it and then stop, with half its versions public. Release
# pull requests run this, so a missing name is found while nothing is out yet.
#
# It can't see whether a crate is enrolled for trusted publishing, because
# crates.io shows that to its owners only.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo_root"

# The sparse index keeps a crate at a path made from its name's first letters.
index_path() {
	case "${#1}" in
	1 | 2) printf '%s/%s' "${#1}" "$1" ;;
	3) printf '3/%s/%s' "${1:0:1}" "$1" ;;
	*) printf '%s/%s/%s' "${1:0:2}" "${1:2:2}" "$1" ;;
	esac
}

metadata="$(cargo metadata --no-deps --format-version 1)"
checked=0
missing=()
while IFS= read -r package; do
	status="$(curl --silent --show-error --location --retry 5 --retry-connrefused \
		--output /dev/null --write-out '%{http_code}' \
		"https://index.crates.io/$(index_path "$package")")"
	case "$status" in
	200) ;;
	404) missing+=("$package") ;;
	*)
		echo "::error::crates.io answered $status for $package, so its name could not be checked." >&2
		exit 1
		;;
	esac
	checked=$((checked + 1))
done < <(jq -r '.packages[] | select(.publish != []) | .name' <<<"$metadata")

if [ "$checked" -eq 0 ]; then
	echo "::error::No publishable crates were found." >&2
	exit 1
fi

if [ "${#missing[@]}" -eq 0 ]; then
	echo "All $checked crates have their names on crates.io."
	exit 0
fi

echo "::error::Not on crates.io yet: ${missing[*]}. Register them before this release is merged." >&2
cat >&2 <<EOF

An owner of the other crates registers each new one once, with a crates.io token
that has the publish-new and trusted-publishing scopes:

  CARGO_REGISTRY_TOKEN=<token> monochange publish placeholder$(printf ' --package %s' "${missing[@]}")
  CRATES_IO_TOKEN=<token> setup/scripts/enroll_trusted_publishers.sh$(printf ' --crate %s' "${missing[@]}")

Then run this check again.
EOF
exit 1
