#!/bin/bash
# The private sharing extension, tried in a throwaway headless GNOME Shell
# (as ../headless-screen.sh): the real session is never touched, and no
# real screen is captured.
#
#   crates/kagaz-core/tests/private-share/run.sh [hide|races|still|look ...]
#   KAGAZ_APP_TESTS=<kagaz-desktop's test program> KAGAZ_SETUP_TEST=<its test> .../run.sh setup
#
# Needs gnome-shell, pipewire, wireplumber, and Python with GTK 4 and
# GStreamer's PipeWire plugin. KEEP=folder keeps the pictures and logs.
set -u
HERE="$(cd "$(dirname "$0")" && pwd)"
if [ -z "${KAGAZ_EXAMPLE:-}" ]; then
    (cd "$HERE/../.." && cargo build -q -p kagaz-core --example private_share) || exit 1
    export KAGAZ_EXAMPLE="${CARGO_TARGET_DIR:-$HERE/../../../../target}/debug/examples/private_share"
fi
if [ $# -ne 1 ]; then
    # Each part in a desktop of its own, two at a time.
    [ $# -gt 0 ] || set -- hide races still look
    status=0
    out=$(mktemp -d /tmp/kagaz-private-out-XXXXXX)
    while [ $# -gt 0 ]; do
        pids=""
        for part in "$1" "${2:-}"; do
            [ -n "$part" ] || continue
            bash "$0" "$part" > "$out/$part" 2>&1 &
            pids="$pids $!"
        done
        for p in $pids; do wait "$p" || status=1; done
        for part in "$1" "${2:-}"; do [ -n "$part" ] && { echo "== $part"; cat "$out/$part"; }; done
        shift; [ $# -gt 0 ] && shift
    done
    rm -rf "${out:?}"
    exit $status
fi
PART=$1
R=$(mktemp -d /tmp/kagaz-private-XXXXXX)
OUT=${KEEP:-$R/out}; mkdir -p "$OUT"
export KAGAZ_TEST_SESSION=$R
stop_session() {
    local p pids=""
    for p in $(pgrep -u "$(id -u)"); do
        [ "$p" = $$ ] && continue
        { tr '\0' '\n' < /proc/$p/environ; } 2>/dev/null | grep -qx "KAGAZ_TEST_SESSION=$R" && pids="$pids $p"
    done
    [ -n "$pids" ] || return 0
    kill $pids 2>/dev/null; timeout 1 tail -f /dev/null; kill -9 $pids 2>/dev/null
    return 0
}
cleanup() {
    stop_session
    for m in $R/run/doc $R/run/gvfs; do grep -qs " $m " /proc/mounts && fusermount3 -u -z $m; done
    rm -rf "${R:?}"
}
trap cleanup EXIT
export XDG_RUNTIME_DIR=$R/run XDG_CONFIG_HOME=$R/config XDG_DATA_HOME=$R/data XDG_CACHE_HOME=$R/cache
export XDG_STATE_HOME=$R/state GVFS_DISABLE_FUSE=1 GIO_USE_VFS=local
mkdir -p $XDG_RUNTIME_DIR $XDG_CONFIG_HOME $XDG_STATE_HOME $XDG_DATA_HOME/gnome-shell/extensions
chmod 700 $XDG_RUNTIME_DIR
echo "user-db:kagaztest" > $R/dconf-profile; export DCONF_PROFILE=$R/dconf-profile
unset WAYLAND_DISPLAY DISPLAY PIPEWIRE_REMOTE
enable="gsettings set org.gnome.shell enabled-extensions \"['private-sharing@app.kagaz']\""
if [ "$PART" = setup ]; then
    # Put in place by the app's own code, then loaded as at a sign-in.
    enable="gsettings set org.gnome.shell enabled-extensions \"['another@example.org']\"
        XDG_CURRENT_DESKTOP=GNOME WAYLAND_DISPLAY=none $KAGAZ_APP_TESTS --ignored --exact ${KAGAZ_SETUP_TEST} || exit 1"
else
    cp -r "$HERE/../../gnome/private-sharing" "$XDG_DATA_HOME/gnome-shell/extensions/private-sharing@app.kagaz"
fi
# WITH="uuid ...": beside these of the person's own extensions (copies);
# BEFORE="command": run before the desktop starts, such as one's setting.
if [ -n "${WITH:-}" ] && [ -d "$HOME/.local/share/glib-2.0/schemas" ]; then
    mkdir -p "$XDG_DATA_HOME/glib-2.0"; cp -rL "$HOME/.local/share/glib-2.0/schemas" "$XDG_DATA_HOME/glib-2.0/schemas"
fi
for u in ${WITH:-}; do
    for d in "$HOME/.local/share/gnome-shell/extensions/$u"; do [ -d "$d" ] && cp -rL "$d" "$XDG_DATA_HOME/gnome-shell/extensions/$u"; done
    enable="$enable; gsettings set org.gnome.shell enabled-extensions \"\$(gsettings get org.gnome.shell enabled-extensions | sed \"s/]/, '$u']/\")\""
done
mkdir -p $XDG_DATA_HOME/applications
printf '[Desktop Entry]\nType=Application\nName=Kagaz\nExec=true\n' > $XDG_DATA_HOME/applications/kagaz-desktop.desktop
second=""; [ "$PART" = look ] && second="--virtual-monitor 1024x768"
dbus-run-session -- bash -c "
    echo \$DBUS_SESSION_BUS_ADDRESS > $R/bus
    $enable
    gsettings set org.gnome.shell welcome-dialog-last-shown-version 99
    pipewire > $R/pipewire.log 2>&1 &
    sleep 0.5
    wireplumber > $R/wireplumber.log 2>&1 &
    ${BEFORE:-:}
    exec gnome-shell --headless --wayland --no-x11 --virtual-monitor 1280x800 $second --unsafe-mode" \
    > $R/shell.log 2>&1 &
for i in $(seq 1 60); do
    [ -s $R/bus ] && gdbus introspect --address "$(cat $R/bus)" -d org.gnome.Mutter.ScreenCast \
        -o /org/gnome/Mutter/ScreenCast > /dev/null 2>&1 && break
    timeout 0.5 tail -f /dev/null
done
timeout 1.5 tail -f /dev/null
export WAYLAND_DISPLAY=$(ls $R/run | grep -E '^wayland-[0-9]+$' | head -1) GDK_BACKEND=wayland
DBUS_SESSION_BUS_ADDRESS="$(cat $R/bus)" timeout 90 python3 "$HERE/check.py" "$PART" "$OUT"
status=$?
# Anything the extension or the desktop complained about.
if grep -E 'JS ERROR|CRITICAL|private-sharing' -A6 $R/shell.log | grep -vE 'dbus-daemon' > $R/complaints && [ -s $R/complaints ]; then
    echo "FAIL the desktop's log complains:"; head -${LINES_SHOWN:-30} $R/complaints; status=1
fi
[ -n "${KEEP:-}" ] && cp $R/shell.log "$OUT/shell.log"
exit $status
