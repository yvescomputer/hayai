#!/bin/bash
# The same measurements for all three, one after another, only while the PC is quiet.
cd "$(dirname "$(realpath "$0")")/.." && mkdir -p bench/out
PROBE=${PROBE:-bench/probe/target/release/probe}
quiet() { for i in $(seq ${QUIET_TRIES:-40}); do P=$(grep -oP 'some avg10=\K[0-9]+' /proc/pressure/cpu); [ "$P" -lt "${QUIET:-6}" ] && return; sleep 1; done; echo "(PC busy: CPU pressure $P%)"; }
declare -A CMD=([hayai]="target/release/examples/demo" [gpui]="${GPUI:-bench/gpui/target/release/list-gpui}" [electron]="bench/electron/node_modules/electron/dist/electron --ozone-platform=wayland bench/electron")
for a in ${@:-hayai gpui electron}; do
  quiet; timeout 50 bench/desk.sh $PROBE $a ${RUNS:-5} -- ${CMD[$a]} 2>&1 | tail -3 | tee -a bench/out/results.txt
  echo "   pressure after: $(head -1 /proc/pressure/cpu | cut -d' ' -f2)"
done
