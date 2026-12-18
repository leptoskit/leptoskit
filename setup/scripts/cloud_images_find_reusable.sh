#!/usr/bin/env bash
# Discovers and verifies reusable exact-revision multi-arch Cloud image digests
# from trusted GitHub Actions provenance without ever trusting mutable tags.
#
# Trust model:
#   1. Candidate digests are discovered ONLY from immutable workflow artifacts
#      (`leptoskit-cloud-{control,worker,builder,notifications}-digest`) owned
#      by a completed trusted same-repo workflow run for the exact 40-char
#      `SOURCE_REVISION` on `main` (or prior `publish.yml` run when enabled).
#      Mutable tags (`:main`, `:<sha>`, `:vX.Y.Z`) are NEVER consulted to pick
#      candidate digests.
#   2. Every one of the four images must carry a distinct `sha256:<64hex>`
#      digest.
#   3. Each candidate is verified against GHCR strictly by immutable digest
#      (`ghcr.io/<repo>/leptoskit-cloud-<name>@sha256:...`): raw manifest
#      SHA-256 must match the digest, mediaType must be a multi-platform OCI
#      index or Docker manifest list, the Linux architecture set must match
#      `EXPECTED_ARCHES` (both `amd64` and `arm64`), and BOTH per-architecture
#      image configs must assert exact `org.opencontainers.image.revision`,
#      `org.opencontainers.image.source`, and allowed
#      `org.opencontainers.image.version` labels.
#   4. Safe fallback: when `REQUIRE_REUSE` is `0` (default for `cloud-images.yml`),
#      any missing/untrusted/mismatched check cleanly reports `reusable=false`
#      with the exact reason and exits 0 so the workflow falls back to building.
#      When `REQUIRE_REUSE` is `1` (candidate deployment preflight), failure
#      exits non-zero.
set -euo pipefail

gh_cmd="${CLOUD_IMAGES_GH:-gh}"
docker_cmd="${CLOUD_IMAGES_DOCKER:-docker}"
unzip_cmd="${CLOUD_IMAGES_UNZIP:-unzip}"

repo="${GITHUB_REPOSITORY:-}"
trusted_repo="${TRUSTED_REPOSITORY:-leptoskit/leptoskit}"
revision="${SOURCE_REVISION:-}"

expected_version_labels="${EXPECTED_VERSION_LABELS:-${EXPECTED_VERSION_LABEL:-}}"
expected_arches_raw="${EXPECTED_ARCHES:-amd64 arm64}"
current_run_id="${CURRENT_RUN_ID:-${GITHUB_RUN_ID:-0}}"
allow_publish_workflow="${ALLOW_PUBLISH_WORKFLOW_PROVENANCE:-1}"
require_reuse="${REQUIRE_REUSE:-0}"

output_json="${OUTPUT_JSON:-}"
work=""

# shellcheck disable=SC2329 # Invoked via trap.
cleanup() {
	[ -z "$work" ] || rm -rf "$work"
}
trap cleanup EXIT INT TERM

fail() {
	printf 'cloud images reuse: %s\n' "$*" >&2
	exit 1
}

emit_result() {
	local reusable="$1" reason="$2" run_id="$3" wf="$4" c="$5" w="$6" b="$7" n="$8"
	local payload
	payload="$(jq -cn \
		--argjson reusable "$reusable" \
		--arg reason "$reason" \
		--arg run_id "$run_id" \
		--arg workflow "$wf" \
		--arg control "$c" \
		--arg worker "$w" \
		--arg builder "$b" \
		--arg notifications "$n" '
		{
			reusable: $reusable,
			reason: $reason,
			provenance_run_id: $run_id,
			provenance_workflow: $workflow,
			control_digest: $control,
			worker_digest: $worker,
			builder_digest: $builder,
			notifications_digest: $notifications
		}
	')"

	if [ -n "$output_json" ]; then
		printf '%s\n' "$payload" >"$output_json"
	fi

	if [ -n "${GITHUB_OUTPUT:-}" ]; then
		{
			printf 'reuse=%s\n' "$reusable"
			printf 'reuse_reason=%s\n' "$reason"
			printf 'provenance_run_id=%s\n' "$run_id"
			printf 'provenance_workflow=%s\n' "$wf"
			printf 'control_digest=%s\n' "$c"
			printf 'worker_digest=%s\n' "$w"
			printf 'builder_digest=%s\n' "$b"
			printf 'notifications_digest=%s\n' "$n"
		} >>"$GITHUB_OUTPUT"
	fi
	printf '%s\n' "$payload"
}

