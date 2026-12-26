#!/bin/bash
# Runs a command inside a private X11 desktop: an X server on a screen of its own, with Openbox.
# usage: bench/desk.sh bench/x11.sh <command...>     X_COMPOSITOR=1: with picom. X_WM= : without a window manager.
#   X_TOUCH=<fifo>: with a touch screen that plays what is written there, see wl_proxy.py. X_ARGS: more for the server.
# The server gets a folder for sockets of its own, so it can never meet the one of the user's session.
[ -n "$X_INSIDE" ] || X_INSIDE=1 exec bwrap --dev-bind / / --tmpfs /tmp/.X11-unix --die-with-parent "$0" "$@"
D=${HAYAI_DEV:-${REAL_HOME:-$HOME}/.cache/hayai-dev}; X=${X_TOOLS:-$D/xpkg/root/usr}
x() { local n=$1; shift; if [ -x "$X/bin/$n" ]; then LD_LIBRARY_PATH=$X/lib XDG_DATA_DIRS=$X/share:/usr/share exec "$X/bin/$n" "$@"; else exec "$n" "$@"; fi; }
end() { kill $C $M $S $T 2>/dev/null; wait $S 2>/dev/null; }
trap end EXIT; trap 'exit 1' TERM INT HUP
# Never -displayfd: it skips X's lock check and takes over the socket of the session's own display :0.
swaymsg "output * scale ${X_DESK_SCALE:-1.5}" >/dev/null
THROUGH=$WAYLAND_DISPLAY
if [ -n "$X_TOUCH" ]; then
  mkfifo "$X_TOUCH"; python3 "$(dirname "$0")/wl_proxy.py" "$DESK_DIR/through" "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" touch="$X_TOUCH" & T=$!
  THROUGH=$DESK_DIR/through; while [ ! -S "$THROUGH" ]; do sleep .02; done
fi
# Others may be looking for a number at the same time: the lock decides who gets it.
for n in $(seq $((90+RANDOM%20)) 120); do
  [ -e /tmp/.X$n-lock ] && continue
  WAYLAND_DISPLAY=$THROUGH prlimit --core=1 Xwayland :$n $X_ARGS -noreset -geometry ${X_SIZE:-2560x1440} -fullscreen >"$DESK_DIR/x.log" 2>&1 & S=$!
  for i in $(seq 100); do [ -e /tmp/.X11-unix/X$n ] && break 2; kill -0 $S 2>/dev/null || break; sleep .05; done
done
kill -0 $S 2>/dev/null || { cat "$DESK_DIR/x.log"; exit 1; }
sleep .2; kill -0 $S 2>/dev/null || { cat "$DESK_DIR/x.log"; exit 1; }
unset XMODIFIERS # the user's input method is not here, and Xlib hangs when one goes away
export DISPLAY=:$n X_PID=$S X_TOOLS=$X HAYAI_PLATFORM=x11
if [ "${X_WM-openbox}" ]; then
  # Bare: no menus, keys or programs of its own.
  mkdir -p "$DESK_DIR/ob"
  cat > "$DESK_DIR/ob/rc.xml" <<R
<openbox_config xmlns="http://openbox.org/3.4/rc"><focus><focusNew>yes</focusNew><raiseOnFocus>no</raiseOnFocus></focus><theme><name>Clearlooks</name></theme>
<desktops><number>2</number></desktops><keyboard/><mouse><context name="Client"><mousebind button="Left" action="Press"><action name="Focus"/><action name="Raise"/></mousebind></context>
<context name="Titlebar"><mousebind button="Left" action="Drag"><action name="Move"/></mousebind></context></mouse></openbox_config>
R
  x openbox --config-file "$DESK_DIR/ob/rc.xml" >"$DESK_DIR/wm.log" 2>&1 & M=$!
fi
[ -z "$X_COMPOSITOR" ] || { x picom --config /dev/null --backend xrender >"$DESK_DIR/picom.log" 2>&1 & C=$!; }
sleep .1
[ -z "$M" ] || kill -0 $M 2>/dev/null || { cat "$DESK_DIR/wm.log"; exit 1; }
"$@"
