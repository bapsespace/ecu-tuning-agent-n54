#!/usr/bin/env bash
# Proves the install steps of llms-install.md on this computer: install-guide.sh DIST VERSION
# DIST holds SHA256SUMS.txt and this system's release archive. Run from the repo's root.
#
# The commands are read out of llms-install.md: the first code block under "### Linux", "### macOS" or "### Windows".
# Only the download address is changed, to a server on this computer. The home folder is a throwaway one.
set -euo pipefail

dist=$(cd "$1" && pwd)
version=$2
fail() { echo "install guide: $*" >&2; exit 1; }

work=$(mktemp -d)
server=
running=
cleanup() {
  for pid in $running $server; do
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  done
  rm -rf "$work" || true
}
trap cleanup EXIT

exe=
case $(uname -s) in
  Linux) section=Linux; archive=n54tune-linux-x86_64.tar.gz; shells=bash ;;
  Darwin)
    section=macOS; shells="bash zsh" # zsh is what a Mac's Terminal runs
    if [ "$(uname -m)" = arm64 ]; then archive=n54tune-macos-arm64.tar.gz; else archive=n54tune-macos-x86_64.tar.gz; fi ;;
  MINGW* | MSYS*) section=Windows; archive=n54tune-windows-x86_64.zip; shells=powershell; exe=.exe ;;
  *) fail "unknown system $(uname -s)" ;;
esac

# What a user should end up with.
mkdir "$work/expected" "$work/www"
if [ "$section" = Windows ]; then 7z x -bso0 "-o$work/expected" "$dist/$archive"; else tar -xzf "$dist/$archive" -C "$work/expected"; fi
cp "$dist/$archive" "$dist/SHA256SUMS.txt" "$work/www/"

# The local server, on a free port that it prints.
python=
for name in python3 python; do
  if "$name" -c '' 2>/dev/null; then python=$name; break; fi
done
[ -n "$python" ] || fail "no Python for the local server"
# Not "-m http.server": that looks up this computer's name first, which can take minutes on a Mac.
cat > "$work/server.py" <<'PY'
import http.server, socketserver

class Server(http.server.ThreadingHTTPServer):
    def server_bind(self):
        socketserver.TCPServer.server_bind(self)
        self.server_name, self.server_port = "localhost", self.server_address[1]

with Server(("127.0.0.1", 0), http.server.SimpleHTTPRequestHandler) as server:
    print("port", server.server_port, flush=True)
    server.serve_forever()
PY
(cd "$work/www" && exec "$python" ../server.py) > "$work/server.txt" 2> "$work/server-errors.txt" &
server=$!
port=
for _ in $(seq 60); do
  port=$(sed -n 's/^port \([0-9][0-9]*\).*/\1/p' "$work/server.txt")
  [ -z "$port" ] || break
  sleep 0.5
done
[ -n "$port" ] || { cat "$work/server-errors.txt" >&2; fail "the local server did not start"; }

# The commands.
awk -v heading="### $section" '
  { sub(/\r$/, "") }
  $0 == heading { found = 1; next }
  found && !inside && /^#/ { exit }
  found && /^```/ { if (inside) exit; inside = 1; next }
  inside { print }
' llms-install.md > "$work/guide.txt"
[ -s "$work/guide.txt" ] || fail "llms-install.md has no code block under '### $section'"
address='https://github\.com/[^/]*/[^/]*/releases/latest/download'
[ "$(grep -c "$address" "$work/guide.txt")" = 1 ] || fail "the block for $section should name the download address exactly once"
sed "s|$address|http://127.0.0.1:$port|" "$work/guide.txt" > "$work/block.ps1"
if grep -nE 'https?://' "$work/block.ps1" | grep -v "http://127.0.0.1:$port"; then fail "the block for $section downloads from elsewhere too"; fi

# install SHELL HOME: runs the block; its output goes to $work/output.txt.
install() {
  mkdir -p "$2"
  case $1 in
    # The Windows PowerShell 5.1 that comes with Windows, not pwsh.
    powershell)
      USERPROFILE=$(cygpath -w "$2") powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass \
        -File "$(cygpath -w "$work/block.ps1")" ;;
    zsh) HOME=$2 zsh -f "$work/block.ps1" ;;
    *) HOME=$2 "$1" "$work/block.ps1" ;;
  esac < /dev/null > "$work/output.txt" 2>&1
}

check_installed() {
  local program=$1/.local/bin/n54tune$exe skill=$1/.claude/skills/n54tune
  cmp "$work/expected/n54tune$exe" "$program" || fail "the program is not the one from the archive"
  [ -x "$program" ] || fail "the program is not executable"
  cmp "$work/expected/skills/n54tune/SKILL.md" "$skill/SKILL.md" || fail "the skill is not the one from the archive"
  [ ! -L "$skill" ] || fail "the skill's folder is still a link"
  [ "$(tr -d '\r' < "$work/output.txt" | tail -n 1)" = "n54tune $version" ] || fail "the block did not end with the version"
}

must_stop() { # SHELL HOME WHY
  if install "$1" "$2"; then cat "$work/output.txt"; fail "$1: it went on with $3"; fi
  grep -q STOP "$work/output.txt" || { cat "$work/output.txt"; fail "$1: it failed without saying STOP, with $3"; }
  [ ! -e "$2/.local" ] && [ ! -e "$2/.claude" ] || fail "$1: it installed something, with $3"
  echo "ok: $1: stops with $3"
}

if [ "$section" = Windows ]; then
  powershell.exe -NoProfile -Command '$v = $PSVersionTable.PSVersion; "PowerShell $v"; if ($v.Major -ne 5) { exit 1 }' ||
    fail "this is not Windows PowerShell 5"
fi

for shell in $shells; do
  home="$work/home of $shell" # with spaces, as in many Windows user names
  installed=$home/.local/bin/n54tune$exe

  install "$shell" "$home" || { cat "$work/output.txt"; fail "$shell: a new installation failed"; }
  check_installed "$home"
  echo "ok: $shell: a new installation"

  # An update, while the old program runs (Windows does not let a running program be replaced).
  # Not a pipe: "wait" would then wait for the sleep too.
  N54TUNE_HOME="$work/store" "$installed" mcp > /dev/null 2>&1 < <(exec sleep 120 2> /dev/null) &
  running=$!
  sleep 2
  kill -0 "$running" 2>/dev/null || fail "$shell: the installed program does not keep running as an MCP server"
  if [ "$section" != Windows ]; then # an older setup may have a link here
    rm -r "$home/.claude/skills/n54tune"
    mkdir "$work/linked-$shell"
    ln -s "$work/linked-$shell" "$home/.claude/skills/n54tune"
  fi
  install "$shell" "$home" || { cat "$work/output.txt"; fail "$shell: an update failed"; }
  check_installed "$home"
  kill -0 "$running" 2>/dev/null || fail "$shell: the running program was stopped by the update"
  kill "$running" 2>/dev/null || true
  wait "$running" 2>/dev/null || true
  running=
  echo "ok: $shell: an update while the old program runs"

  printf x >> "$work/www/$archive"
  must_stop "$shell" "$work/changed-$shell" "a changed archive"
  cp "$dist/$archive" "$work/www/"
  grep -v "$archive" "$dist/SHA256SUMS.txt" > "$work/www/SHA256SUMS.txt" || true
  must_stop "$shell" "$work/unlisted-$shell" "a file that SHA256SUMS.txt does not list"
  cp "$dist/SHA256SUMS.txt" "$work/www/"
done
echo "the install steps for $section in llms-install.md work"
