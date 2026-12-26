#!/bin/bash
# Checks the Linux platform from outside: typing, clipboard, input method, dragging, popups, windows, desktop services.
# usage: bench/platform.sh [part...]     With PLATFORM_ON=hyprland in Hyprland instead of Sway, with x11 on an X server with Openbox. Runs in a private desktop with a private message bus. Needs
#   cargo build --profile fast --example platform --example trouble; (cd bench/drive && cargo build --release)
cd "$(dirname "$(realpath "$0")")/.."
if [ -z "$PLATFORM_INSIDE" ]; then
  T=$(mktemp -d /tmp/hayai-platform.XXXX); trap 'rm -rf $T' EXIT
  mkdir -p $T/bin $T/home/.local/state/omarchy/current/theme
  printf 'mode = "dark"\naccent = "#C4A1FF"\nbackground = "#19142A"\nforeground = "#E9E1FF"\nlighter_background = "#2A2340"\n' > $T/home/.local/state/omarchy/current/theme/colors.toml
  # Nothing may reach the real desktop: a bus without services, and a browser that only takes notes.
  printf '#!/bin/sh\necho "$1 ${XDG_ACTIVATION_TOKEN:+token}" >> %s/opened\n' $T > $T/bin/xdg-open; chmod +x $T/bin/xdg-open
  printf '<busconfig><type>session</type><listen>unix:path=%s/bus</listen><auth>EXTERNAL</auth><policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>' $T > $T/bus.conf
  export PLATFORM_INSIDE=$T PATH=$T/bin:$PATH REAL_HOME=$HOME HOME=$T/home DBUS_SESSION_BUS_ADDRESS=unix:path=$T/bus XCURSOR_PATH=${XCURSOR_PATH:-/usr/share/icons}
  unset XDG_STATE_HOME XDG_ACTIVATION_TOKEN
  dbus-daemon --config-file=$T/bus.conf --nofork & B=$!
  if [ "$PLATFORM_ON" = x11 ]; then
    # Some parts need a server of their own.
    on() { bench/desk.sh bench/x11.sh "$0" "$@"; }; R=0
    for p in ${@:-most fingers bare}; do case $p in
      fingers) X_TOUCH=$T/touch on fingers || R=1;;
      bare) X_ARGS="-extension RANDR -extension MIT-SHM -extension Present -extension SYNC -extension SHAPE -extension RENDER -extension DRI3" on bare_x || R=1;;
      most) on || R=1;;
      *) on $p || R=1;;
    esac; done; (exit $R)
  elif [ "$PLATFORM_ON" = hyprland ]; then HYPR_BUS=$DBUS_SESSION_BUS_ADDRESS bench/desk.sh bench/hypr.sh "$0" "$@"; else bench/desk.sh "$0" "$@"; fi; R=$?
  kill $B; wait $B 2>/dev/null; exit $R
