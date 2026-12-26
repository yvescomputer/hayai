#!/bin/bash
# Pictures of a program's window. usage: [SIZE=1200x800] [SCALE=1.5] [DO="at 90 60;click;sleep 300"] [AFTER=0.9] bench/desk.sh bench/shoot.sh out.png <program...>
# Several sizes and scales make several pictures: SIZE="1200x800 500x400" SCALE="1 1.5 2". What is in DO goes to bench/drive, with 0 0 at the window's corner.
OUT=$1; shift
drive() { "$(dirname "$0")/drive/target/release/drive" "$@" "sleep 40"; }
prlimit --core=1 "$@" & P=$!
id() { swaymsg -t get_tree | python3 -c '
import json,sys
def go(n):
    if n.get("app_id"): print(n["id"])
    for c in n["nodes"]+n["floating_nodes"]: go(c)
go(json.load(sys.stdin))' | tail -1; }
for i in $(seq 100); do W=$(id); [ -n "$W" ] && break; sleep .03; done
[ -n "$W" ] || { echo "no window"; exit 1; }
SCALE=${SCALE:-1.5} SIZE=${SIZE:-1200x800} N=0
for c in $SCALE; do
  swaymsg "output * scale $c" >/dev/null
  for s in $SIZE; do
    # Twice: the first may still be about the old scale.
    for i in 1 2; do swaymsg "[con_id=$W] fullscreen disable, floating enable, resize set ${s/x/ }, move position 20 20" >/dev/null; sleep .1; done
    export DRIVE_SIZE=$(python3 -c "print(f'{round(3840/$c)}x{round(2160/$c)}')")
    sleep ${AFTER:-.9}
    if [ -n "$DO" ]; then
      A=(); IFS=';' read -ra ALL <<< "$DO"
      for a in "${ALL[@]}"; do a=$(sed 's/^ *//' <<< "$a"); [[ $a =~ ^at\ (-?[0-9]+)\ (-?[0-9]+)$ ]] && a="at $((BASH_REMATCH[1] + 20)) $((BASH_REMATCH[2] + 20))"; A+=("$a"); done
      drive "${A[@]}" "sleep 350"
    fi
    F=$OUT; [ "$SCALE $SIZE" = "$c $s" ] || F=${OUT%.png}-$c-$s.png
    grim -g "10,10 $((${s%x*} + 20))x$((${s#*x} + 20))" $F
    N=$((N+1))
  done
done
kill $P 2>/dev/null; wait $P 2>/dev/null
echo "$N pictures"
