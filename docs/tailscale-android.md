# Tailscale discovery on Android

The requested experience is the desktop peer list on a standalone phone:
reuse the installed Tailscale app's existing session, without a PC, a second
Tailscale sign-in or an API key.

## Experimental reader (2026-12-21)

Android Kagaz now offers an explicit **Read Tailscale devices** action in
Computers & phones. The first setup explains the feature, then opens Android
Accessibility settings. The user enables the reader themselves. For a
portable setup path, version 1.3.1 uses Android's public Accessibility page;
the direct per-service shortcut is protected on the tested Android 12 phone.
Returning from settings checks the access grant even on phones that do not
send a WebView focus event. A completed requested refresh brings the results
into view. For a sideloaded app, some phones first require App info → ⋮ → Allow restricted
settings; Kagaz explains this when access is unavailable.

A requested refresh opens the already signed-in Tailscale app, rewinds its
unfiltered device list and collects device names and numeric Tailscale
addresses. It returns to Kagaz when finished. It does not sign in, switch
accounts, change VPN settings, take screenshots, read passwords, inspect
clipboard contents or send the inventory to a server. There are no idle or
background inventory reads. Android access can be revoked in Reader settings.

The service is scoped to Tailscale's package. It only scrolls its device list
while a requested refresh is active. Compose's full-page scroll can skip
rows under the large header and ignores smaller-page arguments. Forward
scrolling therefore uses short, slow vertical swipes inside the list's bounds.
Backward page actions return to the beginning before collection starts.

Each consecutive page must overlap the previous one. Repeated addresses
must retain their names; the final page must remain stable with no forward
scroll available. A timeout, interruption, locked phone, filled search,
failed scroll, changed list or lost foreground discards all partial rows.
The pass is bounded to 60 seconds, 100 samples and 512 distinct addresses.
Kagaz returns to itself only if Tailscale is still foreground. A fresh
refresh immediately clears the previous result.

Completed rows are temporary process memory. Only pressing **Add** saves a
device through the normal connection setup. **Clear list** discards the
inventory. The phone's own device row may also appear because it is part of
Tailscale's list. Online state and operating system are not exposed by the
row text, so the reader reports **Status unknown** rather than inventing them.

This is a visible, opt-in UI bridge, not the direct background daemon API
used on desktop. Tailscale UI changes can require reader updates. A failed
pass reports no inventory rather than claiming that a partial list is complete.

### Validation

The isolated Android 16 lab used the official Tailscale Android app and a
local Headscale server with 18 synthetic peer devices plus the emulator's
own row. The reader collected all 19 rows, including a repeat starting at
the bottom. The former full-page method skipped four peers. Cancellation
returned to idle with zero partial rows. Kotlin parser/collection tests and
JavaScript setup/cancellation tests cover the non-UI parts. On the Infinix
Android 12 phone, enabling the reader through the public Accessibility page
and requesting a refresh listed all five device rows. Version 1.3.0's direct
settings shortcut was rejected by Android, and the UI initially failed to
notice the permission grant; version 1.3.1 corrects that setup path.
On the installed 1.3.1 build, the settings button opened the public
Accessibility screen successfully, access was retained across the update,
and a fresh refresh again read all five rows and brought them into view.
Adding a row and making a remote-desktop connection are separate checks.

## Direct integration boundary

Desktop Kagaz reads `tailscale status --json` under the operating system's
local-access rules. The official Android app has similar information
internally, but its LocalAPI calls run inside its own process: Kotlin calls
Go, which invokes the handler over an in-memory `net.Pipe`. This is not an
HTTP or Unix socket that another Android app can open. The Android manifest
does not expose a general peer-list service or content provider.

- [Android LocalAPI implementation](https://github.com/tailscale/tailscale-android/blob/main/libtailscale/localapi.go)
- [Android app manifest](https://github.com/tailscale/tailscale-android/blob/main/android/src/main/AndroidManifest.xml)
- [Device-list UI](https://github.com/tailscale/tailscale-android/blob/main/android/src/main/java/com/tailscale/ipn/ui/view/MainView.kt)

The web client's routes expose current-node data and exit-node choices,
not a general peer-list endpoint. Android normally installs a broad CGNAT
route, which is not a peer directory. MagicDNS resolves supplied names and
addresses; it does not provide a full list via DNS zone transfers.

Sources: [web API routes](https://github.com/tailscale/tailscale/blob/main/client/web/web.go),
[Android route selection](https://github.com/tailscale/tailscale/blob/main/ipn/ipnlocal/local.go)
(`shouldUseOneCGNATRoute`),
[DNS resolver](https://github.com/tailscale/tailscale/blob/main/net/dns/resolver/tsdns.go).

An upstream read-only Android IPC interface could replace the visible UI
bridge with a background peer list, while retaining the phone's existing
session and an explicit access grant. It should expose only the active
profile's inventory, never credentials, node keys or a general LocalAPI proxy.
A separately authenticated cloud API or a new embedded Tailscale node would
change the requested authentication experience.

Saved Tailscale IP addresses or DNS names continue to connect through the
phone's existing VPN independently of this optional inventory reader.
