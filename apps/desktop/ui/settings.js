// Settings. The app's own (the accounts Kagaz is signed in to, and about)
// are on the Settings page; each kind of device keeps its settings on its
// own page, behind its gear: the doorbell's here are its ring sounds, for
// every doorbell first and then per kind (OneTouch, stations on this
// network; other brands add their own section).
//
// KagazRing plays the ring: the tone chosen for the caller (a device's
// own, else its kind's), on a loop, until stopped.
// Uses app.js's globals: $, invoke, selectCategory.

const KagazRing = (() => {
  let listing = null; // { tones, settings } from Rust
  const buffers = new Map(); // tone id -> AudioBuffer
  let playing = null; // { source, gain }
  // Each start or stop counts one up. Loading a tone takes a moment (a
  // file from Rust, then decoding): a tone that finishes loading after a
  // later stop (a ring answered at once) must not start, or it loops on
  // with nothing left to stop it.
  let turn = 0;

  async function tones() {
    if (!listing) listing = await invoke("ringtones_list");
    return listing;
  }
  function forget() {
    listing = null;
  }

  async function buffer(id) {
    if (buffers.has(id)) return buffers.get(id);
    const bytes = await invoke("ringtone_audio", { id });
    const data = bytes instanceof ArrayBuffer ? bytes : new Uint8Array(bytes).buffer;
    const decoded = await KagazPlayer.audioContext().decodeAudioData(data.slice(0));
    buffers.set(id, decoded);
    return decoded;
  }

  function toneFor(settings, peer, kind) {
    const own = settings.devices[(peer || "").trim().toLowerCase()];
    return own || settings.events[kind] || settings.events.all || "soft-chime";
  }

  async function play(id, loop, volume, mine) {
    halt();
    const decoded = await buffer(id);
    if (mine !== turn) return; // stopped (or started again) meanwhile
    halt();
    const ctx = KagazPlayer.audioContext();
    const gain = ctx.createGain();
    gain.gain.value = volume;
    gain.connect(ctx.destination);
    const source = ctx.createBufferSource();
    source.buffer = decoded;
    source.loop = loop;
    source.connect(gain);
    source.start();
    playing = { source, gain };
    source.onended = () => { if (playing && playing.source === source) ended(); };
  }

  // Told once when the tone playing now stops (a Listen button turns back).
  let onStop = [];
  function whenStopped(fn) {
    onStop.push(fn);
  }
  function ended() {
    playing = null;
    const fns = onStop;
    onStop = [];
    for (const fn of fns) fn();
  }

  // Ring for `peer` (a device's or person's name) of `kind`.
  async function start(peer, kind) {
    const mine = ++turn;
    try {
      const { settings } = await tones();
      if (mine !== turn) return;
      await play(toneFor(settings, peer, kind), true, settings.volume, mine);
    } catch (e) {
      // No sound file could be played: a plain two-note chime instead.
      if (mine === turn) beep();
    }
  }

  function beep() {
    const ctx = KagazPlayer.audioContext();
    const t = ctx.currentTime;
    for (const [freq, at, len] of [[784, 0, 0.5], [622, 0.35, 0.8]]) {
      const o = ctx.createOscillator();
      const g = ctx.createGain();
      o.frequency.value = freq;
      g.gain.setValueAtTime(0.0001, t + at);
      g.gain.exponentialRampToValueAtTime(0.4, t + at + 0.02);
      g.gain.exponentialRampToValueAtTime(0.0001, t + at + len);
      o.connect(g).connect(ctx.destination);
      o.start(t + at);
      o.stop(t + at + len + 0.05);
    }
  }

  // Silence what plays now.
  function halt() {
    if (!playing) return;
    try { playing.source.stop(); } catch (_) {}
    try { playing.gain.disconnect(); } catch (_) {}
    ended();
  }

  // Stop: what plays now, and a tone still loading.
  function stop() {
    turn++;
    halt();
  }

  // Hear a tone once (Settings).
  async function preview(id, volume) {
    const mine = ++turn;
    try { await play(id, false, volume, mine); } catch (e) { if (mine === turn) beep(); }
  }

  return { start, stop, preview, tones, forget, toneFor, whenStopped, isPlaying: () => !!playing };
})();

