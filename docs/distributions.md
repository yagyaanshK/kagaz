# Local app distributions

Distributions stay under the git-ignored `dist/` directory. Nothing in this
workflow publishes to GitHub, creates tags or starts Actions.

Every new executable includes its app version in the filename, for example
`kagaz-desktop-windows-x64-1.0.0.exe`. The app's embedded version and Windows
file properties use the same version. Start at **1.0.0**; a later fix uses
**1.0.1**, keeping the earlier EXE. The earlier date-based candidate is retained
as an archive, but new distributions use these explicit versions.
The connection-mode feature advances the desktop app to **1.1.0**; its
Ubuntu Remote Login handoff is still an explicitly documented limitation.
The remote-screen refresh control advances the desktop app to **1.2.0**.
**1.2.1** distinguishes network timing from estimated input-to-screen timing
and displays durations of 100 ms or more in seconds.
**1.3.0** adds the opt-in experimental Android Tailscale device-list reader;
the phone's Accessibility grant and actual device validation remain explicit.
**1.3.1** opens the public Android Accessibility settings screen for reader
setup; some Android versions restrict the direct per-service shortcut.
**1.3.2** reduces the Android remote-session bars: the header is 48 CSS px
and the six labelled tools fit a single compact row with 48 CSS px touch
targets. It preserves the phone's system insets and the ordinary navigation.
**1.3.3** corrects nearby operating-system identification: shared SMB/NetBIOS
services do not establish Windows, Mac identifiers include modern models,
and uncertain labels explicitly say **Likely …** with the evidence available.
It also distinguishes iPhone/iPad and Android phone/tablet model clues,
uses mobile network names, and stops labelling anonymous private addresses
as phones.
The Add-computer page also gains Reload for its network and Tailscale lists,
preserving the form while it searches.
**1.3.4** connects a remote session again after a sleep only once this
computer is on a network, up to six times, and logs why each try failed;
the timing chip in the session's bar keeps its width. `kagaz-share` for
Windows takes the app's version from here on (it said 0.1.0 before). Kagaz
finds it beside itself as `kagaz-share.exe`: rename the versioned copy to that.
**1.3.5** finds TVs on networks that do not pass announcements on, adds a TV
by its address, writes TV searches and sessions in Kagaz's log, and goes on
with the processor's encoder when the graphics chip's stops.
**1.3.6** gives a TV a nickname, mutes Mirror on a TV that is not found, and
puts a switch beside each shortcut for the screen and the sound.
**1.3.7** keeps the sound on the TV whole while the screen is hidden: it no
longer waits for pictures, and hidden pictures no longer take half a second.
**1.4.0** adds **Private sharing** on GNOME: a copy of the screen without the
apps you choose, for a meeting, a TV or a second screen
([private-sharing.md](private-sharing.md)). Regular mirroring is unchanged.
**1.5.0** adds sound to it: each app has a button for the picture and one for
the sound, so a TV plays the presentation and not the chat, or music alone
with no picture at all.
**1.6.0** adds it to online meetings: a "Kagaz microphone" to choose there,
with the person's voice and the chosen apps.
**1.12.0** was a first Music for Lights, withdrawn: its colours were too strong
and fast. **1.12.1** adds **Music** to Lights on Linux, lights that move
with the sound in three moods, one for each room, each within bounds
([lights.md](lights.md)), and **Daylight**, lights that follow the sun. It also tries a light's connection a second time, as
many lights drop the first one.
**1.13.0** lets each room choose the colours and the brightness music gives its
lights, shows the day on the Daylight card, and signs in to a Wipro account
from the Lights screen.
**1.14.0** adds **Theatre** to Lights: lights that take on the colours of a
film playing on this computer's screen.
**1.15.0** keeps several Wipro accounts signed in at once, with the lights
grouped under each; signing out of one folds its lights away.
**1.16.0** controls lights that are not on this network through their Wipro
account, while it is signed in.
**1.17.0** sets up a new Wipro light without the Wipro app, and has schedules
and Daylight reach lights through their account too.
**1.18.0** carries what the Wipro sign-in needs, so it works from the app alone,
brings that sign-in to Android, keeps a removed light removed, and has Home by
room ([home.md](home.md)).
**1.19.0** brings Music to Android, with the microphone or the phone's own sound,
and has lights answer the music sooner on every device.
**1.20.0** adds Alexa as an additional Ubuntu Lights connection: browser
sign-in, OS-vault session persistence, switches and brightness using existing
Alexa-linked bulbs, without changing their original pairings. The Ubuntu
build carries its Alexa helper; Windows and Android support come later.
The separate browser prototype's on/off and brightness have been physically
verified; the integrated build remains a candidate until tested in Kagaz.
**1.21.0** has modes, Music that keeps to the beat with a safety switch, and
Music and Theatre through the account. A light's last direct reading outlasts
Wipro's old list on another network, a moving mode gives a light its own scene
back, and the Alexa account shows what its routines do.
A new build is a **candidate**, even when its
compile and local tests pass. Only a successful device check can make it
**confirmed working**, independently for each artifact/platform.

