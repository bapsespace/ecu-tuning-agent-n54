#!/usr/bin/env bash
# Unpacks a release archive like a user would and starts the program in it once: smoke.sh ARCHIVE VERSION
set -euo pipefail

archive=$1
version=$2
fail() { echo "smoke test of $archive: $*" >&2; exit 1; }

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/app" "$work/home"
case $archive in
  *.zip) program=n54tune.exe; 7z x -bso0 "-o$work/app" "$archive" ;;
  *) program=n54tune; tar -xzf "$archive" -C "$work/app" ;;
esac

found=$(cd "$work/app" && find . -type f | LC_ALL=C sort)
wanted=$(printf '%s\n' ./LICENSE "./$program" ./skills/n54tune/SKILL.md)
[ "$found" = "$wanted" ] || fail "it holds other files than it should: $found"
[ -x "$work/app/$program" ] || fail "$program is not executable"

# The program must not need libraries that the user may not have.
case $archive in
  *windows*) if grep -qai 'vcruntime140\.dll' "$work/app/$program"; then fail "it needs the Visual C++ runtime"; fi ;;
  *linux*) if readelf -lW "$work/app/$program" | grep INTERP >/dev/null; then fail "it is not a static program"; fi ;;
esac

got=$("$work/app/$program" --version | tr -d '\r')
[ "$got" = "n54tune $version" ] || fail "--version says '$got', not 'n54tune $version'"

request='{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"smoke","version":"0"}}}'
# The input stays open for a moment, so the program can answer before it sees the end.
answer=$({ printf '%s\n' "$request"; sleep 3; } | N54TUNE_HOME="$work/home" "$work/app/$program" mcp)
case $answer in
  *'"serverInfo"'*) ;;
  *) fail "no MCP answer to initialize, but: $answer" ;;
esac
echo "$got starts and answers MCP"
