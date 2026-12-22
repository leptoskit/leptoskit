#!/usr/bin/env bash
# Builds a small project with a build worker image, under the settings its pod
# runs with, and builds it again to check that the project's cache was kept.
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
# From Amazon's copy of Docker's own images, which has no anonymous limit a
# shared runner's address runs into.
base="${CLOUD_BUILDER_SMOKE_BASE:-public.ecr.aws/docker/library/busybox:1.36}"
registry_image="${CLOUD_BUILDER_SMOKE_REGISTRY:-public.ecr.aws/docker/library/registry:2}"
work="$(mktemp -d)"
name="cloud-builder-smoke-$$"
registry="$name-registry"

cleanup() {
	docker rm --force "$name" "$registry" >/dev/null 2>&1 || true
	docker volume rm "$name" >/dev/null 2>&1 || true
	docker network rm "$name" >/dev/null 2>&1 || true
	rm -rf "$work" "$work.log"
}
trap cleanup EXIT

fail() {
	echo "::error::$*" >&2
	exit 1
}

mkdir "$work/source"
cat >"$work/source/Dockerfile" <<DOCKERFILE
FROM $base
COPY changes /changes
RUN --mount=type=cache,target=/kept \\
	cat /changes && ls /kept && touch /kept/from-the-first-build
DOCKERFILE

request() {
	cat >"$work/input.json" <<JSON
{
  "deployment": {"organization": "smoke", "project": "smoke", "environment": "production", "number": $1},
  "digest": "sha256:$(printf '%064d' 0)",
  "toolchain": "stable",
  "targets": ["server"],
  "image_repository": "$registry:5000/smoke/smoke",
  "app": {}
}
JSON
	echo "build $1" >"$work/source/changes"
	chmod -R a+rX "$work"
}

docker network create "$name" >/dev/null
docker volume create "$name" >/dev/null
docker run --detach --name "$registry" --network "$name" "$registry_image" >/dev/null
# The pod's `fsGroup` gives the worker its volume; Docker has no such thing.
docker run --rm --user 0 --entrypoint chown --volume "$name:/cache" "$image" 1000:1000 /cache

# `env -i`, as the worker clears a build's environment.
build() {
	request "$1"
	# shellcheck disable=SC2086 # both variables hold several arguments
	docker run --rm --name "$name" --network "$name" \
		--security-opt seccomp=unconfined --security-opt apparmor=unconfined \
		--volume "$work:/work:ro" --volume "$name:/cache" \
		${CLOUD_BUILDER_SMOKE_DOCKER_ARGS:-} \
		--entrypoint env "$image" -i \
		PATH=/usr/local/bin:/usr/bin:/bin HOME=/tmp TMPDIR=/tmp \
		${CLOUD_BUILDER_SMOKE_ENV:-} \
		leptoskit-cloud-worker build-app \
		--input /work/input.json --output /tmp/output.json --source /work/source \
		--cache-dir /cache --backend buildctl --insecure-registry \
		--sandbox-profile rootless-buildkit 2>&1 | tee "$work.log"
}

build 1 || fail "$image can't build an image"
build 2 || fail "$image can't build an image on the cache it kept"
grep -q "from-the-first-build" "$work.log" ||
	fail "$image didn't keep the project's cache between two builds"
echo "PASS $image builds, pushes, and keeps a project's cache"