// Helpers shared by the settings pages.
const KagazSet = (() => {
  function el(tag, cls, text) {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text !== undefined) e.textContent = text;
    return e;
  }
  function section(title, note) {
    const box = el("section", "set-section");
    box.appendChild(el("h3", "", title));
    if (note) box.appendChild(el("p", "muted small", note));
    return box;
  }
  // A row: a label (and its note) on the left, controls on the right. The
  // label belongs to the row's first field, so tapping its words works too.
  let ids = 0;
  function row(label, note, ...controls) {
    const r = el("div", "set-row");
    const l = el("label", "set-label");
    l.appendChild(el("span", "", label));
    if (note) l.appendChild(el("span", "muted small", note));
    const c = el("span", "set-control");
    c.append(...controls);
    const field = c.querySelector("input, select");
    if (field) {
      if (!field.id) field.id = `set-field-${++ids}`;
      l.htmlFor = field.id;
    }
    r.append(l, c);
    return r;
  }
  // Save a change; when it fails, put the control back and say so in its row.
  async function attempt(r, work, undo) {
    let err = r.querySelector(".set-error");
    try {
      await work();
      if (err) err.remove();
    } catch (e) {
      if (undo) undo();
      if (!err) {
        err = el("span", "small cap-warn set-error");
        err.setAttribute("role", "alert");
        r.querySelector(".set-label").appendChild(err);
      }
      err.textContent = `Not saved: ${e}`;
    }
  }
  return { el, section, row, attempt };
})();

