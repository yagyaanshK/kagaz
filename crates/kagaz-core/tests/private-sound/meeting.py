"""Private sharing's microphone, checked from outside (run.sh meeting): what
a meeting app hears of the chosen apps and of a voice in a pretend room,
where the microphone hears the speakers too."""
import array
import json
import math
import os
import random
import signal
import subprocess
import time
import wave

R = os.environ["R"]
FS = 48000
HZ = {"slides": 1000, "chat": 440, "music": 1500, "unlisted": 700, "web": 2100, "meet": 2600}
VOICE = [130 * k for k in range(2, 12) if 130 * k not in (1040, 1430)]
LOUD, NONE = 1500, 60
bad = 0
started = []


def check(ok, what):
    global bad
    print(("ok   " if ok else "FAIL ") + what, flush=True)
    bad += not ok


def save(name, one, times, rate=1):
    with wave.open(f"{R}/{name}.wav", "wb") as w:
        w.setparams((rate, 2, FS, 0, "NONE", ""))
        b = array.array("h", (int(v) for v in one for _ in range(rate))).tobytes()
        for _ in range(times):
            w.writeframes(b)


def bg(*cmd, **env):
    p = subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env={**os.environ, **env})
    started.append(p)
    return p


def play(app):
    if app == "web":
        return bg(f"{R}/opt/web/web", os.path.join(os.path.dirname(os.path.abspath(__file__)), "player.py"), str(HZ[app]), PYTHONHOME="/usr")
    return bg(f"{R}/opt/{app}/{app}", "-p", "-P", "{ application.name=Chromium }", f"{R}/{app}.wav")


def nodes():
    d = json.loads(subprocess.run(["pw-dump", "-N"], capture_output=True).stdout)
    return {p["node.name"]: (o["id"], p) for o in d if o["type"].endswith(":Node") for p in [(o.get("info") or {}).get("props") or {}] if "node.name" in p}


def links():
    d = {o["id"]: o["info"] for o in json.loads(subprocess.run(["pw-dump", "-N"], capture_output=True).stdout) if o.get("info")}
    name = lambda i: str(d.get(i, {}).get("props", {}).get("node.name"))
    return {(name(o["output-node-id"]), name(o["input-node-id"])) for o in d.values() if "output-node-id" in o}


def strength(x, hz):
    k, a, b = 2 * math.cos(2 * math.pi * hz / FS), 0.0, 0.0
    for v in x:
        a, b = v + k * a - b, a
    return 2 * math.sqrt(max(0, a * a + b * b - k * a * b)) / max(1, len(x))


