"""Private sharing's sound, checked from outside (run.sh): what the TV hears
against what the computer's own speakers play, a tone for each app."""
import array
import json
import math
import os
import signal
import subprocess
import time
import wave

R = os.environ["R"]
HZ = {"slides": 1000, "chat": 440, "music": 1500, "unlisted": 700, "web": 2100}
LOUD, NONE = 1500, 60
bad = 0


def check(ok, what):
    global bad
    print(("ok   " if ok else "FAIL ") + what, flush=True)
    bad += not ok


def tone(app, secs=80):
    f = f"{R}/{app}.wav"
    hz = HZ.get(app, 0)  # "still" plays silence
    if not os.path.exists(f):
        one = array.array("h", (int(8000 * math.sin(2 * math.pi * hz * i / 48000)) for i in range(48000) for _ in (0, 1)))
        with wave.open(f, "wb") as w:
            w.setparams((2, 2, 48000, 0, "NONE", ""))
            for _ in range(secs):
                w.writeframes(one.tobytes())
    return f


def play(app):
    if app == "web":
        cmd = [f"{R}/opt/web/web", os.path.join(os.path.dirname(os.path.abspath(__file__)), "player.py"), str(HZ[app])]
    else:
        cmd = [f"{R}/opt/{app}/{app}", "-p", "-P", "{ application.name=Chromium media.role=Music }", tone(app)]
    return subprocess.Popen(cmd, stderr=subprocess.DEVNULL, stdout=subprocess.DEVNULL, env={**os.environ, "PYTHONHOME": "/usr"})


def strength(x, hz):
    k, a, b = 2 * math.cos(2 * math.pi * hz / 48000), 0.0, 0.0
    for v in x:
        a, b = v + k * a - b, a
    return 2 * math.sqrt(max(0, a * a + b * b - k * a * b)) / max(1, len(x))


def speakers(sink="speakers"):
    """What an output of the computer's plays, by app."""
    f = f"{R}/{sink}-now.wav"
    p = subprocess.Popen(["pw-record", "-P", f"{{ stream.capture.sink=true target.object={sink} }}", "--rate", "48000", "--channels", "2", f], stderr=subprocess.DEVNULL, stdout=subprocess.DEVNULL)
    time.sleep(0.8)
    p.send_signal(signal.SIGINT)
    p.wait()
    with wave.open(f) as w:
        x = array.array("h", w.readframes(w.getnframes()))[::2]
    return {a: strength(x[-9600:], hz) for a, hz in HZ.items()}


