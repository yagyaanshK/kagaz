# Private sharing

Share the screen without the apps you choose: they stay on your own screen
and are never in what others see. Asked for on 2026-12-23, for presenting
from a laptop in a conference room while a chat app is open, and for online
meetings. In 1.4.0, on GNOME 50 only (Ubuntu 26.04). Since 1.5.0 the sound
of chosen apps goes to a TV too, with the picture or without any: a
presentation's video is heard there, a chat's calls stay here. Since 1.6.0
an online meeting hears them as well, with the person's voice. Update this
file as steps land.

**It is a feature apart from regular mirroring** (TVs & displays), on the
owner's word: mirroring that works must not get more complicated for it.
The two are merged only once this has proved itself in use. Until then the
one thing they know of each other is that only one of them is on a TV at a
time.

## What the person does

Private sharing, in the sidebar:

1. **Set up**, once, then sign out and back in. GNOME loads a new extension
   only at sign-in.
2. **Apps**: one list, two buttons an app. *Screen*: in the picture, or
   hidden. *Sound*: the others hear it (on a TV it is then quiet here; in a
   meeting it plays here too), or it stays here. An
   app starts in the picture and silent. The choice is kept, and holds for an
   app opened later. The first row is for all apps: its Screen button off
   means no picture at all, only sound; its Sound button on means every app
   but the hidden ones, those opened later too.
3. **Share it on**, with a small picture of what others see:
   - **A TV on the network:** Show here (Play here, with sound only), beside
     its name. Both columns can be changed while it is on. With no picture
     the TV shows a small sign, which moves about so that it burns no mark.
   - **An online meeting:** Turn on, then share the *window* called "Kagaz
     shared screen", not the whole screen. With an app's sound on, also
     choose "Kagaz microphone" as the microphone there: it carries the
     person's voice and those apps. *Mute my voice* leaves the apps; the
     meeting's own mute silences both. The page shows which microphone the
     voice comes from, who listens, and the setting of each meeting app that
     else takes music for noise.
   - **A screen on a cable:** Show here, beside its name. The desktop has to
     be extended to it (Settings, Displays, Join): mirrored by GNOME it
     shows everything. No sound yet.

The owner asked for one list in place of a section for each thing: keep it
so. Sound alone needs no set-up, as GNOME has no part in it.

In place of a hidden app is what lies behind it, or, by choice, frosted
glass. The glass is made from what is behind the app; nothing of the app is
in it, not even blurred, as blurred text can sometimes be read.

It is off whenever Kagaz starts.

## How it works

GNOME cannot leave a window out of a share. So the share is of something
else: an extension draws a live copy of the screen, made only of the windows
that may be seen, inside an empty window of Kagaz's that lies beneath the
wallpaper. Whoever shares that window shares the copy.

- `crates/kagaz-core/gnome/private-sharing/`: the extension
  (`private-sharing@app.kagaz`), which answers Kagaz over D-Bus.
- `crates/kagaz-core/src/private_share/`: installs it, opens the empty
  window (`canvas.rs`), and gives the copy's pictures to a TV session.
- `apps/desktop/src/private_share.rs`, `apps/desktop/ui/private.js`: the
  app's part and its page.

**It lets in, rather than keeps out.** Only a window known to belong to an
app that is not hidden is drawn. A window whose app is not known stays out,
and so does a menu whose owner cannot be told and may be the hidden app's.
Notifications, the dock, the overview and desktop icons are never in the
copy. The pointer is, except over a hidden window. The top bar is, with
whatever its icons show.

**It ends rather than shows too much:** when Kagaz closes or stops, when the
screen locks, and when screens are connected or removed.

**Sound, one app at a time** (`private_share/sound.rs`, apart from regular
mirroring's `tv/sound.rs`, which takes the whole computer's). Kagaz has an
input of its own in PipeWire that is in no list and that nothing joins by
itself. Each stream of an app whose sound is on is pointed at it; the rest
play on as before. So a hidden, unknown or new app is never sent by default.

- Which app a stream is of (`launchers.rs`): its sandbox's name (snap,
  Flatpak), its program against the system's launchers, or the group the
  system started it in, if the program is that launcher's own. One that
  cannot be told stays here, and the page says how many there are.
- An app that shares its program with one that is to stay (a browser and a
  site installed from it) is kept back too, and its row says so.
- A gate behind the input passes sound only while every stream joined to it
  is an allowed one, and shuts the moment a choice changes.
- An app returns to the output it was on; should Kagaz end suddenly, its
  sound comes back to the computer by itself.
- Only Google Cast takes sound from Kagaz, so sound alone goes that way.

