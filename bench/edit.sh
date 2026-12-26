#!/bin/bash
# Checks text fields and the editor from outside, with real keys, mouse, clipboard and input method.
# usage: bench/edit.sh [part...]     Runs in a private desktop. Needs
#   cargo build --profile fast --example fields --example editor; (cd bench/drive && cargo build --release)
cd "$(dirname "$(realpath "$0")")/.."
if [ -z "$EDIT_INSIDE" ]; then
  T=$(mktemp -d /tmp/hayai-edit.XXXX); trap 'rm -rf $T' EXIT
  mkdir $T/home
  printf '<busconfig><type>session</type><listen>unix:path=%s/bus</listen><auth>EXTERNAL</auth><policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>' $T > $T/bus.conf
  export EDIT_INSIDE=$T HOME=$T/home DBUS_SESSION_BUS_ADDRESS=unix:path=$T/bus XCURSOR_PATH=${XCURSOR_PATH:-/usr/share/icons}
  dbus-daemon --config-file=$T/bus.conf --nofork & B=$!
  bench/desk.sh "$0" "$@"; R=$?; kill $B; wait $B 2>/dev/null; exit $R
fi
T=$EDIT_INSIDE; L=$T/log; OUT=bench/out; mkdir -p $OUT; FAILED=0
# One player for a whole part: without a keyboard the window would not be the active one.
start() {
  : > $L; prlimit --core=1 target/fast/examples/"$@" >> $L 2>&1 & P=$!
  for i in $(seq 80); do W=$(swaymsg -t get_tree | grep -B40 '"app_id": "dev.hayai' | grep -oP '"id": \K\d+' | tail -1); [ -n "$W" ] && break; sleep .05; done
  [ -p $T/in ] || mkfifo $T/in
  bench/drive/target/release/drive < $T/in > $T/drive 2>&1 & D=$!; exec 9> $T/in
  play "at 5 5"; for i in 1 2 3; do swaymsg "[app_id=\"dev.hayai.*\"] fullscreen disable, floating enable, resize set ${SIZE:-760 620}, move position 100 100" >/dev/null; sleep .1; done
}
play() { printf '%s\n' "$@" >&9; }
stop() { exec 9>&-; kill $P 2>/dev/null; wait $P $D 2>/dev/null; sleep .1; }
ok() { if [ "$2" = 0 ]; then echo "  ok    $1"; else echo "  FAIL  $1${3:+: $3}"; FAILED=1; fi; }
# The log has exactly this line, within three seconds.
sees() { for i in $(seq 75); do grep -qxF -- "$2" $L && { ok "$1" 0; return; }; sleep .04; done; ok "$1" 1 "no $2; last: $(tail -3 $L | tr '\n' ' ' | cut -c1-240)"; }
same() { [ "$2" = "$3" ]; ok "$1" $? "$(printf '%q is not %q' "$2" "$3" | cut -c1-300)"; }
fresh() { : > $L; }
shot() { grim -g "100,100 ${SIZE/ /x}" $OUT/edit-$1.png; }
SIZE="760 620"

keys() {
  start fields
  play "layout ch" "key 30 13 18 57" "mods 128" "key 3" "mods 0"; sees "Swiss layout, dead key and Alt Gr" 'name = "aê @"'
  play "layout us" "mods 4" "key 44" "mods 0"; sees "undo takes back a word" 'name = "aê"'
  play "mods 5" "key 44" "mods 0"; fresh; play "key 45"; sees "redo, and on" 'name = "aê @x"'
  play "mods 5" "key 105" "mods 0" "key 14"; sees "a word is selected with Ctrl+Shift+Left and erased" 'name = "aê @"'
  play "mods 4" "key 30 46" "mods 0" "sleep 100"; sleep .3; same "copied text reaches other apps" "$(timeout 2 wl-paste -n)" "aê @"
  printf 'two\nlines' | wl-copy; sleep .1; play "layout us" "key 107" "mods 4" "key 47" "mods 0"; sees "a pasted line break becomes a space" 'name = "aê @two lines"'
  play "mods 4" "key 30 45" "mods 0"; sees "cuts" 'name = ""'
  play "sleep 60" "key 48" "sleep 60" "key 28"; sees "Enter submits" 'submit = "b"'
  swaymsg 'input type:keyboard repeat_rate 50' >/dev/null; swaymsg 'input type:keyboard repeat_delay 200' >/dev/null
  fresh; play "layout us" "sleep 50" "hold 45 700"; sleep 1; n=$(tail -1 $L | tr -cd x | wc -c); [ $n -ge 22 ] && [ $n -le 29 ]; ok "a held key repeats" $? "$n letters in 700 ms, 26 expected"
  play "key 15" "key 30 57 3" "mods 1" "key 3" "mods 0" "key 48"; sees "a filter keeps blanks out" 'mail = "a2@b"'
  play "key 15" "key 30 31 32" "mods 4" "key 30 46" "mods 0" "sleep 100"; sees "a password can be typed" 'password = "asd"'; [ "$(timeout 2 wl-paste -n 2>/dev/null)" != asd ]; ok "but not copied" $?
  play "key 15" "key 2 3 4 5 6 7 8 9" "key 105 105 105 105 105" "key 10"; sees "formatting keeps the cursor in place" 'card = "1234 9567 8"'
  play "key 10"; sees "and goes on there" 'card = "1234 9956 78"'
  shot keys; stop
}

