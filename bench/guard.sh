#!/bin/bash
# Fails when the core has become slower: instructions and allocations per operation, draws and uploads (all of
# them the same on a busy PC), and threads that wake up while nothing happens. Under a minute once built.
cd "$(dirname "$(realpath "$0")")/.." && mkdir -p bench/out
cargo=$(command -v ~/.cache/hayai-dev/bin/hc || echo cargo); bad=0
$cargo build -q --profile fast --example bench_core --example bench_scenes || exit 1
GUARD=1 target/fast/examples/bench_core > bench/out/guard.txt || { bad=1; grep "TOO MUCH" bench/out/guard.txt; }
# An open window with nothing to do. The driver may have threads of its own, those do not count.
wakeups() { for t in /proc/$1/task/*; do case $(cat $t/comm) in bench_scenes|app) grep -h ^voluntary $t/status;; esac; done | awk '{s += $2} END {print s}'; }
idle() { target/fast/examples/bench_scenes open & p=$!; sleep 3; a=$(wakeups $p); sleep 3; b=$(wakeups $p); kill $p; echo "wake-ups in 3 idle seconds: $((b - a))"; [ $((b - a)) -le 1 ]; }
export -f wakeups idle
bench/desk.sh bash -c idle || { echo "TOO MUCH  an idle window has to sleep"; bad=1; }
[ $bad = 0 ] && echo "guard: nothing got slower" || echo "guard: see bench/out/guard.txt"
exit $bad