**Sound in a meeting** (`private_share/meeting.rs`, apart from the TV's,
with its choices and its view of the sound system). A microphone of Kagaz's
own, there only while a meeting is on and an app's sound has been turned on.
Nothing is moved: the chosen apps' sound is copied, each way joined by Kagaz
itself (`pw-link`), so it is heard here from the first moment.

- The same rules and the same gate as for a TV: nothing joins by itself, and
  the sound is shut while an app's way changes, until PipeWire has told whose
  each one is.
- An app that listens to Kagaz's microphone is in the meeting: its own sound
  stays out, chosen or not, or the others would hear themselves. So a
  browser with the meeting in one tab cannot share another tab's sound.
- The voice comes from the system's microphone, and follows another choice
  of it. Kagaz's own is never taken for it, so there is no loop.
- PipeWire's echo remover (WebRTC's) takes what the computer plays out of
  the voice, and steady noise. Without it, on speakers, the others would hear
  an app twice, and a hidden one at all. Where it is missing the page says to
  use headphones.
- The real microphone is open only while Kagaz's is there. When Kagaz ends,
  however it does, the meeting app goes on with the system's microphone.
- The microphone stays until the meeting is turned off, also if every app's
  sound is turned off meanwhile: one that came and went would have to be
  chosen again in the meeting each time. The desktop ending the picture (a
  locked screen) does not end it.

Learnt about WirePlumber 0.5: it keeps the output an app was last pointed at,
by the name the app gives itself, which several apps can share ("Chromium"),
and sends the next one there. It does so only for a target given as a number.
Kagaz gives its input's name, new each time, and nothing is kept.

Learnt about PulseAudio apps on PipeWire: a stream moved while its app is
still setting it up can stay silent for good. So a sound is moved once it
has played for a quarter of a second, and that much is heard here. PipeWire
also gives a stream's number out again once it is free: streams are kept by
their serial.

Learnt about GNOME 50 on the way:

- Sharing a window that has not drawn anything yet crashes GNOME Shell. The
  empty window always has a picture before it is offered.
- A shared window that is one plain surface is copied straight from its
  memory, without what the extension put in it. A surface with a viewport is
  drawn instead, so the empty window has one.
- A new picture has to be announced before the screen's own update. Later,
  shares that include the pointer drop it.
- Nothing may be added inside a window's own surface actor: GNOME frees it
  twice and crashes.
- GNOME offers a window to meeting apps only when its app has a window in
  the dock. Kagaz's main window is that one, so it has to stay open
  (minimised is fine).

## What was tried

`crates/kagaz-core/tests/private-share/run.sh` runs everything in invisible
GNOME desktops of its own and never touches or captures the real one. A test
app paints itself pure magenta; every picture of the share is searched for
it. Each check has its opposite: the ordinary share does show the app.

| Tried | Pictures with the hidden app |
|---|---|
| An ordinary share, for comparison | every one |
| The copy, with the app still, moving, going behind, opening a dialog, opening a menu, covering the screen | 0 |
| The app opened six times during a share | 0 |
| The list changed during a share | only while it was off the list |
| Kagaz ended, the extension turned off (as when the screen locks), and on and off three times, during a share | 0 |
| Frosted glass | 0, nor any trace of its colour |
| A second monitor | 0 |
| Whole Google Cast sessions to a stand-in TV, by the processor's encoder and by the graphics chip's | 0 of 150 each, decoded |

About 40 pictures a second; a still screen makes none, and costs nothing.
The same was run beside copies of ten other extensions (Ubuntu's dock,
tiling and desktop icons, a live wallpaper, window effects): 0 again.

**Not tried yet:** a real meeting app, a real TV, a real second monitor, a
screen at a scale other than 100 %. Other versions of GNOME: the extension
is offered only where it was tried, since a fault in one can end a session.

The sound (`crates/kagaz-core/tests/private-sound/run.sh`), in a sealed
PipeWire with no real device, whole Cast sessions to the stand-in TV, a tone
for each app, listened to on both sides:

| Tried | Result |
|---|---|
| The hidden app started ten times, while an allowed one plays silence | not one sample of it reached the TV (0 of 32767; an allowed app there: 8113) |
| Allowed, hidden and unlisted apps together | the TV has only the allowed ones, the speakers only the others |
| A PulseAudio app, as browsers are, started 36 times | heard each time (6 stayed silent before the wait below) |
| It is paused and played on; an app hidden during the session; sound only | as asked, at once |
| A hidden app that shares its program with a chosen one | both kept here |
| The session ends, or Kagaz is killed | every app is back on the output it was on |
| WirePlumber's own memory afterwards | nothing of Kagaz in it |
| The picture turned off for all and on again, during a session (in the GNOME test) | 87 pictures with the slides, 90 without, 93 with |

