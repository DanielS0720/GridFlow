#!/usr/bin/env bash
# Usage: ci.sh [all|lint|test]. GitHub CI runs `lint` and `test` in separate jobs; the local
# Docker CI runs `all`.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

stage=${1:-all}
case $stage in
  all | lint | test) ;;
  *) echo "usage: $0 [all|lint|test]" >&2; exit 2 ;;
esac

if [[ $stage != test ]]; then
  cargo fmt --all --check
  cargo clippy --workspace --all-targets --all-features -- -D warnings
  bash scripts/test-release.sh
  # Fails on a licence that the packages may not contain. The packages make their own copy.
  bash scripts/notices.sh "${CARGO_TARGET_DIR:-target}/notices/THIRD_PARTY_NOTICES.html"
fi
if [[ $stage != lint ]]; then
  # The examples are not built here: each links the whole app. Clippy (--all-targets) still checks
  # them.
  cargo test --workspace --lib --bins --tests
  cargo test --workspace --doc
fi
