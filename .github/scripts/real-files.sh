#!/usr/bin/env bash
# Runs the test that fetches the real starting files from GitHub. It fails when the program is wrong,
# and only warns when GitHub can't be reached.
set -euo pipefail

reachable() {
  local code
  code=$(curl -q -sS -o /dev/null -w '%{http_code}' --max-time 30 https://raw.githubusercontent.com/dmacpro91/BMW-XDFs/HEAD/ 2>/dev/null) || true
  # Any answer will do, but not "too many requests" or a broken server.
  case $code in 000 | '' | 429 | 5??) return 1 ;; esac
}
run() { cargo test --locked -p n54tune --features n54tune/stand-ins --test base -- --ignored --exact the_real_files; }
skip() { echo "::warning::the_real_files was not checked: raw.githubusercontent.com can't be reached"; exit 0; }

cargo test --locked -p n54tune --features n54tune/stand-ins --test base --no-run
reachable || skip
if run; then exit 0; fi
reachable || skip
echo "It failed although GitHub answers. Once more, in case a download broke off."
sleep 20
run