fi
T=$PLATFORM_INSIDE; L=$T/log; OUT=bench/out; mkdir -p $OUT; FAILED=0
APP=${PLATFORM_APP:-target/fast/examples/platform}
# The pause: with the player gone there is no keyboard, and what it typed last would go with it.
drive() { bench/drive/target/release/drive "$@" "sleep 40"; }
# Should it crash, the user's desktop need not tell.
app() { exec prlimit --core=1 "$APP" "$@"; }
start() { : > $L; app "$@" >> $L 2>&1 & P=$!; W=$(wait_window); put $W 100 100 760 520; sleep .25; }
# A window that just came may not listen yet, and the mouse has to move before the desktop says where it is now.
put() { drive "at 5 5"; for i in 1 2 3 4 5; do place "$@"; sleep .05; windows | grep -q "^$1 .* $2 $3 $4 $5" && return; done; }
wait_window() { for i in $(seq 60); do id=$(windows | head -1 | cut -d' ' -f1); [ -n "$id" ] && { echo $id; return; }; sleep .05; done; }
if [ "$PLATFORM_ON" = hyprland ]; then
  SW=2048 SH=1152; export DRIVE_SIZE=${SW}x$SH
  windows() { hyprctl clients -j | python3 -c '
import json,sys
for c in json.load(sys.stdin): print(c["address"],c["class"],*c["at"],*c["size"],"focused" if c["focusHistoryID"]==0 else "-",c["title"])'; }
  do_() { hyprctl dispatch "hl.dsp.window.$1({ window = \"address:$2\"${3:+, $3} })" >/dev/null; }
  repeat_() { hyprctl eval 'hl.config({ input = { repeat_rate = 50, repeat_delay = 200 } })' >/dev/null; }
  place() { [ -n "$4" ] && do_ resize $1 "x = $4, y = $5"; do_ move $1 "x = $2, y = $3"; }
  close_() { do_ close $1; }
  end_desktop() { kill $(pgrep -x Hyprland); } # alone in its box, see hypr.sh
elif [ "$PLATFORM_ON" = x11 ]; then
  SW=2560 SH=1440; xwin() { bench/drive/target/release/xwin "$@"; }
  windows() { xwin list; }; place() { xwin place "$@"; }; close_() { xwin close $1; }; end_desktop() { kill $X_PID; }
  repeat_() { swaymsg 'input type:keyboard repeat_rate 50' >/dev/null; swaymsg 'input type:keyboard repeat_delay 200' >/dev/null; }
  # The same words for the clipboard as on Wayland.
  cat > $T/bin/wl-copy <<'S'
#!/bin/bash
s=clipboard; t=UTF8_STRING; while [ $# -gt 0 ]; do case $1 in -p) s=primary;; -t) t=$2; shift;; esac; shift; done
LD_LIBRARY_PATH=$X_TOOLS/lib exec $X_TOOLS/bin/xclip -i -selection $s -t "$t" >/dev/null 2>&1
S
  cat > $T/bin/wl-paste <<'S'
#!/bin/bash
s=clipboard; t=UTF8_STRING; while [ $# -gt 0 ]; do case $1 in -p) s=primary;; -t) t=$2; shift;; esac; shift; done
LD_LIBRARY_PATH=$X_TOOLS/lib exec $X_TOOLS/bin/xclip -o -selection $s -t "$t" 2>/dev/null
S
  chmod +x $T/bin/wl-*
else
  SW=2560 SH=1440
  # id, app, x y w h, title of every window
  windows() { swaymsg -t get_tree | python3 -c '
import json,sys
def go(n):
    if n.get("app_id"): r=n["rect"]; print(n["id"],n["app_id"],r["x"],r["y"],r["width"],r["height"],"focused" if n["focused"] else "-",n["name"])
    for c in n["nodes"]+n["floating_nodes"]: go(c)
go(json.load(sys.stdin))'; }
  repeat_() { swaymsg 'input type:keyboard repeat_rate 50' >/dev/null; swaymsg 'input type:keyboard repeat_delay 200' >/dev/null; }
  place() { swaymsg "[con_id=$1] fullscreen disable, floating enable${4:+, resize set $4 $5}, move position $2 $3" >/dev/null; }
  close_() { swaymsg "[con_id=$1] kill" >/dev/null; }
  end_desktop() { kill $(pgrep -f -- "-c $DESK_DIR/sway.conf" | head -1); }
fi
stop() { kill $P 2>/dev/null; wait $P 2>/dev/null; for i in $(seq 40); do [ -z "$(windows)" ] && return; sleep .05; done; }
ok() { if [ "$2" = 0 ]; then echo "  ok    $1"; else echo "  FAIL  $1${3:+: $3}"; FAILED=1; fi; }
# The log has this line, within three seconds.
sees() { for i in $(seq 75); do grep -qE -- "$2" ${3:-$L} && { ok "$1" 0; return; }; sleep .04; done; ok "$1" 1 "no /$2/; last: $(tail -2 ${3:-$L} | tr '\n' ' ' | cut -c1-200)"; }
never() { grep -qE -- "$2" $L; ok "$1" $((! $?)) "$(grep -E -- "$2" $L | head -1)"; }
fresh() { : > $L; }
shot() { grim $OUT/platform-$1.png; }

typing() {
  start
  drive "layout ch" "at 250 185" "click" "sleep 60" "key 30 13 18 13 57" "mods 128" "key 3" "mods 1" "key 21" "mods 0"
  sees "Swiss layout, dead key and Alt Gr" 'one = "aê\^@Z"'
  fresh; drive "layout de" "key 21 26"
  sees "another layout" 'one = "aê\^@Zzü"'
  fresh; drive "layout us,ru" "group 1" "key 33" "mods 4" "key 46" "mods 0"
  sees "Russian letters" 'one = ".*а"'; sees "copy with a Russian layout" 'key Char\(.c.\) None ctrl=true'
  sleep .1; [ "$(timeout 2 wl-paste -n)" = "aê^@Zzüа" ]; ok "copied text reaches other apps" $? "$(timeout 2 wl-paste -n)"
  fresh; repeat_
  drive "layout us" "sleep 50" "hold 45 700" "sleep 300"
  n=$(grep -cE 'one = ".*x"' $L); [ $n -ge 22 ] && [ $n -le 29 ]; ok "a held key repeats at the desktop's rate" $? "$n letters in 700 ms, 26 expected"
  fresh; drive "layout us" "key 103 1 59 28 14 111" ; sees "keys with names" 'key (Up|Escape|F\(1\)|Delete)'
  stop
}

clipboard() {
  start; drive "layout us" "at 250 185" "click" "sleep 50"
  printf 'héllo\nworld' | wl-copy; drive "layout us" "mods 4" "key 47" "mods 0"
  sees "pastes from other apps" 'one = "héllo\\nworld"'
  fresh; head -c 60000000 /dev/zero | tr '\0' x | wl-copy -t 'text/plain;charset=utf-8'; drive "layout us" "mods 4" "key 47" "mods 0" "key 30"
  sees "types on during a large paste" 'one = "héllo\\nworlda"'
  for i in $(seq 60); do grep -q 60000000 $L && break; sleep .05; done; sees "pastes 60 MB" 'paste 60000000 bytes'
  a=$(grep -n 'worlda' $L | head -1 | cut -d: -f1); b=$(grep -n 'paste 6' $L | head -1 | cut -d: -f1); echo "        typed at line $a, pasted at line $b"
  magick -size 40x30 xc:red png:$T/i.png; wl-copy -t image/png < $T/i.png; fresh; drive "layout us" "mods 4" "key 48" "mods 0"
  sees "pastes images" "image $(stat -c %s $T/i.png) bytes"
  fresh; printf 'primary' | wl-copy -p; drive "at 250 185" "click middle"; sees "middle click pastes the selection" 'primary"'
  drive "layout us" "mods 4" "key 23" "mods 0"; sleep .1; timeout 2 wl-paste -p -n | grep -q 'worldaprimary'; ok "selection reaches other apps" $? "$(timeout 2 wl-paste -p -n | head -c 100)"
  fresh; drive "layout us" "mods 4" "key 46 47" "mods 0"; sees "pastes its own copy" 'paste [0-9]+ bytes'
  stop
  # A window that is not in use must not be asked for its clipboard, and nothing may hang when it is gone.
  timeout 2 wl-paste -n >/dev/null 2>&1; [ $? != 124 ]; ok "copies go away with the app" $?
}

method() {
  start
  drive "layout us" "ime" "sleep 100" "at 700 500" "click" "sleep 100" "at 250 185" "click" "sleep 200" "preedit ni" "sleep 60" "preedit niha" "sleep 60" "commit 你好" "sleep 60" "commit x" "delete 1 0" "sleep 100" "at 700 500" "click" "sleep 150" > $T/ime 2>&1 & D=$!
  sleep .75; shot ime; wait $D
  sees "preedit" 'preedit "ni" Some'; sees "commit" 'one = "你好"'; sees "delete around the caret" 'delete 1 0'
  cat $T/ime | tr '\n' ';' | cut -c1-600; echo
  stop
}

popups() {
  start
  drive "at 155 237" "click" "sleep 250" "at 200 290"; shot menu
  drive "layout us" "key 30"; sees "a menu gets the keys" 'popup key Char\(.a.\)'
  drive "at 200 388" "click" "sleep 250" "at 360 412" "sleep 400" & sleep .6; shot submenu; wait $!; sees "opens a menu in a menu" 'menu More'
  fresh; drive "layout us" "key 1"; sees "Escape closes the inner one" 'popup 2 closed'; never "and only that" 'popup 1 closed'
  drive "at 700 450" "click" "sleep 100"; sees "a click elsewhere closes the rest" 'popup 1 closed'; never "and does nothing else" 'down Left'
  place $W $((SW-180)) $((SH-200)); sleep .1
  drive "at $((SW-125)) $((SH-63))" "click" "sleep 250"; shot flipped
  drive "at $((SW-124)) $((SH-64))" "sleep 50"; fresh; drive "layout us" "key 1"; sees "closes at the screen's edge" 'popup . closed'
  drive "at $((SW-125)) $((SH-63))" "click" "sleep 100"; fresh; close_ $W; sleep .3; sees "closes with its window" 'ended'
  kill -0 $P 2>/dev/null; ok "the app ends" $((! $?)); wait $P; ok "without an error" $?
}

windows_() {
  start
  drive "at 234 237" "click" "sleep 300" "at 234 237"; [ "$(windows | grep -c hayai)" = 2 ]; ok "opens a second window" $? "$(windows)"
  sees "tells when it is not in use" 'active: false'; shot two
  fresh; close_ $(windows | grep second | cut -d' ' -f1); sleep .2; [ "$(windows | grep -c hayai)" = 1 ]; ok "closing it leaves the first" $?
  drive "at 579 237" "click" "sleep 300"; sees "fullscreen" 'fullscreen: true'
  drive "at 479 137" "click" "sleep 300"; sees "and back" 'fullscreen: false'
  place $W 100 100 900 600; sleep .2
  [ -n "$PLATFORM_ON" ] || { swaymsg 'output HEADLESS-1 scale 2' >/dev/null; sleep .3; shot scale2; swaymsg 'output HEADLESS-1 scale 1.5' >/dev/null; }
  stop; start --confirm; close_ $W; sees "asks before closing" 'asked to close'; sleep .2; [ "$(windows | wc -l)" = 1 ]; ok "and stays open" $?; close_ $W; sees "unless told to" ended
}

dragging() {
  start; sleep .1
  app >> $T/log2 2>&1 & Q=$!; X=; while [ -z "$X" ] && kill -0 $Q; do sleep .1; X=$(windows | grep -v "^$W " | grep hayai-platform | cut -d' ' -f1); done; sleep .3
  put $X 1100 100 760 520; sleep .3
  drive "at 586 314" "down" "sleep 40" "at 600 330" "at 650 420" "sleep 50" "at 900 500" "at 1200 320" "sleep 30" "at 1273 314" "sleep 200" "at 1280 318" "sleep 700" "up" > /dev/null & D=$!; sleep .9; shot drag; wait $D
  sees "takes a press away when a drag starts" 'press taken away'
  sees "files and text arrive in the other window" 'dropped \["/etc/hostname", "/etc/hosts"\]' $T/log2
  drive "at 1586 314" "down" "at 1600 330" "at 1650 420" "at 700 500" "at 273 314" "sleep 60" "at 700 520" "sleep 60" "up"; sleep .1; never "nothing where nothing takes it" 'dropped'
  drive "at 250 185" "click"; sees "works on after that" 'down Left 150 85'
  kill $Q; wait $Q 2>/dev/null; stop
}

frame() {
  export HAYAI_DECORATIONS=client; : > $L; app >> $L 2>&1 & P=$!; W=$(wait_window); unset HAYAI_DECORATIONS
  place $W 100 100; sleep .4; windows; shot frame
  read -r _ _ x y w h _ <<< "$(windows)"
  drive "at $((x+300)) $((y+20))" "down" "at $((x+320)) $((y+40))" "sleep 50" "at $((x+400)) $((y+120))" "sleep 50" "up"; sleep .1
  read -r _ _ x2 y2 _ <<< "$(windows)"; [ $x2 -gt $((x+50)) ] && [ $y2 -gt $((y+50)) ]; ok "the title bar moves the window" $? "$x $y -> $x2 $y2"
  local in=2; [ "$PLATFORM_ON" = x11 ] && in=-3 # no margin around the window there
  drive "at $((x2+w+in)) $((y2+h/2))" "down" "sleep 80" "at $((x2+w+58+in)) $((y2+h/2))" "sleep 80" "at $((x2+w+100+in)) $((y2+h/2))" "sleep 80" "up"; sleep .15
  read -r _ _ x3 y3 w3 h3 _ <<< "$(windows)"; [ $w3 -ge $((w+90)) ] && [ $h3 = $h ]; [ $? = 0 ] || [ "$PLATFORM_ON" = hyprland ]; ok "an edge changes the size (Hyprland does that itself)" $? "$w x $h -> $w3 x $h3"
  drive "at $((x3+w3-21)) $((y3+20))" "sleep 500" & sleep .4; shot frame-hover; wait $!
  drive "at $((x3+w3-21)) $((y3+20))" "click"; sees "its close button ends the app" 'ended'; wait $P; ok "without an error" $?
}

desktop() {
  python3 bench/portal.py > $T/portal 2>&1 & M=$!; sees "stand-in for the portal" ready $T/portal
  start
  sees "theme before the first frame" 'system dark=true accent=ffffa1c4|system dark=true accent=ffc4a1ff'; sees "settings of the desktop" 'motion=false text=1.25 theme=true'
  fresh; set_() { gdbus call --address "$DBUS_SESSION_BUS_ADDRESS" -d org.freedesktop.portal.Desktop -o /org/freedesktop/portal/desktop -m org.test.Set "$@" >/dev/null; }
  set_ org.gnome.desktop.interface text-scaling-factor '<1.5>'; sees "follows changes" 'text=1.5'
  t=$HOME/.local/state/omarchy/current; mkdir $t/next; printf 'mode = "light"\naccent = "#2060FF"\nbackground = "#F6F2EA"\nforeground = "#22201C"\nlighter_background = "#FFFFFF"\n' > $t/next/colors.toml
  fresh; rm -r $t/theme; mv $t/next $t/theme; sees "follows a new theme" 'system dark=false'; sleep .1; shot light
  sed -i 's/2060FF/FF2060/' $t/theme/colors.toml; fresh; sees "and edits of it" 'system dark=false' ; printf 'mode = "dark"\naccent = "#C4A1FF"\nbackground = "#19142A"\n' > $t/theme/colors.toml
  drive "at 388 237" "click"; sees "open dialog" 'chosen \["/tmp/a b.png", "/tmp/ü.png"\]'; sees "asks as a child of the window" 'OpenFile parent Open file' $T/portal
  drive "at 456 237" "click"; sees "save dialog" 'save as \["/tmp/a b.png'; sees "suggests a name" "SaveFile parent.*current_name', 'notes.txt'" $T/portal
  drive "at 520 237" "click"; sees "links go to the portal, with a token" 'OpenURI https://example.org/ token' $T/portal
  drive "at 316 237" "click"; sees "notification" 'Notify Platform \| Backup <done> \| 3 files &amp; 1 folder' $T/portal; sees "tells which button" 'clicked Button\(0\)'
  kill $M; wait $M 2>/dev/null; sleep .1
  drive "at 520 237" "click"; sees "links without a portal" 'https://example.org/ token' $T/opened
  drive "at 388 237" "click"; sees "a missing portal cancels the dialog" 'chosen \[\]'
  kill -0 $P; ok "still runs" $?; stop
}

# No desktop offers a way to play a touch screen, so the go-between does.
finger() { local l; for l in "$@"; do case $l in down*|move*) set -- $l; echo "$1 $2 $(($3+o)) $(($4+o))";; *) echo "$l";; esac; done > $T/touch; }
fingers() {
  local o=0; if [ "$PLATFORM_ON" = x11 ]; then X= o=100; else # there it is the whole desktop that is touched
   
    mkfifo $T/touch; python3 bench/wl_proxy.py $T/fingers "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" touch=$T/touch & X=$!
    while [ ! -S $T/fingers ]; do sleep .02; done
  fi
  : > $L; WAYLAND_DISPLAY=$T/fingers app >> $L 2>&1 & P=$!; W=$(wait_window); put $W 100 100 760 520; sleep .3
  finger "down 0 150 85" "sleep 40" "up 0"; sees "a tap is a click" 'down Left 150 85'
  fresh; finger "down 0 600 450" "sleep 700" "up 0"; sees "holding still is a right click" 'down Right 600 450'
  fresh; finger "down 0 55 137" "sleep 40" "up 0" "sleep 300"; sleep .5; finger "down 0 700 450" "sleep 30" "up 0"; sees "a tap elsewhere closes a menu" 'popup 1 closed'
  drive "at 400 500"; fresh; printf 'pinch 1.25 1.5\n' > $T/touch; sees "two fingers on a touchpad" 'pinch 1.25'
  fresh; { echo "down 0 500 400"; echo "down 1 600 400"; for i in 10 20 30 40 50; do echo "move 0 $((500-i)) 400"; echo "move 1 $((600+i)) 400"; echo "sleep 8"; done; echo "up 0"; echo "up 1"; } > $T/touch
  sees "two fingers on the screen" 'pinch 1.[0-9]'
  fresh; finger "down 0 500 400" "move 0 480 400" cancel "down 0 150 85" "sleep 20" "up 0"; sees "goes on when the desktop takes the fingers" 'down Left 150 85'
  stop; [ -z "$X" ] || { kill $X; wait $X 2>/dev/null; rm $T/touch; }
}

# A desktop that can do little: everything optional is missing.
bare() {
  local real=$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY
  python3 bench/wl_proxy.py $T/bare "$real" -wp_viewporter -wp_fractional_scale_manager_v1 -wp_cursor_shape_manager_v1 -wp_presentation -zxdg_decoration_manager_v1 -zwp_text_input_manager_v3 \
    -wl_data_device_manager -zwp_primary_selection_device_manager_v1 -xdg_activation_v1 -zxdg_exporter_v2 -xdg_toplevel_icon_manager_v1 -zwp_pointer_gestures_v1 & X=$!
  while [ ! -S $T/bare ]; do sleep .02; done
  : > $L; WAYLAND_DISPLAY=$T/bare app >> $L 2>&1 & P=$!; W=$(wait_window); place $W 100 100; sleep .3
  sees "draws its own frame" 'needs_frame: true'
  drive "layout ch" "at 250 223" "click" "key 30 13 18" "sleep 300" & sleep .7; shot bare; wait $!; sees "typing" 'one = "aê"'
  drive "layout us" "mods 4" "key 46 47" "mods 0" "at 155 275" "click" "sleep 250" "at 200 330" "click"; sees "menus" 'menu'; sees "goes on without a clipboard" 'one = "aê"'
  kill -0 $P; ok "still runs" $?; stop; kill $X; wait $X 2>/dev/null
}

# ---- An app that does odd things (examples/trouble.rs), told what to do line by line. ----

trap '' PIPE # it may be gone
tell() { printf '%s\n' "$@" >&7; }
trouble() { rm -f $T/orders; mkfifo $T/orders; : > $L; prlimit --core=1 $TROUBLE "$@" < $T/orders >> $L 2>&1 & P=$!; exec 7> $T/orders; W=$(wait_window); }
calm() { exec 7>&-; stop; }
# Ends within two seconds, and by itself.
over() { timeout 2 tail --pid=$P -f /dev/null; kill -0 $P 2>/dev/null && { ok "$1" 1 "still runs"; calm; return; }; wait $P 2>/dev/null; R=$?; exec 7>&-; [ $R = 101 ] || [ $R = 134 ]; ok "$1" $? "exit $R"; }
alive() { kill -0 $P 2>/dev/null; ok "$1" $? "$(grep hayai: $L)"; }

TROUBLE=${TROUBLE:-target/fast/examples/trouble}
# The release profile ends at the first panic, the debug one (if it is there) takes the app thread down alone.
crashes() {
  python3 bench/portal.py > $T/portal 2>&1 & M=$!; sees "stand-in for the portal" ready $T/portal
  local t; for t in $TROUBLE $([ -x target/debug/examples/trouble ] && echo target/debug/examples/trouble); do
    TROUBLE=$t trouble; sleep .2; tell "panic out of order"; over "a crash in the app's code ends it"; sees "and says what happened" 'out of order'
    sees "also to who has no terminal" "Notify .*Trouble.* has crashed \| out of order" $T/portal
    TROUBLE=$t trouble crash; over "a crash before the first window"; sees "is reported too" 'cannot be built'
  done
  kill $M; wait $M 2>/dev/null
  trouble; sleep .2; tell "hang 1500"; sleep .1; drive "at 300 300" "wheel 1"; close_ $W; sleep .3; [ -z "$(windows)" ]; ok "closes while the app is busy" $?; calm
}

oddities() {
  trouble; sleep .2; put $W 100 100
  tell "icon 0 0 0"; sleep .1; alive "an empty icon"; tell "icon 0 65536 0" "icon 0 2 16" "icon 0 2 15"; sleep .1; alive "odd icons"
  tell "size 0 0 0"; sleep .2; alive "no size"; tell "size 0 4294967295 4294967295"; sleep .4; alive "an endless size"; tell "size 0 640 420"; sleep .2
  tell "open 0 0" "open 100000 100000"; sleep .5; alive "windows of odd sizes"
  tell 'title 0 a\0b'; sleep .1; alive "a title with a zero in it"
  tell "title 0 $(head -c 200000 /dev/zero | tr '\0' x)"; sleep .2; alive "an endless title"
  tell "close 0" "close 1" "close 2" "close 99"; sleep .3; calm
  trouble 0 0 crash; over "a crash before it has a size"; [ "$PLATFORM_ON" = hyprland ] || return # Sway tiles it
  trouble 0 0; sleep .3; read _ _ _ _ w h _ <<< "$(windows)"; [ ${w:-0} -gt 60 ] && [ $w -lt 200 ] && [ $h -gt 30 ] && [ $h -lt 120 ]; ok "a first window as large as its content" $? "$w x $h"; calm
}

# Copied before anybody touched the window: the desktop may refuse that, and then another app's text counts.
early() {
  printf 'theirs' | wl-copy; trouble; tell "copy ours"; sleep .2; printf 'newer' | wl-copy; sleep .1; put $W 100 100
  drive "layout us" "at 300 300" "click" "sleep 60"; tell "paste 0"; sees "pastes what is on the clipboard, not what the app once copied" 'paste "newer"'
  tell "copy mine" "paste 0"; sees "and its own things right away" 'paste "mine"'; calm
}

# Work that never ends must not keep the picture from changing.
flood() {
  trouble; sleep .2; put $W 100 100; drive "at 300 300" "sleep 50"; grim $T/a.png; tell "flood"; sleep .1; drive "at 300 300" "click" "click" "sleep 100"; grim $T/b.png
  sees "hears clicks while it always has something to do" '0 up'; ! cmp -s $T/a.png $T/b.png; ok "and shows what they do" $?; calm
}

# Popups wait for their parent, and what is asked of them meanwhile must not get lost.
families() {
  trouble; sleep .2; put $W 100 100; tell "blink 0" "family"; sleep .5
  sees "a popup closed before it opened is gone" '1 closed'; read _ parent _ gone < <(grep family: $L); sees "also when it still waits for its parent" "^$gone closed"; [ $(grep -c opened $L) = 0 ]; alive "goes on"; shot family
  n=$(wc -l < $L); tell "close $parent"; sleep .3; [ $(tail +$((n+1)) $L | grep -c closed) = 2 ]; ok "closes with its parent" $?
  calm
}

# Windows and popups that come, change and go faster than the desktop answers.
storm() {
  local s; for s in ${SEEDS:-1 2 3}; do
    trouble; tell "storm $s 300"; for i in $(seq 200); do grep -q "is over" $L && break; kill -0 $P 2>/dev/null || break; sleep .05; done
    sees "storm $s" "is over"; sleep .4; [ "$(windows | wc -l)" = 1 ]; ok "leaves one window" $? "$(windows)"; fresh; tell "copy x"; sees "that works" "did copy"; alive "and lives"; calm
  done
}

# ---- What only Hyprland does. ----

# The app's own line lies exactly along the window's edges: right size, right scale, no stretching.
whole() {
  local r i; for i in $(seq 40); do
    r=$(python3 - $1 <<'P'
import json,subprocess,sys
run=lambda *a: subprocess.run(a,capture_output=True).stdout
all=lambda what: json.loads(run("hyprctl",what,"-j"))
w=next(c for c in all("clients") if c["address"]==sys.argv[1]); m=next((m for m in all("monitors") if m["id"]==w["monitor"]),None)
if not m: sys.exit(print("on no output:",w["monitor"],[m["id"] for m in all("monitors")]))
(x,y),(w,h)=w["at"],w["size"]; r=lambda v: int(v*m["scale"]+.5); a,b=r(x-m["x"]),r(y-m["y"]); c,d=a+r(w),b+r(h)
ppm=run("grim","-t","ppm","-o",m["name"],"-"); _,size,_,px=ppm.split(b"\n",3); width=int(size.split()[0])
line=lambda x,y: max(abs(p-q) for p,q in zip(px[(y*width+x)*3:][:3],(0,224,160)))<12
u,v=[a+(c-a)*k//8 for k in range(1,8)],[b+(d-b)*k//8 for k in range(1,8)]
bad=[n for n,on in {"left":[line(a,y) for y in v],"right":[line(c-1,y) for y in v],"top":[line(x,b) for x in u],"bottom":[line(x,d-1) for x in u],
  "inside":[not line(x,y) for x,y in ((a+5,v[3]),(c-6,v[3]),(u[3],b+5),(u[3],d-6))]}.items() if on.count(True)<len(on)]
print(f"{m['name']} {c-a}x{d-b} at {a},{b}: wrong at",*bad if bad else ["no edge"])
P
); [[ $r = *"no edge" ]] && break; sleep .05
  done
  [[ $r = *"no edge" ]]; ok "$2" $? "$r"
}
wm() { hyprctl dispatch "hl.dsp.$1" >/dev/null; }
scale_() { hyprctl eval "hl.monitor({ output = \"$1\", mode = \"preferred\", position = \"$2\", scale = \"$3\" })" >/dev/null; }
desks() {
  [ "$PLATFORM_ON" = hyprland ] || { echo "  only on Hyprland"; return; }
  local one two=desk-2 s a b; one=$(hyprctl monitors -j | python3 -c 'import json,sys; print(json.load(sys.stdin)[0]["name"])')
  trouble; sleep .2; a="window = \"address:$W\""
  whole $W "floats"
  wm "window.float({ action = \"off\", $a })"; whole $W "fills its tile"
  tell "open 300 200"; sleep .3; b=$(windows | grep -v "^$W " | cut -d' ' -f1); wm "window.float({ action = \"off\", window = \"address:$b\" })"; whole $W "makes room for another"; tell "close 1"; whole $W "and takes it back"
  for s in 1 1.5 1.6 2 1.25; do scale_ $one 0x0 $s; whole $W "scale $s"; done
  wm "window.fullscreen({ mode = \"fullscreen\", $a })"; whole $W "fullscreen"; sees "and knows" 'fullscreen: true'; wm "window.fullscreen({ mode = \"fullscreen\", $a })"; whole $W "and back"
  hyprctl output create headless $two >/dev/null; scale_ $two 2560x0 2; sleep .3
  wm "window.move({ monitor = \"$two\", $a })"; whole $W "on an output of another scale"
  tell "popup 0"; sleep .3; shot desks; drive "at 5 5"
  wm "window.move({ monitor = \"$one\", $a })"; whole $W "and back"
  wm "window.move({ monitor = \"$two\", $a })"; sleep .1; hyprctl output remove $two >/dev/null; wm "focus({ $a })"; whole $W "its output is unplugged"
  wm "window.move({ workspace = \"special:drawer\", $a })"; sleep .2; wm "workspace.toggle_special(\"drawer\")"; sleep .2; fresh; tell "size 0 500 300" "title 0 Drawer"; sees "listens in a hidden workspace" 'did title'; wm "workspace.toggle_special(\"drawer\")"; whole $W "comes out of it"
  tell "glass"; sleep .4; hyprctl clients -j | grep -q '"title": "Glass"'; ok "a window the desktop blurs behind" $?; shot glass
  tell "spin" "hang 400"; close_ $W; sleep .8; [ -z "$(windows | grep "^$W ")" ]; ok "closes while it is busy" $?; calm
}

# Panels: what the desktop says is where. name level x y w h
panels_() {
  if [ "$PLATFORM_ON" = x11 ]; then xwin panels
  elif [ "$PLATFORM_ON" = hyprland ]; then hyprctl layers -j | python3 -c '
import json,sys
for m,v in json.load(sys.stdin).items():
    for l,all in v["levels"].items():
        for s in all: print(s["namespace"],["background","bottom","top","overlay"][int(l)],s["x"],s["y"],s["w"],s["h"])'
  else grim -t ppm - | python3 -c '
import sys # Sway does not tell, so: what is painted next to the window
import numpy as np
f=sys.stdin.buffer; f.readline(); w,h=map(int,f.readline().split()); f.readline()
p=np.frombuffer(f.read(),np.uint8).reshape(h,w,3); s=w/int(sys.argv[1]); seen=(p!=p[h//2,w-3]).any(2)
seen[int(70*s):int(700*s),int(60*s):int(900*s)]=False
if seen.any(): y,x=np.where(seen.any(1))[0],np.where(seen.any(0))[0]; print("hayai-trouble",*(round(v/s) for v in (x[0],y[0],x[-1]+1-x[0],y[-1]+1-y[0])))' $SW; fi; }
# Where windows may be: x y w h
room() { if [ "$PLATFORM_ON" = x11 ]; then xwin area; elif [ "$PLATFORM_ON" = hyprland ]; then hyprctl monitors -j | python3 -c '
import json,sys
m=json.load(sys.stdin)[0]; l,t,r,b=m["reserved"]; print(l,t,round(m["width"]/m["scale"])-l-r,round(m["height"]/m["scale"])-t-b)'
  else swaymsg -t get_workspaces | python3 -c 'import json,sys; r=json.load(sys.stdin)[0]["rect"]; print(r["x"],r["y"],r["width"],r["height"])'; fi; }
is() { local want=$3; [ "$PLATFORM_ON$2" = panels_ ] && want=$(sed -E 's/ (background|bottom|top|overlay)//' <<< "$3")
  for i in $(seq 30); do [ "$($2)" = "$want" ] && { ok "$1" 0; return; }; sleep .05; done; ok "$1" 1 "$($2 | tr '\n' ';') and not $want"; }
order() { fresh; tell "$@"; for i in $(seq 40); do grep -q "^did ${*: -1}" $L && return; sleep .05; done; }
panels() {
  local n; trouble; put $W 100 100 760 520; sleep .2; tell "screens?"; sees "knows the screens" "screens .*\\[0.0, 0.0, $SW.0, $SH.0\\] x1"
  order "panel 300 40 trl own"; n=$(sed -n 's/^panel //p' $L); is "a bar along the top" panels_ "hayai-trouble top 0 0 $SW 40"; is "windows leave room" room "0 40 $SW $((SH-40))"
  fresh; drive "at 200 20" "click"; sees "is clicked" "^$n up Left"; drive "at 700 400" "click" "press a"; sees "leaves the keyboard to the window" "^0 key Char\\('a'\\) down=true"
  order "popup $n"; sees "opens a popup" 'opened'; sleep .2; shot panel; drive "at 700 500" "click"; sees "which closes" 'closed'
  order "size $n 300 64"; is "grows, and its room with it" room "0 64 $SW $((SH-64))"
  order "move $n 0 0 bmrl own"; is "moves to the bottom, away from the edge" room "0 0 $SW $((SH-74))"; is "and is there" panels_ "hayai-trouble top 10 $((SH-74)) $((SW-20)) 64"
  order "move $n 0 0 bmrl 6"; is "keeps less room than it takes" room "0 0 $SW $((SH-16))"
  order "move $n 0 0 bl none never background"; is "another corner, behind everything" panels_ "hayai-trouble background 0 $((SH-64)) 300 64"; is "without room of its own" room "0 0 $SW $SH"
  order "close $n"; is "closes" panels_ ""
  order "panel 300 200 - none always overlay"; n=$(sed -n 's/^panel //p' $L); is "in the middle" panels_ "hayai-trouble overlay $(((SW-300)/2)) $(((SH-200)/2)) 300 200"
  fresh; drive "press b"; sees "takes the keyboard without a click" "^$n key Char\\('b'\\) down=true"; order "close $n"; drive "at 700 400" "click" "press c"; sees "and gives it back" "^0 key Char\\('c'\\) down=true"
  order "panel 300 200 - none never overlay - through"; n=$(sed -n 's/^panel //p' $L); fresh; drive "at $((SW/2)) $((SH/2))" "click"; sleep .2; never "clicks go through it" "^$n "; order "close $n"
  [ -n "$PLATFORM_ON" ] || { fresh; swaymsg create_output >/dev/null; sees "a new screen" 'screens .*HEADLESS-2'; swaymsg output HEADLESS-2 unplug >/dev/null; sleep .2; }
  order "panel 300 40 trl own"; tell "close 0"; sleep .3; order "title 9 x"; is "a panel lives without a window" panels_ "hayai-trouble top 0 0 $SW 40"
  if [ "$PLATFORM_ON" = x11 ]; then
    # One screen that says it is two.
    fresh; { xrandr --setmonitor left 1280/300x1440/300+0+0 XWAYLAND0; xrandr --setmonitor right 1280/300x1440/300+1280+0 none; } >/dev/null 2>&1; sleep .2
    is "stays on its own" panels_ "hayai-trouble top 0 0 1280 40"
    fresh; tell "panel 300 40 trl own never top right"; sees "one on another screen" '^panel'; is "is there" panels_ "$(printf 'hayai-trouble top 0 0 1280 40\nhayai-trouble top 1280 0 1280 40')"
    xrandr --delmonitor right 2>/dev/null; sees "goes with it" 'closed'; xrandr --delmonitor left 2>/dev/null; is "and the other one has it all" panels_ "hayai-trouble top 0 0 $SW 40"
  elif [ "$PLATFORM_ON" = hyprland ]; then
    local one; one=$(hyprctl monitors -j | python3 -c 'import json,sys; print(json.load(sys.stdin)[0]["name"])'); hyprctl output create headless desk-2 >/dev/null; scale_ desk-2 2560x0 1; sleep .3
    fresh; tell "panel 300 40 trl own never top desk-2"; sees "one on another screen" '^panel'; is "is there" "panels_" "$(printf 'hayai-trouble top 0 0 2048 40\nhayai-trouble top 2560 0 1920 40')"
    hyprctl output remove desk-2 >/dev/null; sees "goes with it" 'closed'
  elif [ -z "$PLATFORM_ON" ]; then
    swaymsg create_output >/dev/null; sleep .3; swaymsg output HEADLESS-1 disable >/dev/null; sleep .4; swaymsg output HEADLESS-1 enable >/dev/null; sleep .4; swaymsg output HEADLESS-3 unplug >/dev/null; sleep .2
    is "outlives its screen" room "$(swaymsg -t get_outputs | python3 -c 'import json,sys; r=json.load(sys.stdin)[0]["rect"]; print(r["x"],r["y"]+40,r["width"],r["height"]-40)')"
  fi
  alive "still runs"; calm
}

# ---- What only X11 does. ----

# A real input method, with nothing of the user's: its own bus, home and settings.
xim_() {
  local f=$HOME/.config/fcitx5; mkdir -p $f; printf '[Groups/0]\nName=Default\nDefault Layout=us\nDefaultIM=pinyin\n[Groups/0/Items/0]\nName=pinyin\n[GroupOrder]\n0=Default\n' > $f/profile
  mkdir -p $f/conf; echo "UseOnTheSpot=$1" > $f/conf/xim.conf; printf '[Behavior]\nActiveByDefault=True\n' > $f/config
  env -u WAYLAND_DISPLAY fcitx5 --disable=all --enable=xcb,xim,pinyin,punctuation,classicui > $T/fcitx 2>&1 & M=$!
  for i in $(seq 60); do xprop -root XIM_SERVERS 2>/dev/null | grep -q fcitx && break; sleep .05; done
  export XMODIFIERS=@im=fcitx; start; unset XMODIFIERS
  drive "layout us" "at 250 185" "click" "sleep 200" "type nihao" "sleep 400" & D=$!; sleep .8; shot xim; wait $D
  if [ $1 = True ]; then sees "shows what is being composed" 'preedit "ni ?hao"'; else never "lets it show what is being composed" 'preedit "'; fi
  drive "layout us" "press space" "sleep 100"; sees "commits it" 'one = "你好"'; fresh
  drive "layout us" "press ctrl+k" "press esc" "sleep 50"; sees "leaves other keys to the app" 'key Char\(.k.\) None ctrl=true'; sees "with names, too" 'key Escape'
  fresh; drive "layout us" "type wo" "press space" "press enter" "type wo" "press space" "press enter"; sees "keeps the order" 'one = "你好我'; [ "$(grep -oE 'one =|key Enter .*down=true' $L | cut -c1-7 | tr '\n' ' ')" = "one = key Ent one = key Ent " ]; ok "of keys, too" $? "$(tail -8 $L)"
  kill $M; wait $M 2>/dev/null; sleep .1; fresh; drive "layout us" "press x"; sees "types on without it" 'one = ".*x"'; [ $(grep -c "one =" $L) = 1 ]; ok "and nothing twice" $?
  stop
}
xim() { xim_ True; xim_ False; }

compositor() {
  export HAYAI_DECORATIONS=client; : > $L; app >> $L 2>&1 & P=$!; W=$(wait_window); unset HAYAI_DECORATIONS; put $W 100 100; sleep .2
  read -r _ _ _ _ w h _ <<< "$(windows)"; sees "no round corners without a compositor" 'tiled: \[true, true, true, true\], needs_frame: true'
  fresh; LD_LIBRARY_PATH=$X_TOOLS/lib $X_TOOLS/bin/picom --config /dev/null --backend xrender > $T/picom 2>&1 & M=$!
  sees "one starts" 'tiled: \[false, false, false, false\]'; sleep .3; shot compositor; read -r _ _ _ _ w2 h2 _ <<< "$(windows)"; [ ${w2:-0} -gt $((w+10)) ]; ok "then there is room for a shadow" $? "$w x $h -> $w2 x $h2"
  xprop -id $W _GTK_FRAME_EXTENTS | grep -qE '= [1-9]'; ok "which the window manager knows about" $?
  fresh; kill $M; wait $M 2>/dev/null; sees "and it ends" 'tiled: \[true, true, true, true\]'; sleep .2; read -r _ _ _ _ w3 h3 _ <<< "$(windows)"; [ "$w3 $h3" = "$w $h" ]; ok "and all is as before" $? "$w3 x $h3"
  stop
}

scaled() {
  xwin dpi 144; : > $L; app >> $L 2>&1 & P=$!; W=$(wait_window); sleep .3; read -r _ _ _ _ w h _ <<< "$(windows)"; [ "$w $h" = "1140 780" ]; ok "a window at 1.5x" $? "$w x $h"
  put $W 100 100; drive "at 325 227" "click"; sees "and clicks in it" 'down Left 150 85'; drive "at 183 307" "click" "sleep 200"; shot scaled; drive "press esc"; sees "and menus" 'popup 1 closed'
  xwin dpi 192; sleep .4; read -r _ _ _ _ w h _ <<< "$(windows)"; [ "$w $h" = "1520 1040" ]; ok "follows a change" $? "$w x $h"; xwin dpi 96; stop
}

# A server that can do little.
bare_x() {
  : > $L; app >> $L 2>&1 & P=$!; W=$(wait_window); put $W 100 100 760 520; sleep .3; sees "comes up" 'active: true'
  drive "layout ch" "at 250 185" "click" "key 30 13 18" "sleep 300" & sleep .7; shot bare; wait $!; sees "typing" 'one = "aê"'
  drive "at 155 237" "click" "sleep 250" "at 200 290" "click"; sees "menus" 'menu'; kill -0 $P; ok "still runs" $?; stop
}

# Last: takes the desktop away.
lost() {
  kill $KEEP; start; end_desktop; s=$(date +%s%N); timeout 3 tail --pid=$P -f /dev/null; ms=$((($(date +%s%N)-s)/1000000))
  wait $P; r=$?; [ $r -lt 128 ] && [ $ms -lt 1500 ]; ok "ends when the desktop goes away" $? "exit $r after $ms ms"; grep hayai: $L
}

# A mouse and a keyboard that stay, as on a real PC, whatever the player does.
bench/drive/target/release/drive "layout us" "sleep 1000000" & KEEP=$!; sleep .3
ALL="typing clipboard method popups windows_ dragging frame desktop fingers bare crashes oddities early flood families storm desks panels lost"
[ "$PLATFORM_ON" != x11 ] || ALL="typing clipboard popups windows_ dragging frame desktop xim compositor scaled crashes oddities early flood families storm panels lost"
for p in ${@:-$ALL}; do echo "$p"; $p; done
kill $KEEP 2>/dev/null; wait $KEEP 2>/dev/null
[ $FAILED = 0 ] && echo "all fine" || { echo "something failed"; exit 1; }
