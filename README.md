<p align="center"><img src="assets/logo.svg" alt="Kagaz" width="96" height="96"></p>

# Kagaz

**Devices that just work. Any OS, any device, any connection.**

Kagaz (कागज़, "paper") is a free, source-available toolbox for the devices around
you that come with bad software: printers and scanners first, then robot
vacuums, IP cameras, doorbells and whatever else answers on the network or a
cable. It finds the device, tells you what it can do, gets the official
driver when one is needed, and lets you use the device from one fast, small
app or from the command line. No always-on server, no hub, no account: one
small binary on your laptop, on Linux, Windows or macOS.

The base app stays tiny because it knows nothing about any particular kind
of device. Support for each device class is a module you download on demand,
and so is the optional AI assistant that can work out how to talk to a device
nobody has written a module for yet.

> Status: early development. Nothing to download yet. See [Roadmap](#roadmap).

## Why

Most devices made in the last decade speak open standards: IPP for printing,
eSCL and WSD for scanning, mDNS and WS-Discovery to be found, IPP-USB over a
cable. On a good day the operating system notices and everything works. On a
bad day you are on a vendor website guessing which of twelve downloads applies
to you, then discovering the "Scan to PC" button needs a second tool with four
manual steps. Kagaz is built for the bad days.

## What it is not

Not a smart-home hub. Home Assistant is excellent at running a house from an
always-on box; Kagaz is the tool you open on a laptop when you want to deal
with a device, and it borrows freely from the protocol work the Home Assistant
and Valetudo communities have already done, without asking you to run either.

## Principles

1. **Standards first.** Driverless protocols are used whenever the device
   offers them, with the same code on every OS. No driver, no vendor app.
2. **Official drivers only, by default.** When a device needs a driver, Kagaz
   identifies the exact model, fetches the vendor's own package from the
   vendor's own server, verifies it, shows you what it will do, and runs the
   vendor installer after you consent. Community-written backends (for example
   open-source SANE drivers) exist as an opt-in fallback, off by default, with
   a clear warning.
3. **Fast and bloat-free.** A native Rust core, a small UI, instant start.
   Heavy optional pieces such as OCR engines and language data are never
   bundled; they are downloaded in-app only if you ask for them, and
   everything else works without them.
4. **CLI is a first-class citizen.** `kagaz` on the command line can do
   everything the window can, is scriptable, and is the thing power users and
   automation reach for.
5. **Honest about limits.** If a device cannot work on this OS without a
   driver that does not exist, Kagaz says so in plain words instead of
   pretending.
6. **Modules, on demand, sandboxed.** Each device class is a module compiled
   to WebAssembly: one file that runs the same on every OS, written in any
   language, and allowed to reach only the device and ports it declares. The
   core and the UI are native and stay on the fast path; modules only do
   device talk, which the network bounds, not the CPU.
7. **AI only when you ask for it.** An optional assistant module can
   write and test a driver for an unknown device on the fly. It runs with any
   model you configure, local or remote, with your own keys, and anything it
   writes runs in the same sandbox as every other module, after you have seen
   what it will do. Nothing of this ships in the base app.

## How it is built

```
crates/kagaz-core   library: discovery, device model, module host, driver database
crates/kagaz-cli    the `kagaz` command, a thin layer over the core
apps/desktop        the desktop app (Tauri 2, plain HTML/CSS/JS), another thin layer over the core
modules/            device-class modules (first: printers and scanners), built to WebAssembly
drivers/            community-maintained database: model -> official driver per OS
docs/               design notes and protocol references
```

Rust for the core and CLI; Tauri for the desktop window. One repository, one
version, three operating systems.

## Platforms

| OS | Packages planned |
|---|---|
| Linux, Debian/Ubuntu family | `.deb`, static tarball |
| Linux, Arch family (including [Omarchy](https://omarchy.org)) | AUR package, static tarball |
| Linux, Fedora family | `.rpm`, static tarball |
| Windows 10/11 | installer and portable `.exe` |
| macOS 12+ | `.dmg`, Homebrew |

The desktop app follows the desktop it runs on: GNOME, KDE and tiling Wayland
compositors such as Hyprland (Omarchy's default) are all first-class, with
no GNOME-only or systemd-only assumptions in the core.

## Try it today

```
cargo run -p kagaz-cli -- discover
```

finds every printer and scanner on your network (mDNS/DNS-SD,
WS-Discovery, and an SNMP broadcast for printers that announce nothing) and
on your USB ports (IPP-USB and the classic printer class,
with the device's IEEE 1284 identity), and says which of them can print and
scan without a driver. `--json` gives machine-readable output.

```
kagaz explain 1
```

(or `kagaz explain 192.168.1.20`, `kagaz explain brother`) says in plain
words whether this computer can print to and scan from that device right
now, why, and what would fix it.

```
kagaz scan brother
```

scans without a driver (WSD-Scan, verified on a Brother; eSCL written from
the specification, not yet verified on a device) to `scan-<date>-<time>.pdf`
in the current directory: the feeder if it has paper, else the glass, at
300 dpi in colour. `--source`, `--dpi`, `--mode gray|bw`, `--format jpeg|png`,
`--paper`, `-o file` change that, and `--max-size 2M` keeps a file under a
size by re-encoding and shrinking pages, so no separate compressor is needed.

```
kagaz status brother
kagaz identify brother
```

ask a printer over IPP how it is doing (state, problems in plain words,
toner, loaded paper, queue) and make it flash its display so you know which
one it is.

```
kagaz print brother document.pdf --sides long
```

prints a PDF, JPEG or PNG without a driver on any IPP Everywhere printer:
rendered here (pure Rust) at the printer's resolution and paper size, sent
as PWG Raster. `--copies`, `--paper`, `--gray`, and `--dry-run` to check
with the printer without printing.

```
kagaz driver brother --plan
kagaz driver brother
```

finds the vendor's official driver for a device in the `drivers/` database
(or, for Brother on Linux, on Brother's own download server), shows every
package with its checksum status and every command it will run, downloads
and verifies the packages, and runs the administrator steps through the OS
prompt only after you type yes. `--remove` undoes it.

```
kagaz button-settings
kagaz button-settings --set image resolution=300
```

shows and changes what a Brother's own Scan to PC button does (resolution,
paper, both sides) per action. The values live in Brother's files; Kagaz
writes only your personal copy in `~/.brscan-skey/` and `--reset` removes
it so Brother's default applies again. The window has the same under
"Scan button".

```
kagaz fans
kagaz fan 4a24 add --name "Bedroom fan" --room Bedroom
kagaz fan "Bedroom fan" speed 3
kagaz fan "Bedroom fan" off
```

Atomberg ceiling fans, the way their app and remote reach them: over
Bluetooth from this computer (a fan answers from the day it is unboxed, no
Wi-Fi setup needed) and over the Wi-Fi network once a fan is on it. `fans`
lists the fans you added, by room, with how each is now (Off, Speed 3,
Boost, light on, hours left on the timer) or "out of reach", then the fans
within reach that are not added yet. `fan <name> on|off|speed N|light on|off|
brightness N|sleep on|off|timer 1|2|3|6|read` does one thing at a time, as
the fan wants it; `read` also gives the fan's own count of how long it has
run and been switched off to date, and `read --raw` its state as it came.
`fan <id> add`, `rename`, `room` and `forget` keep the
list, and `kagaz rooms` keeps the rooms, in `~/.config/kagaz/fans.toml`.
Verified over Bluetooth: found, state read, on, speeds 1 to 5 and Boost
decoded from an Aris set with its remote, a command taken by a Renesa.
Light, colour, brightness, sleep and timer are still from the community's
notes, as is Wi-Fi, which awaits a fan on the network.

```
kagaz lights
kagaz light "Floor lamp" 40%
kagaz light "Floor lamp" warm
kagaz light "Floor lamp" off
```

Wi-Fi lights made on Tuya's platform (Wipro, Smart Life, Tuya Smart and many
other brands), over the home network. `lights` lists the ones you connected,
by room, then those found that are not connected yet. `light <name>` takes
`on`, `off`, a brightness, `warm`, `soft`, `cool`, `daylight` or a colour.
Connecting them is done once, in the app. Found on a real network; controlling
a real light is not tried yet.

```
kagaz remote add study-laptop.local --name "Study laptop"
kagaz remote
kagaz remote paths "Study laptop"
kagaz remote ssh "Study laptop"
kagaz remote open "My phone"
kagaz remote try "My phone" --sound
kagaz remote send "Study laptop" report.pdf
kagaz remote pair office-laptop.local
```

Your own computers and phones, and the fragile part of using one from
another: reaching it. A device is remembered with every way to it (its
address on the local network, its name, its Tailscale address, and for a
phone that shares its hotspot, whatever the gateway is then); all are tried
at once and the first to answer is used. `remote` lists the devices with
how each is reached now and how fast, or why it is out of reach ("this
device is not on its network; Tailscale is turned off here"). `remote add`
asks the device what it speaks (Remote Desktop, VNC, SSH) and, for Remote
Desktop, remembers the certificate it shows, so that a computer whose
router gave it a new address is found again and another device at its old
address is not mistaken for it. `remote nearby` shows what on this network
shows its screen, and your Tailscale devices (read from Tailscale on this
computer; nothing is changed there). `remote ssh` and `remote copy` run
the system's own ssh and scp over the working path, with one known-hosts
entry per device whichever address it has. `remote pair` pairs with a computer
that runs Kagaz and shares its screen while its person goes on using it
(`kagaz-share`, being built: see docs/remote-connection.md): its code,
then three words both show; after that this device signs in with the
computer's PIN, or the person there is asked. `remote try --sound` plays
a device's sound here and tells how it arrives. On the computer being
shared, Kagaz waits in the tray while sharing is on, and can start with
Windows; the sign-in screen and administrator prompts are answered by
someone there, through Windows' own Remote Desktop, or by Kagaz's helper
service, installed only when chosen (with an administrator's password)
and removed when the choice goes back.

A device's screen can be seen and used from here over Remote Desktop (a
Windows computer, GNOME's own remote access) or VNC (a phone running a VNC
server, a Mac's Screen Sharing with a VNC password, a Linux computer's
VNC). Remote Desktop is used where a device speaks both. Its parts come
from the IronRDP library; the session is Kagaz's own: the certificate the
computer shows is remembered at the first connection and compared every
time after, before anything of the sign-in is sent, and another one stops
the connection until you say to take it. The computer draws its screen at
the viewer's size. The picture comes the newer way Remote Desktop has
(its graphics pipeline: H.264 for what moves, lossless codecs for text,
each frame acknowledged so that the computer sends as fast as Kagaz keeps
up); H.264 is decoded by OpenH264 (BSD-2-Clause), built into Kagaz from
its source (with `nasm` on the building computer, or named by `NASM`,
its fast routines are built in; without, it works, slower). A computer whose screen comes out wrong that way can be set
to the older picture on its page. VNC is spoken by Kagaz itself, and protects nothing by
itself, so Kagaz says "not encrypted on this network" unless the session
travels through Tailscale.

A Windows computer shared with Kagaz can also be reached **from anywhere**
(This computer › Port and networks, off until turned on), with no server
in between and nothing of it open to the internet at large: a door of its
own on UDP answers only knocks sealed with a paired device's secret and
says nothing to anything else; behind it an encrypted connection with the
certificate pinned at pairing carries the session to the computer, where
the PIN and the question apply as at home. The router is asked to let the
door in where it takes such a request; the computer's addresses reach its
paired devices on every connection and through BitTorrent's address book,
sealed so that only each device finds and reads its own; where neither
side can be reached, the two meet halfway. A device shows it as one more
way in, From afar, tried when nothing nearby answers.

`remote open` starts the Kagaz window on the device's screen. `remote
try` opens a session and tells it in numbers, a line a second (how often
the picture came, how much travelled, the delay), without showing or
keeping any picture. `remote clip` sends text to the device's clipboard
(over Remote Desktop text is handed over when something is pasted there,
so the command stays connected for half a minute). In the window,
Send files goes the way chosen for the device: by default Windows there
asks where to save them (Kagaz shows the files as a drive, `\\tsclient\Kagaz`,
and starts Windows' own folder chooser and copy from its Run box); or
their folder opens there; or over SSH into a folder there; or by the
clipboard as below. Files dragged from this computer onto the window
are dropped there as a real Windows drop, wherever they are let go: a
folder, the desktop, a program or a page's upload box (Kagaz's helper
there holds the drag; it starts from Windows' Run box once a session,
or by itself where "Files from Kagaz over Remote Desktop" is turned on
in Kagaz's Share page on that computer). A folder of this computer can be shared with a
device as a drive, both ways. `remote send` sends
files over Remote Desktop, by the computer's clipboard: Kagaz says which
files there are (their names and sizes, never where they are kept), and
the computer reads them when they are pasted there, into whichever folder
you paste. That takes someone to paste, so the command opens the window
on the computer's screen with the files on offer; `--here` keeps it in
the terminal instead, for a computer that someone sits at. VNC carries no
files (`remote copy` does, where the device runs an SSH server). `remote
pattern` serves a moving test card over VNC, to try the viewer without a
real screen. A session in the terminal plays no sound: the computer's
sound is for the window. By the clipboard, whole folders are refused
(through the drive they go whole); there are no monitors to choose from, as the computer makes
one screen for the viewer. `remote try` ends by saying how the picture
came (which codecs, how many frames) and tells each second how much work
decoding it was. Both kinds of session are checked against test servers
that show a generated test card (for Remote Desktop,
`tools/rdp-test-server`, which the tests start once it is built: `cargo
build --manifest-path tools/rdp-test-server/Cargo.toml`; with `--h264` it
sends the card as H.264, with `--sound` a made tone; no sound is played
in the tests, what arrives is counted), not yet against
a real computer or phone. The list lives in `~/.config/kagaz/remote.toml`;
passwords are never in it. Plan:
[docs/remote-connection.md](docs/remote-connection.md).

```
kagaz tvs
kagaz tv "Living room" mirror
kagaz tv "Living room" mirror --window
kagaz tv "Living room" extend
kagaz tv "Living room" volume -5
kagaz tv "Living room" pair
kagaz tv "Living room" press home down ok
```

This computer's screen on a TV, with nothing to install on the TV. `tvs`
lists the TVs nearby and the ways each one answers. `mirror` shows the
screen, or one window, and picks the route itself: Miracast over the
network, Google Cast, or Wi-Fi Direct for a TV on no network (from Linux);
`--via` chooses. `mirror --pattern` sends a test picture instead of the
screen. `extend` makes the TV a second monitor (GNOME). `volume` tells how
loud the TV is, or sets it: 0 to 100, +5, -5, mute or unmute, on TVs with
Google Cast; what plays there goes on. `press` presses keys of the remote on
a Google TV or Android TV, after `pair` once, with the code the TV shows
(new, not yet confirmed on a real TV). The graphics chip
makes the picture where it can, up to 1080p at 60 pictures a second.
Seen on real TVs so far: from Ubuntu, an LG by Miracast and a Google TV by
Cast; from an Android phone, the LG by Cast. The Windows version is built
but not yet confirmed on a TV, and the Mac one is written but not yet built
or run. Notes: [docs/tv-displays.md](docs/tv-displays.md).

```
kagaz tapo login
kagaz cameras
```

Tapo cameras anywhere in the world, through your own TP-Link account and
TP-Link's relay, exactly as the Tapo app reaches them, but shown the way
you want: sign in once in the window's **Security cameras** page (or
`kagaz tapo login`; email code supported), and it shows every camera on
the account side by side,
any number, tap to enlarge, on the desktop and on a phone alike. The
window plays the video itself: Kagaz takes the relay's stream apart into
pictures and sound and the page decodes them with the browser's own
decoder, so no helper program is needed. (`kagaz cameras` and the
desktop's fallback modes still use the go2rtc engine, downloaded and
checksum-verified on first use, never bundled.) `kagaz tapo record
<camera> --seconds 10` saves raw video to prove the path. No Tapo Care
subscription is needed; only your own cameras are reachable.

```
kagaz tapo recordings <camera> --date 2026-10-06
kagaz tapo download <camera> --from "2026-10-06 10:00" --to +10
```

What is on a camera's SD card, and saving some of it: `recordings` lists
the card, the days with footage and one day's clips (times on the camera's
own clock); `download` saves a span as MP4 with sound (AAC, through a
checksum-pinned ffmpeg fetched once; or raw MPEG-TS with `--ts`), as fast as
the camera sends it. In the window, switch
"Live" to "Playback": pick a day and a time and press "Play all", or click a
camera's timeline, and every camera shows the same moment from its card;
the bar above the grid moves all of them together, and a slider sets the
speed (0.25x to 8x);
"Download…" under a camera saves a span. The speaker badge on a tile plays
that camera's sound (Kagaz decodes the camera's G.711 itself; no extra
needed). A Tapo camera on the same network as the computer is viewed
straight from the camera, as the app does on the same Wi-Fi, when the
account password is kept in the private session file (`kagaz tapo login
--no-local` to never keep it); the rest goes through the relay. Cameras can
be arranged into
groups ("rooms"): "Rearrange", "Add group", drag cameras between groups,
collapse a group, "View" one alone, play one group from a chosen time. The
layout is kept in `~/.config/kagaz/cameras.toml`.

`scripts/install-desktop-entry.sh` puts a build from this checkout in the
Linux app list and dock with Kagaz's icon (`--remove` takes it out).

The desktop window (`cargo run -p kagaz-desktop`) shows the same devices,
the same plain-words explanation and the same scan options; on Linux it
needs the webkit2gtk and gtk3 development packages to build. On a Mac,
install `cmake` first (`brew install cmake`): the sound codec (Opus) is
built with it, for `kagaz-cli` too.

## The app

The window opens on **Home**: the devices set up on this computer or
phone, grouped by kind (doorbell, security cameras, printers and
scanners, ceiling fans, lights, TVs), each kind collapsed until you tap it. **Add a device** starts
from the kind of device, then its brand: brands Kagaz works with show in
colour, the ones planned show greyed as "coming soon" (cameras such as
DSLRs, robot vacuums, fridges, washing machines and air conditioners
are listed the same way). Each kind of device keeps its own settings on
its page, behind its gear: the doorbell's hold the ring sounds (calm tones
Kagaz makes itself, or your own songs), first for every doorbell, then
each brand's own (OneTouch: ringing here, door stations, family, one
device; stations on this network). The app's **Settings** holds what
applies to the whole app: the accounts Kagaz is signed in to, and about.

On **Printers & scanners**, **Add** keeps a printer the search found in
**My printers**. Kagaz remembers how to reach it, so it is listed at once
the next time, with how it is: Ready, Printing, Needs attention (in the
printer's own words, such as "out of paper") or Offline. A search still
runs alongside, lists new printers under **Found nearby**, and catches a
printer that the router has given a new address.

A scan shows first, then you save it: press **Scan**, look the page over,
use the tools on it, then **Save…** (PDF, JPEG or PNG, under the size
chosen). A scan under way can be stopped with **Cancel scan**: the scanner
is told to stop.

Scan and Copy can also take **both sides of an ID card or a passport page
on one page**, as a printer's 2-in-1 ID copy does, for any scanner Kagaz
reaches, including ones whose panel offers ID copy only for copying. Put the
card face down in the half of the glass by its corner mark and scan the
front; turn it over in the same place and scan the back. The page has the
front's half above the back's, each just where it lay; Scan saves it, Copy
prints it at real size.

The same three **tools** work on every scan, every ID page, and any PDF,
JPEG or PNG on this device from the **Tools** page (no printer needed; the
original stays as it was):

- **Tidy**: **Clean background** turns the lid's grey white; **Find the
  card** puts a frame around each card (one per half of an ID page), as
  Adobe Scan does. Drag a frame's corners onto the card, a tilted one too,
  and a side's middle to bend it for a page that bows; corners are rounded
  as a card's are, and outside the frames turns white. Remove a frame for a
  one-sided ID.
- **Crop**: a frame around what to keep (a photo, a signature), then just
  that area at its real size, enlarged to fill the page without
  stretching, or the whole page with the rest white.
- **Compress**: under 200 KB to 5 MB, as PDF, JPEG or PNG; it says the size.

Undo goes back one tool, Start over to the page as it came. Nothing is
stretched by Tidy or plain Crop, so a card or signature keeps its real size.
The tools are written once (kagaz-core `tools`, the window's `bench.js`), so
a new source, such as a camera, only adds a button.

On **Fans**, the fans you added show at once, by room, each with
how it was last seen; a look around runs alongside and the ones within
reach get their controls: Turn on and off, the speed, the light (on fans
that have one), Sleep and a timer. A timer shows as a countdown on the
card and on Home; when it ends, Kagaz asks the fan how it is. A fan that does not answer stays listed
as out of reach rather than vanishing. **Found nearby** lists the fans
within reach that are not added yet; **Add** asks for a name and a room.
**Rearrange** makes, renames and removes rooms, and moves fans between
them; the fan's own menu does the same for one fan. Rooms and names live
in `~/.config/kagaz/fans.toml`, shared with the command line. On a phone
the page uses the phone's own Bluetooth: the first look asks for Nearby
devices (location before Android 12), and to turn Bluetooth on if it is
off.

On **Computers & phones**, the computers and phones you added each say
how they are reached now and how fast ("Within reach: local network,
12 ms") or why not; **Found nearby** lists what on this network shows its
screen and the devices in your Tailscale that are not added yet. **Add**
takes one of those or an address, asks the device what it speaks, and
opens its page: every way to reach it with how each does, more addresses,
"It also shares its hotspot" for a phone, what it is and who signs in.
**Connect** turns the window into the device's screen, over Remote Desktop
or VNC: the mouse, the wheel and the keys go there, and the bar shows how
the session travels and its delay, with tools to send keys such as Ctrl +
Alt + Del and for full screen. That bar is Kagaz's green while a device's
screen shows, so that it is told apart from the device's own screen under
it. If another page comes on screen meanwhile (a call at the door), the
session goes on and Computers leads back to it. A Remote Desktop computer draws its screen
at the window's size and again when the window changes (or at a fixed
size, scaled, if you choose that on its page); it asks who signs in, and
if it ever shows another certificate than the one remembered, Kagaz stops
and asks before signing in. Text copied on either side is on the other's
clipboard, in any script, and over Remote Desktop so is a picture (a
screenshot, an image out of a page): one copied on the computer is on
this clipboard at once; one copied here goes over when it is pasted
there. Over VNC the picture can be made sharper or
smoother (by itself unless you choose). "Keep left click on the left" is for a device
whose mouse buttons are swapped. With **Remember** the password is kept in
the system's password store (never in Kagaz's own files) and used from
then on; the device's page turns that off and forgets it. **Send files**
(Remote Desktop) puts the files you choose on the computer's clipboard:
paste there, in any folder, and they are copied over, with a note here of
how far each has got. A Remote Desktop computer's **sound** plays here
instead of there (through this system's own sound; turned off for a
computer on its page): the speaker button turns it off for the moment,
and it waits by itself while another page of Kagaz shows, so that a call
at the door is not talked over. On a fast link Kagaz takes only the
full sound (plain, stereo), where the computer would else send its
thinnest; on a slower one the computer is asked to suit its sound to the
link as it goes. Kagaz keeps only as much sound ready as the way it
arrives needs (some computers send half a second at a time), so that it
plays without gaps and little later than the link makes it. Esc, the
mouse's back and forward buttons and the lock keys belong to the device
while its screen has the focus: full screen is the window's own (a
page's would end with Esc), and Caps Lock and Num Lock there follow
this keyboard.

**This computer's own keys** (Print Screen, the Windows key, Alt + Tab,
Ctrl + Alt + Del and the like) go to one side only, never both, and
which is your choice for each device, on its page under Keyboard or in
the viewer's key menu: to the device **in full screen only** (the
default: nothing of this computer shows then), **whenever the session's
window is active and the pointer is inside it**, or **never**. The first time, this
computer asks whether Kagaz may have its keys (on GNOME, Super + Esc
takes them back at any moment). **Ctrl + Esc** leaves full screen.
On a computer **each session has a window of its own**, named after its
device, so several run at once and Kagaz's main window stays free for a
call at the door, the cameras or another Connect. A device with a window
says so in the list, and its button brings that window to the front;
Connect on its page asks before opening another (most Windows computers
give an account one screen, so the window already open would lose it;
Kagaz connects all the same if you say so). Closing a session's window
ends that session, after a question. Closing the main window ends them
all after one question, or, if you choose so behind the gear of
Computers & phones, leaves the session windows open (the house button in
a session's bar brings the main window back). A call at the door shows
in the session's window too, with Answer and Decline, unless turned off
there. A **pinch** on the
touchpad zooms what is under the pointer on the device (it goes there as
Ctrl + wheel, as Windows makes of a pinch itself), not Kagaz's own page.

On **TVs & displays**, the TVs you added show at once, and **Mirror** puts
this computer's or phone's screen on one. **Add** takes a TV found nearby,
or its address where the network keeps TVs from being found; a nickname
can stand in for the TV's own name. A TV with Google Cast has its **volume**
under its card: mute, quieter, louder and a slider, mirroring or not. A Google
TV or Android TV has a **Remote** there too, paired once by a code on the TV:
arrows, Back, Home, input, play keys, power, typing and apps, with the arrow
keys and Enter on a computer.
**Every session starts hidden**: the TV shows frosted glass, with no detail of the screen in it, and the sound
stays here until you show it. The screen and the sound each have a switch
of their own, so the sound can play on the TV while the screen stays
hidden. The same switches are in the tray and on keyboard shortcuts on a
computer (Ctrl + Alt + H for everything, Ctrl + Alt + S for the sound), and
in the notification, the quick panel and a floating button on a phone. The
sound needs a TV with Google Cast; Miracast carries only the picture for
now. An app may forbid its sound or picture to others (Spotify's sound on
Android, films in some streaming services); that is the app's choice. An
iPhone uses its own Screen Mirroring, which Kagaz only points to. A
computer can also be the screen that phones and computers with Kagaz show
theirs on: off until you turn it on, and it asks about each one (built,
not yet tried on real devices).

On **Lights**, each light has its switch and brightness, and a room with
several has one switch for all; tap a light for warm to cool white, colours,
its name and room. **Connect** brings all of an account's lights at once:
type the user code the lights' own app shows, and scan the code Kagaz shows
with that app. Kagaz takes the names, rooms and keys, signs out again, and
from then on talks to the lights on your own Wi-Fi. Your own Tuya developer
project or a light's own key work as well. **Connect** is on the page whether
or not a light is found, so you can sign in from any network. To switch a
light you are on its Wi-Fi, or its Wipro account stays signed in: then Kagaz
goes through Wipro when you are away, and the light says so. A new Wipro light
can be put on your Wi-Fi from Kagaz too, on a computer (not yet tried on a real
light). The lights stay in their app and in Alexa.

A light's sheet also has **Schedules**: turn it, or its whole room, on or off
and set its shade at a time of day, or at sunrise or sunset with an offset, on
the weekdays you choose. Sunrise and sunset come from a place you give once
(latitude and longitude, kept on this device only; no location permission).
Schedules run while Kagaz is open, on the lights' Wi-Fi or through their
signed-in Wipro account: there is no always-on server.

**Modes**, at the top of the page, are looks with a name: Night, Day, Party, or
your own. Each has its lights, a brightness, and a white, a colour, or several
colours the lights slowly move through by themselves. One tap turns a mode on,
another puts the lights back as they were.

**Daylight**, at the top of the page on a computer, lets the lights you choose
follow the sun: soft at sunrise, cool and bright at noon, warm by sunset, then
dimmer until your bedtime and a faint amber through the night. They can come on
by themselves at sunrise. A light you change yourself keeps that until the next
sunrise or for an hour, as you choose. It needs Kagaz open on a computer that
is awake, on the lights' Wi-Fi or with their Wipro account signed in.

**Music**, at the top of the page on Linux and Android, moves the lights you
choose with the sound: what the computer or phone plays, or what its microphone
hears. Either all
together (colour by pitch, brightness by loudness) or taking turns at bass,
mids and treble, or **Random**, hopping between ten colours with every change in
loudness. Kagaz finds the beat and changes the lights on it. The mood sets the colours and the pace: **Relaxed** (warm and
slow), **Party**, or **Rave** (strong and fast; its warning about seizures is
meant). Sliders set how much they follow the beat, how often colours change and
how softly they fade. **Seizure safety** is on until you switch it off: it keeps
any light from flashing more than twice a second. Each room can have its own mood while the others stay as they are. Stop
puts each light back as it was; the sound is only listened to, never kept or
sent. Lights that are not on this network follow through their Wipro account,
more slowly: every second or two. On a phone Android asks before Kagaz may hear what the phone
plays, and some apps do not let it; the microphone works with everything.

Not tried yet: the scan with a brand's own app, which may refuse it with
"please use the designated app" (Tuya Smart and Smart Life accept the code),
and controlling a real light. More: [docs/lights.md](docs/lights.md). Home, places and rooms:
[docs/home.md](docs/home.md).

**Private sharing** (Ubuntu 26.04, GNOME 50) shares the screen without the
apps you choose: present from a laptop while the chat stays on it. One list
has two buttons for each app:

- **Screen**: in the picture, or hidden. In a hidden app's place is what
  lies behind it, or frosted glass with nothing of the app in it.
- **Sound**: heard by the others, or on this computer only. Every app's sound
  stays here until you turn it on. With the screen off for all apps only the
  sound goes: music on the TV while you work.

It goes to a TV on the network, to a second screen on a cable, or into an
online meeting, where you share the window "Kagaz shared screen", not the
whole screen. For the sound, choose "Kagaz microphone" there: it carries your
voice and the apps you chose, with the speakers' sound taken out, and **Mute
my voice** leaves only the apps. Of TVs, only those with Google Cast take
sound; a screen on a cable gets none yet. Kagaz lets in
only what it knows belongs to an app you share, so a window or a sound it
cannot place stays here, as do notifications and the dock. It is off each
time Kagaz starts, and ends when the screen locks. **Set up** adds a small
extension to GNOME, and you sign out and in once. Its limits: a browser
counts as one app with all its tabs, and one with the meeting in it cannot
share its other tabs' sound; meeting apps take music for noise until a
setting of theirs is changed (the page says which). Tried in test desktops and against a
stand-in TV, where nothing of a hidden app came through; not yet confirmed
on a real TV or in a real meeting. How it works, and every check:
[docs/private-sharing.md](docs/private-sharing.md).

Each page keeps its place: leave a printer's page with a scan under way
for the cameras, and coming back finds the scan where it was. Camera
pictures play only while their page is chosen (on a phone, also only
while Kagaz is on screen), sparing the connection; downloads carry on.
A kind of device has one name everywhere (Security cameras, Fans, Air
purifiers…). Settings lists each kind you have, by name, and a row opens
that kind's own settings. Wide windows have a sidebar; phones a bottom
bar. The sidebar lists
Home, then only the kinds of device you have added, by name, with **Add
a device** at their end (every kind Kagaz knows is behind it), and Tools
and Settings at its foot (and Private sharing, where it works); a long list
of kinds scrolls between the two.
A narrower window shows the same as icons. A phone's bar stays Home,
Tools and Settings, and Home lists your kinds by name.

On a phone, Kagaz keeps listening for doorbell calls after you close it,
with a small "Ready for doorbell calls" notification; some phones stop
background apps to save battery, so allow Kagaz to run in the background
there.

A ring (from OneTouch or from a door station on your network) shows as a
call's notification, as in WhatsApp, also when Kagaz's window is closed: **Decline** stops
the ring on this device (the others ring on), **Answer** opens Kagaz and
picks up, and tapping the card opens the ring without answering. A volume
key quiets the ring. The doorbell's settings choose, for each device, what
a ring does: **Notification and ring sound** (the default), or **Silent
notification** (on a computer: a notification that opens the call when
clicked, no chime, no window jumping forward); on a phone, **Vibrate**
goes with either. During a call on a phone, Home (or Back with nowhere
left to go in Kagaz) shrinks the call into a small floating window, as
WhatsApp's calls do, with Hang up on it; tap it to come back to the call.

## OneTouch doorbell accounts

In the app, open **Doorbell → Sign in**. Select **OneTouch Smart Cloud**
for migrated accounts, or **OTIPVDP (legacy)** for an older account. After
sign-in, each device of the account is one card: tap it and its live view
plays inside it, with a **Call** button under the picture. Live view is
picture only (the relay sends no sound for it); a call brings the door's
sound, your microphone and **Open door**. Wide pictures fill the width with
their controls along the bottom, tall ones fill the height with their
controls down the side, and full screen turns a wide picture on its side on
an upright phone. **Ring me here** makes this device ring when someone calls
the account. **Recordings & snapshots** shows cloud history. Local intercom
calls continue to work separately.
Enable **Remember sign-in securely** to keep the login in your password
store (the desktop's vault, or the Android Keystore on a phone). OneTouch
allows one session per account, so Kagaz signs in again only when you open
the Doorbell pane; ringing works without that. Sign out keeps the saved
login; **Forget saved sign-in** removes it. Give each person in the home
their own login (OneTouch's family accounts, up to ten): then nobody signs
anyone else out, each is listed under the doorbell's devices with a Call
button. The doorbell's **History** tab shows the visitors (with the
station's picture of them) and the calls, by day, with filters for
visitors, calls, missed calls and stations on this network.

The integration builds and passes protocol/UI checks; authenticated playback
still needs verification with a real account. See [protocol notes and limits](docs/onetouch.md).

## Roadmap

- **M1 Find and explain.** Discover printers and scanners on the network and
  USB (mDNS/DNS-SD, WS-Discovery, SNMP, IPP-USB); show model, address,
  protocols, and what this OS can do with the device right now. CLI first,
  then the window.
- **M2 Driverless scan.** Scan over eSCL and WSD (glass and feeder, preview,
  PDF/JPEG/PNG), identical on all OSes. WSD done; eSCL written, awaiting a
  device to verify it on.
- **M3 Driverless print.** Print over IPP, with job and supplies status.
  Done for IPP Everywhere (PWG Raster) printers; AirPrint-only (URF) printers next.
- **M4 Driver finder.** The `drivers/` database and the consent-based
  vendor-installer flow, starting with Brother on Linux (which is where this
  project was born). Database, Brother lookup, plan and install flow done;
  Windows and macOS entries to come.
- **M5 Extras, all optional downloads.** OCR to searchable PDF (Tesseract),
  the printer's Scan-button listener (cross-vendor push scan), smart filing
  with on-device models, print queue and supplies view.
- **M6 Module host.** Move the printer/scanner support into the first
  WebAssembly module; the base app becomes device-agnostic.
  > *Update, 2026-10-21:* kept as written, but no longer the next step.
  > The three classes shipped so far (printers and scanners, Tapo cameras,
  > doorbells) all needed things a sandbox cannot do on its own: multicast
  > and SIP, sound and video decoding, raster rendering, the OS password
  > vault, notifications, a foreground service on Android. A module runtime
  > would add megabytes and a serialisation boundary without making any of
  > that faster or safer. New classes stay native in kagaz-core, split by
  > Cargo features if binary size ever matters. The sandbox is for M8,
  > where code nobody has reviewed must run.
- **M7 More device classes, each its own module.** Robot vacuums (starting
  with devices on the Tuya/SmartLife platform), IP cameras and doorbells
  (ONVIF, RTSP), and onward as contributors bring devices. Tapo cameras over
  the TP-Link cloud are in (pulled forward by need); local ONVIF/RTSP cameras
  next.
  > *Update, 2026-10-21:* the next two classes are **TVs** and **ceiling
  > fans**, before robot vacuums and local ONVIF cameras.
  >
  > **TVs, LG webOS first.** The pains to solve: a remote on the laptop or
  > phone, and sending the screen or a file to the TV. Discovery is mDNS
  > plus a probe of the webOS control ports: a 2024 webOS TV on the test
  > network answered no SSDP search at all, which most webOS libraries rely
  > on. Pairing goes through the TV's own on-screen prompt, the way its
  > app does. Order: pair and remote (keys, text entry, volume, input,
  > launch an app, turn on by Wake-on-LAN), then casting (a file or page
  > from this computer; mirroring last, it is the hardest). Other brands
  > follow by protocol family: Android TV / Google TV (one pairing
  > protocol covers Xiaomi, TCL, Sony, OnePlus and some Hisense and
  > Philips), Samsung Tizen, Roku, Sony Bravia, Hisense VIDAA.
  > *Update, 2026-12-25:* mirroring came first after all, and is in, with
  > sound over Google Cast, for TVs of any brand that take Miracast or
  > Cast. Sending files and the remote come next.
  > *Update, 2026-12-27:* a TV's volume is in, over Google Cast, and a
  > remote for Google TV and Android TV.
  >
  > **Ceiling fans, Atomberg first** (Bluetooth route in since 2026-10-21:
  > find, remember by room and name, control; Wi-Fi written, unverified).
  > Most fans have no network at all;
  > Kagaz will say so honestly, and whether a bridge (Bond, Broadlink, an
  > RF dongle) is ever acceptable is left open. Atomberg fans advertise
  > over Bluetooth LE even before they are put on Wi-Fi, and three on the
  > test home were reachable that way and not on the network, so the
  > first route is Bluetooth from a laptop or phone (no hub, no account).
  > Wi-Fi comes second: the community-documented local protocol (state
  > broadcast over UDP, JSON commands with a direct reply; unofficial and
  > may change with firmware) and, if needed, Atomberg's cloud API with
  > the key from their developer portal. Verbs: on and off, speed, light,
  > timer, sleep. This is the first class where a home-automation hub has
  > more to offer than Kagaz; Kagaz's part is the vendor-app replacement,
  > not rules.
- **Print from anywhere.** Send a document to your own printer at home
  from a phone or laptop elsewhere, through a Kagaz device on the printer's
  network that you set up for it; no vendor cloud.
- **Computers & phones.** View and control your own computers and phones
  from each other.
  > *Added 2026-11-16:* plan in [docs/remote-connection.md](docs/remote-connection.md).
  > First a viewer for RDP and VNC in the desktop window that tries every
  > known path to a device at once (home network, Tailscale, a phone's
  > hotspot); then the viewer on the phone, Wake-on-LAN, adb and SFTP;
  > then Kagaz on both ends with pairing and its own session, hosts on
  > Linux, Windows and Android, and a self-hostable relay last.
- **M8 AI assistant module.** Configurable model backends (local servers,
  OpenRouter, OpenAI-compatible and Anthropic endpoints, the Claude Agent SDK
  as the agent runtime), used to draft, test and package a module for a
  device that has none.

## Contributing

Issues and pull requests are welcome; see [CONTRIBUTING.md](CONTRIBUTING.md).
The driver database in `drivers/` is the easiest place to help: one file per
model, pointing at the vendor's official downloads.

## License

Kagaz is source-available under the [Kagaz License 1.2.0](LICENSE) (KGZ-1.2.0: the Kagaz Additional Terms with the PolyForm Strict License 1.0.0). It is not open source.

- **Use:** anyone may use the official releases, or the code from this repository built without changes, for any purpose, at home or at work, free of charge.
- **Contribute:** anyone may read the code, check it, and send changes back to this repository, under the [CLA](CLA.md).
- **Not allowed without written permission:** passing on Kagaz or any build of it, changed or not; forks or other works based on it (except contributions here); copying its code into other software; translating or porting it to another language; giving its code to an AI agent or model to rewrite Kagaz, even "from scratch"; using its code to train or fine-tune AI models, or in datasets for that; and making money from it. (Using AI to read, check or contribute to the code is fine. A rewrite by someone who never worked from this code is outside these terms.)

To ask for permission, open an issue.
