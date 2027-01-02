# Lights

Smart lights in Kagaz: how they are found, connected and controlled, what
has been seen working and what has not.

## Which lights

Wi-Fi lights on Tuya's platform, whatever brand is on the box: Wipro, Smart
Life, Tuya Smart and many more. They all speak one protocol on the home
network. Lights behind a hub (Zigbee, Bluetooth) are not covered; an account
that has them shows them as "of a kind Kagaz does not control yet".

## Finding them

A light says every few seconds that it is there, on UDP 6666, 6667 or 7000.
Kagaz listens while the Lights page or "On your network" looks, and at no
other time. That gives its address, its id and the version it speaks. It does
not give control: every light has a key of its own (`local_key`), which only
the account it was set up with knows.

## Connecting: three ways to the keys

1. **Smart Life or Tuya Smart scans a code.** The person types the user code
   from the app and account that already contain their lights (Me, Settings,
   Account and Security). Kagaz shows a code for that app to scan and confirm.
   This is Tuya's "device sharing" sign-in, the one Home Assistant uses.
   No password reaches Kagaz. It is not a general Wipro-account login.
2. **The person's own Tuya developer project**, with its Access ID and Access
   Secret. Kagaz tries Tuya's data centres until one knows it.
3. **A light's own key**, typed for one light.

With the first two Kagaz takes each light's name, room and key, and keeps
nothing of the account; after the first it signs out again. The keys are in
`light-keys.toml` beside Kagaz's other settings, readable only by this user,
and are never given to the app's own page. Names and rooms are in
`lights.toml`. A name changed in Kagaz stays when connecting again.

A light gets a new key when it is set up anew in its app. Kagaz then says
"Connect it again".

## Several accounts at once

A Wipro account can also stay signed in, with its email and password, and
there can be several. Kagaz brings each one's lights up to date when the
Lights page opens, every 15 minutes while it is open, and on Refresh now. An
account that fails is marked, and holds up neither the others nor its own
lights: they are controlled on the home network with the keys Kagaz has.

- **Where things are.** Passwords are only in the system's own password
  store, one entry for each account. `light-accounts.toml` has each account's
  email, the name given to it, and whether it is signed out. `lights.toml`
  has which account each light came from.
- **On the page** the lights are grouped by account once there is more than
  one, by room inside each. Lights brought in by a code or their own key are
  under "Added directly".
- **Signing out** forgets that account's password and folds its lights away
  at the end of the page. They still work there. Signing in again brings
  them back.
- **A light in two accounts** is listed once, under the one synced last.

## Away from home: through the account

At home nothing changes: Kagaz talks to a light directly. When a light does
not answer on this network and its Wipro account is signed in, Kagaz asks
Wipro's server how it is and has it pass changes on, as the Wipro app does.
The light then says "via Wipro".

- **What Wipro sees** is those looks and changes, as with its own app. While
  the Lights page is open and lights are not on this network, that is a look
  at the account about every 15 seconds. With the page closed, nothing.
- **At home** a light that is switched off at the wall does not answer
  either, so its account is asked too. If Wipro cannot reach it, it says
  "Offline". For a minute or two after it lost power Wipro may still take it
  for reachable.
- **Which account.** Each light goes through the one it came from. Lights of
  an account that is signed out, or added by a code or a key, work on their
  own network only and otherwise say "Not on this network".
- **What counts as how it is.** Lights do what they are told and do not always
  tell Wipro of it, whose list then shows an old state for minutes or hours (seen
  on real bulbs, 2027-01-02). Wipro says when it heard each value, so Kagaz keeps
  what it last told the light, and what the light last said itself on its own
  network, in `light-told.toml`, and takes Wipro's word only where that is newer. A change made in another app that the light did not tell
  Wipro of cannot be known this way.
  Asking the light to report, by an order with empty values as the app's own code
  has it, was accepted by Wipro and brought no report from a real bulb.
- **Sliders** send where they are let go, not every step on the way.
- **Schedules and Daylight** go this way too, so they switch lights at home
  while you are out, with the Lights page closed as well. Nothing is asked of
  Wipro for them unless a schedule comes due or Daylight is on; Daylight then
  looks at the account every five minutes while its lights are not here.
