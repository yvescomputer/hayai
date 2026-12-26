#!/bin/bash
# A private Hyprland, itself a window of the private Sway: bench/desk.sh bench/hypr.sh <command...>
# It runs in a box without the user's session, its bus, or screens and input devices, so it cannot touch any of them.
[ -n "$DESK_DIR" ] || { echo "start this inside bench/desk.sh"; exit 1; }
if [ -z "$HYPR_INSIDE" ]; then
  R=/run/user/$(id -u); D=$DESK_DIR/hypr; mkdir -p $D
  cat > $D/hyprland.lua <<C
hl.monitor({ output = "", mode = "preferred", position = "0x0", scale = "${HYPR_SCALE:-1.25}" })
hl.config({
    general = { gaps_in = 0, gaps_out = 0, border_size = 2 },
    decoration = { rounding = 10 },
    animations = { enabled = false },
    misc = { disable_hyprland_logo = true, disable_splash_rendering = true, force_default_wallpaper = 0, focus_on_activate = true },
    xwayland = { enabled = false }, -- it would take the user's own display :0 for a dead one and remove its socket
    ecosystem = { no_update_news = true, no_donation_nag = true },
})
hl.window_rule({ name = "float", match = { class = ".*" }, float = true })
C
  HIDE=(--tmpfs "$R" --dir "$R/hypr-box" --bind "$R/$WAYLAND_DISPLAY" "$R/sway" --tmpfs /tmp/.X11-unix --tmpfs /run/systemd --tmpfs /run/dbus --tmpfs /dev/input)
  for c in /dev/dri/card*; do HIDE+=(--bind /dev/null "$c"); done
  exec bwrap --dev-bind / / "${HIDE[@]}" --die-with-parent --unshare-pid --proc /proc env -u HYPRLAND_INSTANCE_SIGNATURE -u DISPLAY -u SWAYSOCK -u WAYLAND_DISPLAY HYPR_INSIDE=$D XDG_RUNTIME_DIR=$R/hypr-box \
    DBUS_SESSION_BUS_ADDRESS=${HYPR_BUS:-unix:path=/nonexistent} LIBSEAT_BACKEND=seatd SEATD_SOCK=/nonexistent \
    HYPRLAND_NO_SD_VARS=1 HYPRLAND_NO_SD_NOTIFY=1 HYPRLAND_NO_RT=1 HYPRLAND_NO_CRASHREPORTER=1 "$0" "$@"
fi
D=$HYPR_INSIDE
# Hyprland wants a newer window protocol than Sway has.
python3 bench/wl_proxy.py $XDG_RUNTIME_DIR/desk $XDG_RUNTIME_DIR/../sway xdg_wm_base=5 &
while [ ! -S $XDG_RUNTIME_DIR/desk ]; do sleep .02; done
# No core dumps: the user would be told about them.
WAYLAND_DISPLAY=$XDG_RUNTIME_DIR/desk prlimit --core=1 Hyprland -c $D/hyprland.lua > $D/log 2>&1 & H=$!
own() { basename "$(ls -d $XDG_RUNTIME_DIR/wayland-? 2>/dev/null)"; }
for i in $(seq 100); do [ -n "$(own)" ] && hyprctl -i 0 version >/dev/null 2>&1 && break; sleep .05; done
[ -n "$(own)" ] || { echo "Hyprland did not start"; tail -5 $D/log; exit 1; }
export WAYLAND_DISPLAY=$(own) HYPRLAND_INSTANCE_SIGNATURE=$(ls $XDG_RUNTIME_DIR/hypr | head -1)
"$@"; R=$?
kill $H; wait $H 2>/dev/null; exit $R
