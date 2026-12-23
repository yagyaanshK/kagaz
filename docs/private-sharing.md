# Private sharing

Share the screen without the apps you choose: they stay on your own screen
and are never in what others see. Asked for on 2026-12-23, for presenting
from a laptop in a conference room while a chat app is open, and for online
meetings. In 1.4.0, on GNOME 50 only (Ubuntu 26.04). Update this file
as steps land.

**It is a feature apart from regular mirroring** (TVs & displays), on the
owner's word: mirroring that works must not get more complicated for it.
The two are merged only once this has proved itself in use. Until then the
one thing they know of each other is that only one of them is on a TV at a
time.

## What the person does

Private sharing, in the sidebar:

1. **Set up**, once, then sign out and back in. GNOME loads a new extension
   only at sign-in.
2. **Apps to hide**: a switch for each open app. The list is kept, and holds
   for an app opened later.
3. **Turn on.** A small picture shows what others see.
4. Share it one of three ways:
   - **An online meeting:** share the *window* called "Kagaz shared screen",
     not the whole screen.
   - **A TV on the network:** Show here, beside its name.
   - **A screen on a cable:** Show here, beside its name. The desktop has to
     be extended to it (Settings, Displays, Join): mirrored by GNOME it
     shows everything.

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

**Sound stays on the computer.** The computer's sound would carry the hidden
app's calls and chimes too.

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

## Limits

- One site in a browser cannot be hidden: open it in a window of its own
  (the browser's "Install" or "Create shortcut"), or hide the browser.
- Sharing the *whole screen* in a meeting still shows everything. Only the
  window "Kagaz shared screen" is private.
- An app that is not hidden can still show something private of its own.

## Next

Only on the owner's word: Windows and macOS (both can leave a window out of
a capture themselves), the same list when sharing with another of the
person's devices, sound without the hidden app's, and then one feature with
regular mirroring.
