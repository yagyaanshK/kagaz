# Home, places and rooms

Home shows the devices of one **place**, room by room.

## A device's tile

- Tap the round icon to switch a light or a fan on or off.
- Tap the rest of the tile to open the device.
- **All off** beside a room's name turns off its lights and fans.

Kagaz asks the lights on screen how they are every 20 seconds or so. Those reached
through their account are asked every five minutes. A fan is
asked nothing until you use its switch, since it takes only so many
connections; an old reading says how old it is ("Off · 3 h ago").

## My rooms and Everything

**My rooms** shows only the rooms you choose. The choice is kept on that phone
or computer, so everyone sees their own; **Everything** is one tap away. It
hides rooms from view. It does not lock them.

To change the rooms, tap **My rooms** again while it is on, or open the place's
menu and choose **Choose my rooms**.

## Arrange

**Arrange** puts devices in rooms, stars favourites (shown at the top), and
adds, names, orders and removes rooms. A room can have a floor; rooms then
stand under their floors. All kinds of device share one list of rooms: a room
renamed on Home is renamed on the Lights and Fans pages and in schedules.

## Places

The title at the top is the place on show. Tap it to go to another, or to add
one (an office, a parent's home). Two places can each have a Bedroom.

Kagaz knows a place by its router. On arriving there, it shows that place by
itself. It learns a place's router the first time lights there answer; for the
others, choose **I'm here now** in the place's menu.

- On a network it does not know, Kagaz asks which place it is.
- Android hides the router's own address from apps. Many routers share the same
  network address, so there Kagaz asks before it changes place.
- A device that works only on its own network says so when you are elsewhere
  ("Only works at Home"). Cameras, door stations through an account, lights
  through their account, and computers over Tailscale go on working.

Computers and phones go along with you, so they show at every place unless you
put them in a room.

## Devices nearby

Home has one line for new devices found nearby. It opens a list of everything
on the network and in Bluetooth range, each device once, with signs for how it
was found: Wi-Fi, Bluetooth, and a globe for your Tailscale network.

A device found over both is shown as one only where that is sure:

- both give the same name of its own ("Asha's phone"), and no other device
  nearby has it;
- both addresses are the same chip's; or
- you said so.

Two phones of one model give the same name ("Galaxy S10"), so Kagaz does not
join those by itself. Open one and choose **Same as "Galaxy S10" over
Bluetooth**; Kagaz remembers it. **Not the same device** takes it back.

## Where it is kept

`places.toml` in Kagaz's settings folder has the places, their rooms and which
device is where. It names your routers' addresses, so only your user can read
it. Which place and rooms are on show is kept by each app on its own.
