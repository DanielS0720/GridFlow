# The local CI image: the Rust image of the GitHub runners' toolchain plus the Linux packages the
# desktop app needs to build (scripts/linux-deps.sh, the same script the GitHub jobs run) and jq, for
# scripts/test-release.sh.
FROM rust:1.100.1-bookworm

COPY scripts/linux-deps.sh /tmp/linux-deps.sh
RUN bash /tmp/linux-deps.sh \
    && apt-get update -qq \
    && apt-get install -y --no-install-recommends jq \
    && rm -rf /tmp/linux-deps.sh /var/lib/apt/lists/*
