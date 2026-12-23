#!/usr/bin/env bash
# Writes the public half of a new minisign key (Ed25519), for a package that is only for a test.
# The private half is never written: these packages are not signed. Usage: throwaway-key.sh <file>
set -euo pipefail

if [[ $# -ne 1 || -z $1 ]]; then
  echo "usage: $0 <file>" >&2
  exit 2
fi

# `Ed`, the number of the key (8 bytes) and the key (32 bytes, the last ones of the DER form).
{
  printf Ed
  openssl rand 8
  openssl genpkey -algorithm ed25519 | openssl pkey -pubout -outform DER | tail -c 32
} | openssl base64 -A | {
  read -r key || true
  # 42 bytes in base64.
  [[ ${#key} -eq 56 ]] || {
    echo "openssl did not make an Ed25519 key" >&2
    exit 1
  }
  printf 'untrusted comment: throwaway key of a test build\n%s\n' "$key"
} >"$1"
