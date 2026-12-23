# Private sharing

Share the screen without the apps you choose: they stay on your own screen
and are never in what others see. Asked for on 2026-12-23, for presenting
from a laptop in a conference room while a chat app is open, and for online
meetings. In 1.4.0, on GNOME 50 only (Ubuntu 26.04). Since 1.5.0 the sound
of chosen apps goes to a TV too, with the picture or without any: a
presentation's video is heard there, a chat's calls stay here. Update this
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
   hidden. *Sound*: plays on the TV (and is quiet here), or stays here. An
   app starts in the picture and silent. The choice is kept, and holds for an
   app opened later. The first row is for all apps: its Screen button off
   means no picture at all, only sound; its Sound button on means every app
   but the hidden ones, those opened later too.
3. **Share it on**, with a small picture of what others see:
   - **A TV on the network:** Show here (Play here, with sound only), beside
     its name. Both columns can be changed while it is on. With no picture
     the TV shows a small sign, which moves about so that it burns no mark.
   - **An online meeting:** Turn on, then share the *window* called "Kagaz
     shared screen", not the whole screen. No sound yet.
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

## Limits

- One site in a browser cannot be hidden: open it in a window of its own
  (the browser's "Install" or "Create shortcut"), or hide the browser.
- The first quarter of a second of each new sound plays on the computer.
- Sharing the *whole screen* in a meeting still shows everything. Only the
  window "Kagaz shared screen" is private.
- An app that is not hidden can still show something private of its own.

## Next

Only on the owner's word: Windows and macOS (both can leave a window out of
a capture themselves), the same list when sharing with another of the
person's devices, sound in a meeting (as a microphone, with the person's
voice) and on a screen on a cable, and then one feature with regular
mirroring.
