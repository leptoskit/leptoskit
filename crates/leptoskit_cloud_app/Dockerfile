# syntax=docker/dockerfile:1

FROM rust:1.98.0-trixie AS builder
ENV CARGO_NET_RETRY=10
WORKDIR /src

RUN apt-get update \
	&& apt-get install -y --no-install-recommends build-essential pkg-config libssl-dev cmake clang \
	&& rm -rf /var/lib/apt/lists/* \
	&& rustup target add wasm32-unknown-unknown

# The lockfile's wasm-bindgen turns the client Wasm into the loader and
# `_bg.wasm` the console's pages import, under the console's own stem.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
	cargo install --locked wasm-bindgen-cli --version 0.2.129

COPY . .

# Build the production control plane binary (SSR console + Postgres + SQLite)
# and the Wasm hydration bundle served from LEPTOSKIT_CLOUD_SITE.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
	--mount=type=cache,target=/src/target \
	CARGO_BUILD_JOBS=4 cargo build --release --locked \
		-p leptoskit_cloud_app --bin leptoskit-cloud-control --features production \
	&& cp /src/target/release/leptoskit-cloud-control /usr/local/bin/leptoskit-cloud-control \
	&& mkdir -p /srv/site/pkg \
	&& CARGO_BUILD_JOBS=4 cargo build --release --locked \
		--target wasm32-unknown-unknown \
		-p leptoskit_cloud_app --lib --no-default-features --features hydrate \
	&& wasm-bindgen --target web --out-dir /srv/site/pkg --out-name leptoskit_cloud_app \
		/src/target/wasm32-unknown-unknown/release/leptoskit_cloud_app.wasm \
	&& test -s /srv/site/pkg/leptoskit_cloud_app.js \
	&& test -s /srv/site/pkg/leptoskit_cloud_app_bg.wasm \
	&& grep -q 'export function hydrate(' /srv/site/pkg/leptoskit_cloud_app.js \
	&& grep -aq hydrate /srv/site/pkg/leptoskit_cloud_app_bg.wasm \
	&& { ! grep -q './snippets/' /srv/site/pkg/leptoskit_cloud_app.js \
		|| test -n "$(find /srv/site/pkg/snippets -type f -size +0c -print -quit)"; }

FROM debian:trixie-slim AS runtime
RUN apt-get update \
	&& apt-get install -y --no-install-recommends ca-certificates curl \
	&& rm -rf /var/lib/apt/lists/* \
	&& useradd --uid 65532 --user-group --create-home --shell /usr/sbin/nologin leptoskit

COPY --from=builder /usr/local/bin/leptoskit-cloud-control /usr/local/bin/leptoskit-cloud-control
COPY --from=builder --chown=65532:65532 /srv/site /srv/site

USER 65532:65532
ENV LEPTOSKIT_CLOUD_BIND=0.0.0.0:8080 \
	LEPTOSKIT_CLOUD_SITE=/srv/site
EXPOSE 8080

HEALTHCHECK --interval=15s --timeout=5s --start-period=15s --retries=3 \
	CMD ["curl", "-fsS", "http://127.0.0.1:8080/readyz"]

ENTRYPOINT ["/usr/local/bin/leptoskit-cloud-control"]
CMD ["serve"]
