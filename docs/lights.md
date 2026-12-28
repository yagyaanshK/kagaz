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

1. **The lights' own app scans a code.** The person types the user code
   their app shows (Me, Settings, Account and Security), Kagaz shows a code,
   the app scans it and asks to confirm. This is Tuya's "device sharing"
   sign-in, the one Home Assistant uses. No password reaches Kagaz.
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

**The sign-in uses Home Assistant's client id**, as Kagaz has none of its
own yet. Tuya could stop that at any time: new sign-ins would fail, lights
already connected would go on, as they need only their keys. A client id of
Kagaz's own has to be asked of Tuya.

A brand's own app may refuse the code ("use the designated app"), as other
people have reported for some brands. Smart Life is meant to work; lights
then have to be set up in it once, and Alexa linked to it.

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
"Found over Bluetooth" card already lists these.

**The control channel.** A combo light that is connected over Bluetooth
exposes GATT service `0x1910` with two characteristics: `0x2b11`
(write / write-without-response) for orders in, and `0x2b10` (notify) for
status out. This is the same channel Tuya's own app uses.

**But the channel is encrypted.** Unlike Atomberg's plain bytes, every order
written to `0x2b11` is sealed with AES under a session key Kagaz and the light
agree at the start of each connection, made from the light's own key
(`local_key`) and a random number the light gives. So Bluetooth is a second
*transport*, not a second way to the key: a stock Tuya light's `local_key` is
assigned by Tuya's servers when it is set up, and only they hold it. There is
no way to control such a light that does not start with that key.

**One key, either transport.** Kagaz gets the key the same three ways it
already does for the network (a code the app scans, a developer project, or a
key typed for one light), and keeps it the same way (`light-keys.toml`). With
it in hand, a light can be driven **over the network, over Bluetooth, or both**
— whichever is in reach. The account also tells Kagaz what each light
advertises itself as over Bluetooth (its `uuid`, which is not a secret — a
combo light broadcasts it to all); that is how a listed light is matched to the
one heard over the air. The handshake is: ask the light about itself (sealed
with a key made from `local_key`), take the random number from its answer to
make the session key, pair, then send and read data points sealed with that.

The data points are the same as over Wi-Fi (20 on, 22 brightness, and so on);
only the transport and the sealing differ, so the same reading of a light and
the same working-out of a change serve both.

## Schedules

A light's sheet has **Schedules**. Each schedule turns a light — or its whole
room — on or off and sets a shade (brightness, warm–cool white, or a colour),
at a trigger, on chosen weekdays:

- **a clock time**, or
- **sunrise or sunset**, shifted by an offset (e.g. 15 minutes before sunset).

Sunrise and sunset need the home's latitude and longitude, asked for once when
the first sun schedule is saved and kept in `settings.toml` on this device
only (the longitude is prefilled from the time zone; no location permission,
no network lookup). The sun maths is the standard sunrise equation, in
`lights/schedule.rs`, checked against an almanac in its tests.

Schedules live in `<config>/light-schedules.toml`. The engine is a quiet timer
in the desktop app that ticks each minute and applies a schedule the moment it
comes due, once (a per-id record stops a double-fire inside the catch-up
window). It runs **only while Kagaz is open and on the lights' Wi-Fi** — there
is no always-on server. A light out of reach when a schedule fires is passed
over. Away-from-home firing needs the cloud and is not done yet.

## What has been tried

- Seen on a real network: four Wipro bulbs found, all version 3.5.
- Tuya accepts a real user code and gives a code to scan.
- Signing and sealing the sign-in's requests: the same values as Tuya's own
  published library makes.
- Everything else against stand-ins: a pretend light for each version, a
  pretend Tuya, and the page on the Ubuntu, Windows and Android layouts.
- Schedule maths (sun times, the day mask, the fire window) is tested; a
  schedule firing on a real light is not tried yet.
- A real Wipro bulb was probed over Bluetooth: it connects, and it exposes the
  Tuya control service `0x1910` with `0x2b11` (write) and `0x2b10` (notify) —
  so it is a combo device, drivable over Bluetooth. The advert carried company
  id `0x07D0`, service UUID `0xA201` and the `0x01`-plus-device-id service data.
- The Bluetooth transport is written (`lights/ble.rs`): the sealed handshake,
  the fragment framing and the data-point codec, with its own tests. The
  account sign-in now also keeps each light's advertised `uuid`, so a listed
  light can be found over the air. `kagaz light <name> on --bluetooth` drives a
  light that way.
- **Not yet, for want of a real account's keys on hand:** the scan with a real
  app, a developer project with real details, changing a real light over Wi-Fi,
  and the Bluetooth handshake and an order against a real bulb.

## Next

Other brands that need no account, on the home network: WiZ, LIFX, WLED,
Yeelight, Philips Hue (the bridge's button), Shelly. And Tuya's other kinds,
such as plugs.
