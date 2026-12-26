#!/bin/bash
# Checks `hayai new`, `hayai dev` and `hayai build` as someone would use them. Runs in a private desktop. The first run takes minutes.
# Needs (cd tools/hayai && cargo build --release); (cd bench/drive && cargo build --release)
cd "$(dirname "$(realpath "$0")")/.."
if [ -z "$DEV_INSIDE" ]; then
  export DEV_INSIDE=$(mktemp -d /tmp/hayai-dev.XXXX) CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$PWD/target/dev-check} XDG_STATE_HOME=/nonexistent
  trap 'rm -rf $DEV_INSIDE' EXIT; bench/desk.sh "$0" "$@"; exit $?
fi
T=$DEV_INSIDE; L=$T/log; FAILED=0; HAYAI=$PWD/tools/hayai/target/release/hayai; ROOT=$PWD
ok() { if [ "$2" = 0 ]; then echo "  ok    $1"; else echo "  FAIL  $1${3:+: $3}"; FAILED=1; fi; }
windows() { swaymsg -t get_tree | grep -c '"app_id": "[^"]'; }
# Within $3 seconds (10) the output has this line.
sees() { for i in $(seq $((${3:-10}*20))); do grep -qE -- "$2" $L && { ok "$1" 0; return; }; sleep .05; done; ok "$1" 1 "no /$2/; last: $(tail -4 $L | tr '\n' ' ' | cut -c1-400)"; }
drive() { $ROOT/bench/drive/target/release/drive "$@" "sleep 60"; }
fresh() { : > $L; }
shot() { sleep .4; grim $T/$1.png; }
same() { [ "$(magick compare -metric AE $T/$1.png $T/$2.png null: 2>&1 | cut -d' ' -f1 | cut -d. -f1)" -lt 50 ]; }

cd $T; $HAYAI new wave > $L 2>&1; ok "makes a project" $? "$(cat $L)"; cd wave
$HAYAI dev >> $L 2>&1 & P=$!
for i in $(seq 6000); do [ "$(windows)" = 1 ] && break; kill -0 $P 2>/dev/null || break; sleep .05; done
[ "$(windows)" = 1 ]; ok "opens the window" $? "$(tail -5 $L)"; drive "at 5 5" "sleep 300"; shot start
sed -i 's/"Hello").font/"Tuned").font/' src/main.rs; fresh; sees "a save is built" 'ms|swapped|updated|reload'; tail -2 $L; shot text; ! same start text; ok "and seen" $?
sed -i 's/"Tuned").font/"Hello").font/' src/main.rs; sleep 2; shot back; same start back; ok "and undone" $?
cp src/main.rs $T/good; fresh; echo "fn broken( {" >> src/main.rs; sees "a mistake is shown" 'main.rs:[0-9]+'; grep -q __hayai $L; ok "without what is only ours" $((! $?)); shot wrong; ! same start wrong; ok "in the window too" $?
cp $T/good src/main.rs; sleep 2.5; shot right; same start right; ok "until it is gone" $?
sed -i 's/^    let count = persist.*/&\n    if true { panic!("on purpose"); }/' src/main.rs; fresh; sees "a panic is told" 'on purpose'; sleep .3; [ "$(windows)" = 1 ] && kill -0 $P; ok "and the window stays" $?; shot panic
cp $T/good src/main.rs; sleep 2.5; shot again; same start again; ok "and is itself again" $?
mv src $T/away; sleep .4; mv $T/away src; sleep .3; sed -i 's/"Hello").font/"Moved").font/' src/main.rs; sleep 2.5; shot moved; ! same start moved; ok "a folder that was away for a moment" $?
cp $T/{start,wrong,panic}.png $ROOT/bench/out/ 2>/dev/null
gone() { for i in $(seq 60); do kill -0 $1 2>/dev/null || return 0; sleep .05; done; return 1; }
A=$(pgrep -P $P | head -1); swaymsg '[app_id=".*"] kill' >/dev/null; gone $P; ok "ends when the window is closed" $? "$(tail -3 $L)"
$HAYAI dev >> $L 2>&1 & P=$!; for i in $(seq 1200); do [ "$(windows)" = 1 ] && break; sleep .05; done
A=$(pgrep -P $P | head -1); kill $P; gone $P && gone $A; ok "and the window when it ends" $? "$(pgrep -af $T)"
if [ "$1" = build ]; then
  $HAYAI build > $L 2>&1; ok "packs it" $? "$(tail -5 $L)"; tar -tzf $(find $CARGO_TARGET_DIR target -name '*.tar.gz' 2>/dev/null | head -1) | grep -q install.sh; ok "with a way to install it" $?
fi
[ $FAILED = 0 ] && echo "all fine" || { echo "something failed"; exit 1; }