// The doorbell's settings page (its gear).
const KagazDoorbellSettings = (() => {
  const { el, section, row, attempt } = KagazSet;
  let listing = null;

  function toneSelect(value, same) {
    const sel = document.createElement("select");
    if (same) {
      const o = el("option", "", same);
      o.value = "";
      sel.appendChild(o);
    }
    for (const t of listing.tones) {
      const o = el("option", "", t.own ? `${t.name} (yours)` : t.name);
      o.value = t.id;
      sel.appendChild(o);
    }
    sel.value = value || "";
    return sel;
  }

  function playButton(getId) {
    const b = el("button", "icon play-tone", "▶");
    b.type = "button";
    b.title = "Listen";
    b.setAttribute("aria-label", "Listen");
    const shown = (on) => {
      b.textContent = on ? "■" : "▶";
      b.title = on ? "Stop" : "Listen";
      b.setAttribute("aria-label", b.title);
    };
    b.addEventListener("click", async () => {
      if (KagazRing.isPlaying()) { KagazRing.stop(); return; }
      const id = getId();
      if (!id) return;
      await KagazRing.preview(id, listing.settings.volume);
      if (KagazRing.isPlaying()) {
        shown(true);
        KagazRing.whenStopped(() => shown(false));
      }
    });
    return b;
  }

  async function save() {
    const s = listing.settings;
    listing = await invoke("ringtones_set", { events: s.events, devices: s.devices, volume: s.volume });
    KagazRing.forget();
  }

  // A tone row for one kind (`key` in events), falling back to every doorbell's.
  function kindTone(key, label, note) {
    const s = listing.settings;
    const sel = toneSelect(s.events[key] || "", key === "all" ? null : "Same as every doorbell");
    if (key === "all") sel.value = s.events.all || "soft-chime";
    sel.setAttribute("aria-label", `${label} tone`);
    const r = row(label, note, sel, playButton(() => sel.value || s.events.all || "soft-chime"));
    let was = sel.value;
    sel.addEventListener("change", () => {
      const before = s.events[key];
      if (sel.value) s.events[key] = sel.value; else delete s.events[key];
      attempt(r, async () => { await save(); was = sel.value; }, () => {
        if (before) s.events[key] = before; else delete s.events[key];
        sel.value = was;
      });
    });
    return r;
  }

  // One device's own tone.
  function deviceTone(name, kindKey) {
    const s = listing.settings;
    const key = name.trim().toLowerCase();
    const sel = toneSelect(s.devices[key] || "", "Same as its kind");
    sel.setAttribute("aria-label", `${name} tone`);
    const r = row(name, "", sel, playButton(() => sel.value || s.events[kindKey] || s.events.all || "soft-chime"));
    let was = sel.value;
    sel.addEventListener("change", () => {
      const before = s.devices[key];
      if (sel.value) s.devices[key] = sel.value; else delete s.devices[key];
      attempt(r, async () => { await save(); was = sel.value; }, () => {
        if (before) s.devices[key] = before; else delete s.devices[key];
        sel.value = was;
      });
    });
    return r;
  }

  // How a ring shows on this device: the notification with the ring sound,
  // or the notification only (never a sound alone); and, on a phone,
  // vibration with either.
  function ringStyle() {
    const s = listing.settings;
    const phone = /Android|iPhone|iPad/i.test(navigator.userAgent);
    const box = document.createDocumentFragment();
    const style = document.createElement("select");
    for (const [value, text] of [["ring", "Notification and ring sound"], ["silent", "Silent notification"]]) {
      const o = el("option", "", text);
      o.value = value;
      style.appendChild(o);
    }
    style.value = s.silent ? "silent" : "ring";
    style.setAttribute("aria-label", "When someone rings");
    const note = () => (style.value === "silent"
      ? "On this device. Just the notification; tap it to open the call. The tones below return if you switch back."
      : phone ? "On this device. Follows the phone's silent, vibrate and Do Not Disturb modes; a volume key quiets a ring." : "On this device.");
    const styleRow = row("When someone rings", note(), style);
    box.appendChild(styleRow);
    const vibrate = document.createElement("input");
    vibrate.type = "checkbox";
    vibrate.className = "toggle";
    vibrate.checked = s.vibrate !== false;
    let vibrateRow = null;
    const save = (r, undo) => attempt(r, async () => {
      listing = await invoke("ring_style_set", { silent: style.value === "silent", vibrate: vibrate.checked });
      const n = styleRow.querySelector(".set-label .muted");
      if (n) n.textContent = note();
    }, undo);
    let wasStyle = style.value;
    style.addEventListener("change", () => save(styleRow, () => { style.value = wasStyle; }).then(() => { wasStyle = style.value; }));
    vibrate.addEventListener("change", () => save(vibrateRow, () => { vibrate.checked = !vibrate.checked; }));
    if (phone) {
      vibrate.setAttribute("aria-label", "Vibrate");
      vibrateRow = row("Vibrate", "While it rings, in either case.", vibrate);
      box.appendChild(vibrateRow);
    }
    return box;
  }

  function drawAll(box) {
    const s = listing.settings;
    const sec = section("Every doorbell", "The ring for any doorbell not set on its own below.");
    sec.appendChild(ringStyle());
    sec.appendChild(kindTone("all", "Ringtone", "Calm tones made by Kagaz, or your own."));
    const range = document.createElement("input");
    range.type = "range";
    range.min = "0.1";
    range.max = "1";
    range.step = "0.05";
    range.value = String(s.volume);
    range.setAttribute("aria-label", "Ring volume");
    const volumeRow = row("Ring volume", "", range);
    let wasVolume = s.volume;
    range.addEventListener("change", () => {
      s.volume = Number(range.value);
      attempt(volumeRow, async () => { await save(); wasVolume = s.volume; }, () => {
        s.volume = wasVolume;
        range.value = String(wasVolume);
      });
    });
    sec.appendChild(volumeRow);
    // Own tones.
    for (const t of listing.tones.filter((t) => t.own)) {
      const rm = el("button", "", "Remove");
      rm.type = "button";
      rm.setAttribute("aria-label", `Remove ${t.name}`);
      const r = row(t.name, "Your tone", playButton(() => t.id), rm);
      rm.addEventListener("click", async () => {
        if (!(await KagazAsk.confirm(`Remove the tone ${t.name}?`, "Remove tone", "Rings that use it go back to every doorbell's tone."))) return;
        attempt(r, async () => {
          listing = await invoke("ringtone_remove", { id: t.id });
          KagazRing.forget();
          draw();
        });
      });
      sec.appendChild(r);
    }
    const pick = document.createElement("input");
    pick.type = "file";
    pick.accept = "audio/*,.mp3,.m4a,.aac,.ogg,.opus,.wav,.flac";
    pick.className = "hidden";
    const add = el("button", "", "+ Add your own tone");
    add.type = "button";
    const note = el("p", "muted small");
    add.addEventListener("click", () => pick.click());
    pick.addEventListener("change", async () => {
      const file = pick.files && pick.files[0];
      pick.value = "";
      if (!file) return;
      if (file.size > 15 * 1024 * 1024) { note.textContent = "Choose an audio file under 15 MB."; return; }
      note.textContent = "Adding…";
      try {
        const data = await new Promise((resolve, reject) => {
          const r = new FileReader();
          r.onload = () => resolve(String(r.result).split(",")[1] || "");
          r.onerror = () => reject(r.error);
          r.readAsDataURL(file);
        });
        listing = await invoke("ringtone_add", { name: file.name.replace(/\.[^.]+$/, ""), fileName: file.name, data });
        KagazRing.forget();
        draw();
      } catch (e) {
        note.textContent = String(e);
      }
    });
    const own = el("div", "set-own");
    own.append(add, pick, note);
    sec.appendChild(own);
    box.appendChild(sec);
  }

  async function drawOneTouch(box) {
    const [calls, ot] = await Promise.all([invoke("calls_status").catch(() => null), invoke("onetouch_peek").catch(() => null)]);
    if (!ot || !(ot.logged_in || ot.remembered || (calls && calls.devices && calls.devices.length))) return;
    const sec = section("OneTouch", ot.logged_in ? `Signed in as ${ot.username}.` : "Your OneTouch account.");
    const sw = document.createElement("input");
    sw.type = "checkbox";
    sw.className = "toggle";
    sw.checked = !!(calls && calls.enabled);
    sw.setAttribute("aria-label", "Ring me here");
    let ringRow = null;
    sw.addEventListener("change", () => attempt(ringRow, async () => {
      await invoke("calls_enable", { enabled: sw.checked });
      if ($("calls-enabled")) $("calls-enabled").checked = sw.checked;
    }, () => { sw.checked = !sw.checked; }));
    sec.appendChild(ringRow = row("Ring me here", /Android/i.test(navigator.userAgent)
      ? "Ring on this phone for calls to your OneTouch account, even after you close Kagaz (a small “Ready for doorbell calls” notification shows it is listening). If it stops after a while, allow Kagaz to run in the background in Android's battery settings."
      : "Ring on this computer for calls to your OneTouch account.", sw));
    sec.appendChild(kindTone("doorbell", "Door stations and monitors", "A ring from a door station, an indoor monitor or a guard phone."));
    sec.appendChild(kindTone("family", "Family", "A call from someone in your home with their own login."));
    // A tone per device.
    const names = [];
    for (const d of (calls && calls.devices) || []) if (d.kind !== "apps") names.push([d.name, "doorbell"]);
    if (typeof otPeople !== "undefined") for (const p of otPeople) names.push([p.name, "family"]);
    if (names.length) {
      const per = el("details", "set-more");
      per.appendChild(el("summary", "", "A tone for one device or person"));
      for (const [name, kind] of names) per.appendChild(deviceTone(name, kind));
      sec.appendChild(per);
    }
    box.appendChild(sec);
  }

  async function drawLocal() {
    const slot = $("door-settings-local-tone");
    slot.innerHTML = "";
    slot.appendChild(kindTone("local", "Ringtone", ""));
    try {
      const st = await invoke("doorbell_stations");
      if ((st.stations || []).length) {
        const per = el("details", "set-more");
        per.appendChild(el("summary", "", "A tone for one station"));
        for (const s of st.stations) per.appendChild(deviceTone(s.name, "local"));
        slot.appendChild(per);
      }
    } catch (_) {}
  }

  async function draw() {
    const all = $("door-settings-all");
    const one = $("door-settings-onetouch");
    all.innerHTML = "";
    one.innerHTML = "";
    drawAll(all);
    await drawOneTouch(one);
    await drawLocal();
  }

  async function show() {
    $("door-settings-all").innerHTML = '<p class="muted">Loading…</p>';
    try {
      listing = await invoke("ringtones_list");
    } catch (e) {
      $("door-settings-all").textContent = String(e);
      return;
    }
    await draw();
  }

  return { show };
})();

