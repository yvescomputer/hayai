#!/bin/bash
# Runs the unit tests as a Windows program, with DXVK for Direct3D. Arguments go to the test program.
# usage: bench/desk.sh bench/win/test.sh [filter]
cd "$(dirname "$0")/../.."; . bench/win/env.sh
HC=$D/bin/hc; [ -x "$HC" ] || HC=cargo
exe=$($HC test --no-run --profile fast --target x86_64-pc-windows-gnu --lib --message-format=json 2>/dev/null | grep -o '"executable":"[^"]*"' | tail -1 | cut -d'"' -f4)
[ -n "$exe" ] || { echo "does not build"; exit 1; }
export DLLS="d3d11,dxgi=n"
exec bench/win/run.sh bash -c '
  for f in d3d11 dxgi; do cp "$PROTON/lib/wine/dxvk/x86_64-windows/$f.dll" "$WINEPREFIX/drive_c/windows/system32/"; done
  win "$@"' - "$exe" "$@"