class Ear:
    """A program that listens to a source or an output, all the time."""

    def __init__(self, target, program="pw-record", sink=False):
        self.f = f"{R}/ear-{len(started)}.raw"
        props = ["-P", "{ stream.capture.sink=true }"] if sink else []
        self.p = bg(program, "-r", *props, "--target", target, "--rate", str(FS), "--channels", "2", "--format", "s16", "--raw", self.f)
        self.at = 0

    def left(self, secs):
        """The left side of what it hears in the next `secs`."""
        time.sleep(0.35)  # what is on its way
        a = os.path.getsize(self.f) // 4 * 4
        time.sleep(secs + 0.1)
        with open(self.f, "rb") as f:
            f.seek(a)
            b = f.read(int(secs * FS) * 4)
        return array.array("h", b[: len(b) // 4 * 4])[::2]

    def hear(self, secs=0.5):
        x = self.left(secs)
        self.most = max((abs(v) for v in x), default=0)
        return {a: round(max((strength(x[i : i + 4800], hz) for i in range(0, len(x) - 4799, 4800)), default=0)) for a, hz in HZ.items()}


def voice(x):
    return round(math.sqrt(sum(strength(x[: FS // 2], hz) ** 2 for hz in VOICE)))


def only(heard, *apps):
    return all((v > LOUD) if a in apps else (v < NONE) for a, v in heard.items())


class Kagaz:
    def __init__(self, **rules):
        self.p = subprocess.Popen([os.environ["KAGAZ_EXAMPLE"], json.dumps(rules)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        started.append(self.p)
        self.said = self.p.stdout.readline().strip()

    def ask(self, line):
        self.p.stdin.write(line + "\n")
        self.p.stdin.flush()
        return self.p.stdout.readline().strip()

    def status(self):
        return json.loads(self.ask("status"))


CHAT = ["chat.desktop", "class:chat"]
screen = dict(on=[], off=[CHAT], others=True)
for a, hz in HZ.items():
    save(a, [8000 * math.sin(2 * math.pi * hz * i / FS) for i in range(FS)], 100, 2)
syllable = lambda t: max(0, math.sin(2 * math.pi * 3 * t)) ** 0.7
save("voice", [900 * syllable(i / FS) * sum(math.sin(2 * math.pi * hz * i / FS + hz) for hz in VOICE) for i in range(FS)], 100)
random.seed(4)
y, film = 0, []
for i in range(4 * FS):
    y = 0.6 * y + random.uniform(-1, 1)
    film.append(9000 * y * max(0, math.sin(2 * math.pi * 2.25 * i / FS)) ** 0.7)
save("film", film, 25, 2)

# The room: the speakers' sound comes to it a little later and weaker, and
# the microphone hears the room. The headset is a second microphone.
for n in ("air", "ear"):
    subprocess.run(["pw-cli", "create-node", "adapter", f"{{ factory.name=support.null-audio-sink node.name={n} media.class=Audio/Sink object.linger=true audio.position=[MONO] priority.session=1 }}"], stdout=subprocess.DEVNULL)
time.sleep(0.4)
room = bg("pw-loopback", "-c", "1", "--delay", "0.06", "--capture-props", "{ node.name=room target.object=speakers stream.capture.sink=true }", "--playback-props", "{ node.name=room-out target.object=air }")
for n, name, rank in (("air", "built-in", 900), ("ear", "headset", 800)):
    bg("pw-loopback", "-c", "1", "--capture-props", f"{{ node.name={name}-in target.object={n} stream.capture.sink=true }}", "--playback-props", f'{{ node.name={name} media.class=Audio/Source node.description="{name} microphone" priority.session={rank} }}')
time.sleep(0.8)

k = Kagaz(**screen)
check(k.said == "on", "the microphone is there")
time.sleep(0.8)
n = nodes().get("kagaz-microphone")
check(n and n[1]["node.description"] == "Kagaz microphone" and n[1]["media.class"] == "Audio/Source", "in the system's list by its name")
shown = [p["node.name"] for _, p in nodes().values() if p.get("media.class") in ("Audio/Source", "Audio/Sink") and "kagaz" in p["node.name"]]
check(shown == ["kagaz-microphone"], f"and it is the only thing Kagaz adds there {shown}")
meet = Ear("kagaz-microphone", f"{R}/opt/meet/ears")
here = Ear("speakers", sink=True)
time.sleep(1)
st = k.status()
check([a["name"] for a in st["usedBy"]] == ["meet"] and st["voice"] == "built-in microphone" and st["echoRemoved"], f"it knows who listens, and whose voice goes {st}")
check(only(meet.hear()), "nothing plays, nobody speaks: silence")

# The hidden app starts ten times while an allowed one plays silence, the
# voice off, as the room would carry the speakers' sound.
k.ask("mute")
still = play("still")
time.sleep(0.5)
a = os.path.getsize(meet.f)
for _ in range(10):
    c = play("chat")
    time.sleep(0.35)
    c.kill()
    c.wait()
    time.sleep(0.1)
time.sleep(0.3)
with open(meet.f, "rb") as f:
    f.seek(a // 4 * 4)
    b = f.read()
most = max(map(abs, array.array("h", b[: len(b) // 4 * 4])))
check(most == 0 and len(b) > 3 * FS * 4, f"ten starts of the hidden app: not one sample of it (the loudest {most}, in {len(b) / FS / 4:.1f} s)")
still.kill()

apps = {a: play(a) for a in ("slides", "chat", "unlisted", "web", "meet")}
time.sleep(1.2)
h = meet.hear()
check(only(h, "slides", "web"), f"the meeting hears the slides and the browser only, not its own sound {h}")
check(only(here.hear(), "slides", "web", "chat", "unlisted", "meet"), "and all of it plays on here")
# Evenly: no gaps.
x = meet.left(3)
parts = [strength(x[i : i + 480], 1000) for i in range(0, len(x) - 479, 480)]
low = sorted(parts)[len(parts) // 2] * 0.7
check(len(parts) > 290 and not sum(p < low for p in parts), f"without a gap in 3 s ({sum(p < low for p in parts)} of {len(parts)} parts weak)")
silent = 0
for _ in range(6):
    apps["web"].kill()
    apps["web"].wait()
    apps["web"] = play("web")
    time.sleep(0.7)
    silent += meet.hear(0.2)["web"] < LOUD
check(not silent, f"the browser opened six times: heard each time ({silent} silent)")
apps["web"].send_signal(signal.SIGUSR1)
time.sleep(0.5)
off = meet.hear(0.2)["web"]
apps["web"].send_signal(signal.SIGUSR1)
time.sleep(0.5)
on = meet.hear(0.2)["web"]
check(off < NONE and on > LOUD, f"paused and played on ({off}, {on})")
k.ask("rules " + json.dumps(dict(on=[], off=[CHAT, ["slides.desktop"]], others=True)))
h = meet.hear()
check(only(h, "web"), f"the slides, hidden meanwhile, are heard no more {h}")
k.ask("rules " + json.dumps(dict(on=[["slides.desktop"], ["meet.desktop"]], off=[CHAT], others=False)))
h = meet.hear()
check(only(h, "slides"), f"the meeting app stays out even where it is chosen {h}")

# The output changes: the way to the meeting stays.
subprocess.run(["pw-metadata", "0", "default.configured.audio.sink", '{ "name": "cable" }', "Spa:String:JSON"], capture_output=True)
time.sleep(0.6)
h = meet.hear()
check(only(h, "slides") and ("cable", True) in [(a, b.endswith("-played")) for a, b in links()], f"another output chosen: heard all the same, and that one is taken out of the voice {h}")
subprocess.run(["pw-metadata", "0", "default.configured.audio.sink", '{ "name": "speakers" }', "Spa:String:JSON"], capture_output=True)

# The voice, in a room with a film on the speakers that nobody shares.
for a in apps.values():
    a.kill()
k.ask("rules " + json.dumps(dict(on=[["slides.desktop"]], off=[CHAT, ["music.desktop"]], others=False)))
k.ask("speak")
plain = Ear("built-in")
film = bg(f"{R}/opt/chat/chat", "-p", f"{R}/film.wav")
rms = lambda x: round(math.sqrt(sum(v * v for v in x) / max(1, len(x))))
time.sleep(4)
raw, clean = rms(plain.left(1)), rms(meet.left(1))
check(raw > 300 and clean < raw / 30, f"the speakers' sound is taken out of the voice (the microphone hears {raw}, the meeting {clean})")
film.kill()
said = bg("pw-play", "--target", "air", f"{R}/voice.wav")
time.sleep(1.5)
raw, clean = voice(plain.left(1)), voice(meet.left(1))
check(raw > 500 and clean > raw * 0.7, f"a voice comes through ({raw} in the room, {clean} in the meeting)")
# On headphones the room does not hear the film. (On speakers a voice gets
# weaker beside it: to a half where the film is half as loud, as with any
# echo remover. This one takes some five seconds to learn of the change.)
room.kill()
film = bg(f"{R}/opt/chat/chat", "-p", f"{R}/film.wav")
time.sleep(7)
v = voice(meet.left(1))
check(v > raw * 0.7, f"on headphones, beside a film, as strong ({v})")
film.kill()
s = play("slides")
time.sleep(0.8)
x = meet.left(1)
v, t = voice(x), round(strength(x, 1000))
check(v > raw * 0.7 and t > LOUD, f"together with the slides (voice {v}, slides {t})")
k.ask("mute")
x = meet.left(0.5)
v, t = voice(x), round(strength(x, 1000))
check(v < NONE and t > LOUD, f"muted: the slides only (voice {v}, slides {t})")
k.ask("speak")
time.sleep(0.5)

# Kagaz's own chosen as the system's microphone: the voice is still the real one.
default = lambda name: subprocess.run(["pw-metadata", "0", "default.configured.audio.source", json.dumps({"name": name}), "Spa:String:JSON"], capture_output=True)
default("kagaz-microphone")
time.sleep(1)
x = meet.left(1)
check(k.status()["voice"] == "built-in microphone" and voice(x) > raw * 0.7 and max(map(abs, x)) < 30000, f"chosen as the system's own: no loop, the real voice ({voice(x)})")
# Another microphone: the voice follows.
default("headset")
time.sleep(1)
st = k.status()
quiet = voice(meet.left(1))
said.kill()
said = bg("pw-play", "--target", "ear", f"{R}/voice.wav")
time.sleep(1.5)
v = voice(meet.left(1))
check(st["voice"] == "headset microphone" and quiet < NONE and v > raw * 0.7, f"a headset chosen: its voice instead ({quiet}, then {v})")

# Kagaz ends suddenly.
k.p.kill()
k.p.wait()
time.sleep(0.8)
left = [n for n in nodes() if "kagaz" in n]
check(not left and here.hear()["slides"] > LOUD, f"Kagaz ended suddenly: nothing of it is left {left}, and the slides play on here")
k = Kagaz(**screen)
time.sleep(0.8)
said = k.ask("end")
time.sleep(0.4)
left = [n for n in nodes() if "kagaz" in n]
check(said == "off" and not left, f"ends well ({said}, {left})")
kept = subprocess.run(["grep", "-rlE", "kagaz-meeting", f"{R}/state"], capture_output=True, text=True).stdout
check(not kept, "the system remembers nothing of the ways")
for p in started:
    p.kill()
print("all well" if not bad else f"{bad} failed")
raise SystemExit(bool(bad))
