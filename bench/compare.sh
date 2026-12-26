#!/bin/bash
# One measurement in Hayai, GPUI and Electron, taking turns, so that a busy PC disturbs all of them alike.
# Waits up to WAIT seconds (20) for a quiet CPU and GPU before each run and notes what else was going on.
#   dash5 dash20   5,000 and 20,000 live cells, 20% of them change per frame (SHARE=)
#   springs        200 boxes on springs                    open     a view with 10,000 elements
#   resize         a window whose size keeps changing      latency  one scroll step to pixels (DESK_HZ=1000, the most a headless Sway can do)
#   launch         start to the first text                 scroll   the list of the demo; rich: cards with pictures and shadows
#   chat           10,000 messages in Markdown, the last one arrives at 200 words a second
#   table          1,000,000 rows, 100 of them change per frame, always sorted
#   graph          5,000 nodes and their connections under a moving camera      page     scrolling a long text
#   type           a key to the letter on screen, in 50,000 lines (DESK_HZ=1000)
# usage: compare.sh <what> [rounds=3] [names...]      prints medians and the range
cd "$(dirname "$(realpath "$0")")/.." && mkdir -p bench/out
WHAT=${1:?what}; ROUNDS=${2:-3}; shift 2
BIN=${BIN:-target/release/examples}
GPUI=${GPUI:-bench/gpui/target/release/list-gpui}
PROBE=${PROBE:-bench/probe/target/release/probe}
E="${ELECTRON:-bench/electron/node_modules/electron/dist/electron} --ozone-platform=wayland"
ALL="hayai gpui electron"
case $WHAT in
  dash*|springs|chat|table|graph) KIND=frames;; rich|page) KIND=scroll;;
  *) KIND=$WHAT;;
esac
# GPUI has two ways to write a table: one view that renders all of it, or a cached view for every cell.
# Electron takes the test display for a 60 Hz one. Without its limit it shows its best frame rate; its CPU use only
# means something with the limit.
case $WHAT in dash*) ALL="hayai gpui gpui-cached electron electron-free";; springs|table|graph) ALL="hayai gpui electron electron-free";; esac
command() {
  case $WHAT in
    resize|latency|launch|scroll) case $1 in hayai*) echo $BIN/demo;; gpui) echo $GPUI;; electron) echo $E bench/electron;; esac;;
    *) case $1 in
      hayai*) echo $BIN/bench_scenes $WHAT;; gpui) echo $GPUI $WHAT;; gpui-cached) echo $GPUI ${WHAT}c;;
      electron) echo $E bench/electron scene=$WHAT;; electron-free) echo $E --disable-frame-rate-limit bench/electron scene=$WHAT;;
    esac;;
  esac
}
gpu() { nvidia-smi --query-gpu=utilization.gpu --format=csv,noheader,nounits; }
cpu() { grep -oP 'some avg10=\K[0-9]+' /proc/pressure/cpu; }
quiet() { for i in $(seq ${WAIT:-20}); do [ $(cpu) -lt 8 ] && [ $(gpu) -lt 15 ] && sleep .3 && [ $(gpu) -lt 15 ] && return; sleep .7; done; }
OUT=bench/out/$WHAT${DESK_HZ:+-$DESK_HZ}.txt; : > $OUT
for r in $(seq $ROUNDS); do for who in ${@:-$ALL}; do
  quiet; busy="othercpu=$(cpu) othergpu=$(gpu)"
  timeout 40 bench/desk.sh $PROBE $KIND $who -- $(command $who) 2>/dev/null | grep "^$who " | sed "s/$/ $busy/" >> $OUT
done; done
python3 bench/table.py $OUT