// The app's Settings page: what applies to the whole app.
const KagazSettings = (() => {
  const PHONE = /^(android|ios)$/.test(window.__KAGAZ_OS__ || "");
  const { el, section, row } = KagazSet;

  async function drawAccounts(body) {
    const box = section("Signed in here", "Passwords stay in this device's password store.");
    const [ot, cam, xm] = await Promise.all([
      invoke("onetouch_peek").catch(() => null),
      invoke("cameras_status").catch(() => null),
      invoke("xiaomi_signed_in").catch(() => null),
    ]);
    if (ot) box.appendChild(door("doorbell", "OneTouch", ot.logged_in ? `Signed in as ${ot.username} · Doorbell` : ot.remembered ? `Saved sign-in: ${ot.remembered.username} · Doorbell` : "Not signed in · Doorbell", () => selectCategory("doorbell")));
    if (cam) box.appendChild(door("cameras", "Tapo", (cam.logged_in ? "Signed in" : "Not signed in") + " · Security cameras", () => selectCategory("cameras")));
    if (xm !== null) box.appendChild(door("cameras", "Xiaomi", (xm ? "Signed in" : "Not signed in") + " · Security cameras", () => selectCategory("cameras")));
    body.appendChild(box);
  }

  // One door to every kind's settings: a row for each kind of device
  // the person has, by name (Home says which, as for the sidebar). A row
  // opens what that kind's gear opens; a kind without settings of its
  // own yet opens its page, where each device's are.
  const KIND_DOORS = {
    cameras: ["Playback, tiles in a row", () => setTimeout(() => $("cam-gear").click(), 0)],
    doorbell: ["Ringtones, ringing here, door stations", () => doorSettings(true)],
    fans: ["Names and rooms", null],
    lights: ["Names and rooms", null],
    print: ["Your printers, the Scan button", null],
    purifiers: ["Names", null],
    remote: ["Session windows, keyboard, sound", () => KagazRemote.openSettings()],
    society: ["Entries and exits, vehicles", null],
  };
  async function drawDevices(body) {
    const kinds = typeof KagazHome !== "undefined" ? await KagazHome.list().catch(() => []) : [];
    if (!kinds.length) return;
    const box = section("Your devices");
    for (const k of kinds) {
      const [note, then] = KIND_DOORS[k.id] || ["", null];
      const r = el("div", "set-row set-door");
      r.tabIndex = 0;
      r.setAttribute("role", "button");
      const ic = el("span", "set-door-icon ic");
      ic.innerHTML = KagazIcons.svg(k.icon);
      const l = el("span", "set-label");
      l.append(el("span", "", k.title));
      const words = [note, k.count ? `${k.count} device${k.count === 1 ? "" : "s"}` : ""].filter(Boolean).join(" · ");
      if (words) l.append(el("span", "muted small", words));
      const go = el("span", "set-door-go ic");
      go.innerHTML = KagazIcons.svg("forward");
      r.append(ic, l, go);
      const open = () => {
        k.open();
        if (then) then();
      };
      r.addEventListener("click", open);
      r.addEventListener("keydown", (ev) => {
        if (ev.key === "Enter" || ev.key === " ") {
          ev.preventDefault();
          open();
        }
      });
      box.append(r);
    }
    body.appendChild(box);
  }

  // On a phone: doorbell calls ring in Do Not Disturb, or show only their
  // card. Android keeps that switch itself, on the "Doorbell calls"
  // notifications' page; the toggle opens that page and shows what was
  // chosen there once Kagaz is back on screen.
  let dndToggle = null;
  async function readDnd() {
    if (!dndToggle) return;
    try {
      dndToggle.checked = (await invoke("ring_in_dnd")) === true;
    } catch (_) {}
  }
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible") readDnd();
  });

  async function drawRinging(body) {
    let on;
    try {
      on = await invoke("ring_in_dnd");
    } catch (_) {
      return;
    }
    if (on === null || on === undefined) return; // a computer
    const box = section("Ringing");
    const t = el("input", "toggle");
    t.type = "checkbox";
    t.checked = on;
    t.setAttribute("aria-label", "Ring during Do Not Disturb");
    const r = row("Ring during Do Not Disturb", "Doorbell calls ring and vibrate even in Do Not Disturb, Bedtime and Sleep modes. Android holds this switch: Kagaz opens its page to turn Override Do Not Disturb on or off.", t);
    t.addEventListener("change", () => {
      t.checked = !t.checked; // only Android's page changes it
      KagazSet.attempt(r, () => invoke("ring_dnd_settings"));
    });
    dndToggle = t;
    box.appendChild(r);
    body.appendChild(box);
  }

  // Where screenshots, recordings and (on a phone) scans and downloads go.
  async function drawSaving(body) {
    let folder;
    try {
      folder = await invoke("save_folder");
    } catch (_) {
      return;
    }
    const box = section("Saving");
    const label = el("span", "muted small save-folder");
    const change = el("button", "", "Change…");
    change.type = "button";
    const open = el("button", "", "Open");
    open.type = "button";
    const reset = el("button", "link", "Use Downloads/Kagaz");
    reset.type = "button";
    const r = row("Save pictures and videos in", "", change, open);
    r.querySelector(".set-label").appendChild(label);
    const show = (f) => {
      label.textContent = f.label;
      reset.classList.toggle("hidden", !f.custom);
    };
    show(folder);
    change.addEventListener("click", () => KagazSet.attempt(r, async () => show(await invoke("save_folder_choose"))));
    open.addEventListener("click", () => KagazSet.attempt(r, () => invoke("save_folder_open")));
    reset.addEventListener("click", () => KagazSet.attempt(r, async () => show(await invoke("save_folder_reset"))));
    box.appendChild(r);
    const note = el("p", "muted small", "Screenshots and recordings from the cameras go here" + (/Android|iPhone|iPad/i.test(navigator.userAgent) ? ", and scans and saved footage too." : "; save dialogs start here until you save somewhere else, then there."));
    note.appendChild(document.createTextNode(" "));
    note.appendChild(reset);
    box.appendChild(note);
    body.appendChild(box);
  }

  // Battery or performance, app-wide; and which encoder sends the screen
  // to a TV.
  async function drawPower(body) {
    let power, encoder;
    try {
      [power, encoder] = await Promise.all([invoke("pref_get", { key: "power" }), invoke("pref_get", { key: "tv_encoder" })]);
    } catch (_) {
      return;
    }
    const box = section("Power");
    const choice = (key, value, options) => {
      const s = el("select");
      for (const [v, text] of options) {
        const o = el("option", "", text);
        o.value = v;
        s.appendChild(o);
      }
      s.value = value;
      let saved = value;
      s.addEventListener("change", () => {
        const r = s.closest(".set-row");
        KagazSet.attempt(r, async () => {
          await invoke("pref_set", { key, value: s.value });
          saved = s.value;
        }, () => { s.value = saved; });
      });
      return s;
    };
    box.appendChild(row("Optimise for", "Battery uses less power: the screen goes to a TV at up to 30 pictures a second, on the graphics chip's low-power encoder where it has one.",
      choice("power", power, [["performance", "Performance"], ["battery", "Battery"]])));
    box.appendChild(row("Screen to a TV, encoded by", "The graphics chip is faster and frees the processor; Automatic uses it when it can.",
      choice("tv_encoder", encoder, [["auto", "Automatic"], ["hardware", "The graphics chip only"], ["software", "The processor only"]])));
    body.appendChild(box);
  }

  function drawAbout(body) {
    const box = section("About Kagaz");
    box.appendChild(el("p", "muted small", "Free to use, source-available under the Kagaz License. Brand names and logos belong to their owners and are shown only to say which devices Kagaz works with."));
    body.appendChild(box);
  }

  // ---------- the page: one door to every setting ----------
  // As drawn in design/mockups/settings: a field that finds a setting,
  // Kagaz's own (each a row that opens its page, or a switch where one
  // switch is all there is), then each kind the person has. A row's page
  // opens over Settings (the bar names it; Back comes back here).
  function door(icon, label, note, open) {
    const r = el("div", "set-row set-door");
    r.tabIndex = 0;
    r.setAttribute("role", "button");
    const ic = el("span", "set-door-icon ic");
    ic.innerHTML = KagazIcons.svg(icon);
    const l = el("span", "set-label");
    l.append(el("span", "", label));
    if (note) l.append(el("span", "muted small", note));
    const go = el("span", "set-door-go ic");
    go.innerHTML = KagazIcons.svg("forward");
    r.append(ic, l, go);
    r.addEventListener("click", open);
    r.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter" || ev.key === " ") {
        ev.preventDefault();
        open();
      }
    });
    return r;
  }

  // Kagaz's own pages, each drawn by its function above.
  const PAGES = {
    accounts: ["Accounts", drawAccounts],
    saving: ["Where things are saved", drawSaving],
    power: ["Power", drawPower],
    about: ["About Kagaz", drawAbout],
  };
  function openPage(id) {
    const [title, draw] = PAGES[id];
    const pane = $("settings");
    pane.dataset.title = title;
    const body = $("settings-body");
    body.replaceChildren();
    Promise.resolve().then(() => draw(body)).catch(() => {}); // some pages draw at once, others wait for Rust
    KagazNav.push("settings-sub", () => {
      delete pane.dataset.title;
      drawIndex();
    });
    $("main").scrollTop = 0;
  }

  // Every setting by name, for the field: where it lives and how to get
  // there. Kept by hand beside the pages; each kind's own are named by
  // the words on its row.
  function findable(kinds) {
    const list = [
      ["OneTouch account", "Accounts", () => openPage("accounts"), "family"],
      ["Tapo account", "Accounts", () => openPage("accounts"), "family"],
      ["Sign in, sign out", "Accounts", () => openPage("accounts"), "family"],
      ["Save pictures and videos in", "Where things are saved", () => openPage("saving"), "file"],
      ["Screenshots, recordings, scans", "Where things are saved", () => openPage("saving"), "file"],
      ["Optimise for performance or battery", "Power", () => openPage("power"), "bolt"],
      ...(PHONE ? [] : [["Show screens here when Kagaz starts", "Kagaz", () => { typed = ""; drawIndex(); }, "tv"]]),
      ["Screen to a TV, encoded by", "Power", () => openPage("power"), "bolt"],
      ["Licence", "About Kagaz", () => openPage("about"), "info"],
    ];
    if (phoneRinging) list.push(["Ring during Do Not Disturb", "Kagaz", () => { typed = ""; drawIndex(); }, "bell"]);
    for (const k of kinds) {
      const [note, then] = KIND_DOORS[k.id] || ["", null];
      const go = () => { k.open(); if (then) then(); };
      for (const word of (note || "").split(/[,;]\s*/).filter(Boolean)) list.push([word.replace(/^./, (c) => c.toUpperCase()), k.title, go, k.icon]);
      list.push([k.title, "Your devices", go, k.icon]);
    }
    return list;
  }

  let phoneRinging = false;
  let typed = "";
  async function drawIndex() {
    const body = $("settings-body");
    const box = el("div", "set-search");
    const ic = el("span", "ic");
    ic.innerHTML = KagazIcons.svg("search");
    const field = el("input");
    field.type = "search";
    field.placeholder = "Find a setting";
    field.setAttribute("aria-label", "Find a setting");
    field.value = typed;
    box.append(ic, field);
    const list = el("div", "set-index");
    body.replaceChildren(box, list);
    const kinds = typeof KagazHome !== "undefined" ? await KagazHome.list().catch(() => []) : [];
    let [ot, cam, folder, dnd, power, atStart] = await Promise.all([
      invoke("onetouch_peek").catch(() => null),
      invoke("cameras_status").catch(() => null),
      invoke("save_folder").catch(() => null),
      invoke("ring_in_dnd").catch(() => null),
      invoke("pref_get", { key: "power" }).catch(() => null),
      invoke("pref_get", { key: "screen_here_at_start" }).catch(() => null),
    ]);
    phoneRinging = dnd !== null && dnd !== undefined;
    const signed = [ot && ot.logged_in ? "OneTouch" : "", cam && cam.logged_in ? "Tapo" : ""].filter(Boolean);
    const all = findable(kinds);

    function drawList() {
      const q = typed.trim().toLowerCase();
      list.replaceChildren();
      if (q) {
        const hits = all.filter(([label, where]) => (label + " " + where).toLowerCase().includes(q));
        const found = section(hits.length ? `${hits.length} found` : "Nothing found");
        for (const [label, where, go, icon] of hits) found.append(door(icon || "settings", label, where, go));
        list.append(found);
        return;
      }
      const app = section("Kagaz");
      app.append(door("family", "Accounts", signed.length ? `${signed.join(", ")}: signed in` : "Sign in to OneTouch, Tapo", () => openPage("accounts")));
      if (phoneRinging) {
        // A single switch: right here, not a page of its own. Android
        // holds it; the switch opens Android's page for it.
        const r = el("div", "set-row set-door set-switch");
        const ic = el("span", "set-door-icon ic");
        ic.innerHTML = KagazIcons.svg("bell");
        const l = el("label", "set-label");
        l.append(el("span", "", "Ring during Do Not Disturb"), el("span", "muted small", "Opens Android's setting for Kagaz's calls"));
        const t = el("input", "toggle");
        t.type = "checkbox";
        t.id = "set-dnd";
        l.htmlFor = t.id;
        t.checked = dnd === true;
        t.addEventListener("change", () => {
          t.checked = !t.checked; // only Android's page changes it
          KagazSet.attempt(r, () => invoke("ring_dnd_settings"));
        });
        dndToggle = t;
        const c = el("span", "set-control");
        c.append(t);
        r.append(ic, l, c);
        app.append(r);
      }
      if (!PHONE && atStart !== null) {
        // A single switch too: this computer as a screen at each start.
        // Off unless chosen; the TVs page's own switch lasts until Kagaz
        // closes.
        const r = el("div", "set-row set-door set-switch");
        const ic = el("span", "set-door-icon ic");
        ic.innerHTML = KagazIcons.svg("tv");
        const l = el("label", "set-label");
        l.append(el("span", "", "Show screens here when Kagaz starts"), el("span", "muted small", "Lists this computer as a screen for your phones and computers each time Kagaz opens. Off: turn it on on the TVs page when you need it."));
        const t = el("input", "toggle");
        t.type = "checkbox";
        t.id = "set-here-start";
        l.htmlFor = t.id;
        t.checked = atStart === "on";
        t.addEventListener("change", () => {
          const want = t.checked;
          KagazSet.attempt(r, async () => { await invoke("pref_set", { key: "screen_here_at_start", value: want ? "on" : "off" }); atStart = want ? "on" : "off"; }, () => { t.checked = !want; });
        });
        const c = el("span", "set-control");
        c.append(t);
        r.append(ic, l, c);
        app.append(r);
      }
      app.append(door("file", "Where things are saved", folder ? folder.label : "Screenshots, recordings, scans", () => openPage("saving")));
      if (power) app.append(door("bolt", "Power", power === "battery" ? "Battery" : "Performance", () => openPage("power")));
      app.append(door("info", "About Kagaz", "Licence", () => openPage("about")));
      list.append(app);
      if (kinds.length) drawDevices(list);
    }
    field.addEventListener("input", () => {
      typed = field.value;
      drawList();
    });
    drawList();
  }

  async function show() {
    if (KagazNav.has("settings-sub")) return;
    delete $("settings").dataset.title;
    await drawIndex();
  }

  return { show };
})();
