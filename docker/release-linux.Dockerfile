# Where the Linux packages are made (packaging/build-linux.sh). Ubuntu 22.04 has the oldest C library
# (2.35) of the systems that GridFlow supports: a program that is linked here starts on all of them.
# The image has only the tools; the code comes in when it runs, from the repo root:
#
#   docker build -f docker/release-linux.Dockerfile -t gridflow-release-linux .
#   docker run --rm -v "$PWD:/src" -v <new folder>:/out gridflow-release-linux \
#     packaging/build-linux.sh <version> /out
#
# Both base images are pinned by digest. The Rust one is the one of docker/api.Dockerfile: change
# both together.
FROM rust:1.100.1-bookworm@sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d AS rust

FROM ubuntu:22.04@sha256:f8094bc50f643efc04935a4bc01e4050c7e117cfaefc6653c8215aa876f7762f

COPY scripts/linux-deps.sh /tmp/linux-deps.sh
# gcc and libc6-dev for the C code of some crates and the linker; dpkg-dev to find the packages that
# the program needs; the .NET runtime and squashfs-tools for `vpk`; liblzma5 for `cargo-deb`.
RUN apt-get update -qq \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        ca-certificates curl dotnet-runtime-8.0 dpkg-dev gcc libc6-dev liblzma5 squashfs-tools unzip \
    && bash /tmp/linux-deps.sh \
    && rm -rf /tmp/linux-deps.sh /var/lib/apt/lists/*

# Rust's own programs need an older C library than this one.
COPY --from=rust /usr/local/cargo /usr/local/cargo
COPY --from=rust /usr/local/rustup /usr/local/rustup
# This variable wins over rust-toolchain.toml, which would download another version.
ENV CARGO_HOME=/usr/local/cargo \
    RUSTUP_HOME=/usr/local/rustup \
    RUSTUP_TOOLCHAIN=1.100.1 \
    PATH=/usr/local/cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin

WORKDIR /src
ENTRYPOINT ["bash"]