- **Music and Theatre** go this way too, for the lights that are not here. They
  then follow about every second, more seldom with many lights (a second for
  four, two for eight), all of an account at the same moment. A colour that
  hardly changed is not sent. Nobody says how much Wipro's server bears: when
  it refuses something, Kagaz halves the pace, down to one in 16 seconds or
  so, and does not sign in again for it. Every 20 seconds the light is looked
  for here, and from then on told directly. Not for lights reached through
  Alexa. Not yet watched on real lights.
- **The sign-in** stays in memory while Kagaz is open. If Wipro refuses it,
  Kagaz waits a minute before trying again, then longer each time.
- **Tried on real Wipro lights** from another network (2026-12-31): they
  showed "via Wipro" and the server took the changes. The calls: state from
  the account's device list (`cloudOnline`, `dataPointInfo.dps`), changes
  with `thing.m.device.dp.publish`.

The code is `lights/afar.rs`, over `lights/wipro.rs`.

## Builds that can sign in to Wipro

A Wipro account's requests have to be signed by the code of Wipro's own app.
That code is not in this source. A build for a computer carries it, with a
small Java to run it, when `KAGAZ_WIPRO_HELPER` names the packed file
(`apps/desktop/build.rs`); it adds about 60 MB. Kagaz unpacks it into its
cache (`extras/`) the first time an account is used, readable by this user
only. Without it everything else works, and signing in says that this copy
was built without it. Android's builds have the library in `jniLibs`, and
signing in to Wipro on a phone has been tried and works.

## Taking a light off the list

**Remove from Kagaz** forgets the light's key and leaves the light as it is.
One from an account stays off: syncs skip it. To have it back with its name
and room, open its account under **Accounts and lights**; removed lights are
listed there. Setting the light up again brings it back too.

## Setting up a new light

**Accounts and lights**, then **Set up a new light**, puts a Wipro light
that is new or was reset on your Wi-Fi and in an account that is signed in,
without the Wipro app. With several accounts Kagaz asks which one.

1. Switch the light off and on three times, until it blinks fast.
2. Type the Wi-Fi it is to use. Kagaz fills in the name of the one the
   computer is on (Linux and Windows).
3. Wait, for two minutes at most. Then give it a name and a room.

- **2.4 GHz only.** The lights do not hear 5 GHz. The computer may be on
  5 GHz or on a cable, as long as it is the same home network and the router
  passes broadcasts on to its 2.4 GHz side. A guest Wi-Fi often does not.
- **The Wi-Fi password** goes to the light over the air, and anyone near who
  listens in those seconds can read it. That is how these lights are made;
  their own app does the same. Kagaz does not keep the password.
- **A light of another account** has to be removed there first. Wipro then
  says so, and Kagaz shows it.
- **Only this way in.** A light that blinks slowly offers its own Wi-Fi
  instead; Kagaz does not do that way, nor over Bluetooth, yet.
- **On a phone** the Wipro sign-in works; setting up a new light this way
  has not been tried on a phone yet.
- **Not tried on a real light yet.** Tested with a pretend light that reads
  the message back, and a pretend server.

The code is `lights/pair`: `air.rs` writes the message as packet lengths and
multicast addresses, `mod.rs` calls the light while it asks the server who
came (`s.m.gw.token.create`, then `thing.m.device.list.token` every two
seconds).

**The sign-in uses Home Assistant's client id**, as Kagaz has none of its
own yet. Tuya could stop that at any time: new sign-ins would fail, lights
already connected would go on, as they need only their keys. A client id of
Kagaz's own has to be asked of Tuya.

