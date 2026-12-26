#!/bin/bash
# Runs a command inside a private Windows desktop: Proton's Wine on a private X server.
# usage: bench/desk.sh bench/win/run.sh <command...>   (inside, `win app.exe` starts a program, `shot file.png` takes a picture)
# Its X server gets a folder for sockets of its own, so it can never meet the one of the user's session.
[ -n "$WIN_INSIDE" ] || WIN_INSIDE=1 exec bwrap --dev-bind / / --tmpfs /tmp/.X11-unix --die-with-parent "$0" "$@"
D=${HAYAI_DEV:-$HOME/.cache/hayai-dev}
# tabtip: Proton's on-screen keyboard asks windows for accessibility data in a way that crashes Wine's own code for it.
export PROTON=${PROTON:-$HOME/.local/share/Steam/steamapps/common/Proton - Experimental/files}
export WINEPREFIX=${WINEPREFIX:-$D/wine/prefix} WINEDEBUG=${WINEDEBUG:--all} WINEDLLOVERRIDES="${DLLS:+$DLLS;}mscoree,mshtml=;winemenubuilder.exe,tabtip.exe=d"
export LD_LIBRARY_PATH="$PROTON/lib/x86_64-linux-gnu" WIN_SIZE=${WIN_SIZE:-1920x1080}
mkdir -p "$WINEPREFIX"
end() { "$PROTON/bin/wineserver" -k 2>/dev/null; [ -n "$X" ] && kill $X 2>/dev/null; wait $X 2>/dev/null; }
end # left over from a run that was cut off; it only knows our own prefix
trap end EXIT; trap 'exit 1' TERM INT HUP
B=$DESK_DIR/bin; mkdir -p "$B"
printf '#!/bin/bash\nexec "$PROTON/bin/wine" "$@"\n' > "$B/win"
printf '#!/bin/bash\nunset LD_LIBRARY_PATH\nexec grim "$@"\n' > "$B/shot"
chmod +x "$B"/*; export PATH="$B:$PATH"
# Never -displayfd: it skips X's lock check and takes over the socket of the session's own display :0.
for n in $(seq 90 120); do [ -e /tmp/.X$n-lock ] || break; done
env -u LD_LIBRARY_PATH Xwayland :$n -noreset -geometry $WIN_SIZE -fullscreen >"$DESK_DIR/x.log" 2>&1 & X=$!
for i in $(seq 100); do [ -e /tmp/.X11-unix/X$n ] && break; sleep .05; done
kill -0 $X 2>/dev/null || { cat "$DESK_DIR/x.log"; exit 1; }
export DISPLAY=:$n
[ -z "$LAYOUT" ] || env -u LD_LIBRARY_PATH setxkbmap "$LAYOUT"
# Wine's own desktop has a window manager, so title bars, maximising and hit testing go the Windows way.
dpi=$(awk "BEGIN { printf \"%08x\", ${SCALE:-1} * 96 }")
cat >"$DESK_DIR/desk.reg" <<R
REGEDIT4
[HKEY_CURRENT_USER\Software\Wine\Explorer]
"Desktop"="hayai"
[HKEY_CURRENT_USER\Software\Wine\Explorer\Desktops]
"hayai"="$WIN_SIZE"
[HKEY_CURRENT_USER\Control Panel\Desktop]
"LogPixels"=dword:$dpi
R
win regedit /S "$DESK_DIR/desk.reg"; 
"$@"
