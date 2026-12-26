#!/bin/bash
# Two busy windows (examples/torture.rs) with each renderer, tiled next to each other in a private desktop. Fails if one
# ends early, complains, or stops drawing. usage: torture.sh [seconds] [renderers...]   Pictures go to bench/out/torture-*.png
cd "$(dirname "$(realpath "$0")")/.." && mkdir -p bench/out
T=${1:-3}; shift; export T
export VK_ADD_LAYER_PATH=${VK_ADD_LAYER_PATH:-$HOME/.cache/hayai-dev/pkg/usr/share/vulkan/explicit_layer.d}
one() {
  log=bench/out/torture-$1.log
  case $1 in
    cpu) export HAYAI_RENDERER=cpu;;
    gpu) export HAYAI_RENDERER=gpu;;
    valid) export HAYAI_VALIDATE=1;;
    lavapipe) export HAYAI_RENDERER=gpu VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json;;
    lavapipe-valid) export HAYAI_VALIDATE=1 HAYAI_RENDERER=gpu VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json;;
    lost) export HAYAI_LOSE=${HAYAI_LOSE:-100};; # the graphics driver fails again and again
  esac
  HAYAI_TRACE=1 target/fast/examples/torture $T >$log 2>&1 & p=$!
  sleep .7; swaymsg '[app_id=hayai-torture] fullscreen disable' >/dev/null
  sleep $(awk "BEGIN {print $T * 0.8 - .7}"); grim bench/out/torture-$1.png
  wait $p; echo "$1: exit $?, $(grep -cE 'VUID|Validation' $log) validation messages, $(grep -o 'frames: [0-9]*' $log | tr '\n' ' ')"
  grep -E 'VUID|hayai:|panicked' $log | sort | uniq -c | sort -rn | head -${LINES_SHOWN:-4} | cut -c1-300
}
export -f one
# TORTURE_ON=x11: on an X server.
for r in "${@:-cpu}"; do bench/desk.sh ${TORTURE_ON:+bench/$TORTURE_ON.sh} bash -c "one $r"; done