A brand's own app may refuse the code ("use the designated app"). This was
observed with Wipro. Tuya Smart, Smart Life and branded apps have separate
account systems: using the same email in another app does not transfer the
account or its devices. See Tuya's [account-system explanation](https://support.tuya.com/en/help/_detail/K93eolrqjoiu7)
and the [Home Assistant integration prerequisites](https://www.home-assistant.io/integrations/tuya/).

Keeping a Wipro setup requires an authorization route accepted for that
account, a project already authorized for the devices, or device keys supplied
by the owner. A new developer project does not automatically grant access to
an OEM account. Moving a test bulb to Tuya Smart or Smart Life requires
pairing it there and changes its Wipro binding; routines and voice links may
need recreating. Kagaz does not reset or migrate bulbs automatically.

An account that lists lights but supplies no usable local keys produces an
access error, rather than "no lights". Partial imports report the number of
lights missing keys. Saving keys adds the lights; a successful local status
read is still needed to establish that they are reachable and controllable.

## Controlling them

One connection to TCP 6668 for each light, kept for 30 seconds after the last
order. Versions 3.3, 3.4 and 3.5 are written; from 3.4 each connection
agrees a key of its own. Data points: 20 on, 21 mode, 22 brightness, 23 warm
to cool, 24 colour; older lights use 1 to 5. While a slider is dragged one
order at a time goes out, and only the newest waits.

Alexa and the brand's app go on working. A change made there shows in Kagaz
within some seconds while the Lights page is open.

## Over Bluetooth

Some Tuya lights are **combo devices**: Bluetooth and Wi-Fi in one. They can
be found and driven over Bluetooth directly, without the home network — useful
when a light is in reach but off the Wi-Fi, or the network is down. A light
that is Bluetooth only for its first setup, and Wi-Fi for everything after,
cannot; the two look alike until a light is probed.

**Finding them over the air.** A combo light advertises with company id
`0x07D0` (Tuya), service UUID `0xA201`, the short name `TY`, and service data
of one `0x01` byte followed by the light's 16-character device id. Its
manufacturer data carries a protocol version, a few flags (among them whether
the light is already bound to an account) and an encrypted body. Kagaz's
Nearby devices page already lists these.

**The control channel.** A combo light that is connected over Bluetooth
exposes GATT service `0x1910` with two characteristics: `0x2b11`
(write / write-without-response) for orders in, and `0x2b10` (notify) for
status out. This is the same channel Tuya's own app uses.

**Discovery is not authorization.** Kagaz's current Bluetooth implementation
requires authorized device credentials before it can establish a control
session. Finding an advertisement or a GATT service does not establish that
access. This is an experimental second transport, not an account-connection
or onboarding implementation.

**Experimental Bluetooth credentials.** The implementation takes the key the same three ways it
already does for the network (a code the app scans, a developer project, or a
key typed for one light), and keeps it the same way (`light-keys.toml`). With
it in hand, the CLI can attempt a Bluetooth connection. This reuse of the
LAN key has not been validated against a real bulb; passing framing and
codec tests does not establish hardware compatibility. The desktop Lights
page still uses the LAN transport. The account also tells Kagaz what each light
advertises itself as over Bluetooth (its `uuid`, which is not a secret — a
combo light broadcasts it to all); that is how a listed light is matched to the
one heard over the air. The handshake is: ask the light about itself (sealed
with a key made from `local_key`), take the random number from its answer to
make the session key, pair, then send and read data points sealed with that.

The data points are the same as over Wi-Fi (20 on, 22 brightness, and so on);
only the transport and the sealing differ, so the same reading of a light and
the same working-out of a change serve both.

## Alexa on Ubuntu

**Connect with Alexa** on the Lights connection sheet uses the Amazon account
that already controls the lights. Select its marketplace (initially
`amazon.in`), enter the account email or phone number, and complete Amazon's
sign-in and verification in the browser. Return to Kagaz: the account's lights
appear on the ordinary Lights page, with switches and brightness sliders.
Their original app bindings are preserved. Internet access is required, and
the state says **via Alexa**. Only light endpoints are imported.

The authorized session, including cookies and refresh tokens, is kept in the
operating system's credential store. No Amazon password is saved. A locked or
unavailable store produces an error rather than quietly saving plaintext or
claiming that the session was remembered. Reopening Kagaz restores the saved
session through AlexaPy's normal validation and refresh. **Reconnect Alexa**
opens browser sign-in again; **Sign out** removes the saved session and stops
its helper. The lights stay listed, folded away, and their original pairing
is unchanged. Lights removed from Kagaz stay removed during account refresh.

**What your routines do**, in the account's window, lists the routines that do
something in the home: what starts each and what it tells which device, as Alexa
has it. Kagaz only reads them. It shows no ids, and nothing of routines that
only talk or play. A step that runs a scene of another app does not say what is
in that scene. Not yet seen with a real account.

This first integration provides the physically verified controls: **on/off
and brightness**. Colour, colour temperature, Daylight and light shows are
not exposed for Alexa-only endpoints. Ubuntu is the initial target; the
Alexa option is not shown on Windows or phones. It uses the unofficial
[AlexaPy client](https://alexapy.readthedocs.io/en/latest/api/alexaapi/smart-home.html)
and may need updating when Amazon changes its service.

An Ubuntu distribution must carry the optional helper; Python and pip are not
required on the user's computer. On a Linux filesystem outside the checkout,
make a virtualenv, install `scripts/lights-alexa-requirements.txt` and
`PyInstaller==6.22.3`, then run that environment's Python with:

```sh
python scripts/build-alexa-helper.py --output /tmp/kagaz-alexa-bundle
KAGAZ_ALEXA_HELPER=/tmp/kagaz-alexa-bundle/kagaz-alexa-helper \
  cargo build --release --features custom-protocol -p kagaz-desktop
```

For development, `KAGAZ_ALEXA_PYTHON` may point to an isolated environment's
Python with the pinned requirements installed. The process communicates with
Rust through private stdin/stdout pipes; the browser handles only sign-in.
Its cookie serialization is pinned to AlexaPy 1.41.0 and is tested for
round-tripping without writing session files. The shared adapter is also used
by the separate compatibility probe below.

## Optional Alexa compatibility probe

For lights already linked from Wipro to Alexa, `scripts/lights-alexa-probe.py`
provides an isolated development test of account discovery, power and
brightness control through that existing connection. It does not reset,
rebind or migrate bulbs. This is cloud control through Alexa and Wipro,
not the LAN transport, and it is not integrated into Kagaz's Lights page yet.

The optional client is pinned in `scripts/lights-alexa-requirements.txt`.
[AlexaPy uses unofficial APIs](https://pypi.org/project/AlexaPy/), so real
account authorization and device control must be verified before treating
this as a supported Kagaz connection method. The newer GraphQL light
operations are used; rejected or partially acknowledged commands produce
errors, and state is read back separately.

Install those requirements into a virtualenv outside the checkout. Run the
probe with `--profile <private-folder>` and `--ready-file <private-json-file>`.
Open the URL in that private ready file on the same computer. The server
binds only to loopback. Sign-in uses a temporary local AlexaPy proxy; the
probe does not save the Amazon password. Session tokens stay in the private
profile. Keep that profile and ready file out of Git and remove them after
testing. Amazon's verification screens use the client's standard forwarding
support and must be completed by the person signing in.

Opening the page does not log in or change a device. It lists only light
endpoints, and only explicit controls send changes to a selected light.
Names and provider identifiers are not logged. The unit tests use synthetic
adapters. An additional opt-in Firefox test submits a synthetic form without
contacting Amazon:

```sh
KAGAZ_TEST_FIREFOX=1 <venv-python> -m unittest discover -s scripts/tests -p test_lights_alexa_probe.py
```

`KAGAZ_FIREFOX_BINARY` can select a native Firefox executable when a system
wrapper cannot access the isolated temporary profile. Browser profiles and
test artifacts belong on a local filesystem outside the repository.

## Schedules

A light's sheet has **Schedules**. Each schedule turns a light — or its whole
room — on or off and sets a shade (brightness, warm–cool white, or a colour),
at a trigger, on chosen weekdays:

- **a clock time**, or
- **sunrise or sunset**, shifted by an offset (e.g. 15 minutes before sunset).

Sunrise and sunset need the home's latitude and longitude, asked for once when
the first sun schedule is saved, or in the Daylight window, and kept in `settings.toml` on this device
only (the longitude is prefilled from the time zone; no location permission,
no network lookup). The sun maths is the standard sunrise equation, in
`lights/schedule.rs`, checked against an almanac in its tests.

Schedules live in `<config>/light-schedules.toml`. The engine is a quiet timer
in the desktop app that ticks each minute and applies a schedule the moment it
comes due, once (a per-id record stops a double-fire inside the catch-up
window). It runs **only while Kagaz is open** — there is no always-on server.
A light that is not on this network is told through its Wipro account, if that
is signed in; one that cannot be reached either way is passed over. The lights
of a room are told at the same time. Clock times are those of the computer: in
another time zone they come at another time at home, sunrise and sunset do not.

## Modes

Looks with a name (`lights/modes.rs`), as tiles at the top of the Lights page: a
tap turns one on, another puts its lights back as they were. Night, Day and Party
are there to begin with, without lights until they are chosen; any can be changed
or deleted, and new ones made. They are kept on this device only.

- **A mode** has its lights, a brightness, and a white, a colour, or two to six
  colours the lights move through, at a speed, each light its own colour or all
  the same.
- **Moving** is done by the lights: each is given a scene (data point 25) and
  plays it, with Kagaz closed too. Lights of a room may drift apart with time.
  Kagaz looks whether the light took it; if not, it moves that light itself, in
  steps of half a second, for as long as it runs, and the page says so.
- **Speed.** How often the colour changes and how softly it fades are two
  sliders, over all of the light's own range (its two numbers from 1 to 100, with
  most of the way for the slow ones; a colour each 30 to 1.5 seconds when Kagaz
  moves it). They begin in the middle at the light's 15, which looked smoothest
  on real bulbs; 45 looked abrupt. Near the quick end the window warns about
  seizures. The brightness stays as it is.
- **Several at once**, in different rooms. A light that goes from one mode into
  another is still put back to how it was before the first.
- **A light changed by hand**, by a schedule, or in another app leaves its mode
  and is not put back; one that moves, when it plays a scene of other colours or
  shows a colour or white of its own. Daylight leaves a light alone while it is in a mode. Music
  and Theatre take it, and give it back to its mode.
- **The light's own scene.** A light keeps one scene, which a moving mode writes
  over. An Alexa routine such as "night mode", or a tap in the Wipro app, may only
  say "play your scene". Kagaz therefore keeps the one the light had and gives it
  back when the mode is turned off; and, on the same network and while Kagaz runs,
  within about two minutes after someone else took the light out of the mode or
  switched it off. The light is then told once more what it shows, since it may
  begin to play what it is given. Builds before 1.21.0 that have modes lose it.
- **Out of reach** when its mode is turned off, a light goes back once it is there
  again, within a day, while Kagaz runs. On this network or through its Wipro
  account; Alexa's lights take no part.

The modes, and how each light in one was before, are in
`<config>/light-modes.toml`.

## Daylight

Lights that follow the sun (`lights/daylight.rs`), set up from the Lights page:
which lights, bedtime, and how bright at noon and at night. Off until turned on.
The day is drawn in that window and, smaller, on the Daylight card, with a line
where it is now. Without a place there is no sunrise to draw: the window asks
for it first, and the card says so.

- **The curve.** At sunrise the dimmest amber; over the first twenty minutes the
  warmest white; then cooler and brighter with the sun's height to the coolest
  white at noon, and warmer again to sunset, when it is still 60% of the way up,
  bright enough to live by. From there warmer and dimmer until bedtime, and
  the faint amber until sunrise. The sun's height is taken against that
  day's own noon, so a winter noon is bright too. No minute differs from the
  one before by more than 5% (tested over a year at five latitudes). Whites
  below the bulb's warmest are shown with its colours; a bulb without colours
  stays at its warmest white.
- **On and off.** A light that is off stays off. At sunrise, if so chosen (it is
  to begin with), the chosen lights that are off come on at their dimmest,
  once each morning.
- **A change by someone** is kept until the next sunrise or for an hour, as
  chosen, or until the light is switched off and on. Changes made in Kagaz, by
  a schedule with a shade of its own, or in another app count (the last once seen
  at two looks in a row, as lights at times repeat an old answer). A light's
  Schedules show the pause, with Resume.
- **When.** The same timer as schedules, each minute, so the same limits: only
  while Kagaz is open and the computer awake. A computer asleep at sunrise
  lights nothing; opened within ten minutes it still does.
- **Away from home** it goes through the lights' Wipro account, every five
  minutes and without the smooth way there: a change by someone at home is seen
  within ten minutes, and lights come on within five of sunrise. The home
  network is still tried every minute, so once back it is as before. Bedtime
  is by the computer's clock. Not yet watched on real lights.
- **Music** has a light first; daylight takes it up again when that ends.

What was chosen is in `<config>/light-daylight.toml`.

## Music

Lights that move with the sound (`lights/music.rs`), on Linux and Android. Off
until started from the Lights page, and over with Stop, or when Kagaz quits.

- **Sound.** Through PipeWire: what the default output plays (its monitor,
  taken in as an internal stream, so no microphone sign shows), or the default
  microphone (which does show the sign). It follows the system when the
  default changes. Nothing is kept or sent.
- **On Android** (`KagazHear.kt`, `hearing.rs`) the microphone comes first: it
  hears any music, from a speaker or a TV too. It is taken as for speech
  recognition, which leaves the level as it is, so loud and soft stay apart.
  The other choice is what the phone plays, from Android 10. Android gives that
  only as part of sharing the screen and asks each time; Kagaz makes no
  picture of it. Apps can keep their sound from others, and then only silence
  comes: after four seconds of it while something plays, the page says so and
  suggests the microphone. It goes on in other apps and with the phone locked,
  under a notification with Stop. A doorbell call has the microphone first, and
  the lights rest meanwhile. If Android ends the sharing, as when the phone is
  shown on a TV, the lights go back and the page says why.
- **Listening.** Every 20 ms, a 43 ms window: loudness, bass (30 to 250 Hz),
  mids (to 2 kHz), treble (to 10 kHz) and the middle of the spectrum for
  pitch. Loudness and the three are placed between the least and the
  most of the last seconds, so soft and loud music do the same. The pitch is
  placed by how much of the last while lay below it: music mostly stays near
  its own middle, and so each colour still has its turn.
- **The beat** (`lights/beat.rs`). What is new in the sound from one step to the
  next, low sounds counting most, repeats with the beat: how far apart gives the
  tempo (60 to 187 a minute; outside of that half or twice), where it falls the
  beat. From then on Kagaz knows when the next one comes and tells the lights
  ahead, by 0.1 s for its own hearing and what the slowest light in step takes to
  answer, so that they change with the beat and not after it. On made-up tunes
  from 72 to 174 a minute it was off by 18 ms at most; noise and held notes give
  no beat, and the lights then follow the sound alone. Not yet measured on real
  music.
- **Showing.** Colour by pitch, or a colour each for bass, mids and treble, the
  lights of a room taking turns however many there are; in one of three moods.
  With a beat, a light is brightest on it, and colours change on one: every 8 in
  Relaxed, every 2 in Party, each in Rave, and not before a light can get there.
- **Random** is like the music mode of the lights' own app: how loud it is picks
  one of ten colours, for all lights alike, and any sound makes them hop. It does
  not look for a beat.
- **Fine control**, for all rooms: how much goes by the beat (not at all to
  fully), how often colours change, and how softly they fade, each slower or
  faster than the mood.
- **Colours.** Each room's are the mood's own, Sunset, Ocean, Rainbow, or one's
  own for bass, mids and treble; between two of these a light goes the short
  way round the colour wheel. By pitch, Shift leans them to those of the low or
  the high sounds. A strip shows which sounds get which. Chosen colours are at
  least 80% strong, as a red at Relaxed's 60% would be pink.
- **Brightness.** Each room can be dimmer or brighter than its mood: brighter
  lifts both ends, to full and about 75 to 80% at the most; dimmer keeps their
  proportions, down to a quarter.
- **Rooms.** Each room has its own mood, or Off, in which its lights are not
  touched; within a room single lights can be left out. Rooms can be switched
  on, off or to another mood while the others go on without a break. With
  several rooms, each is Off until chosen; without rooms all lights are one.
- **Moods**, before the fine control, with seizure safety on:

  | | Relaxed | Party | Rave |
  |---|---|---|---|
  | Its own colours | candle to gold | teal, violet, pink | green, blue, hot pink |
  | Strength of colour | 60% | 80% | 100% |
  | Its own brightness | 35 to 60% | 30 to 80% | 15 to 100% |
  | Hue turns at most, a second | 6 degrees | 90 | 200 |
  | Brightness changes at most, a second | 6% | 60% | 160% |
  | Goes along with a beat (two a second) | 1 to 2% | 13% | 23% |

  A light brightens as soon as the sound rises and fades more gently after it,
  so a beat is seen when it is heard.

- **Seizure safety.** Fast or flashing coloured light can bring on seizures. A
  switch, on to begin with, holds every light within bounds that no sound, mood
  or slider can pass, held by tests against the worst sound there could be: hue
  and brightness change no faster than Rave's in the table, a light brightens (by
  a tenth or more) at most twice a second, under the three of WCAG 2.3.1, so a
  beat quicker than 97 a minute is followed every second time; and changing the
  mood or the colours glides over. Red, the riskiest colour, can be chosen in
  every mood (the owner's choice, 2026-12-30); within 35 degrees of it the hue
  turns at most 90 degrees a second, so a light comes to red at most twice a
  second. Relaxed is the default. Rave shows its
  warning and is never remembered: it is chosen anew each time. The bounds are
  for each light and lower the risk; they do not make Rave safe for someone
  sensitive to light. Switched off (the owner's choice, 2027-01-02), which is
  remembered and warned of as long as it lasts, none of these bounds hold: Party
  and Rave go two and four times as fast, the sliders go further, and lights may
  flash with every beat, as fast as ten orders a second allow. A light told
  through its Wipro account is always kept slow, and does not follow the beat.
- **Sending.** A thread and a connection for each light, at most ten orders a
  second, not waiting for answers; five to one with more than two orders not
  answered yet, as on a weak Wi-Fi. A light out of reach is tried again every
  two seconds.
- **In step.** All lights of a show are told on one clock, ten ticks a second,
  each what there was to show at that tick. Kagaz measures how long each takes
  to answer (the middle of its last 16) and holds the quick ones back until the
  slowest of their room has answered too, by 100 ms at most; rooms do not wait
  for each other. A light more than 100 ms slower than most of its room is not
  waited for, nor is one that has said nothing for two seconds. That one gets no
  more orders until it speaks, so that a pile of them does not flash by when it
  does, and after six seconds a new connection. The sheet shows each light's
  time. What this cannot even out: an answer that is
  late just once, and how long a light itself takes to fade to a new colour,
  which it does not say. Two pretend lights that answer after 10 and 80 ms
  change within a few milliseconds of each other. Of six real ones on one Wi-Fi,
  four answered after 40 to 100 ms; one hung at 299 and one was out of reach,
  which is what the last two rules are for.
- **Putting back.** How each light stood is read before the first order,
  written back at the end and read again to see that it took. If the light does
  not answer, as on a weak Wi-Fi, it is tried again for 40 seconds (8 when
  Kagaz closes), and the page says so meanwhile. A light that was off is told so
  with every order, so it does not light up on the way. How each light
  stood is also kept in `light-looks.toml` (readable by this user only) until it
  is back so. If Kagaz is cut off during a show, by an update, a crash or an
  empty battery, it puts those lights back when it runs again: at once, then
  each minute for ten minutes, then the next time. The same goes for a light that
  could not be reached when a show ended. Not if the light is off or no
  longer in a colour, if it was told something by hand since, or after a day:
  then someone wants it as it is. A colour chosen in another app meanwhile looks
  like the show's and is not noticed.
- **Someone else.** Changing a light in Kagaz, or a schedule doing so, takes
  that light out of the music first. So does changing it from its own app, by
  voice, or from another Kagaz: the latest a person did counts. Switched off it
  stays off; given another colour or white it keeps that, and the other lights go
  on. Of two Kagaz with a show on the same lights, the one started last has them.
  Kagaz tells someone else's colour from the echo of its own by what it told
  the light in the last ten seconds, so a colour close to one of those is not
  noticed. Through its Wipro account this takes half a minute or more, and
  only works for what the light tells Wipro. Tested with pretend lights only.

## Theatre

Lights that take on the colours of a film (`lights/theatre.rs`), on Linux so
far. Off until started from the Lights page; Music and Theatre take each
other's place, and what is said above of sending, putting back and someone else
changing a light holds for both (`lights/seat.rs`).

- **Picture.** This computer's screen or a window, through the desktop's own
  sharing dialog, which asks each time. It is looked at ten times a second, 96
  by 54 pixels, and not kept or sent. Where pictures come from is a small
  interface (`Pictures`), so that something else can give them: what a TV plays
  in its own apps is not on this computer's screen, and **Kagaz cannot see that
  yet**.
- **Which colour.** The hue with the most vivid and light pixels, not the
  average, which for most films is a brown; greys, skin and shadows count
  little, and of two much the same it stays with the one before. Black bars are
  left out once they have been there for three seconds. How light the whole
  picture is makes the brightness.
- **Which side.** A light shows the whole picture, or its left or right half.
- **Feel**, for each room, with a Brightness slider as in Music:

  | | Subtle | Vivid |
  |---|---|---|
  | Strength of colour, at most | 60% | 100% |
  | Its own brightness, dark to bright | 8 to 45% | 5 to 80% |
  | Follows a change within about | 2 to 3 seconds | 1 second |
  | Brightness changes at most, a second | 25% | 80% |

- **Between two colours** a light goes through paler ones, not round the colour
  wheel, which would show colours that are not in the film.
- **Bounds.** Films do flash. As in Music, a light brightens at most twice a
  second and comes to a strong red at most twice, whatever the picture does;
  tests hold it to that with cuts between the worst pictures at every pace.
- **Paused** (nothing moves for six seconds) the lights come up to a soft warm
  glow. **All black** for twelve seconds they do the same, and the page says that
  the app may not let others see its films.
- **Ended from the desktop** ("stop sharing"), the show is over and every light
  is put back.

## What has been tried

- Giving a light its own scene back: with pretend lights only. Whether a real
  bulb flickers at it is not known.
- Modes with pretend lights only: one that plays scenes, one that was off, one
  that takes no scene and is moved by Kagaz, one out of reach; on, changed while
  on, one mode over another, and off. The scene's layout is from published
  examples; its speed and look have not been seen on a real bulb yet.
- Theatre on a hidden test desktop's real screen, one half red and one blue: two
  pretend bulbs took a side each, went to the soft glow when nothing moved, and
  were put back when the desktop said that the sharing had stopped
  (`KAGAZ_ONLY=headless_lights crates/kagaz-core/tests/headless-screen.sh`). The
  sharing dialog itself, real films and real bulbs have not been tried.
- Music on four real Wipro bulbs (version 3.5) with this computer's sound: they
  move, and Relaxed and Party keep to their colours and brightness. Two rooms in
  different moods at once, one of them switched off while the other goes on, and
  every bulb back as it was at the end. On a weak Wi-Fi (answers after 0.2 to
  1.7 seconds) an earlier version left three bulbs in the music's colour; the
  repeated tries made for that are tested against a pretend light only.
- Music on a real phone (Android 17) with the owner's bulbs: both the microphone
  and the phone's own sound are heard, one can be changed for the other while it
  goes on, and the lights go on with the phone locked. They were slow to answer;
  the quicker answer made for that has been measured on made-up beats only.
- Daylight on the same four: bulbs that are off stay off, one switched on
  takes the tone of the moment, one changed by hand is paused until Resume, and
  at a made-up sunrise all come on at their dimmest amber and begin to turn.
  A whole day has not been watched, nor the evening.
- Real Tuya version 3.5 light broadcasts have been observed on a network.
- Tuya accepts a real user code and gives a code to scan.
- Signing and sealing the sign-in's requests: the same values as Tuya's own
  published library makes.
- Everything else against stand-ins: a pretend light for each version, a
  pretend Tuya, and the page on the Ubuntu, Windows and Android layouts.
- Schedule maths (sun times, the day mask, the fire window) is tested; a
  schedule firing on a real light is not tried yet.
- A real Wipro bulb was probed over Bluetooth: it connects, and it exposes the
  Tuya control service `0x1910` with `0x2b11` (write) and `0x2b10` (notify) —
  consistent with a Tuya Bluetooth transport. This does not establish that
  pairing or control commands work. The advert carried company
  id `0x07D0`, service UUID `0xA201` and the `0x01`-plus-device-id service data.
- The Bluetooth transport is written (`lights/ble.rs`): the sealed handshake,
  the fragment framing and the data-point codec, with its own tests. The
  account sign-in now also keeps each light's advertised `uuid`, so a listed
  light can be found over the air. `kagaz light <name> on --bluetooth` drives a
  light that way.
- Wipro refused the device-sharing QR authorization with "Please use the
  designated app". Its existing bulb pairings have been preserved.
- Music: the listening on made-up tones, the bounds over the worst cases,
  whole shows with pretend lights of versions 3.3 to 3.5, and the computer's
  own sound on a real PipeWire. The first, too strong version moved four real
  version 3.5 bulbs at once and put them back into the scene they were in; the moods
  have not been on real bulbs yet. Asked over a second connection
  meanwhile, the bulbs' answers of their own colour stood still for seconds
  while they went on changing: do not judge a show by those.
- **Not yet, for want of a real account's keys on hand:** a successful account
  authorization, a developer project with real details, changing a real light over Wi-Fi,
  and the Bluetooth handshake and an order against a real bulb.

## Next

Other brands that need no account, on the home network: WiZ, LIFX, WLED,
Yeelight, Philips Hue (the bridge's button), Shelly. And Tuya's other kinds,
such as plugs.
