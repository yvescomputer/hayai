#!/bin/bash
# Private 4K/240 headless desktop. usage: desk.sh <command...>; runs it inside, then tears everything down.
export XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}
D=$(mktemp -d /tmp/hayai-desk.XXXX)
sed "s/@240Hz/@${DESK_HZ:-240}Hz/" "$(dirname "$(realpath "$0")")/sway.conf" > $D/sway.conf
env -u WAYLAND_DISPLAY -u DISPLAY -u HYPRLAND_INSTANCE_SIGNATURE DESK_DIR=$D SWAYSOCK=$D/sway.sock WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 \
  WLR_RENDERER=${DESK_RENDERER:-gles2} sway --unsupported-gpu -c $D/sway.conf >$D/sway.log 2>&1 &
# What runs in here talks to a bus of its own or to none, never to the user's.
case $DBUS_SESSION_BUS_ADDRESS in *$XDG_RUNTIME_DIR/*|'') export DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent;; esac
S=$!; trap 'kill $S 2>/dev/null; wait $S 2>/dev/null; rm -rf $D' EXIT
export SWAYSOCK=$D/sway.sock
for i in $(seq 100); do swaymsg -t get_outputs >/dev/null 2>&1 && break; sleep .05; done
for i in $(seq 100); do [ -s $D/display ] && break; sleep .02; done
WAYLAND_DISPLAY=$(cat $D/display) || exit 1
export WAYLAND_DISPLAY; unset DISPLAY; export DESK_DIR=$D
[ -n "$DESK_DEBUG" ] && { cat $D/sway.log; echo "display $WAYLAND_DISPLAY"; }
"$@"
