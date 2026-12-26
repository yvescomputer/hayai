#!/bin/bash
# Builds the checks for Windows and runs them in the private Windows desktop. SCALE=1.5 sets the display scale.
cd "$(dirname "$(realpath "$0")")/../.."; . bench/win/env.sh
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$PWD/target}
[ -n "$NOBUILD" ] || ${CARGO:-cargo} build -q --profile fast --target x86_64-pc-windows-gnu --manifest-path bench/win/check/Cargo.toml || exit 1
export EXE=$CARGO_TARGET_DIR/x86_64-pc-windows-gnu/fast/win-check.exe OUT=${OUT:-/tmp}
# LAYOUT=de instead tries that keyboard layout, with a real keyboard as far as Windows can tell.
exec bench/desk.sh bench/win/run.sh bash -c 'if [ -n "$LAYOUT" ]; then
  win "$EXE" | while read -r l; do echo "$l"; [ "$l" != typing ] || env -u LD_LIBRARY_PATH python3 bench/win/keys.py 29 34; done; exit; fi
win "$EXE" & P=$!; for i in ${SHOTS}; do sleep $i; shot "$OUT/check-$i.png"; done; wait $P; echo "exit $?"'
