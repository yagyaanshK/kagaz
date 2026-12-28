// The settings of a computer or phone, and those of every session window:
// drawn the same on its page in the main window (remote.js) and behind
// the gear of a session's own window (session.js), so that a setting is
// changed without leaving the screen. Each part is a section; the page
// around it saves.

const KagazRemoteSettings = (() => {
  // Where a password or PIN is kept: the system's own store (the phone's
  // on a phone).
  const PHONE = /^(android|ios)$/.test(window.__KAGAZ_OS__ || "");
  const STORE = PHONE ? "this phone's password store" : "this computer's password store";
  function el(tag, cls, text) {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text != null) e.textContent = text;
    return e;
  }
  let ids = 0;
  // A row: its words (and a note under them), and one control.
  function setRow(label, note, control) {
    const r = el("div", "set-row");
    const l = el("label", "set-label");
    l.append(el("span", "", label));
    if (note) l.append(el("span", "muted small", note));
    const c = el("span", "set-control");
    c.append(control);
    const field = c.querySelector("input, select");
    if (field) {
      field.id = field.id || `remote-set-${++ids}`;
      l.htmlFor = field.id;
    }
    r.append(l, c);
    return r;
  }
  function switchRow(on, label, note, change) {
    const row = el("div", "set-row");
    const l = el("label", "switch wrap");
    const box = el("input");
    box.type = "checkbox";
    box.checked = on;
    l.append(box, " " + label);
    if (note) l.append(el("small", "muted", note));
    box.addEventListener("change", () => change(box.checked));
    row.append(l);
    return row;
  }
  function select(id, options, chosen, change) {
    const s = el("select");
    if (id) s.id = id;
    for (const [v, words] of options) {
      const o = el("option", "", words);
      o.value = v;
      o.selected = v === chosen;
      s.append(o);
    }
    s.addEventListener("change", () => change(s.value));
    return s;
  }

  const KEY_MODES = [["full-screen", "Full screen only"], ["window", "Window active, pointer inside"], ["never", "Never: they stay here"]];

  // One device's sections. `o`: rdp (it is reached over Remote Desktop),
  // vnc (it can be connected over VNC), canRemember, and what to do with
  // a change: settings(next), user(name), remember(on).
  function device(d, o) {
    const ubuntu = KagazRdpModes.unixHelper(d);
    const sharing = d.rdp_mode === 'desktop-sharing';
    const settings = { ...(d.settings || {}) };
    const keep = () => o.settings({ ...settings });
    const screen = el("section", "set-section");
    if (o.rdp) {
      // Remote Desktop draws its screen for the viewer, and suits the
      // picture to the connection by itself.
      screen.append(el("h3", "", "Screen and sound"));
      const size = select("remote-size", [["", "Fit this window, sharp"], ["own", "Fixed 1920 × 1080, scaled to fit"]], settings.own_size ? "own" : "", (v) => {
        if (v) settings.own_size = true;
        else delete settings.own_size;
        keep();
      });
      const sizeRow = el("div", "set-row");
      if (sharing) size.disabled = true;
      const sizeLabel = el("label", "", "Size");
      sizeLabel.htmlFor = "remote-size";
      sizeRow.append(sizeLabel, size);
      // Remote Desktop's newer picture (H.264 and its companions) is used
      // unless it comes out wrong on this computer.
      const older = switchRow(!!settings.older_picture, "Use the older picture",
        "Slower and heavier on the connection, for a computer whose screen otherwise comes out wrong or black. Takes effect at the next connection.", (on) => {
          if (on) settings.older_picture = true;
          else delete settings.older_picture;
          keep();
        });
      // Its sound plays here unless turned off for this computer.
      const sound = switchRow(!settings.mute, "Play its sound here",
        "Instead of on the computer itself. The speaker button over its screen mutes it for now. Takes effect at the next connection.", (on) => {
          if (on) delete settings.mute;
          else settings.mute = true;
          keep();
        });
      screen.append(sizeRow, older, sound, el("p", "muted small", sharing
        ? "Desktop Sharing mirrors Ubuntu’s existing monitor. Kagaz scales that picture; Remote Login can draw a separate desktop at the phone or window’s size."
        : "The computer suits its picture to the connection, and shows one screen sized for this window."));
    } else {
      screen.append(el("h3", "", "Picture"));
      const picRow = el("div", "set-row");
      const picLabel = el("label", "", "Picture");
      picLabel.htmlFor = "remote-picture";
      const slider = el("span", "rc-slider");
      const range = el("input");
      range.id = "remote-picture";
      range.type = "range";
      range.min = 0;
      range.max = 10;
      range.value = settings.picture == null ? 0 : settings.picture;
      range.disabled = settings.picture == null;
      slider.append(el("span", "", "Sharper"), range, el("span", "", "Smoother"));
      picRow.append(picLabel, slider);
      const auto = switchRow(settings.picture == null, "Adjust by itself to the connection", "", (on) => {
        range.disabled = on;
        if (on) delete settings.picture;
        else settings.picture = Number(range.value);
        keep();
      });
      range.addEventListener("change", () => {
        settings.picture = Number(range.value);
        keep();
      });
      screen.append(picRow, auto);
      if (o.vnc) screen.append(el("p", "muted small", "Over VNC the device's whole screen is shown at its own size, fitted to the window. Sound and files need Remote Desktop."));
    }

    const mouse = el("section", "set-section");
    mouse.append(el("h3", "", "Mouse"), switchRow(!!settings.swapped_buttons, "Keep left click on the left",
      "For a device whose mouse buttons are swapped: a left click here stays a left click there.", (on) => {
        if (on) settings.swapped_buttons = true;
        else delete settings.swapped_buttons;
        keep();
      }));

    // Where this computer's own keys go while its screen is used (the
    // viewer's key menu has the same choice). Each press goes to one
    // side only.
    const keys = el("section", "set-section");
    keys.append(el("h3", "", "Keyboard"));
    const keysRow = el("div", "set-row");
    const keysLabel = el("label", "", "This computer's own keys go to it");
    keysLabel.htmlFor = "remote-system-keys";
    keysRow.append(keysLabel, select("remote-system-keys", KEY_MODES, settings.system_keys || "full-screen", (v) => {
      if (v === "full-screen") delete settings.system_keys;
      else settings.system_keys = v;
      keep();
    }));
    keys.append(keysRow, el("p", "muted small", "Print Screen, the Windows key, Alt + Tab, Ctrl + Alt + Del and the like, which this computer otherwise keeps. Each press goes to one of the two, never both. Ctrl + Esc leaves full screen; the first time, this computer asks whether Kagaz may have its keys."));
    // A phone keeps these keys to itself, keyboard plugged in or not: the
    // choice is a computer's only.
    if (PHONE) keys.classList.add("hidden");

    // Files sent from here to a Remote Desktop computer, and a folder of
    // this computer shown there as a drive.
    const files = el("section", "set-section");
    if (o.rdp && !d.paired) {
      files.append(el("h3", "", "Files"));
      const ssh = (d.ways || []).some((w) => w.speaks === "ssh");
      const ways = ubuntu ? [["clipboard", "On its clipboard, to paste"]]
        : [["ask", "It asks where to save them"], ["open", "Their folder opens there"], ["clipboard", "On its clipboard, to paste"]];
      if (ssh) ways.push(["ssh", "Over SSH, into a folder"]);
      const how = ubuntu && settings.send_files !== 'ssh' ? 'clipboard' : settings.send_files || "ask";
      const sshRow = el("div");
      const drawSsh = (v) => {
        sshRow.replaceChildren();
        if (v !== "ssh") return;
        const folder = el("input");
        folder.type = "text";
        folder.placeholder = "Downloads";
        folder.value = settings.ssh_folder || "";
        folder.addEventListener("change", () => {
          if (folder.value.trim()) settings.ssh_folder = folder.value.trim();
          else delete settings.ssh_folder;
          keep();
        });
        sshRow.append(setRow("Folder there", "From the account's home; with the session's password", folder));
      };
      const notes = {
        ask: "Windows' own dialog there, through the Kagaz drive",
        open: "On the Kagaz drive there, in a window",
        clipboard: "Waiting until Ctrl + V in a folder there",
        ssh: "With scp; the computer runs an SSH server",
      };
      const howRow = setRow("Files sent from here", notes[how], select(null, ways, how, (v) => {
        if (v === "ask") delete settings.send_files;
        else settings.send_files = v;
        howRow.querySelector(".set-label .muted").textContent = notes[v];
        drawSsh(v);
        keep();
      }));
      files.append(howRow, sshRow);
      if (ubuntu) files.append(el('p','muted small','Send files and folders over the RDP clipboard, then paste in Files. Native dragging uses Kagaz’s session helper on Ubuntu; it stops when the session ends.'));
      drawSsh(how);
      // A folder of this computer, shown there as a drive both ways.
      const shared = settings.shared_folder;
      const pick = el("span", "rc-buttons");
      const choose = el("button", "", shared ? "Change" : "Choose…");
      choose.type = "button";
      choose.addEventListener("click", async () => {
        const folder = o.pickFolder ? await o.pickFolder() : null;
        if (!folder) return;
        settings.shared_folder = folder;
        keep();
      });
      pick.append(choose);
      if (shared) {
        const stop = el("button", "", "Stop sharing");
        stop.type = "button";
        stop.addEventListener("click", () => {
          delete settings.shared_folder;
          keep();
        });
        pick.append(stop);
      }
      if (!ubuntu) files.append(setRow("Share a folder with it", shared ? `${shared}: a drive there, both ways, from the next connection` : "None: only files you send are shown there", pick));
      // Files from it to here (its drop zone, copied there and pasted
      // here): where they go.
      const comes = settings.receive_files || "ask";
      const into = el("div");
      const drawInto = (v) => {
        into.replaceChildren();
        if (v !== "folder") return;
        const at = settings.receive_folder;
        const change = el("button", "", at ? "Change" : "Choose…");
        change.type = "button";
        change.addEventListener("click", async () => {
          const folder = o.pickFolder ? await o.pickFolder() : null;
          if (!folder) return;
          settings.receive_folder = folder;
          keep();
        });
        const b = el("span", "rc-buttons");
        b.append(change);
        into.append(setRow("Their folder", at || "None chosen yet: Downloads until then", b));
      };
      const comesNotes = {
        ask: "This computer's folder chooser asks, each time",
        downloads: "Beside what is there, numbered where a name is taken",
        folder: "The folder chosen below",
      };
      const comesRow = setRow("Files from it", comesNotes[comes], select(null, [["ask", "Ask where each time"], ["downloads", "Into Downloads"], ["folder", "Into a folder"]], comes, (v) => {
        if (v === "ask") delete settings.receive_files;
        else settings.receive_files = v;
        comesRow.querySelector(".set-label .muted").textContent = comesNotes[v];
        drawInto(v);
        keep();
      }));
      files.append(comesRow, into);
      drawInto(comes);
    }

    const signIn = el("section", "set-section");
    signIn.append(el("h3", "", "Sign-in"));
    if (d.paired) {
      // Paired with Kagaz on it: this device signs in as itself, with
      // the computer's PIN, or the person there is asked.
      signIn.append(el("p", "muted small", "Paired with Kagaz on it. It lets this device in with its PIN, or asks the person there."));
      if (o.canRemember) {
        signIn.append(switchRow(!!d.remember, "Remember the PIN", `In ${STORE}, once the computer accepts it. Turning this off forgets it.`, (on) => o.remember(on)));
      }
      return { screen, mouse, keys, signIn, files };
    }
    const userRow = el("div", "set-row");
    const userLabel = el("label", "", "Sign in as");
    userLabel.htmlFor = "remote-user";
    const user = el("input");
    user.id = "remote-user";
    user.type = "text";
    user.autocomplete = "username";
    user.placeholder = "the account's user name";
    user.value = d.user || "";
    user.addEventListener("change", () => o.user(user.value));
    userRow.append(userLabel, user);
    signIn.append(userRow);
    if (o.canRemember) {
      signIn.append(switchRow(!!d.remember, "Remember the password", `In ${STORE}, once the device accepts it. Turning this off forgets it.`, (on) => o.remember(on)));
    }
    return { screen, mouse, keys, signIn, files };
  }

  // What holds for every session window; `keep(change)` saves a change.
  function windows(w, keep) {
    const win = el("section", "set-section");
    win.append(el("h3", "", "Session windows"), el("p", "muted small", "Each session has a window of its own; Kagaz's main window stays free for everything else."));
    const closing = select(null, [["", "End all sessions, after asking"], ["keep", "Keep session windows open"]], w.keep_open ? "keep" : "", (v) => keep({ keep_open: v === "keep" }));
    const ringLabel = el("label", "switch");
    const ring = el("input");
    ring.type = "checkbox";
    ring.checked = w.ring !== false;
    ring.setAttribute("aria-label", "Show a call at the door in a session's window");
    ringLabel.append(ring);
    ring.addEventListener("change", () => keep({ ring: ring.checked }));
    win.append(
      setRow("When Kagaz's main window closes", w.keep_open ? "Kagaz stays behind them; the Kagaz button in a session's bar brings its main window back." : "", closing),
      setRow("Show a call at the door in a session's window", "With Answer and Decline, also in full screen", ringLabel),
    );
    return win;
  }

  return { device, windows, setRow, KEY_MODES };
})();
