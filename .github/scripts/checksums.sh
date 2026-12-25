#!/usr/bin/env bash
# Writes SHA256SUMS.txt beside the files: checksums.sh FOLDER FILE...
# The install guides read it, so it is the same on every system: checksum, two spaces, bare file name, LF.
set -euo pipefail

cd "$1"
shift
for file in "$@"; do
  if command -v sha256sum >/dev/null; then sum=$(sha256sum < "$file"); else sum=$(shasum -a 256 < "$file"); fi
  printf '%s  %s\n' "${sum%% *}" "$file"
done > SHA256SUMS.txt
if [ "$(grep -cE '^[0-9a-f]{64}  n54tune-[a-z0-9_.-]+$' SHA256SUMS.txt)" != $# ]; then
  echo "SHA256SUMS.txt is not what it should be:" >&2
  cat SHA256SUMS.txt >&2
  exit 1
fi
cat SHA256SUMS.txt