mouse() {
  start fields
  play "layout us" "key 24 49 18 57 20 17 24" "at 192 322" "sleep 60" "click" "sleep 40" "click" "sleep 150"
  sees "typing" 'name = "one two"'; sleep .4; one=$(timeout 2 wl-paste -p -n)
  same "a double click selects a word for the middle button" "$one" "one"
  play "sleep 500" "at 650 430" "click" "sleep 300" "click middle"; sees "which puts it into another field" 'message = "one"'
  printf 'from outside' | wl-copy -p; sleep .1; play "click middle"; sleep .2; grep -q 'message = ".*from outside' $L; ok "takes the selection of other apps" $? "$(tail -1 $L)"
  play "at 640 322" "sleep 30" "down" "at 643 322" "at 650 322" "at 665 322" "sleep 20" "up"; sleep .2; n=$(grep amount $L | tail -1 | tr -cd 0-9); [ "$n" -gt 30 ]; ok "a number is dragged" $? "$n"
  play "sleep 500" "click" "sleep 40" "key 103 103" "mods 1" "key 108" "mods 0"; sees "and stepped with the arrows" "amount = $((n+2-10))"
  stop
}

method() {
  start fields
  play "layout us" "ime" "sleep 100" "at 700 430" "click" "sleep 100" "preedit ni" "sleep 60" "preedit niha" "sleep 300"; sleep .6; shot method
  grep -q "message" $L; ok "what is being composed is not in the text yet" $((! $?))
  play "commit 你好"; sees "commit" 'message = "你好"'
  play "commit x"; sees "and more" 'message = "你好x"'; play "delete 1 0"; fresh; play "commit y"; sees "delete around the cursor" 'message = "你好y"'
  sleep .2; grep -q 'ime: around "你好' $T/drive; ok "the input method knows the text around" $? "$(tail -2 $T/drive)"
  play "at 240 398" "click" "sleep 100"; stop
}

code() {
  printf 'fn main() {\n    let a = 1;\n    let b = a;\n}\n' > $T/a.rs; SIZE="1000 620"
  start editor $T/a.rs
  # The end of line 1, a new line below it, text with a pair and an indentation.
  play "layout us" "key 107 28" "key 33 57" "mods 1" "key 26" "mods 0" "key 28 45"; sleep .3
  play "mods 4" "key 31" "mods 0"; sleep .3
  same "indents by itself and closes brackets" "$(cat $T/a.rs)" $'fn main() {\n    f {\n        x\n    }\n    let a = 1;\n    let b = a;\n}'
  play "mods 4" "key 44 44 44 44 44 44 31" "mods 0"; sleep .3; same "undo, all the way" "$(cat $T/a.rs)" $'fn main() {\n    let a = 1;\n    let b = a;\n}'
  # a of line 2: selected with Ctrl+D, the next one too, then both renamed.
  play "mods 4" "key 102" "mods 0" "key 108" "mods 4" "key 106 106" "mods 0"; play "mods 4" "key 32 32" "sleep 150" "mods 0" "key 46 46"; sleep .3; shot code
  play "mods 4" "key 31" "mods 0"; sleep .3; same "two cursors rename a variable" "$(cat $T/a.rs)" $'fn main() {\n    let cc = 1;\n    let b = cc;\n}'
  play "key 1" "mods 4" "key 53" "mods 0" "mods 8" "key 103" "mods 0" "mods 4" "key 31" "mods 0"; sleep .3
  same "comments a line and moves it up" "$(cat $T/a.rs)" $'fn main() {\n    // let b = cc;\n    let cc = 1;\n}'
  play "mods 4" "key 33" "mods 0" "sleep 200" "key 46" "sleep 100" "key 28 28" "sleep 100"; sleep .7; shot find
  stop
}

for part in ${@:-keys mouse method code}; do echo "$part"; $part; done
[ $FAILED = 0 ] && echo "all fine"
exit $FAILED
