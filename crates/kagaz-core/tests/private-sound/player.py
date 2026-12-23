"""An app that speaks PulseAudio, as browsers do: a tone, paused and played
again at SIGUSR1."""
import signal
import sys

import gi

gi.require_version("Gst", "1.0")
from gi.repository import GLib, Gst

Gst.init(None)
p = Gst.parse_launch(f"audiotestsrc freq={sys.argv[1]} volume=0.25 ! audio/x-raw,rate=48000,channels=2 ! pulsesink")
p.set_state(Gst.State.PLAYING)


def turn():
    playing = p.get_state(Gst.SECOND)[1] == Gst.State.PLAYING
    p.set_state(Gst.State.PAUSED if playing else Gst.State.PLAYING)
    return True


GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGUSR1, turn)
GLib.MainLoop().run()