class Session:
    def __init__(self, **rules):
        self.p = subprocess.Popen([os.environ["KAGAZ_EXAMPLE"], json.dumps(rules), *map(str, HZ.values())], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.said = self.p.stdout.readline().strip()

    def ask(self, line):
        self.p.stdin.write(line + "\n")
        self.p.stdin.flush()
        return self.p.stdout.readline().strip()

    def hear(self, secs=1):
        w = self.ask(f"hear {secs}").split()
        n = len(HZ)
        self.secs, self.lit, self.most = float(w[n + 2]), int(w[n + 4]), int(w[n + 6])
        return dict(zip(HZ, map(float, w[1 : n + 1])))

    def rules(self, **r):
        self.ask("rules " + json.dumps(r))

    def end(self):
        return self.ask("end")


def only(heard, *apps):
    return all((v > LOUD) if a in apps else (v < NONE) for a, v in heard.items())


def joined():
    """The programs whose sound is joined to Kagaz's input."""
    d = {o["id"]: o for o in json.loads(subprocess.run(["pw-dump", "-N"], capture_output=True).stdout)}
    node = lambda i: (d.get(i, {}).get("info") or {}).get("props") or {}
    ours = [i for i in d if str(node(i).get("node.name", "")).startswith("kagaz-private-")]
    return [node(o["info"]["output-node-id"]).get("node.name") for o in d.values() if o["type"].endswith("Link") and o["info"]["input-node-id"] in ours], len(ours)


CHAT = ["chat.desktop", "class:chat"]
screen = dict(on=[], off=[CHAT], others=True)

# The screen, with the sound of all but the hidden app.
s = Session(**screen)
check("taken true" in s.said and "failed None" in s.said, f"the TV took the sound ({s.said})")
check(only(s.hear()), "nothing plays: the TV hears nothing")
check(abs(s.secs - 1) < 0.1, f"and time passes for it all the same ({s.secs} s in 1)")
check(s.lit > 1000, "its sign shows")
# An allowed app that plays silence, so the way to the TV is open, while the
# hidden one starts and ends ten times, loud: a single sample would show.
still = play("still")
time.sleep(0.8)
s.p.stdin.write("hear 6\n")
s.p.stdin.flush()
for _ in range(10):
    c = play("chat")
    time.sleep(0.35)
    c.kill()
    c.wait()
    time.sleep(0.15)
w = s.p.stdout.readline().split()
check(joined()[0] and int(w[-1]) <= 2 and float(w[-5]) > 5.5, f"ten starts of the hidden app: not one sample of it (the loudest {w[-1]} of 32767, in {w[-5]} s)")
m = play("music")
s.hear()
check(s.most > 7000, f"where one of an allowed app does show ({s.most})")
m.kill()
still.kill()
time.sleep(0.4)
apps = {a: play(a) for a in ("slides", "chat", "unlisted", "web")}
time.sleep(1.5)
h = s.hear()
check(only(h, "slides", "web"), f"the TV hears the slides and the browser only {h}")
here = speakers()
check(only(here, "chat", "unlisted"), f"the speakers play the hidden app and the unlisted one only {here}")
src = json.loads(s.ask("sources"))
check([x["app"]["name"] for x in src[0]] == ["chat", "slides", "web"] and src[1] == 1, f"the list tells them apart {src}")
# The hidden app starting again and again, by the name the slides go by too.
for _ in range(5):
    apps["chat"].kill()
    apps["chat"].wait()
    apps["chat"] = play("chat")
    h = s.hear(0.6)
    if h["chat"] > NONE:
        break
check(only(h, "slides", "web"), f"the hidden app opened five times: never heard {h}")
# The browser opened again and again: one moved too soon stays silent.
silent = 0
for _ in range(8):
    apps["web"].kill()
    apps["web"].wait()
    apps["web"] = play("web")
    time.sleep(1.1)
    silent += s.hear(0.3)["web"] < LOUD
check(not silent, f"the browser opened eight times: heard each time ({silent} silent)")
for want, what in ((False, "paused: silent"), (True, "played on: heard")):
    apps["web"].send_signal(signal.SIGUSR1)
    time.sleep(1)
    h = s.hear(0.3)["web"]
    check((h > LOUD) == want and speakers()["web"] < NONE, f"{what}, and not on the speakers ({h:.0f})")
apps["music"] = play("music")
time.sleep(0.8)
h = s.hear()
check(only(h, "slides", "web", "music"), f"an app opened later is heard {h}")
# Hidden meanwhile: listened to from the moment on.
s.p.stdin.write("rules " + json.dumps(dict(on=[], off=[CHAT, ["slides.desktop"]], others=True)) + "\n")
s.p.stdin.flush()
h = s.hear() if s.p.stdout.readline() == "set\n" else {}
check(h and only(h, "web", "music"), f"the slides, hidden during the session, are heard no more {h}")
check(speakers()["slides"] > LOUD, "and play here again")
# Sound only: one app.
s.rules(on=[["music.desktop"]], off=[CHAT], others=False)
time.sleep(0.8)
h = s.hear()
check(only(h, "music"), f"sound only: the one chosen app {h}")
# A hidden app that shares its program with the chosen one.
with open(f"{R}/data/applications/chat-site.desktop", "w") as f:
    f.write(f"[Desktop Entry]\nType=Application\nName=site\nExec={R}/opt/music/music --app=x\n")
s.end()
s = Session(on=[["music.desktop"]], off=[["chat-site.desktop"]], others=False)
h = s.hear()
check(only(h), f"kept back when it cannot be told from a hidden one {h}")
s.rules(on=[["music.desktop"], ["chat-site.desktop"]], off=[], others=False)
time.sleep(0.8)
check(only(s.hear(), "music"), "and heard once that one is chosen too")
said = s.end()
check("failed None" in said and "Ok(" in said, f"ends well ({said})")
time.sleep(0.5)
here = speakers()
check(only(here, *HZ), f"all of it plays here again {here}")

# An app the person had sent to another output goes back there.
def stream(app):
    d = json.loads(subprocess.run(["pw-dump", "-N"], capture_output=True).stdout)
    pid = apps[app].pid
    client = next(o["id"] for o in d if o["type"].endswith("Client") and o["info"]["props"].get("pipewire.sec.pid") == pid)
    return next(str(o["id"]) for o in d if ((o.get("info") or {}).get("props") or {}).get("media.class") == "Stream/Output/Audio" and o["info"]["props"].get("client.id") == client)


subprocess.run(["pw-metadata", stream("slides"), "target.object", "cable", "Spa:String"], capture_output=True)
time.sleep(0.4)
was = speakers("cable")["slides"]
s = Session(**screen)
h = s.hear()
gone = speakers("cable")["slides"]
s.end()
time.sleep(0.5)
now = speakers("cable")["slides"]
check(was > LOUD and h["slides"] > LOUD and gone < NONE and now > LOUD, f"an app on another output goes to the TV and back there ({was:.0f}, {h['slides']:.0f}, {gone:.0f}, {now:.0f})")

# Kagaz ends suddenly.
s = Session(**screen)
time.sleep(0.3)
who, n = joined()
check(n == 1 and sorted(set(who)) == sorted({w for w in who if w not in ("chat", "unlisted")}) and who, f"only allowed streams are joined to it {sorted(set(who))}")
s.p.kill()
s.p.wait()
time.sleep(1)
here = speakers()
check(all(here[a] > LOUD for a in ("chat", "unlisted", "web", "music")), f"Kagaz ended suddenly: the sound is back here {here}")
time.sleep(1.2)
kept = subprocess.run(["grep", "-rl", "kagaz-private", f"{R}/state"], capture_output=True, text=True).stdout
check(not kept, "the system remembers nothing of it")
for p in apps.values():
    p.kill()
print(f"{'all well' if not bad else str(bad) + ' failed'}")
raise SystemExit(bool(bad))