A tone of 440 Hz once seemed to come through at 1 %. It was the measure: a
slice cut short of a tenth of a second reads other tones as that one.

**Not tried yet:** the sound on a real TV.

The microphone (`crates/kagaz-core/tests/private-sound/run.sh meeting`), in
a sealed PipeWire, with a pretend room in which the microphone hears the
speakers, and a meeting app that listens and plays the others' voices:

| Tried | Result |
|---|---|
| The hidden app started ten times, the voice muted | not one sample of it (0) |
| Allowed, hidden and unlisted apps, and the meeting's own sound | the meeting has only the allowed ones; the speakers play them all |
| A tone listened to for 30 s | no gap |
| An app hidden meanwhile; the meeting app chosen itself; another output chosen | as asked, at once |
| A film on the speakers, nobody speaking | 3245 at the microphone, 0 in the meeting |
| A voice alone; beside a film on headphones | as strong as in the room |
| The voice muted | the apps go on, nothing of the voice |
| Kagaz's microphone chosen as the system's; a headset chosen | no loop; the voice follows |
| A TV and a meeting at the same time | each has the allowed apps |
| Kagaz killed | nothing of it is left, the apps play on |
| Chromium as the meeting app | it lists the microphone and hears the allowed app only; its own clean-up of the sound makes a tone 20 dB weaker unless turned off |

On speakers a voice gets weaker while something plays: to a half where the
film is half as loud at the microphone, to a quarter where it is louder.
Every echo remover does this. After headphones are put in it takes about
five seconds to learn that the room is quiet.

**Not tried yet:** a real meeting app, a real microphone, real speech.

## Limits

- One site in a browser cannot be hidden: open it in a window of its own
  (the browser's "Install" or "Create shortcut"), or hide the browser.
- To a TV, the first quarter of a second of each new sound plays on the
  computer.
- A meeting in a browser: that browser's other tabs cannot be heard there.
- Sharing the *whole screen* in a meeting still shows everything. Only the
  window "Kagaz shared screen" is private.
- An app that is not hidden can still show something private of its own.

## Windows: not started, what is known

Looked into on 2026-12-25; nothing is built yet. From Microsoft's pages and
this code, not from trying it.

**First version** (the owner's word): the picture on a TV, in a meeting and
on a second screen, and the chosen apps' sound on the TV. Sound in a meeting
comes later: a microphone of Kagaz's own needs a signed driver there. The
one thought of is VB-CABLE, which the person would install.

**The picture.** Windows' capture (`Windows.Graphics.Capture`) has no list of
windows to leave out, and `SetWindowDisplayAffinity` works only on an app's
own windows; tools that use it on others put code into them, which Kagaz
does not do.

- *Suggested:* capture each allowed window by itself (`CreateForWindow`) and
  draw them, in their order on the screen, in a window of Kagaz's named
  "Kagaz shared screen". It lets in rather than keeps out, as on GNOME: an
  app that is not known is not drawn. No extension, no signing out. Menus and
  dialogs are windows of their own, and need an owner that can be told.
- *Not this:* the magnifier (`MagSetWindowFilterList`). It can leave windows
  out, but only those already on its list (the mode that lets in is not
  supported since Windows 7), so a hidden app just opened could show for a
  moment.

**The sound.** Windows can record one app with the programs it starts
(process loopback, `PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE`).
`tv/sound_win.rs` takes the whole computer's sound and mutes the output.

**To try first, on a real Windows PC,** as the design rests on it:

1. Does an app muted in the volume mixer still record at full level? If not,
   keeping it quiet on the computer needs another way. Forum posts disagree.
2. Do meeting apps get the picture of Kagaz's window while it lies behind
   others?
3. Do `tv/capture_win.rs` and `tv/sound_win.rs` work at all? Both were only
   built from Linux, and neither is noted as run on Windows.

Then the checks made for GNOME, with test apps of one plain colour and one
tone each, and never the real screen: no picture and no sample of the hidden
app, however often it is opened.

Where to start: the whole of `private_share/` is built on Linux only
(`lib.rs`), and `apps/desktop/src/private_share.rs` has a module `elsewhere`
that answers "unsupported" on Windows. The page (`ui/private.js`) should need
little change: no set-up step, and no sound in a meeting yet.

## Next

Only on the owner's word: Windows (above), macOS (which can leave a window
out of a capture itself), the same list when sharing with another of the
person's devices, sound on a screen on a cable, and then one feature with
regular mirroring.
