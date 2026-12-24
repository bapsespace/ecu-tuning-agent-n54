#!/bin/sh
# Makes every picture in docs/img again: the diagrams, and the viewer with the tests' made-up car. No real bin, XDF or log is read.
# Needs cargo, node, google-chrome and python3. Run it from the top folder of the repo.
set -e
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
python3 tools/readme_diagrams.py docs/img
cargo build --release --locked
N54TUNE_DEMO="$tmp" cargo test --locked -p n54tune --test demo -- --ignored
export N54TUNE_HOME="$tmp/store"; b=target/release/n54tune
"$b" project new "Demo 335i" --xdf "$tmp/demo.xdf" --bin "$tmp/demo.bin"
"$b" logs add "$tmp/drive1.csv" "$tmp/drive2.csv"
node tools/server_look.mjs "$b" "$tmp/out" \
  'post:/p/demo-335i/profile:{"turbo":"17t","hpfp":"stock","lpfp":"upgraded","injectors":"stock","fuel":"ron95","map_sensor":"bar_3_5","bottom_end":"built","gearbox":"manual","slot":2,"cats":"no"}' \
  'post:/p/demo-335i/logs:{"logs":[["L1",0],["L2",0]]}'
"$b" run timing
ONE=1 node tools/server_look.mjs "$b" "$tmp/out" p/demo-335i/r/1 'shot:viewer-table:section:has(.heat)' 'shot:viewer-pull:section:has(select)'
cp "$tmp"/out/viewer-*.png docs/img/
