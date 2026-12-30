#!/usr/bin/env bash
# Publishes (or reuses by immutable digest) all four multi-arch Cloud image
# manifests in a single runner, verifies exact platforms, OCI labels, child
# platform digest preservation on reuse, and double-read digest stability, and
# writes the four `leptoskit-cloud-*.digest.txt` pins plus workflow outputs.
set -euo pipefail

docker_cmd="${CLOUD_IMAGES_DOCKER:-docker}"
repo="${GITHUB_REPOSITORY:-}"
mode="${IMAGE_MODE:-}"
revision="${SOURCE_REVISION:-}"
release_tag="${RELEASE_TAG:-}"
expected_version="${VERSION_LABEL:-}"
expected_arches_raw="${EXPECTED_ARCHES:-amd64 arm64}"
reuse="${REUSE_VERIFIED_DIGESTS:-false}"

digests_dir="${ARCH_DIGESTS_DIR:-digests}"
out_dir="${PUBLISHED_DIGESTS_DIR:-published-digests}"
work=""

# shellcheck disable=SC2329 # Invoked via trap.
cleanup() {
	[ -z "$work" ] || rm -rf "$work"
}
trap cleanup EXIT INT TERM

fail() {
	printf '::error::%s\n' "$*" >&2
	exit 1
}

sha256_of() {
	if command -v sha256sum >/dev/null 2>&1; then
		sha256sum <"$1" | awk '{print tolower($1)}'
	else
		shasum -a 256 <"$1" | awk '{print tolower($1)}'
	fi
}

[ -n "$repo" ] || fail "GITHUB_REPOSITORY is required"
[[ "$revision" =~ ^[0-9a-f]{40}$ ]] || fail "Invalid SOURCE_REVISION: ${revision}"
[ -n "$expected_version" ] || fail "VERSION_LABEL is required"
case "$mode" in
release)
	[ -n "$release_tag" ] || fail "RELEASE_TAG is required in release mode"
	[ "$expected_version" = "$release_tag" ] || fail "VERSION_LABEL '${expected_version}' must equal RELEASE_TAG '${release_tag}' in release mode"
	;;
main) ;;
*) fail "Refusing to publish from mode '${mode}'" ;;
esac

read -r -a requested_arches <<<"$expected_arches_raw"
[ "${#requested_arches[@]}" -gt 0 ] || fail "No architectures requested"
expected_platforms="$(printf '%s\n' "${requested_arches[@]}" | sort -u | paste -sd' ' -)"

work="$(mktemp -d "${TMPDIR:-/tmp}/cloud-images-publish.XXXXXX")" || fail "Cannot create work directory"
err="${work}/stderr"
mkdir -p "$out_dir"

inspect() {
	"$docker_cmd" buildx imagetools inspect "$@"
}

read_manifest() {
	local ref="$1" file="$2"
	inspect "${ref}" --raw >"${file}" 2>"${err}"
}

manifest_digest() {
	local file="$1" digest
	[ -s "${file}" ] || fail "Empty manifest read; refusing to hash it"
	digest="$(sha256_of "${file}")"
	[[ "${digest}" =~ ^[a-f0-9]{64}$ ]] || fail "Cannot hash the manifest read into ${file}"
	printf 'sha256:%s\n' "${digest}"
}

confirm_digest() {
	local ref="$1" first="$2" second="$3" digest
	digest="$(manifest_digest "${first}")"
	read_manifest "${ref}" "${second}" ||
		fail "Cannot re-read ${ref}: $(tr '\n' ' ' <"${err}")"
	[ "$(manifest_digest "${second}")" = "${digest}" ] ||
		fail "${ref} changed between reads; refusing to record ${digest}"
	printf '%s\n' "${digest}"
}

stable_digest() {
	local ref="$1" first="$2" second="$3"
	read_manifest "${ref}" "${first}" ||
		fail "Cannot read ${ref}: $(tr '\n' ' ' <"${err}")"
	confirm_digest "${ref}" "${first}" "${second}"
}

