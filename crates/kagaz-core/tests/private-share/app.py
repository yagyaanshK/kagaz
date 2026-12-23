"""Windows for the private sharing test: `Slides` (blue, a white bar going
across) and `Secret` (pure magenta, with a dialog and a menu that come and
go)."""
import signal
import sys

import gi

kind = sys.argv[1]
gi.require_version("Gtk", "4.0")
from gi.repository import Gdk, GLib, Graphene, Gtk


def paint(sn, r, g, b, x, y, w, h):
    c = Gdk.RGBA()
    c.red, c.green, c.blue, c.alpha = r, g, b, 1
    sn.append_color(c, Graphene.Rect().init(x, y, w, h))


class Box(Gtk.Widget):
    def __init__(self, kind):
        super().__init__(hexpand=True, vexpand=True)
        self.kind, self.n, self.menu = kind, 0, None

    def do_size_allocate(self, w, h, base):
        if self.menu:
            self.menu.present()

    def do_snapshot(self, sn):
        w, h = self.get_width(), self.get_height()
        if self.kind == "Secret":
            paint(sn, 1, 0, 1, 0, 0, w, h)
        else:
            self.n += 1
            paint(sn, 0, 0, 1, 0, 0, w, h)
            if "still" not in sys.argv:
                paint(sn, 1, 1, 1, (self.n * 4) % max(1, w - 40), 0, 40, h)

    def do_measure(self, _o, _s):
        return 40, 40, -1, -1


def run(app):
    w = Gtk.ApplicationWindow(application=app, title=kind, decorated=False)
    box = Box(kind)
    w.set_child(box)
    w.set_default_size(*((400, 300) if kind == "Secret" else (900, 600)))
    if kind == "Slides" and "still" not in sys.argv:
        box.add_tick_callback(lambda *_: (box.queue_draw(), True)[1])
    w.present()
    if kind == "Secret" and "still" not in sys.argv:
        menu = Gtk.Popover(autohide=False, has_arrow=False)
        inside = Box("Secret")
        inside.set_size_request(260, 260)
        menu.set_child(inside)
        menu.set_parent(box)
        box.menu = menu

        def dialog():
            d = Gtk.Window(title="Secret dialog", transient_for=w, default_width=250, default_height=150, decorated=False)
            d.set_child(Box("Secret"))
            d.present()
            GLib.timeout_add(450, lambda: (d.destroy(), False)[1])
            return True

        # The menu opens at a signal, and the dialogs, which would close it, stop.
        dialogs = [GLib.timeout_add(1300, dialog)]
        GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGUSR1, lambda: (dialogs and GLib.source_remove(dialogs.pop()), menu.popup(), True)[2])


GLib.set_prgname(kind)
a = Gtk.Application(application_id=None if kind == "kagaz-desktop" else "test." + kind, flags=0)
a.connect("activate", run)
a.run([])
