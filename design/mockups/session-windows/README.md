# Session windows mockups

Each session with a computer or phone in a window of its own (asked 2026-11-18), so
that several run at once and Kagaz's main window stays free for everything else.

- `index.html`: the main window beside two sessions, the three questions (closing a
  session's window, connecting again to a device that has a window, closing the main
  window with sessions open) and a call at the door shown in a session's window.
- `win.html?os=gnome|windows|macos&scene=main|session&name=…&desk=windows|ubuntu&ask=close|again|quit&ring=1`:
  one window on its own.
- Add `&drop=1` to a session scene to preview the translucent dotted
  file-drop notch extending down from the toolbar over the remote screen
  (2026-11-24). It is a slim centered tab, capped at 180 × 32 CSS pixels, with
  curved shoulders and bottom corners. `&drop=ready` previews its opaque
  state after the helper has confirmed files. The title, tools and remote
  screen keep their positions and dimensions.
- `&notice=helper`, `&notice=received` or `&notice=short` previews the compact,
  translucent message beneath the toolbar. It fits the text, wraps long
  instructions, and always has a close button separate from its action.

The windows use the app's own `style.css`, `skins.css`, `platform.js` and `icons.js`
(from `apps/desktop/ui/`); `mock.css` holds only the mockup's extras. Devices are
made up and the "remote screens" are coloured stand-ins.