decline() {
	local reason="$1"
	if [ "$require_reuse" = "1" ]; then
		fail "$reason"
	fi
	printf 'cloud images reuse: falling back to build (%s)\n' "$reason" >&2
	emit_result false "$reason" "" "" "" "" "" ""
	exit 0
}

sha256_of() {
	if command -v sha256sum >/dev/null 2>&1; then
		sha256sum <"$1" | awk '{print tolower($1)}'
	else
		shasum -a 256 <"$1" | awk '{print tolower($1)}'
	fi
}

[ -n "$repo" ] || fail "GITHUB_REPOSITORY is required"
[[ "$repo" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] ||
	fail "GITHUB_REPOSITORY '${repo}' is not an owner/repository pair"

if [ "$repo" != "$trusted_repo" ]; then
	decline "repository '${repo}' does not match trusted repository '${trusted_repo}'"
fi

[[ "$revision" =~ ^[0-9a-f]{40}$ ]] ||
	fail "SOURCE_REVISION must be a lowercase 40-character commit SHA, got '${revision}'"
[ -n "$expected_version_labels" ] ||
	fail "EXPECTED_VERSION_LABEL or EXPECTED_VERSION_LABELS is required"

read -r -a requested_arches <<<"$expected_arches_raw"
[ "${#requested_arches[@]}" -gt 0 ] || fail "EXPECTED_ARCHES must not be empty"
expected_platforms="$(printf '%s\n' "${requested_arches[@]}" | sort -u | paste -sd' ' -)"

if [ "$expected_platforms" != "amd64 arm64" ]; then
	decline "reuse requires both linux/amd64 and linux/arm64 platforms (requested: [${expected_platforms}])"
fi

allowed_versions_json="$(
	printf '%s\n' "$expected_version_labels" | tr ',' '\n' | sed '/^[[:space:]]*$/d' | jq -R . | jq -s 'unique'
)"
[ "$(jq -r 'length' <<<"$allowed_versions_json")" -gt 0 ] ||
	fail "no non-empty allowed OCI version labels provided"

work="$(mktemp -d "${TMPDIR:-/tmp}/cloud-images-reuse.XXXXXX")" || fail "cannot create work directory"
repo_lower="${repo,,}"
expected_source="https://github.com/${trusted_repo}"

# Collect candidate trusted workflow runs for the exact revision.
candidates_file="$work/candidates.jsonl"
: >"$candidates_file"

cloud_runs_url="repos/${repo}/actions/workflows/cloud-images.yml/runs"
cloud_runs_url+="?head_sha=${revision}&status=completed&per_page=20"