manifest_absent() {
	local message="$1"
	if grep -Eqi 'unauthori[sz]ed|forbidden|denied|rate.?limit|too many requests|timed? ?out|timeout|connection (reset|refused)|no such host|EOF|certificate|x509|(^|[^0-9])(401|403|429|5[0-9][0-9])([^0-9]|$)' <<<"${message}"; then
		return 1
	fi
	grep -Eq 'MANIFEST_UNKNOWN|(^|[^0-9])404([^0-9]|$)|: not found' <<<"${message}"
}

expected_source="https://github.com/${repo}"

assert_labels() {
	local image="$1" digest="$2" arch="$3" where="$4" labels rev ver src
	labels="$(inspect "${image}@${digest}" --format '{{json .Image.Config.Labels}}' 2>"${err}")" ||
		fail "Cannot read the ${arch} image config of ${where}: $(tr '\n' ' ' <"${err}")"
	rev="$(jq -r '."org.opencontainers.image.revision" // empty' <<<"${labels:-null}" 2>/dev/null || true)"
	ver="$(jq -r '."org.opencontainers.image.version" // empty' <<<"${labels:-null}" 2>/dev/null || true)"
	src="$(jq -r '."org.opencontainers.image.source" // empty' <<<"${labels:-null}" 2>/dev/null || true)"
	[ "${rev}" = "${revision}" ] ||
		fail "${where} ${arch} image config names revision '${rev}', expected ${revision}"
	[ "${src}" = "${expected_source}" ] ||
		fail "${where} ${arch} image config names source '${src}', expected ${expected_source}"
	[ "${ver}" = "${expected_version}" ] ||
		fail "${where} ${arch} image config names version '${ver}', expected ${expected_version}"
}

