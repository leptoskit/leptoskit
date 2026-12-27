#!/usr/bin/env bash
# Builds a small project with a build worker image, in the two containers its
# pod has and under their settings, and builds it again to check that the
# project's cache was kept. A third build leaves its image in a directory, as
# one does whose image the cloud stores itself, with no registry in reach.
#
#   setup/scripts/cloud_builder_smoke.sh <image>
#
# A build worker whose BuildKit can't start still becomes ready, claims jobs,
# and fails every build, so nothing short of a build shows that it works.
#
# Needs Docker, and a kernel that lets an unprivileged process make a user
# namespace: on Ubuntu 24.04, `kernel.apparmor_restrict_unprivileged_userns=0`,
# as `leptoskit-cloud-platform` sets on a build node.
set -euo pipefail

image="${1:?usage: cloud_builder_smoke.sh <image>}"
# From GitHub's registry: Docker Hub and Amazon's public one both turn away
# anonymous pulls from an address that has made many, as a shared runner's has.
base="${CLOUD_BUILDER_SMOKE_BASE:-ghcr.io/containerd/busybox:1.36@sha256:7b3ccabffc97de872a30dfd234fd972a66d247c8cfc69b0550f276481852627c}"
registry_image="${CLOUD_BUILDER_SMOKE_REGISTRY:-ghcr.io/distribution/distribution:3.0.0@sha256:4ba3adf47f5c866e9a29288c758c5328ef03396cb8f5f6454463655fa8bc83e2}"
work="$(mktemp -d)"
name="cloud-builder-smoke-$$"
registry="$name-registry"
daemon="$name-daemon"

cleanup() {
	docker rm --force "$name" "$daemon" "$registry" >/dev/null 2>&1 || true
	docker volume rm "$name" "$name-sockets" "$name-images" >/dev/null 2>&1 || true
	docker network rm "$name" >/dev/null 2>&1 || true
	rm -rf "$work" "$work.log"
}
trap cleanup EXIT

fail() {
	docker logs "$daemon" >&2 || true
	echo "::error::$*" >&2
	exit 1
}

# `lk` would run it on a project's source beside the worker's credentials, and
# a project's Cargo configuration names programs to run.
if docker run --rm --entrypoint sh "$image" -c 'command -v cargo' >/dev/null; then
	fail "$image has cargo, which runs what a project's configuration names"
fi

mkdir "$work/source"
cat >"$work/source/Dockerfile" <<DOCKERFILE
FROM $base
COPY changes /changes
RUN --mount=type=cache,target=/kept \\
	cat /changes && ls /kept && touch /kept/from-the-first-build
RUN echo "this step is process \$\$"
DOCKERFILE

request() {
	local where="\"image_repository\": \"$registry:5000/smoke/smoke\""
	if [ "$2" = "layout" ]; then
		where="\"image_repository\": \"cloud.invalid/smoke/smoke\", \"image_layout\": \"/images/layout\""
	fi
	cat >"$work/input.json" <<JSON
{
  "deployment": {"organization": "smoke", "project": "smoke", "environment": "production", "number": $1},
  "digest": "sha256:$(printf '%064d' 0)",
  "toolchain": "stable",
  "targets": ["server"],
  $where,
  "app": {}
}
JSON
	echo "build $1" >"$work/source/changes"
	chmod -R a+rX "$work"
}

docker network create "$name" >/dev/null
docker volume create "$name" >/dev/null
docker volume create "$name-sockets" >/dev/null
docker volume create "$name-images" >/dev/null
docker run --detach --name "$registry" --network "$name" "$registry_image" >/dev/null
# The pod's `fsGroup` gives its containers their volumes; Docker has no such
# thing.
docker run --rm --user 0 --entrypoint chown --volume "$name:/cache" --volume "$name-sockets:/sockets" \
	--volume "$name-images:/images" "$image" 1000:1000 /cache /sockets /images

# The container that runs the builds, as `Deployment/build-worker` has it.
# shellcheck disable=SC2086 # the variable holds several arguments
docker run --detach --name "$daemon" --network "$name" \
	--security-opt seccomp=unconfined --security-opt apparmor=unconfined \
	--security-opt systempaths=unconfined \
	--volume "$name:/cache" --volume "$name-sockets:/sockets" \
	${CLOUD_BUILDER_SMOKE_DOCKER_ARGS:-} \
	"$image" serve-builds --socket /sockets/builds.sock --cache-dir /cache >/dev/null

# The worker beside it, under the default profiles. `env -i`, as the worker
# clears a build's environment.
build() {
	request "$1" "$2"
	# shellcheck disable=SC2086 # both variables hold several arguments
	docker run --rm --name "$name" --network "$name" \
		--security-opt no-new-privileges --cap-drop ALL \
		--volume "$work:/work:ro" --volume "$name-sockets:/sockets" --volume "$name-images:/images" \
		${CLOUD_BUILDER_SMOKE_DOCKER_ARGS:-} \
		--entrypoint env "$image" -i \
		PATH=/usr/local/bin:/usr/bin:/bin HOME=/tmp TMPDIR=/tmp \
		${CLOUD_BUILDER_SMOKE_ENV:-} \
		leptoskit-cloud-worker build-app \
		--input /work/input.json --output /images/output.json --source /work/source \
		--daemon /sockets/builds.sock --backend buildctl --insecure-registry \
		--sandbox-profile rootless-buildkit 2>&1 | tee "$work.log"
}

build 1 push || fail "$image can't build an image"
build 2 push || fail "$image can't build an image on the cache it kept"
grep -q "from-the-first-build" "$work.log" ||
	fail "$image didn't keep the project's cache between two builds"
grep -Eq '^#[0-9]+ [0-9.]+ this step is process 1$' "$work.log" ||
	fail "$image runs a build's steps among the worker's processes"
build 3 layout || fail "$image can't build an image for the cloud to store"
# shellcheck disable=SC2016 # expanded in the container
docker run --rm --volume "$name-images:/images:ro" --entrypoint sh "$image" -euc '
	digest="$(sed -n "s/.*\"digest\": *\"sha256:\([0-9a-f]*\)\".*/\1/p" /images/output.json | head -n 1)"
	cd /images/layout/blobs/sha256
	grep -q "\"layers\"" "$digest"
	sha256sum -- * | while read -r sum file; do test "$sum" = "$file"; done
' || fail "$image doesn't leave the image it built where it is told to"
echo "PASS $image builds apart from the worker, pushes, leaves an image to store, and keeps a project's cache"