if cloud_runs="$("$gh_cmd" api "$cloud_runs_url" 2>"$work/api.err")"; then
	jq -c \
		--arg current_id "$current_run_id" \
		--arg repo "$trusted_repo" \
		--arg sha "$revision" '
		(.workflow_runs // [])[]
		| select((.id | tostring) != $current_id)
		| select((.repository.full_name // "") == $repo)
		| select((.head_repository.full_name // "") == $repo)
		| select((.head_sha // "") == $sha)
		| select((.status // "") == "completed" and (.conclusion // "") == "success")
		| select((.event // "") == "push" or (.event // "") == "workflow_dispatch")
		| select((.head_branch // "") == "main")
		| {id: (.id | tostring), workflow: "cloud-images.yml", created_at: (.created_at // "")}
	' <<<"$cloud_runs" >>"$candidates_file"
else

	decline "cannot query cloud-images.yml runs for ${revision}: $(tr '\n' ' ' <"$work/api.err")"
fi

if [ "$allow_publish_workflow" = "1" ]; then
	publish_runs_url="repos/${repo}/actions/workflows/publish.yml/runs"
	publish_runs_url+="?head_sha=${revision}&status=completed&per_page=20"

	if publish_runs="$("$gh_cmd" api "$publish_runs_url" 2>"$work/api-pub.err")"; then
		jq -c \
			--arg current_id "$current_run_id" \
			--arg repo "$trusted_repo" \
			--arg sha "$revision" '
			(.workflow_runs // [])[]
			| select((.id | tostring) != $current_id)
			| select((.repository.full_name // "") == $repo)
			| select((.head_repository.full_name // "") == $repo)
			| select((.head_sha // "") == $sha)
			| select((.status // "") == "completed")
			| select((.event // "") == "push" or (.event // "") == "workflow_dispatch")
			| {id: (.id | tostring), workflow: "publish.yml", created_at: (.created_at // "")}
		' <<<"$publish_runs" >>"$candidates_file"
	fi
fi

if [ ! -s "$candidates_file" ]; then
	decline "no completed trusted workflow run found for revision ${revision}"
fi

sorted_candidates="$work/candidates-sorted.jsonl"
jq -sc 'sort_by(.created_at) | reverse | .[:10][]' "$candidates_file" >"$sorted_candidates"

verify_run_jobs() {
	local run_id="$1" wf="$2" jobs_file="$3"
	if ! "$gh_cmd" api --paginate "repos/${repo}/actions/runs/${run_id}/jobs?per_page=100" >"$work/jobs-raw.json" 2>"$work/jobs.err"; then
		last_reason="run ${run_id} (${wf}): cannot read jobs: $(tr '\n' ' ' <"$work/jobs.err")"

		return 1
	fi
	jq -s '[.[].jobs[]?]' "$work/jobs-raw.json" >"$jobs_file"

	if [ "$wf" = "cloud-images.yml" ]; then
		if ! jq -e '
			any(.[]; .name == "verify publication trust" and .conclusion == "success")
			and any(.[]; .name == "collect published digests" and .conclusion == "success")
			and (all(.[]; (.conclusion == "success" or .conclusion == "skipped")))
		' "$jobs_file" >/dev/null; then
			last_reason="run ${run_id} (${wf}): required cloud-images jobs did not all succeed"

			return 1
		fi
	elif [ "$wf" = "publish.yml" ]; then
		if ! jq -e '
			any(.[]; .name == "build cloud release images / verify publication trust" and .conclusion == "success")
			and any(.[]; .name == "build cloud release images / collect published digests" and .conclusion == "success")
			and ([.[] | select(.name | startswith("build cloud release images /"))]
				| all(.conclusion == "success" or .conclusion == "skipped"))
		' "$jobs_file" >/dev/null; then
			last_reason="run ${run_id} (${wf}): build cloud release images jobs did not succeed"

			return 1
		fi
	else
		last_reason="run ${run_id}: unexpected workflow '${wf}'"

		return 1
	fi
}

extract_single_digest_artifact() {
	local run_id="$1" img_name="$2" artifact_id="$3" out_file="$4"
	local zip_file="$work/${run_id}-${img_name}.zip"
	local extract_dir="$work/${run_id}-${img_name}-dir"
	rm -rf "$zip_file" "$extract_dir"
	mkdir -p "$extract_dir"

	if ! "$gh_cmd" api "repos/${repo}/actions/artifacts/${artifact_id}/zip" >"$zip_file" 2>"$work/art.err"; then
		last_reason="run ${run_id}: cannot download artifact ${img_name}-digest (${artifact_id})"

		return 1
	fi

	local entries expected_file="${img_name}.digest.txt"
	if ! entries="$("$unzip_cmd" -Z1 "$zip_file" 2>"$work/unzip.err" | tr -d '\r' | sed '/^$/d')"; then
		last_reason="run ${run_id}: cannot inspect artifact archive for ${img_name}"

		return 1
	fi

	if [ "$entries" != "$expected_file" ]; then
		last_reason="run ${run_id}: artifact ${img_name}-digest contains unexpected entries '${entries}'"

		return 1
	fi

	if ! "$unzip_cmd" -qq -o "$zip_file" "$expected_file" -d "$extract_dir" 2>"$work/unzip.err"; then
		last_reason="run ${run_id}: cannot extract ${expected_file}"

		return 1
	fi

	if [ -L "$extract_dir/$expected_file" ] || [ ! -f "$extract_dir/$expected_file" ]; then
		last_reason="run ${run_id}: extracted ${expected_file} is missing or a symlink"

		return 1
	fi
	tr -d '[:space:]' <"$extract_dir/$expected_file" >"$out_file"
}

# Because mutable tags can be repointed, verify each image strictly by digest:
# hash the raw manifest, require a multi-platform OCI index or manifest list,
# match the exact Linux architectures, and check every child config's labels.
verify_immutable_index() {
	local img_name="$1" digest="$2" run_id="$3"
	local image="ghcr.io/${repo_lower}/${img_name}"
	local raw="$work/raw-${run_id}-${img_name}.json"
	local err="$work/docker.err"

	if ! "$docker_cmd" buildx imagetools inspect "${image}@${digest}" --raw >"$raw" 2>"$err"; then
		last_reason="run ${run_id}: cannot inspect ${image}@${digest}: $(tr '\n' ' ' <"$err")"

		return 1
	fi

	local actual_hash
	actual_hash="$(sha256_of "$raw")"

	if [ "sha256:${actual_hash}" != "$digest" ]; then
		last_reason="run ${run_id}: ${image}@${digest} raw manifest hashed to sha256:${actual_hash}"

		return 1
	fi

	if ! jq -e '
		.schemaVersion == 2
		and ((.mediaType // "") == "application/vnd.oci.image.index.v1+json"
			or (.mediaType // "") == "application/vnd.docker.distribution.manifest.list.v2+json")
		and (.manifests | type) == "array"
	' "$raw" >/dev/null; then
		last_reason="run ${run_id}: ${image}@${digest} is not a multi-platform OCI index or Docker manifest list"

		return 1
	fi

	local published_arches
	published_arches="$(jq -r '[.manifests[] | select((.platform.os // "") == "linux") | .platform.architecture] | sort | join(" ")' "$raw")"

	if [ "$published_arches" != "$expected_platforms" ]; then
		last_reason="run ${run_id}: ${image}@${digest} publishes [${published_arches}], expected [${expected_platforms}]"

		return 1
	fi

	local arch child_digest labels label_rev label_ver label_src

	for arch in "${requested_arches[@]}"; do
		child_digest="$(jq -r --arg arch "$arch" '
			[.manifests[] | select((.platform.os // "") == "linux" and (.platform.architecture // "") == $arch) | .digest] | first // empty
		' "$raw")"

		if ! [[ "$child_digest" =~ ^sha256:[a-f0-9]{64}$ ]]; then
			last_reason="run ${run_id}: ${image}@${digest} has missing or invalid linux/${arch} manifest digest '${child_digest}'"

			return 1
		fi

		if ! labels="$("$docker_cmd" buildx imagetools inspect "${image}@${child_digest}" --format '{{json .Image.Config.Labels}}' 2>"$err")"; then
			last_reason="run ${run_id}: cannot read linux/${arch} image config for ${image}@${child_digest}: $(tr '\n' ' ' <"$err")"

			return 1
		fi

		label_rev="$(jq -r '."org.opencontainers.image.revision" // empty' <<<"${labels:-null}" 2>/dev/null || true)"
		label_ver="$(jq -r '."org.opencontainers.image.version" // empty' <<<"${labels:-null}" 2>/dev/null || true)"
		label_src="$(jq -r '."org.opencontainers.image.source" // empty' <<<"${labels:-null}" 2>/dev/null || true)"

		if [ "$label_rev" != "$revision" ]; then
			last_reason="run ${run_id}: ${img_name} linux/${arch} revision label is '${label_rev}', expected '${revision}'"

			return 1
		fi

		if [ "$label_src" != "$expected_source" ]; then
			last_reason="run ${run_id}: ${img_name} linux/${arch} source label is '${label_src}', expected '${expected_source}'"

			return 1
		fi

		if ! jq -e --arg v "$label_ver" --argjson allowed "$allowed_versions_json" '($allowed | index($v)) != null' >/dev/null <<<'null'; then
			last_reason="run ${run_id}: ${img_name} linux/${arch} version label is '${label_ver}', allowed ${expected_version_labels}"

			return 1
		fi
	done
}

names=(
	leptoskit-cloud-control
	leptoskit-cloud-worker
	leptoskit-cloud-builder
	leptoskit-cloud-notifications
)

last_reason="no candidate run passed verification"

while IFS= read -r cand; do
	[ -n "$cand" ] || continue
	run_id="$(jq -r '.id' <<<"$cand")"
	wf="$(jq -r '.workflow' <<<"$cand")"

	if ! verify_run_jobs "$run_id" "$wf" "$work/jobs-${run_id}.json"; then
		continue
	fi

	if ! "$gh_cmd" api --paginate "repos/${repo}/actions/runs/${run_id}/artifacts?per_page=100" >"$work/arts-raw-${run_id}.json" 2>"$work/arts.err"; then
		last_reason="run ${run_id} (${wf}): cannot list artifacts: $(tr '\n' ' ' <"$work/arts.err")"
		continue
	fi
	jq -s '[.[].artifacts[]?]' "$work/arts-raw-${run_id}.json" >"$work/arts-${run_id}.json"

	prefix="ghcr.io/${repo_lower}"
	seen=""
	digests=()
	ok=true

	for name in "${names[@]}"; do
		art_id="$(jq -r --arg n "${name}-digest" '
			[.[] | select(.name == $n and (.expired // false) != true) | .id] | first // empty
		' "$work/arts-${run_id}.json")"

		if ! [[ "$art_id" =~ ^[1-9][0-9]*$ ]]; then
			last_reason="run ${run_id} (${wf}): missing non-expired artifact ${name}-digest"
			ok=false
			break
		fi

		pin_file="$work/pin-${run_id}-${name}.txt"
		if ! extract_single_digest_artifact "$run_id" "$name" "$art_id" "$pin_file"; then
			ok=false
			break
		fi

		pin="$(cat "$pin_file")"

		case "$pin" in
		"${prefix}/${name}@"sha256:*) ;;
		*)
			last_reason="run ${run_id} (${wf}): ${name} pin '${pin}' does not name ${prefix}/${name}@sha256:..."
			ok=false
			break
			;;
		esac

		digest="${pin#"${prefix}/${name}@"}"
		if ! [[ "$digest" =~ ^sha256:[a-f0-9]{64}$ ]]; then
			last_reason="run ${run_id} (${wf}): ${name} has invalid digest '${digest}'"
			ok=false
			break
		fi

		case " ${seen} " in
		*" ${digest} "*)
			last_reason="run ${run_id} (${wf}): ${name} duplicates digest ${digest}"
			ok=false
			break
			;;
		esac
		seen="${seen:+${seen} }${digest}"

		if ! verify_immutable_index "$name" "$digest" "$run_id"; then
			ok=false
			break
		fi

		digests+=("$digest")
	done

	if [ "$ok" = true ] && [ "${#digests[@]}" -eq 4 ]; then
		emit_result true "" "$run_id" "$wf" "${digests[0]}" "${digests[1]}" "${digests[2]}" "${digests[3]}"
		exit 0
	fi
done <"$sorted_candidates"

decline "$last_reason"
