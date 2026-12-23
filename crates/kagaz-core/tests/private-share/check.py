"""The private sharing extension, checked from outside in the sealed test
desktop (run.sh): what a meeting would get from the shared window, against
what the whole screen shows. Usage: check.py PART OUT"""
import json
import os
import select
import signal
import subprocess
import sys
import time

import gi

gi.require_version("Gst", "1.0")
from gi.repository import Gio, GLib, Gst

PART, OUT = sys.argv[1], sys.argv[2]
HERE = os.path.dirname(os.path.abspath(__file__))
Gst.init(None)
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
CAST = "org.gnome.Mutter.ScreenCast"
KZ = ("app.kagaz.PrivateSharing", "/app/kagaz/PrivateSharing", "app.kagaz.PrivateSharing")
TITLE = "Kagaz shared screen"
bad = []


def check(ok, what):
    print(("ok   " if ok else "FAIL ") + what, flush=True)
    if not ok:
        bad.append(what)


def call(d, p, i, m, a=None):
    return bus.call_sync(d, p, i, m, a, None, 0, 9000, None).unpack()


def js(code):
    ok, r = call("org.gnome.Shell", "/org/gnome/Shell", "org.gnome.Shell", "Eval", GLib.Variant("(s)", (code,)))
    if not ok:
        raise SystemExit(f"the test desktop refused: {r}\n{code}")
    return json.loads(r) if r else None


def spin(secs, each=None):
    end = time.time() + secs
    while time.time() < end:
        while GLib.MainContext.default().iteration(False):
            pass
        if each:
            each()
        time.sleep(0.012)


def app(*args):
    return subprocess.Popen([sys.executable, os.path.join(HERE, "app.py"), *map(str, args)], stderr=open(OUT + "/apps.log", "a"))


def look():
    return json.loads(call(*KZ, "Look")[0])


WIN = "const W=t=>global.get_window_actors().find(a=>a.meta_window.get_title()===t)?.meta_window;"


class Cast:
    """A share of the whole screen, or of one window."""

    def __init__(self, name, window=None, cursor=1, monitor=""):
        self.name, self.n, self.seen, self.worst, self.changes, self.gap = name, 0, 0, 0, 0, 0
        self.pos = self.at = self.last = None
        self.failed = None
        (self.session,) = call(CAST, "/org/gnome/Mutter/ScreenCast", CAST, "CreateSession", GLib.Variant("(a{sv})", ({},)))
        o = {"cursor-mode": GLib.Variant("u", cursor)}
        if window:
            o["window-id"] = GLib.Variant("t", window)
            m, a = "RecordWindow", GLib.Variant("(a{sv})", (o,))
        else:
            m, a = "RecordMonitor", GLib.Variant("(sa{sv})", (monitor, o))
        (stream,) = call(CAST, self.session, CAST + ".Session", m, a)
        node = []
        bus.signal_subscribe(CAST, CAST + ".Stream", "PipeWireStreamAdded", stream, None, 0, lambda *x: node.append(x[5].unpack()[0]))
        call(CAST, self.session, CAST + ".Session", "Start")
        spin_until(lambda: node)
        self.pipe = Gst.parse_launch(
            f"pipewiresrc path={node[0]} ! videoconvert ! video/x-raw,format=RGB ! appsink name=s emit-signals=true max-buffers=4 sync=false")
        self.pipe.get_by_name("s").connect("new-sample", self.sample)
        self.pipe.set_state(Gst.State.PLAYING)
        self.began = time.time()

    def sample(self, sink):
        s = sink.emit("pull-sample")
        c = s.get_caps().get_structure(0)
        w, h = c.get_value("width"), c.get_value("height")
        ok, m = s.get_buffer().map(Gst.MapFlags.READ)
        a, t = bytes(m.data), time.time()
        s.get_buffer().unmap(m)
        stride = len(a) // h
        # Two magenta pixels side by side; and near magenta, for a blur.
        secret = 2 * a.count(b"\xff\x00\xff\xff\x00\xff")
        self.n += 1
        self.seen += secret > 0
        self.worst = max(self.worst, secret)
        row = a[400 * stride : 401 * stride]
        x = row.find(b"\xff" * 60)
        self.changes += x != self.pos
        self.pos = x
        if self.at:
            self.gap = max(self.gap, round((t - self.at) * 1000))
        self.at, self.last = t, (a, w, h, stride)
        return Gst.FlowReturn.OK

    def pixel(self, x, y):
        a, _w, _h, stride = self.last
        return tuple(a[y * stride + 3 * x : y * stride + 3 * x + 3])

    def pinkest(self):
        """The most magenta pixel, as how far red and blue are over green."""
        a, w, h, stride = self.last
        return max(min(a[y * stride + 3 * x], a[y * stride + 3 * x + 2]) - a[y * stride + 3 * x + 1]
                   for y in range(60, h, 7) for x in range(0, w, 7))

    def end(self):
        secs = time.time() - self.began
        self.pipe.set_state(Gst.State.NULL)
        try:
            call(CAST, self.session, CAST + ".Session", "Stop")
        except GLib.Error:
            pass
        self.fps = self.n / secs
        print(f"     {self.name}: {self.n} pictures, {self.fps:.0f} a second (moving {self.changes / secs:.0f}), longest gap {self.gap} ms, "
              f"secret in {self.seen} (most {self.worst} px)", flush=True)
        if self.last:
            a, w, h, stride = self.last
            with open(f"{OUT}/{self.name}.ppm", "wb") as f:
                f.write(b"P6 %d %d 255\n" % (w, h) + b"".join(a[y * stride : y * stride + w * 3] for y in range(h)))
        return self


