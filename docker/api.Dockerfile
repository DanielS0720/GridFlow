# The server image: `gridflow-api` over the C library, the CA certificates and the licences, with
# no shell and no package manager. Build it from the repo root, once per architecture on a machine
# of that architecture:
#
#   docker build -f docker/api.Dockerfile -t ghcr.io/daniels0720/gridflow-api:<version> .
#
# Both base images are pinned by digest. The Rust one is the version that docker/ci.Dockerfile
# uses. The other has no version tags: to update it, take the digest that
# `docker buildx imagetools inspect gcr.io/distroless/cc-debian13:nonroot` shows. Its C library must
# not be older than the one of the Rust image.
FROM rust:1.100.1-bookworm@sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d AS build

# How many crates to compile at once. Each job can take over 1 GB of memory.
ARG BUILD_JOBS=2
ARG TARGETARCH

WORKDIR /src
# rust-toolchain.toml is left out of the context: it would download another toolchain.
COPY . .
# The caches only make a second build faster; nothing in them reaches the image.
RUN --mount=type=cache,id=gridflow-api-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=gridflow-api-target-$TARGETARCH,target=/src/target \
    cargo build --release --locked --package gridflow-api --jobs "$BUILD_JOBS" \
    && install -D target/release/gridflow-api /out/usr/local/bin/gridflow-api
# The same notices as in the packages of the app, so they also name what only the app has.
RUN --mount=type=cache,id=gridflow-api-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=gridflow-api-target-$TARGETARCH,target=/src/target \
    bash scripts/notices.sh /out/licenses/THIRD_PARTY_NOTICES.html
RUN install -D -m 644 -t /out/licenses LICENSE-MIT LICENSE-APACHE \
    && install -D -m 644 assets/fonts/OFL.txt /out/licenses/Inter-OFL.txt

FROM gcr.io/distroless/cc-debian13:nonroot@sha256:147226966a55b5d45e282d5c504872f2b0abcc2ef2a3a7eba44f8e175f872bdd

LABEL org.opencontainers.image.title="GridFlow API" \
      org.opencontainers.image.description="The GridFlow server: business accounting over a REST API." \
      org.opencontainers.image.source="https://github.com/DanielS0720/GridFlow" \
      org.opencontainers.image.licenses="MIT OR Apache-2.0"

COPY --from=build /out/ /

# By number, so that Kubernetes and the like can tell that it is not root.
USER 65532:65532
# Not a folder this user can write to: without GRIDFLOW_DATABASE_URL the server stops at once,
# instead of keeping the books in a container that is thrown away.
WORKDIR /
ENV GRIDFLOW_BIND=0.0.0.0:8080
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=60s --start-interval=2s --retries=3 \
    CMD ["/usr/local/bin/gridflow-api", "healthcheck"]
# No shell in between: the server itself gets the signal of `docker stop`.
ENTRYPOINT ["/usr/local/bin/gridflow-api"]
