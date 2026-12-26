#!/bin/bash
# Runs an example on a Mac in the background and drives it: run.sh <example> <file with commands> [seconds]
# On the Mac itself. Windows open behind all others and never take the keyboard; HAYAI_HZ stands in for the display,
# so it also works when the screen is off or locked. Pictures land where the commands say.
cd "$(dirname "$0")/../.."
T=${CARGO_TARGET_DIR:-target}
[ $T/pilot.dylib -nt bench/mac/pilot.m ] || clang -fobjc-arc -O1 -dynamiclib bench/mac/pilot.m -o $T/pilot.dylib -framework AppKit -framework QuartzCore 2>&1 | grep error:
HAYAI_BACKGROUND=1 HAYAI_HZ=${HAYAI_HZ-120} PILOT=$2 DYLD_INSERT_LIBRARIES=$T/pilot.dylib $T/${PROFILE:-fast}/examples/$1 &
P=$!; trap 'kill -9 $P 2>/dev/null' EXIT INT TERM
for i in $(seq $((${3:-20} * 10))); do kill -0 $P 2>/dev/null || break; sleep .1; done
kill -0 $P 2>/dev/null && echo "still running after ${3:-20} s"
trap - EXIT; kill -9 $P 2>/dev/null; wait $P; echo "exit $?"
