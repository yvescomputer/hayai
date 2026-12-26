#!/bin/bash
# Uses examples/access the way a screen reader does: AT-SPI on a private D-Bus session, runtime directory and
# desktop, so nothing of the user's own session is involved. usage: a11y.sh [profile]
cd "$(dirname "$(realpath "$0")")/.."
${CARGO:-cargo} build -q --release --target-dir target/drive --manifest-path bench/drive/Cargo.toml || exit 1
R=$(mktemp -d /tmp/hayai-a11y.XXXX); mkdir -p $R/run $R/config $R/cache bench/out; chmod 700 $R/run
trap 'rm -rf $R' EXIT
export XDG_RUNTIME_DIR=$R/run XDG_CONFIG_HOME=$R/config XDG_CACHE_HOME=$R/cache GSETTINGS_BACKEND=memory ATSPI_DBUS_IMPLEMENTATION=dbus-daemon
unset AT_SPI_BUS_ADDRESS DBUS_SESSION_BUS_ADDRESS
timeout 100 dbus-run-session -- bench/desk.sh python3 bench/a11y.py target/${1:-fast}/examples/access 2>&1 | grep -v '^dbus-daemon\|GLib-GIO\|^$'
exit ${PIPESTATUS[0]}