resolve_source() {
	local image="$1" source="$2" arch="$3" file
	file="${work}/source-${arch}.json"
	read_manifest "${image}@${source}" "${file}" ||
		fail "Cannot read ${image}@${source}: $(tr '\n' ' ' <"${err}")"

	if jq -e '(.manifests | type) == "array"' "${file}" >/dev/null; then
		resolved_manifest="$(jq -r --arg arch "${arch}" '
			[.manifests[] | select((.platform.os // "") == "linux" and (.platform.architecture // "") == $arch) | .digest] | first // empty
		' "${file}")"
		[ -n "${resolved_manifest}" ] || fail "${image}@${source} carries no linux/${arch} manifest"
	else
		resolved_manifest="${source}"
	fi
}

verify_index() {
	local image="$1" file="$2" where="$3" arch digest published_arches
	jq -e '
		.schemaVersion == 2
		and ((.mediaType // "") == "application/vnd.oci.image.index.v1+json"
			or (.mediaType // "") == "application/vnd.docker.distribution.manifest.list.v2+json")
		and (.manifests | type) == "array"
	' "${file}" >/dev/null ||
		fail "${where} is not a multi-platform index"
	published_arches="$(jq -r '[.manifests[] | select((.platform.os // "") == "linux") | .platform.architecture] | sort | join(" ")' "${file}")"
	[ "${published_arches}" = "${expected_platforms}" ] ||
		fail "${where} publishes [${published_arches}], expected [${expected_platforms}]"

	for arch in "${requested_arches[@]}"; do
		digest="$(jq -r --arg arch "${arch}" '
			[.manifests[] | select((.platform.os // "") == "linux" and (.platform.architecture // "") == $arch) | .digest] | first // empty
		' "${file}")"
		[ -n "${digest}" ] || fail "${where} has no linux/${arch} manifest"
		assert_labels "${image}" "${digest}" "${arch}" "${where}"
	done
}

extract_child_digests() {
	local file="$1"
	jq -cr '
		[.manifests[]
			| select((.platform.os // "") == "linux")
			| {arch: .platform.architecture, digest: .digest}]
		| sort_by(.arch)
	' "${file}"
}

names=(
	leptoskit-cloud-control
	leptoskit-cloud-worker
	leptoskit-cloud-builder
	leptoskit-cloud-notifications
)
keys=(
	control_digest
	worker_digest
	builder_digest
	notifications_digest
)
reused_vars=(
	REUSED_CONTROL_DIGEST
	REUSED_WORKER_DIGEST
	REUSED_BUILDER_DIGEST
	REUSED_NOTIFICATIONS_DIGEST
)

prefix="ghcr.io/${repo,,}"
seen=""

for index in "${!names[@]}"; do
	image_name="${names[$index]}"
	output_key="${keys[$index]}"
	reused_var="${reused_vars[$index]}"
	image="${prefix}/${image_name}"

	published=""
	if [ "$reuse" = "true" ]; then
		reused_digest="${!reused_var:-}"
		[[ "$reused_digest" =~ ^sha256:[a-f0-9]{64}$ ]] ||
			fail "Missing or invalid ${reused_var} for reused image ${image_name}: '${reused_digest}'"

		source_file="${work}/reused-${image_name}.json"
		read_manifest "${image}@${reused_digest}" "${source_file}" ||
			fail "Cannot read reused manifest ${image}@${reused_digest}: $(tr '\n' ' ' <"${err}")"
		actual_reused="$(manifest_digest "${source_file}")"
		[ "${actual_reused}" = "${reused_digest}" ] ||
			fail "${image}@${reused_digest} hashed to ${actual_reused}"
		verify_index "${image}" "${source_file}" "${image}@${reused_digest}"
		expected_children="$(extract_child_digests "${source_file}")"

		if [ "$mode" = "release" ]; then
			tag_ref="${image}:${release_tag}"
			if read_manifest "${tag_ref}" "${work}/release-${image_name}.json"; then
				verify_index "${image}" "${work}/release-${image_name}.json" "${tag_ref}"
				published="$(confirm_digest "${tag_ref}" "${work}/release-${image_name}.json" "${work}/release-${image_name}-confirm.json")"
				echo "${tag_ref} already publishes ${published} for ${revision} (${expected_version}); reusing it."
			else
				message="$(tr '\n' ' ' <"${err}")"

				manifest_absent "${message}" || fail "Cannot read ${tag_ref}: ${message}"

				"$docker_cmd" buildx imagetools create --tag "${tag_ref}" "${image}@${reused_digest}" >/dev/null
				read_manifest "${tag_ref}" "${work}/release-${image_name}.json" ||
					fail "Cannot read ${tag_ref} after tagging reused digest: $(tr '\n' ' ' <"${err}")"
				verify_index "${image}" "${work}/release-${image_name}.json" "${tag_ref}"
				actual_children="$(extract_child_digests "${work}/release-${image_name}.json")"
				[ "${actual_children}" = "${expected_children}" ] ||
					fail "${tag_ref} platform digests (${actual_children}) differ from verified reused source (${expected_children})"
				published="$(confirm_digest "${tag_ref}" "${work}/release-${image_name}.json" "${work}/release-${image_name}-confirm.json")"

				echo "Tagged ${tag_ref} from verified immutable ${image}@${reused_digest} -> ${published}."
			fi
		else
			tag_names=("${revision}" "main")
			tags=()

			for tag in "${tag_names[@]}"; do
				tags+=(--tag "${image}:${tag}")
			done
			"$docker_cmd" buildx imagetools create "${tags[@]}" "${image}@${reused_digest}" >/dev/null
			published="$(stable_digest "${image}:${tag_names[0]}" "${work}/main-${image_name}-${tag_names[0]}.json" "${work}/main-${image_name}-${tag_names[0]}-confirm.json")"
			verify_index "${image}" "${work}/main-${image_name}-${tag_names[0]}.json" "${image}:${tag_names[0]}"
			actual_children="$(extract_child_digests "${work}/main-${image_name}-${tag_names[0]}.json")"
			[ "${actual_children}" = "${expected_children}" ] ||
				fail "${image}:${tag_names[0]} platform digests differ from verified reused source"

			for tag in "${tag_names[@]}"; do
				actual="$(stable_digest "${image}:${tag}" "${work}/main-${image_name}-${tag}.json" "${work}/main-${image_name}-${tag}-confirm.json")"

				[ "${actual}" = "${published}" ] || fail "${image}:${tag} points at ${actual}, expected ${published}"
			done
		fi
	else
		sources=()

		for arch in "${requested_arches[@]}"; do
			file="${digests_dir}/${image_name}-${arch}.digest"
			[ -f "$file" ] || fail "Missing ${arch} digest for ${image_name}; refusing to publish a partial manifest."
			digest="$(tr -d '[:space:]' <"$file")"
			[[ "$digest" =~ ^sha256:[a-f0-9]{64}$ ]] || fail "Invalid ${arch} digest for ${image_name}: ${digest}"
			resolved_manifest=""
			resolve_source "${image}" "${digest}" "${arch}"
			assert_labels "${image}" "${resolved_manifest}" "${arch}" "${image_name} ${arch} build"
			sources+=("${image}@${digest}")
		done

		if [ "$mode" = "release" ]; then
			tag_ref="${image}:${release_tag}"
			if read_manifest "${tag_ref}" "${work}/release-${image_name}.json"; then
				verify_index "${image}" "${work}/release-${image_name}.json" "${tag_ref}"
				published="$(confirm_digest "${tag_ref}" "${work}/release-${image_name}.json" "${work}/release-${image_name}-confirm.json")"
				echo "${tag_ref} already publishes ${published} for ${revision}; reusing it."
			else
				message="$(tr '\n' ' ' <"${err}")"

				manifest_absent "${message}" || fail "Cannot read ${tag_ref}: ${message}"

				"$docker_cmd" buildx imagetools create --tag "${tag_ref}" "${sources[@]}" >/dev/null
				read_manifest "${tag_ref}" "${work}/release-${image_name}.json" ||
					fail "Cannot read ${tag_ref} after publishing: $(tr '\n' ' ' <"${err}")"
				verify_index "${image}" "${work}/release-${image_name}.json" "${tag_ref}"
				published="$(confirm_digest "${tag_ref}" "${work}/release-${image_name}.json" "${work}/release-${image_name}-confirm.json")"
			fi
		else
			tag_names=("${revision}" "main")
			tags=()

			for tag in "${tag_names[@]}"; do
				tags+=(--tag "${image}:${tag}")
			done
			"$docker_cmd" buildx imagetools create "${tags[@]}" "${sources[@]}" >/dev/null
			published="$(stable_digest "${image}:${tag_names[0]}" "${work}/main-${image_name}-${tag_names[0]}.json" "${work}/main-${image_name}-${tag_names[0]}-confirm.json")"
			verify_index "${image}" "${work}/main-${image_name}-${tag_names[0]}.json" "${image}:${tag_names[0]}"

			for tag in "${tag_names[@]}"; do
				actual="$(stable_digest "${image}:${tag}" "${work}/main-${image_name}-${tag}.json" "${work}/main-${image_name}-${tag}-confirm.json")"
				[ "${actual}" = "${published}" ] || fail "${image}:${tag} points at ${actual}, expected ${published}"
			done
		fi
	fi

	[[ "${published}" =~ ^sha256:[a-f0-9]{64}$ ]] || fail "Invalid manifest digest for ${image}: ${published}"
	case " ${seen} " in
	*" ${published} "*) fail "${image_name} reuses digest ${published} from another image" ;;
	esac
	seen="${seen:+${seen} }${published}"

	printf '%s@%s\n' "${image}" "${published}" >"${out_dir}/${image_name}.digest.txt"
	grep -Eq '@sha256:[a-f0-9]{64}$' "${out_dir}/${image_name}.digest.txt"
	cat "${out_dir}/${image_name}.digest.txt"

	if [ -n "${GITHUB_OUTPUT:-}" ]; then
		printf '%s=%s\n' "${output_key}" "${published}" >>"$GITHUB_OUTPUT"
	fi
done
