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

## What has been tried

- Seen on a real network: four Wipro bulbs found, all version 3.5.
- Tuya accepts a real user code and gives a code to scan.
- Signing and sealing the sign-in's requests: the same values as Tuya's own
  published library makes.
- Everything else against stand-ins: a pretend light for each version, a
  pretend Tuya, and the page on the Ubuntu, Windows and Android layouts.
- **Not yet:** the scan with a real app, a developer project with real
  details, and changing a real light.

## Next

Other brands that need no account, on the home network: WiZ, LIFX, WLED,
Yeelight, Philips Hue (the bridge's button), Shelly. And Tuya's other kinds,
such as plugs.