```text
dist/
  kagaz-desktop-windows-x64-1.0.0.exe current test candidate
  channels.json                     candidate and working version per artifact
  versions/
    legacy-.../                     preserved older distributions, unverified
    1.0.0/
      manifest.json                 checksums, sizes, source revision and status
      kagaz-desktop-windows-x64-1.0.0.exe
  last-working/
    kagaz-desktop-windows-x64-1.0.0.exe  only after explicit confirmation
```

The archive contains exact copies of artifacts, not screenshots, accounts,
logs, databases or source transcripts. Older artifacts can contain legacy
build metadata: preserving them locally does not approve redistribution.
Review source changes and artifact contents for private information before
activating or sharing any replacement. In particular, use neutral package
authors and remap local paths when compiling. Do not put private values into
build identifiers, artifact filenames or manifests.

A direct Cargo release build must enable `--features custom-protocol`, as
`cargo tauri build` does. This selects Tauri's production asset handling.
Without it, an optimized executable still carries the development context,
including the local configuration directory; compiler path remapping alone
does not remove that literal. Inspect the final executable before activation.

Use Python 3.11 or later for the maintenance script. The app itself does not
need Python. From the project root:

```sh
# Preserve existing flat distributions without asserting that they work.
python3 scripts/dist-versions.py snapshot

# Record an audited build. The path is read, but never recorded in the manifest.
python3 scripts/dist-versions.py stage 1.0.0 \
  --file kagaz-desktop-windows-x64-1.0.0.exe=path/to/kagaz-desktop.exe

# Make this the flat EXE to try. The previous copy is archived first.
python3 scripts/dist-versions.py activate 1.0.0

# Only after the user confirms it works on Windows:
python3 scripts/dist-versions.py confirm 1.0.0

# Another platform's build of a version already archived; nothing there is
# replaced. --only then activates, confirms or rejects that one alone.
python3 scripts/dist-versions.py add 1.0.0 \
  --file kagaz-android-arm64-1.0.0.apk=path/to/app.apk
python3 scripts/dist-versions.py activate 1.0.0 --only kagaz-android-arm64-1.0.0.apk

# If it fails instead, leave last-working unchanged:
python3 scripts/dist-versions.py reject 1.0.0
python3 scripts/dist-versions.py list
```

After every full Linux build, the computer's own app icon moves to it too.
Give the script a copy of the build that later builds do not replace:

```sh
scripts/install-desktop-entry.sh path/to/1.0.0/kagaz-desktop
```

Settings that belong to one computer (`KAGAZ_...` lines) go in
`~/.config/kagaz/launch.env`, which the icon reads and the script never
touches.

An archive version cannot be overwritten. Use the next build identifier for
a rebuild. Every activation and confirmation verifies the recorded SHA-256
checksums. Rollback can select an older verified version with `activate`;
it does not remove later archives. Keep `dist/` when moving the project:
Git does not back it up.

Channels group versioned filenames by app/platform, so testing Windows
1.0.1 does not replace the confirmed-working Windows 1.0.0 or any other app.

Regression checks: `python3 -B -m unittest discover -s scripts/tests`.

## Fast or full build

Two ways to build the app, and the owner is asked which one before every
build that is to be run or installed; neither is assumed:

- **Full** (`--release`): the whole app optimised as one piece. Smaller and
  faster; its last step runs on one core for several minutes. For anything
  staged under `dist/` or kept.
- **Fast** (`--profile trial`): skips that step. For trying a change out. Its
  output is in the build folder's `trial/`; the first one compiles every
  library once. Never staged under `dist/`.

## Windows startup correction (2026-11-24)

The TV plugin registered the global-shortcut plugin inside its own setup
callback on Windows and macOS. Tauri initializes plugins while holding its
plugin-store mutex; registering another plugin tries to take that same lock.
Startup therefore hung before displaying the main window. The screenshot
reported by the user showed multiple unresponsive Kagaz processes.

The shortcut plugin now registers on the app builder, before initialization.
Startup errors also show a native Windows error dialog instead of only
panicking into an invisible console. A Windows device check is required
before promoting the corrected build to last-working.
