#!/usr/bin/env bash
# Packs a built program for a release: pack.sh PROGRAM ARCHIVE (run from the repo's root).
# The archive (.zip or .tar.gz) holds, with no folder around them: the program, LICENSE and skills/n54tune/SKILL.md.
set -euo pipefail

program=$1
mkdir -p "$(dirname "$2")"
archive=$(cd "$(dirname "$2")" && pwd)/$(basename "$2")

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/skills/n54tune"
cp "$program" LICENSE "$stage/"
cp .claude/skills/n54tune/SKILL.md "$stage/skills/n54tune/SKILL.md"
name=$(basename "$program")
chmod 755 "$stage/$name"

rm -f "$archive"
cd "$stage"
case $archive in
  *.zip) 7z a -tzip -bso0 "$archive" "$name" LICENSE skills ;;
  # COPYFILE_DISABLE: without it the macOS tar adds "._" files.
  *.tar.gz) COPYFILE_DISABLE=1 tar -czf "$archive" "$name" LICENSE skills ;;
  *) echo "unknown kind of archive: $archive" >&2; exit 1 ;;
esac
echo "packed $archive"
