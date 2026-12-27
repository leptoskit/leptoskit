# syntax=docker/dockerfile:1

FROM moby/buildkit:v0.35.2-rootless AS buildkit

FROM rust:1.98.0-trixie AS worker-builder
ENV CARGO_NET_RETRY=10
WORKDIR /src

RUN apt-get update \
	&& apt-get install -y --no-install-recommends build-essential pkg-config libssl-dev cmake clang \
	&& rm -rf /var/lib/apt/lists/*

COPY . .

RUN --mount=type=cache,target=/usr/local/cargo/registry \
	--mount=type=cache,target=/src/target \
	CARGO_BUILD_JOBS=4 cargo build --release --locked \
		-p leptoskit_cloud_worker --bin leptoskit-cloud-worker \
	&& cp /src/target/release/leptoskit-cloud-worker /usr/local/bin/leptoskit-cloud-worker

FROM worker-builder AS cli-builder
RUN --mount=type=cache,target=/usr/local/cargo/registry \
	--mount=type=cache,target=/src/target \
	CARGO_BUILD_JOBS=4 cargo build --release --locked \
		-p leptoskit_cli --bin lk \
	&& cp /src/target/release/lk /usr/local/bin/lk

FROM worker-builder AS notifications-builder
RUN --mount=type=cache,target=/usr/local/cargo/registry \
	--mount=type=cache,target=/src/target \
	CARGO_BUILD_JOBS=4 cargo build --release --locked \
		-p leptoskit_cloud_notifications --bin leptoskit-cloud-notifications \
	&& cp /src/target/release/leptoskit-cloud-notifications /usr/local/bin/leptoskit-cloud-notifications

FROM worker-builder AS platform-builder
RUN --mount=type=cache,target=/usr/local/cargo/registry \
	--mount=type=cache,target=/src/target \
	CARGO_BUILD_JOBS=4 cargo build --release --locked \
		-p leptoskit_cloud_platform --bin leptoskit-cloud-platform \
	&& cp /src/target/release/leptoskit-cloud-platform /usr/local/bin/leptoskit-cloud-platform

# The version `setup/scripts/install_cloud_release_tools.sh` pins too.
FROM scratch AS kubectl-amd64
ADD --checksum=sha256:c49a28f1f4efc4d475ed05f47f2ce8e563bf7bef69ed77fe1b924ea6d83b6327 --chmod=755 \
	https://dl.k8s.io/release/v1.35.10/bin/linux/amd64/kubectl /kubectl

FROM scratch AS kubectl-arm64
ADD --checksum=sha256:283f1be6a46b3695b625e25030106b8ffe18bd0d3a900f5b65c259ca407f04f5 --chmod=755 \
	https://dl.k8s.io/release/v1.35.10/bin/linux/arm64/kubectl /kubectl

FROM kubectl-${TARGETARCH} AS kubectl

# Minimal image for the Kubernetes cluster worker role (no build tooling).
#
# A release's own copy of it also brings the cluster's settings and nodes to
# that release (`leptoskit-cloud-platform update`), under another identity.
FROM debian:trixie-slim AS cluster
RUN apt-get update \
	&& apt-get install -y --no-install-recommends ca-certificates postgresql-client \
	&& rm -rf /var/lib/apt/lists/* \
	&& useradd --uid 65532 --user-group --create-home --shell /usr/sbin/nologin leptoskit

COPY --from=worker-builder /usr/local/bin/leptoskit-cloud-worker /usr/local/bin/leptoskit-cloud-worker
COPY --from=platform-builder /usr/local/bin/leptoskit-cloud-platform /usr/local/bin/leptoskit-cloud-platform
COPY --from=kubectl /kubectl /usr/local/bin/kubectl

USER 65532:65532
ENTRYPOINT ["/usr/local/bin/leptoskit-cloud-worker"]
CMD ["run"]

# A cluster's notifications hub. It pairs itself from
# `LEPTOSKIT_CLOUD_NOTIFICATIONS_PAIRING_CODE`; the worker binary is here
# for an operator who pairs it by hand.
FROM debian:trixie-slim AS notifications
RUN apt-get update \
	&& apt-get install -y --no-install-recommends ca-certificates \
	&& rm -rf /var/lib/apt/lists/* \
	&& useradd --uid 65532 --user-group --create-home --shell /usr/sbin/nologin leptoskit

COPY --from=worker-builder /usr/local/bin/leptoskit-cloud-worker /usr/local/bin/leptoskit-cloud-worker
COPY --from=notifications-builder /usr/local/bin/leptoskit-cloud-notifications /usr/local/bin/leptoskit-cloud-notifications

USER 65532:65532
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/leptoskit-cloud-notifications"]

# Full image for the build worker role (includes `lk` CLI and rootless BuildKit).
#
# `newuidmap` and `newgidmap` hold the one capability each needs instead of
# being setuid root: as root they'd need CAP_SYS_ADMIN to write a user
# namespace's maps, which a container doesn't have.
#
# The ids a build's steps run as follow the 65,536 the pod itself has, inside
# the 131,072 the platform's build nodes give a pod in a user namespace.
#
# No `cargo`: `lk` would run it on a project's source beside the worker's
# credentials, and a project's Cargo configuration names programs to run.
FROM debian:trixie-slim AS builder
RUN apt-get update \
	&& apt-get install -y --no-install-recommends ca-certificates git libcap2-bin uidmap \
	&& chmod u-s /usr/bin/newuidmap /usr/bin/newgidmap \
	&& setcap cap_setuid=ep /usr/bin/newuidmap \
	&& setcap cap_setgid=ep /usr/bin/newgidmap \
	&& apt-get purge -y --auto-remove libcap2-bin \
	&& rm -rf /var/lib/apt/lists/* \
	&& useradd --uid 1000 --user-group --create-home --shell /bin/sh buildkit \
	&& echo buildkit:65536:65536 > /etc/subuid \
	&& echo buildkit:65536:65536 > /etc/subgid

COPY --from=worker-builder /usr/local/bin/leptoskit-cloud-worker /usr/local/bin/leptoskit-cloud-worker
COPY --from=cli-builder /usr/local/bin/lk /usr/local/bin/lk
COPY --from=buildkit /usr/bin/buildctl /usr/local/bin/buildctl
COPY --from=buildkit /usr/bin/buildkitd /usr/local/bin/buildkitd
COPY --from=buildkit /usr/bin/rootlesskit /usr/local/bin/rootlesskit
COPY --from=buildkit /usr/bin/buildctl-daemonless.sh /usr/local/bin/buildctl-daemonless.sh
# What `buildkitd` runs a build's steps with, and mounts their layers with
# where the kernel refuses overlayfs.
COPY --from=buildkit /usr/bin/buildkit-runc /usr/local/bin/buildkit-runc
COPY --from=buildkit /usr/bin/fuse-overlayfs /usr/local/bin/fuse-overlayfs

USER 1000:1000
ENV LEPTOSKIT_CLOUD_BUILDER_BACKEND=buildctl
ENTRYPOINT ["/usr/local/bin/leptoskit-cloud-worker"]
CMD ["run"]
