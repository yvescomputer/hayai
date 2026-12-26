#!/bin/bash
# Exercises the demo under Vulkan validation: scroll, resize, scale change, close.
cd "$(dirname "$(realpath "$0")")/.."
export VK_ADD_LAYER_PATH=${VK_ADD_LAYER_PATH:-$HOME/.cache/hayai-dev/pkg/usr/share/vulkan/explicit_layer.d}
HAYAI_VALIDATE=1 HAYAI_TRACE=1 ${BIN:-target/release/examples}/demo >bench/out/check.log 2>&1 & P=$!
sleep 1.2
swaymsg '[app_id=hayai-demo] fullscreen disable, floating enable, resize set 900 600' >/dev/null; sleep .4; grim bench/out/small.png
for i in 1 2 3 4 5 6 7 8; do swaymsg "[app_id=hayai-demo] resize set $((600+i*90)) $((400+i*70))" >/dev/null; sleep .05; done
swaymsg 'output HEADLESS-1 scale 2' >/dev/null; sleep .4; grim bench/out/scale2.png; swaymsg 'output HEADLESS-1 scale 1.5' >/dev/null; sleep .3
swaymsg '[app_id=hayai-demo] kill' >/dev/null; sleep .5
if kill -0 $P 2>/dev/null; then echo "STILL RUNNING after close"; kill $P; else wait $P; echo "closed, exit $?"; fi
grep -cE 'VUID|Validation' bench/out/check.log | sed 's/^/validation messages: /'; grep -m3 -E 'VUID|hayai:' bench/out/check.log | cut -c1-400; tail -1 bench/out/check.log