def spin_until(f, secs=6):
    end = time.time() + secs
    while not f() and time.time() < end:
        spin(0.02)
    return bool(f())


ended = []
bus.signal_subscribe(None, KZ[2], "Ended", KZ[1], None, 0, lambda *x: ended.append(x[5].unpack()[0]))
kagaz = None


def tell(line, secs=10):
    kagaz.stdin.write(line + "\n")
    kagaz.stdin.flush()
    return heard(secs)


def heard(secs=10):
    end = time.time() + secs
    while time.time() < end:
        r, _, _ = select.select([kagaz.stdout], [], [], 0)
        if r:
            return kagaz.stdout.readline().strip()
        spin(0.02)
    return ""


def begin(**o):
    """Kagaz's own code (examples/private_share.rs) turns it on."""
    global kagaz
    kagaz = subprocess.Popen([os.environ["KAGAZ_EXAMPLE"], json.dumps(o)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             stderr=open(OUT + "/kagaz.log", "a"), text=True)
    r = heard()
    if not r.startswith("on "):
        raise SystemExit(f"FAIL did not begin: {r}")
    return js(WIN + f"W('{TITLE}').get_id()")


def change(**o):
    check(tell("set " + json.dumps(o)) == "Ok(())", "the list changes")


def names(name):
    return next(a["names"] for a in look()["apps"] if name in a["name"] or name in a["id"])


def end():
    check(tell("end") == "off", "turned off")
    kagaz.wait()


def alive():
    try:
        return js("global.get_window_actors().length") is not None
    except GLib.Error:
        return False


still = ["still"] if PART in ("still", "look") else []
if not spin_until(lambda: bus.call_sync("org.freedesktop.DBus", "/", "org.freedesktop.DBus", "NameHasOwner", GLib.Variant("(s)", (KZ[0],)), None, 0, -1, None).unpack()[0], 8):
    raise SystemExit("FAIL the extension did not load")
js("Main.overview.hide(); 0")
apps = [app("Slides", *still)]
spin(1.2)
apps.append(app("Secret", *still))
spin_until(lambda: js(WIN + "!!W('Secret') && !!W('Slides')"))
js(WIN + "W('Slides').move_frame(true,100,100); W('Secret').move_frame(true,300,200); 0")
spin(0.7)
step = [0]


kinds = {}


def shake(move=True):
    step[0] += 1
    for k in js("global.get_window_actors().map(a=>a.meta_window).map(w=>w.get_window_type()>=9?'menu':w.title).join()").strip('"').split(","):
        kinds[k] = kinds.get(k, 0) + 1
    if not move:
        return
    n = step[0]
    order = {0: "lower", 20: "raise"}.get(n % 40)
    js(WIN + f"const s=W('Secret'); if(s){{s.move_frame(true,{100 + n * 37 % 700},{60 + n * 23 % 400});{f's.{order}();' if order else ''}}} 0")


if PART == "hide":
    # What the check is worth: the ordinary share shows the secret.
    c = Cast("whole-screen"); spin(3); c.end()
    check(c.seen == c.n > 60, "an ordinary share shows the app")
    win = begin(hidden=names("Secret"))
    for mode, name in ((1, "drawn"), (2, "beside")):
        c = Cast(f"copy-pointer-{name}", win, mode); spin(3); c.end()
        check(c.seen == 0 and c.n > 60, f"the copy never shows it (pointer {name})")
    c = Cast("copy-shaken", win); spin(9, shake); c.end()
    check(c.seen == 0 and c.n > 200, "nor while it moves, goes behind and opens a dialog")
    check(kinds.get("Secret dialog", 0) > 20, f"(its dialog was open: {kinds} in {step[0]} looks)")
    # Its menu, with the window still (moving it closes the menu).
    js(WIN + "W('Secret').move_frame(true,500,100); W('Secret').raise(); W('Secret').activate(global.get_current_time()); 0"); spin(0.6)
    kinds.clear()
    menu = Cast("copy-menu", win); spin(0.5)
    apps[1].send_signal(signal.SIGUSR1)
    spin(2.5, lambda: shake(False)); menu.end()
    whole = Cast("whole-screen-menu"); spin(1); whole.end()
    check(whole.worst > 125000 and kinds.get("menu", 0) > 20, f"its menu is open on the person's own screen: {kinds}")
    check(menu.seen == 0 and menu.n > 60, "and never in the copy")
    check(c.changes > 0.6 * c.n, "and the slides go on moving")
    js(WIN + "W('Secret').raise(); W('Secret').maximize(); 0"); spin(0.8)
    c = Cast("copy-covered", win); spin(3); c.end()
    check(c.seen == 0 and c.n > 60, "nor when it covers the whole screen")
    check(max(c.pixel(1200, 700)) > 25, "the wallpaper stays under a window that covers it")
    c = Cast("whole-screen-covered"); spin(1.5); c.end()
    check(c.worst > 900000, "while the person's own screen shows only it")
elif PART == "setup":
    check(any(a["name"] for a in look()["apps"]), "set up by the app, GNOME runs it at the next sign-in")
    win = begin(hidden=names("Secret")); c = Cast("copy-after-setup", win); spin(1); c.end(); end()
    check(c.seen == 0 and c.n > 10, "and it makes the copy")
elif PART == "races":
    # The app opening and closing again and again, from nothing.
    hidden = names("Secret")
    win = begin(hidden=hidden)
    c = Cast("copy-opening", win)
    whole = Cast("whole-opening")
    for _ in range(6):
        apps[1].kill(); apps[1].wait(); spin(0.4)
        apps[1] = app("Secret"); spin(1.5)
    whole.end(); c.end()
    check(whole.seen > 20, "the app opened six times")
    check(c.seen == 0 and c.n > 200, "and not one picture of the copy had it")
    # The list changed while sharing.
    c = Cast("copy-list-changes", win)
    change(hidden=[]); spin(1.2)
    check(c.seen > 5, "taken off the list, it shows")
    change(hidden=hidden); spin(0.3); before = c.seen; spin(1.5)
    check(c.seen == before, "back on the list, it is gone")
    c.end()
    # Kagaz dies in the middle of a share.
    c = Cast("copy-when-kagaz-dies", win); spin(1)
    kagaz.send_signal(signal.SIGKILL); spin(1.5); c.end()
    check(alive() and c.seen == 0, "Kagaz's window gone in the middle of a share: the desktop lives, nothing shown")
    check(bool(ended), f"and private sharing says it ended: {ended}")
    check(not look()["on"], "and is off")
    # Again, and the end asked for while a share runs.
    for i in range(3):
        win = begin(hidden=hidden)
        c = Cast(f"copy-again-{i}", win); spin(0.8); end(); spin(0.5); c.end()
        check(alive() and c.seen == 0 and c.n > 5, f"turned on and off while shared, {i + 1}")
    # The lock screen turns extensions off.
    win = begin(hidden=hidden); c = Cast("copy-locked", win); spin(0.6)
    ended.clear()
    js("Main.extensionManager.disableExtension('private-sharing@app.kagaz'); 0"); spin(1); c.end()
    check(alive() and c.seen == 0 and bool(ended), f"the extension turned off (as when the screen locks): {ended}")
    check(tell('ended').startswith('Some'), 'and Kagaz hears of it'); kagaz.kill()
elif PART == "still":
    # A still screen must stay still: no frames of the copy's own making.
    js(WIN + "W('Secret').minimize(); 0"); spin(1)
    js("globalThis.n=0; globalThis.h=global.stage.connect('after-paint',()=>{globalThis.n++}); 0"); spin(3)
    idle = js("globalThis.n"); win = begin(hidden=names("Secret"))
    c = Cast("copy-still", win, 0); spin(1.5); js("globalThis.n=0; 0"); spin(3)
    on = js("globalThis.n"); c.end()
    check(on <= idle + 6, f"a still screen stays still: {idle} frames in 3 s without, {on} with")
    # The person's own screen looks the same, on and off.
    a = Cast("own-screen-on"); spin(1); a.end(); end(); spin(0.8)
    b = Cast("own-screen-off"); spin(1); b.end()
    same = sum(x != y for x, y in zip(a.last[0][3 * 1280 * 40 :: 97], b.last[0][3 * 1280 * 40 :: 97]))
    check(same == 0, f"the person's own screen is untouched ({same} differ)")
    # Beside Kagaz's own window, as in the app: GNOME lists a window only
    # for an app that has one in the dock.
    apps.append(app("kagaz-desktop")); spin(1.2)
    begin(hidden=[])
    listed = call("org.gnome.Shell.Introspect", "/org/gnome/Shell/Introspect", "org.gnome.Shell.Introspect", "GetWindows")[0]
    check(any(w.get("title") == TITLE for w in listed.values()), "a meeting's window list has the copy")
    check(js(WIN + f"W('{TITLE}').skip_taskbar") is True, "and the dock and Alt+Tab do not")
    check(js(WIN + f"global.display.focus_window !== W('{TITLE}')"), "and it is not the window typed into")
    for a in ("Slides", "kagaz-desktop"):
        js(WIN + f"W('{a}').minimize(); 0"); spin(0.4)
    check(js("global.display.focus_window?.get_title() ?? 'nothing'") == "nothing", "nor with every window minimised")
    js("Main.overview.show(); 0"); spin(1)
    check(js("Main.overview.visible") and TITLE not in js("Main.overview._overview._controls._workspacesDisplay._workspacesViews.flatMap(v=>v._workspaces??[]).flatMap(w=>w._windows??[]).map(w=>w.metaWindow.get_title()).join()"), "nor in the overview")
    js("Main.overview.hide(); 0"); spin(0.6)
    end()
elif PART == "look":
    # Kagaz's own pictures of it, for a TV: in ordinary and graphics memory.
    win = begin(hidden=names("Secret"))
    for way in ("", " gpu"):
        r = tell("pictures" + way)
        check(" pink 0 " in r and not r.endswith("blue 0"), f"Kagaz's own pictures of the copy{way}: {r}")
    # And whole Cast sessions of it, to the stand-in TV on this computer.
    for way in ("", " gpu"):
        r = tell("tv" + way, 40)
        check(" pink 0 " in r and not r.endswith("blue 0") and int(r.split()[3] if r.startswith("sent") else 0) > 20, f"on a (stand-in) TV{way}: {r}")
    # The picture turned off, and on again, while it is on the TV.
    r = tell("tv off", 40)
    runs = eval(r.split("runs ")[1].replace("true", "True").replace("false", "False")) if "runs " in r else []
    kinds = [k for k, _ in runs]
    check(kinds == [True, False, True] and all(n > 30 for _, n in runs) and " pink 0 " in r, f"the picture off and on again on the TV: gone at once, and back ({r})")
    tell('set {"hidden": []}'); spin(0.5); r = tell("tv", 40)
    check(r.startswith("sent") and " pink 0 " not in r, f"where the app does show once it is not hidden: {r}")
    end(); spin(0.5)
    # Glass in its place.
    win = begin(hidden=names("Secret"), look="glass")
    c = Cast("copy-glass", win); spin(2); c.end()
    check(c.seen == 0 and c.pinkest() < 90, f"glass in its place has none of it (pinkest {c.pinkest()})")
    p, q = c.pixel(500, 350), c.pixel(150, 150)
    check(p != q, f"and it can be told where it is: {p} beside {q}")
    # The pointer: in the copy, but not over the hidden window.
    js("""globalThis.v=global.stage.context.get_backend().get_default_seat().create_virtual_device(imports.gi.Clutter.InputDeviceType.POINTER_DEVICE);
          globalThis.v.notify_absolute_motion(global.get_current_time()*1000,150,600); 0"""); spin(0.6)
    c = Cast("copy-pointer", win, 0); spin(0.8)
    def lit(cast, x, y):
        base = cast.pixel(x + 60, y)
        return sum(cast.pixel(i, j) != base for i in range(x - 4, x + 20) for j in range(y - 4, y + 24))
    here = lit(c, 150, 600)
    js("globalThis.v.notify_absolute_motion(global.get_current_time()*1000,600,600); 0"); spin(0.6)
    check(here > 20 and lit(c, 150, 600) == 0 and lit(c, 600, 600) > 20, f"the pointer is in the copy and moves ({here} px)")
    js("globalThis.v.notify_absolute_motion(global.get_current_time()*1000,450,350); 0"); spin(0.6)
    check(lit(c, 450, 350) == 0, "and is not shown over the hidden window")
    c.end()
    end(); spin(0.5)
    # On a second monitor (a room's screen on a cable).
    ms = look()["monitors"]
    check(len(ms) == 2, f"two monitors: {ms}")
    win = begin(hidden=names("Secret"), second=1); spin(0.8)
    c = Cast("second-monitor", monitor="Meta-1"); spin(1.2); c.end()
    a = Cast("first-monitor", monitor="Meta-0"); spin(0.8); a.end()
    # 1280x800 on 1024x768: 1024x640, 64 black above and below.
    check(a.seen > 0 and c.seen == 0 and c.pixel(150, 200) == (0, 0, 255) and c.pixel(500, 20) == (0, 0, 0),
          "the second monitor shows the copy, without the app")
    end(); spin(0.4)
    c = Cast("second-monitor-after", monitor="Meta-1"); spin(0.8); c.end()
    check(c.pixel(150, 200) != (0, 0, 255), "and is itself again after")

for p in apps:
    p.kill()
check(alive(), "the desktop is still running")
sys.exit(1 if bad else 0)
