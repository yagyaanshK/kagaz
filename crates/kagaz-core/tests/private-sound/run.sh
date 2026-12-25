#!/bin/bash
# Private sharing's sound, tried in a sealed PipeWire of its own: no real
# device is opened, nothing is heard, and the real session is not touched.
#
#   crates/kagaz-core/tests/private-sound/run.sh            the sound to a TV
#   crates/kagaz-core/tests/private-sound/run.sh meeting    Kagaz's microphone
#
# The two can run at the same time: each has a sound system of its own.
# Needs pipewire, pipewire-pulse, wireplumber, and Python with GStreamer and
# its PulseAudio plugin (for an app that speaks that).
set -u
HERE="$(cd "$(dirname "$0")" && pwd)"
case "${1:-tv}" in meeting) EXAMPLE=private_meeting CHECK="${CHECK:-$HERE/meeting.py}" ;; *) EXAMPLE=private_sound CHECK="${CHECK:-$HERE/check.py}" ;; esac
if [ -z "${KAGAZ_EXAMPLE:-}" ]; then
    (cd "$HERE/../.." && cargo build -q -p kagaz-core --example $EXAMPLE) || exit 1
    export KAGAZ_EXAMPLE="${CARGO_TARGET_DIR:-$HERE/../../../../target}/debug/examples/$EXAMPLE"
fi
R=$(mktemp -d /tmp/kagaz-sound-XXXXXX); export R
export HOME=$R/home XDG_RUNTIME_DIR=$R/run XDG_CONFIG_HOME=$R/config XDG_STATE_HOME=$R/state XDG_DATA_HOME=$R/data XDG_CACHE_HOME=$R/cache
unset PIPEWIRE_REMOTE PULSE_SERVER DBUS_SESSION_BUS_ADDRESS WAYLAND_DISPLAY DISPLAY
mkdir -p "$HOME" "$XDG_RUNTIME_DIR" "$XDG_STATE_HOME" "$XDG_DATA_HOME/applications" "$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d"
chmod 700 "$XDG_RUNTIME_DIR"
cat > "$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d/sealed.conf" <<'C'
wireplumber.profiles = { main = {
  monitor.alsa = disabled, monitor.alsa-midi = disabled, monitor.bluez = disabled
  monitor.bluez-midi = disabled, monitor.v4l2 = disabled, monitor.libcamera = disabled
} }
C
# Each app is a player of its own folder, so that they are told apart as
# installed apps are; all give themselves the same name, as many do.
for a in slides chat music still unlisted meet; do
    mkdir -p "$R/opt/$a"; cp "$(readlink -f "$(command -v pw-play)")" "$R/opt/$a/$a"
    [ $a = unlisted ] || printf '[Desktop Entry]\nType=Application\nName=%s\nExec=%s %%U\n' "$a" "$R/opt/$a/$a" > "$XDG_DATA_HOME/applications/$a.desktop"
done
cp "$(readlink -f "$(command -v pw-record)")" "$R/opt/meet/ears" # what the meeting app listens with
mkdir -p "$R/opt/web"; cp "$(readlink -f "$(command -v python3)")" "$R/opt/web/web"
printf '[Desktop Entry]\nType=Application\nName=web\nExec=%s\n' "$R/opt/web/web" > "$XDG_DATA_HOME/applications/web.desktop"
# Its list of parts, made once now: seconds the first time.
gst-inspect-1.0 pulsesink > /dev/null 2>&1
pipewire > "$R/pipewire.log" 2>&1 & PIDS=$!
sleep 0.4
wireplumber > "$R/wireplumber.log" 2>&1 & PIDS="$PIDS $!"
pipewire-pulse > "$R/pulse.log" 2>&1 & PIDS="$PIDS $!"
trap 'kill $PIDS 2>/dev/null; wait 2>/dev/null; rm -rf "${R:?}"' EXIT
sleep 1
for s in speakers cable; do
    pw-cli create-node adapter "{ factory.name=support.null-audio-sink node.name=$s node.description=$s media.class=Audio/Sink object.linger=true audio.position=[FL FR] priority.session=$([ $s = speakers ] && echo 900 || echo 100) }" > /dev/null
done
sleep 0.5
timeout 100 python3 "$CHECK"
