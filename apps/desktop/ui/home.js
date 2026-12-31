// Home: the place looked at (places.js) room by room, each device a tile.
// A tile's icon switches the device where it can be switched; the rest of
// the tile opens it. Above the rooms: which place, "My rooms" or everything,
// what needs a look (chips) and the person's favourites. Below them the
// devices in no room, by kind, one line on what was found nearby
// (nearby.js), and "Add a device" (a kind, then a brand, then that brand's
// sign-in or search). Arrange puts devices in rooms and stars favourites.
//
// Home reads what Kagaz already knows and asks only the lights on screen
// how they are (they answer in a moment and may be changed by Alexa or a
// wall switch). It never signs in to a cloud account (OneTouch keeps one
// session per account, so a sign-in here would sign the person's other
// phone out), and never asks a fan until its switch is tapped: a fan takes
// only so many connections.
// Uses app.js's globals: $, invoke, selectCategory, devices, rescan,
// printBrand, title, printerBrand, savedPrinters, stateLine, printerKey,
// checkPrinters, select; onetouch.js's otOpenByName, otCallByName.

const KagazHome = (() => {
  let lastScan = 0;
  let addKind = null; // the kind whose brands are shown in Add a device
  let arranging = false; // rooms and favourites are being set

  function el(tag, cls, text) {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text !== undefined) e.textContent = text;
    return e;
  }
  function button(cls, html, label) {
    const b = el("button", cls);
    b.type = "button";
    if (html) b.innerHTML = html;
    if (label) b.setAttribute("aria-label", label);
    return b;
  }

  // ---------- favourites ----------
  // Kept on this device, as "kind:name" keys, in the order they were starred.
  const FAV_KEY = "kagaz.home.favourites";
  function favs() {
    try {
      const v = JSON.parse(localStorage.getItem(FAV_KEY) || "[]");
      return Array.isArray(v) ? v : [];
    } catch (e) {
      return [];
    }
  }
  function setFavs(list) {
    try {
      localStorage.setItem(FAV_KEY, JSON.stringify(list));
    } catch (e) {}
  }
  const favKey = (kind, name) => `${kind}:${name.trim().toLowerCase()}`;

  // ---------- tiles ----------

  const drawn = new Map(); // a device's id -> its tiles on screen, to keep them true
  let heads = []; // the rooms' headings, likewise

  // How a device is now: { words, on, can, busy, why, tint, tone }.
  function now(d) {
    const n = d.now ? d.now() || {} : {};
    const far = d.local && KagazPlaces.apart(d.id);
    if (far || n.why === "away") {
      // Out of reach at its own place is just that; elsewhere, it is where
      // the device is that matters.
      const h = KagazPlaces.here(), home = KagazPlaces.spot(d.id).place;
      const where = h.place === home ? "" : KagazPlaces.several() || h.unknown ? KagazPlaces.placeName(d.id) : "";
      if (far || where) return { ...n, words: `Only works at ${where}`, on: far ? false : n.on, can: !far, tone: "" };
    }
    return { words: d.sub || "", tone: d.tone || "", can: true, ...n };
  }

  // A tile: the device's icon, name and how it is. The icon is a switch of
  // its own when the device has one. A doorbell's tile adds Live and Call,
  // the two things it is opened for. `named`: say which room it is in.
  function tile(d, named) {
    const t = el("div", "home-tile");
    const main = button("tile-main");
    const mark = d.power && !arranging ? button("tile-switch") : el("span", "tile-lead");
    const face = Object.assign(el("span", "tile-icon"), { innerHTML: KagazIcons.svg(d.icon) });
    mark.append(face);
    const text = el("span", "tile-text"), sub = el("span", "tile-sub");
    text.append(el("span", "tile-name", d.name), sub);
    if (d.power && !arranging) {
      t.append(mark);
      t.classList.add("has-switch");
      mark.addEventListener("click", () => d.power(!now(d).on));
    } else {
      main.append(mark);
    }
    main.append(text);
    main.addEventListener("click", arranging ? () => move(d) : d.open);
    t.append(main);
    if (!arranging && d.actions && d.actions.length) {
      const row = el("span", "tile-actions");
      for (const a of d.actions) {
        const b = button("tile-act", KagazIcons.label(a.icon, a.label));
        b.title = a.title || a.label;
        b.addEventListener("click", a.run);
        row.append(b);
      }
      t.append(row);
      t.classList.add("has-actions");
    }
    if (arranging && d.key) {
      const on = favs().includes(d.key);
      const star = button("tile-star" + (on ? " on" : ""), KagazIcons.svg("star"), on ? `Remove ${d.name} from favourites` : `Add ${d.name} to favourites`);
      star.setAttribute("aria-pressed", String(on));
      star.addEventListener("click", () => {
        const list = favs().filter((k) => k !== d.key);
        if (!on) list.push(d.key);
        setFavs(list);
        show();
      });
      t.append(star);
    }
    const dress = () => {
      const n = now(d), r = KagazPlaces.room(d.id);
      for (const c of ["on", "warn", "bad", "busy"]) t.classList.toggle(c, c === "on" ? !!n.on || n.tone === "on" : c === "busy" ? !!n.busy : n.tone === c);
      face.style.setProperty("--glow", n.tint || "");
      face.classList.toggle("lit", !!n.tint);
      sub.textContent = arranging ? (r ? r.name : KagazPlaces.spot(d.id).place === KagazPlaces.ANYWHERE ? "At every place" : "Not in a room") : [named && r ? r.name : "", n.words].filter(Boolean).join(" \u00b7 ");
      if (d.power && !arranging) {
        mark.disabled = !n.can;
        mark.setAttribute("aria-pressed", String(!!n.on));
        mark.setAttribute("aria-label", `${d.name}: turn ${n.on ? "off" : "on"}`);
        mark.title = n.can ? `Turn ${n.on ? "off" : "on"}` : "";
      }
    };
    dress();
    if (!drawn.has(d.id)) drawn.set(d.id, []);
    drawn.get(d.id).push(dress);
    return t;
  }
  async function move(d) {
    if (await KagazPlaces.chooseSpot(d.id, d.name)) show();
  }

  // One device changed: its tiles, its room's heading and the chips follow,
  // where they stand.
  function changed(id) {
    if ($("home").classList.contains("hidden")) return;
    for (const f of drawn.get(id) || []) f();
    for (const f of heads) f();
    drawChips();
  }

  // ---------- rooms and kinds ----------

  const FIRST = 6; // of a kind's devices in no room, before Show all
  const opened = new Set(); // kinds whose every device shows, while the app runs

  function sectionHead(text, status, ...ends) {
    const h = el("div", "section-head home-room-head");
    const words = el("div", "home-room-words");
    const note = el("span", "home-status", status || "");
    words.append(el("h2", "section-title", text), note);
    h.append(words, ...ends);
    return { h, note };
  }
  function tiles(list, named) {
    const box = el("div", "home-tiles");
    box.append(...list.map((d) => tile(d, named)));
    return box;
  }

  // A room: how many of its things are on, one button for all of them off.
  function roomBox(r, list) {
    const box = el("section", "home-room");
    const off = button("link home-off");
    off.textContent = "All off";
    off.setAttribute("aria-label", `Turn off everything in ${r.name}`);
    off.addEventListener("click", () => allOff(list));
    const edit = button("link home-room-edit");
    edit.textContent = "Edit";
    edit.setAttribute("aria-label", `Edit the room ${r.name}`);
    edit.addEventListener("click", async () => { if (await KagazPlaces.roomSheet(r.id)) show(); });
    const { h, note } = sectionHead(r.name, "", arranging ? edit : off);
    const can = list.filter((d) => d.power);
    const dress = () => {
      const on = can.filter((d) => now(d).on).length;
      note.textContent = !list.length ? "Nothing here yet" : !can.length ? "" : on ? `${on} on` : "Off";
      off.classList.toggle("hidden", !on);
    };
    dress();
    heads.push(dress);
    box.append(h, tiles(list));
    return box;
  }
  // The lights all at once; the fans one after another, as each takes the
  // Bluetooth radio for itself.
  async function allOff(list) {
    const on = list.filter((d) => d.power && now(d).on && now(d).can);
    for (const d of on) if (d.kind !== "fans") d.power(false);
    for (const d of on) if (d.kind === "fans") await d.power(false);
  }

  // Devices in no room, by kind.
  function kindBox(kind, list) {
    const box = el("section", "home-kind");
    const go = button("link home-open");
    go.textContent = "Open";
    go.setAttribute("aria-label", `Open ${kind.title}`);
    go.addEventListener("click", kind.open);
    const every = arranging || opened.has(kind.id) || list.length <= FIRST + 1;
    box.append(sectionHead(kind.title, kind.status, go).h, tiles(every ? list : list.slice(0, FIRST)));
    if (!every) {
      const more = button("link home-more");
      more.textContent = `Show all ${list.length}`;
      more.addEventListener("click", () => { opened.add(kind.id); show(); });
      box.append(more);
    }
    return box;
  }

  // ---------- what Kagaz knows, kind by kind ----------
  // Every device has a lasting `id` (its place and room are kept by it);
  // `local` ones work only on the network they are on.
  const byName = (a, b) => a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: "base" });
  const DOOR_ICON = { door: "doorbell", indoor: "indoor", guard: "guard" };
  const DOOR_WORDS = { door: "Door station", indoor: "Indoor monitor", guard: "Guard phone" };

  async function doorbellKind() {
    const [calls, ot, stations] = await Promise.all([
      invoke("calls_status").catch(() => null),
      invoke("onetouch_peek").catch(() => null),
      invoke("doorbell_stations").catch(() => null),
    ]);
    const kindOf = { "0": "door", "1": "door", "2": "indoor", "3": "guard" };
    const items = new Map();
    for (const d of (ot && ot.devices) || []) {
      items.set(d.name.trim().toLowerCase(), { name: d.name, kind: kindOf[d.kind] || "door", live: d.can_monitor, cloud: true });
    }
    const lineUp = !!(calls && calls.enabled && calls.line === "up");
    for (const d of (calls && calls.devices) || []) {
      if (d.kind === "apps") continue;
      const key = d.name.trim().toLowerCase();
      const had = items.get(key);
      items.set(key, { name: d.name, kind: d.kind || (had && had.kind) || "door", live: had ? had.live : false, cloud: true, offline: !d.online, callable: true });
    }
    for (const s of (stations && stations.stations) || []) {
      const key = s.name.trim().toLowerCase();
      if (!items.has(key)) items.set(key, { name: s.name, kind: "door", live: false, cloud: false });
    }
    const signedUp = (ot && (ot.logged_in || ot.remembered)) || items.size;
    if (!signedUp) return null;
    const status = lineUp ? "Ringing here" : calls && calls.enabled ? "Not connected yet" : "Not ringing here";
    const open = () => selectCategory("doorbell");
    const devs = [];
    for (const d of items.values()) {
      const sub = [DOOR_WORDS[d.kind] || "Device", d.offline ? "offline" : "", d.cloud ? "" : "this network"].filter(Boolean).join(" · ");
      const actions = [];
      if (d.cloud && d.live && !d.offline) actions.push({ icon: "eye", label: "Live", title: `Watch ${d.name} live`, run: () => { open(); if (typeof otOpenByName === "function") otOpenByName(d.name); } });
      if (d.cloud && d.callable && lineUp && !d.offline) actions.push({ icon: "phone", label: "Call", title: `Call ${d.name}`, run: () => { open(); if (typeof otCallByName === "function") otCallByName(d.name); } });
      devs.push({
        id: `doorbell:${d.name.trim().toLowerCase()}`, local: !d.cloud, key: favKey("doorbell", d.name), name: d.name, sub, icon: DOOR_ICON[d.kind] || "doorbell", actions,
        open: () => { open(); if (d.cloud && typeof otOpenByName === "function") otOpenByName(d.name); },
      });
    }
    if (!items.size) devs.push({ id: "doorbell:onetouch", name: "OneTouch", sub: ot && ot.logged_in ? "Signed in" : "Open to sign in again", icon: "doorbell", open });
    const chip = calls && calls.enabled && !lineUp ? { icon: "doorbell", text: "Doorbell not connected", tone: "warn", open } : null;
    return { id: "doorbell", icon: "doorbell", title: "Doorbell", status, devices: devs, open, chips: chip ? [chip] : [], count: items.size };
  }

  async function camerasKind() {
    const cam = await invoke("cameras_status").catch(() => null);
    if (!cam || !cam.logged_in) return null;
    const brandOf = (c) => KagazBrands.byId("security", c.brand || "tapo") || KagazBrands.byId("security", "tapo");
    const names = [...new Set((cam.cameras || []).map((c) => brandOf(c).name))];
    const open = () => selectCategory("cameras");
    const devs = (cam.cameras || []).map((c) => ({ id: `cameras:${c.device_id || `${c.brand || "tapo"}:${c.name}`}`, key: favKey("cameras", c.name), name: c.name, sub: brandOf(c).name, icon: "cameras", open }));
    if (!devs.length) devs.push({ id: "cameras:all", name: "Your cameras", sub: "Open to watch", icon: "cameras", open });
    return { id: "cameras", icon: "cameras", title: "Security cameras", status: names.join(", ") || "Tapo", devices: devs, open, chips: [], count: (cam.cameras || []).length };
  }

  // The printers the person added, each with how it is now.
  function printersKind() {
    if (!savedPrinters || !savedPrinters.length) return null; // not read yet, or none
    const open = () => { printBrand = null; selectCategory("print"); };
    let trouble = 0;
    const devs = savedPrinters.map((d) => {
      const key = printerKey(d);
      const [cls, words] = stateLine(d);
      if (cls === "cap-warn" || cls === "cap-bad") trouble++;
      const b = printerBrand(d);
      return {
        id: `print:${key}`, local: true, key: favKey("print", title(d)), name: title(d), sub: [b && b.name, words].filter(Boolean).join(" · "), icon: "print",
        tone: cls === "cap-warn" ? "warn" : cls === "cap-bad" ? "bad" : "",
        open: () => {
          open();
          const i = devices.findIndex((x) => printerKey(x) === key);
          if (i >= 0) select(i);
        },
      };
    });
    const chips = trouble ? [{ icon: "print", text: trouble === 1 && savedPrinters.length === 1 ? "Printer needs a look" : `${trouble} printer${trouble === 1 ? " needs" : "s need"} a look`, tone: "warn", open }] : [];
    return { id: "print", icon: "print", title: "Printers & scanners", status: "", devices: devs, open, chips, count: devs.length };
  }

  // The fans the person added, as last seen (the Fans page looks for them;
  // Home does not, so it opens at once), each with its switch.
  async function fansKind() {
    const data = await invoke("fans_saved").catch(() => null);
    if (!data || !data.fans.length) return null;
    const open = () => selectCategory("fans");
    KagazFans.home.take(data);
    const devs = data.fans.slice().sort(byName).map((f) => ({
      id: `fans:${f.id}`, local: true, key: favKey("fans", f.name), name: f.name, icon: "fan", open,
      now: () => ({ can: true, ...KagazFans.home.tile(f) }), power: (on) => KagazFans.home.power(f, on),
    }));
    return { id: "fans", icon: "fan", title: "Fans", status: "", devices: devs, open, chips: [], count: devs.length };
  }

  // The lights the person added, each with its switch.
  async function lightsKind() {
    const data = await invoke("lights_saved").catch(() => null);
    if (!data || !data.lights.length) return null;
    const open = () => selectCategory("lights");
    KagazLights.home.take(data);
    const devs = data.lights.slice().sort(byName).map((l) => ({
      id: `lights:${l.id}`, key: favKey("lights", l.name), name: l.name, icon: "bulb", open: () => KagazLights.home.open(l.id),
      now: () => KagazLights.home.tile(l.id), power: (on) => KagazLights.home.power(l.id, on),
    }));
    return { id: "lights", icon: "bulb", title: "Lights", status: "", devices: devs, open, chips: [], count: devs.length };
  }

  // The purifiers the person added, as last seen (the page looks for
  // them; Home does not).
  async function purifiersKind() {
    const data = await invoke("purifiers_saved").catch(() => null);
    if (!data || !data.purifiers.length) return null;
    const open = () => selectCategory("purifiers");
    const devs = data.purifiers.map((p) => ({ id: `purifiers:${p.id}`, local: true, key: favKey("purifiers", p.name), name: p.name, sub: KagazPurifiers.homeWords(p), icon: "purifier", open }));
    return { id: "purifiers", icon: "purifier", title: "Air purifiers", status: "Philips", devices: devs, open, chips: [], count: devs.length };
  }

  // The TVs the person added.
  async function tvsKind() {
    if (typeof KagazTvs === "undefined") return null;
    const list = await KagazTvs.saved();
    if (!list || !list.length) return null;
    const open = () => selectCategory("tvs");
    const devs = list.map((t) => ({ id: `tvs:${t.name}`, local: true, key: favKey("tvs", t.name), name: KagazTvs.shown(t), sub: KagazTvs.homeWords(t), icon: "tv", open }));
    return { id: "tvs", icon: "tv", title: "TVs & displays", status: "", devices: devs, open, chips: [], count: devs.length };
  }

  // The person's computers and phones, as last known (their page checks
  // them; Home does not, so it opens at once).
  async function remoteKind() {
    if (typeof KagazRemote === "undefined") return null;
    const data = await invoke("remote_saved").catch(() => null);
    // A computer that only shares itself has the kind too: its settings
    // are there.
    const shared = typeof KagazShare !== "undefined" && KagazShare.current() && KagazShare.current().settings && KagazShare.current().settings.on;
    if (!data || (!data.devices.length && !shared)) return null;
    const open = () => selectCategory("remote");
    const devs = data.devices.map((d) => ({
      id: `remote:${d.id}`, key: favKey("remote", d.name), name: d.name, sub: KagazRemote.homeWords(d), icon: KagazRemote.shapeIcon(d),
      tone: KagazRemote.within(d.id) ? "on" : "",
      open: () => { open(); KagazRemote.open(d.id); },
    }));
    return { id: "remote", icon: "computer", title: "Computers & phones", status: shared && !devs.length ? "This computer is shared" : "", devices: devs, open, chips: [], count: devs.length };
  }

  // The society's gate: who is waiting, when signed in (or looking at the sample).
  function societyKind() {
    if (typeof KagazSociety === "undefined") return null;
    const st = KagazSociety.homeState();
    if (!st) return null;
    const open = () => selectCategory("society");
    const answer = () => { open(); KagazSociety.open("visitors"); };
    const devs = st.pending.map((v) => ({
      id: "society:gate", name: v.name, sub: `${v.company ? v.company + " " : ""}${v.kind} at ${v.gate} · tap to answer`, icon: "guest", tone: "warn", open: answer,
    }));
    if (!st.pending.length) devs.push({ id: "society:gate", name: "Nobody at the gate", sub: "Open to allow someone in ahead of time", icon: "society", open });
    const n = st.pending.length;
    const chips = n ? [{ icon: "guest", text: `${n} at the gate`, tone: "warn", open: answer }] : [];
    return { id: "society", icon: "society", title: "Society gate", status: st.status, devices: devs, open, chips, count: 0 };
  }

  // The kinds the person has something of, by name: Home lists those,
  // and so does the navigation (shell.js), each by the name it shows.
  const byTitle = (a, b) => a.title.localeCompare(b.title, undefined, { sensitivity: "base" });
  async function kindsNow() {
    const kinds = await Promise.all([doorbellKind(), camerasKind(), printersKind(), fansKind(), lightsKind(), purifiersKind(), tvsKind(), remoteKind(), societyKind()]);
    return kinds.filter(Boolean).sort(byTitle);
  }
  function tellShell(kinds) {
    if (typeof KagazShell !== "undefined") KagazShell.kinds(kinds.map((k) => k.id));
    kindNotes(kinds);
  }
  // For the navigation alone, when Home is not the page on screen.
  let asking = 0;
  async function kinds() {
    const mine = ++asking;
    const list = await kindsNow();
    if (mine === asking) tellShell(list);
  }

  // ---------- drawing Home ----------

  const KIND_ORDER = ["society", "doorbell", "lights", "fans", "purifiers", "tvs", "cameras", "print", "remote"];
  let drawing = 0;
  let shown = []; // the devices on screen
  let needs = []; // chips of what needs a look
  let bare = false; // nothing is set up yet
  let opening = null; // the first look at which place this is

  // What needs a look, most pressing first, then what is on.
  function drawChips() {
    const on = (kind) => shown.filter((d) => d.kind === kind && now(d).on).length;
    const lit = on("lights"), turning = on("fans");
    const chips = [
      ...needs,
      ...(lit ? [{ icon: "bulb", text: `${lit} light${lit === 1 ? "" : "s"} on`, open: () => selectCategory("lights") }] : []),
      ...(turning ? [{ icon: "fan", text: `${turning} fan${turning === 1 ? "" : "s"} on`, open: () => selectCategory("fans") }] : []),
    ];
    const row = $("home-chips");
    row.replaceChildren(...chips.map((c) => {
      const b = button("status-chip" + (c.tone ? " " + c.tone : ""), KagazIcons.label(c.icon, c.text));
      b.setAttribute("role", "listitem");
      b.addEventListener("click", c.open);
      return b;
    }));
    row.classList.toggle("hidden", !chips.length || arranging);
  }

  // The place on show, as the bar's title (shell.js puts it there).
  const placeName = el("span", "home-place-name", "Home");
  const placeBtn = button("home-place");
  placeBtn.append(placeName, Object.assign(el("span", "ic"), { innerHTML: KagazIcons.svg("down") }));
  placeBtn.setAttribute("aria-haspopup", "dialog");
  placeBtn.addEventListener("click", async () => { if (await KagazPlaces.menu()) show(); });

  // The place, and which of its rooms show.
  function drawTop(canChoose) {
    const p = KagazPlaces.place(), v = KagazPlaces.view();
    placeName.textContent = p.name;
    placeBtn.setAttribute("aria-label", `${p.name}: choose a place`);
    const mine = v.mine && !arranging;
    $("home-view").classList.toggle("hidden", !canChoose || arranging);
    $("home-view-mine").setAttribute("aria-pressed", String(mine));
    $("home-view-all").setAttribute("aria-pressed", String(!mine));
    $("home-arrange").textContent = arranging ? "Done" : "Arrange";
    $("home-arrange").classList.toggle("hidden", bare || !!KagazPlaces.trouble());
    $("home-top").classList.toggle("hidden", $("home-arrange").classList.contains("hidden") && $("home-view").classList.contains("hidden"));
    $("home-arrange-hint").classList.toggle("hidden", !arranging);
    const line = arranging ? null : KagazPlaces.line();
    const where = $("home-where");
    where.classList.toggle("hidden", !line && !KagazPlaces.trouble());
    where.replaceChildren();
    if (KagazPlaces.trouble()) {
      where.append(el("span", "", "Your rooms could not be read, so everything shows without them."));
      where.title = KagazPlaces.trouble();
    } else if (line) {
      const b = button("link");
      b.textContent = line.action;
      b.addEventListener("click", async () => { await line.run(); show(); });
      where.append(el("span", "", line.text), b);
    }
  }

  async function show() {
    const mine = ++drawing;
    // Which place this is comes first, but Home does not wait on it.
    if (!opening) opening = Promise.race([KagazPlaces.look(true), new Promise((r) => setTimeout(r, 600))]);
    const [kinds] = await Promise.all([kindsNow(), opening]);
    for (const k of kinds) for (const d of k.devices) d.kind = k.id;
    await KagazPlaces.settle([...new Set(kinds.flatMap((k) => k.devices.map((d) => d.id)))]);
    if (mine !== drawing) return; // a newer drawing is on its way
    asking++; // and none older for the navigation
    drawn.clear();
    heads = [];
    bare = !kinds.length;

    const rank = (d) => (KIND_ORDER.indexOf(d.kind) + 1 || 99);
    const here = kinds.flatMap((k) => k.devices).filter((d) => KagazPlaces.at(d.id)).sort((a, b) => rank(a) - rank(b));
    const p = KagazPlaces.place(), view = KagazPlaces.view();
    const only = view.mine && !arranging;
    const inRoom = (r) => here.filter((d) => KagazPlaces.spot(d.id).place === p.id && KagazPlaces.spot(d.id).room === r.id);
    const used = p.rooms.filter((r) => inRoom(r).length);
    needs = kinds.flatMap((k) => k.chips).filter((c) => c.tone === "warn");
    drawTop(p.rooms.length > 1 && used.length > 0);

    // Favourites, in the order they were starred.
    const fav = favs().map((k) => here.find((d) => d.key === k)).filter(Boolean);
    $("home-favs").replaceChildren(...(arranging ? [] : fav.map((d) => tile(d, true))));
    $("home-favs-box").classList.toggle("hidden", !fav.length || arranging);

    // The rooms, under their floors when the home has some.
    const root = document.createDocumentFragment();
    shown = [];
    for (const { floor, rooms } of KagazPlaces.floors(p)) {
      const boxes = [];
      for (const r of rooms) {
        const list = inRoom(r);
        if (only ? !view.rooms.includes(r.id) : !list.length && !arranging) continue;
        shown.push(...list);
        boxes.push(roomBox(r, list));
      }
      if (floor && boxes.length) root.append(el("h2", "home-floor", floor));
      root.append(...boxes);
    }
    if (arranging) {
      const add = button("add-device home-add-room", KagazIcons.label("plus", "Add a room"));
      add.addEventListener("click", async () => { if (await KagazPlaces.addRoom()) show(); });
      root.append(add);
    }
    // Those in no room.
    if (!only) {
      for (const k of kinds.slice().sort((a, b) => rank({ kind: a.id }) - rank({ kind: b.id }))) {
        const list = here.filter((d) => d.kind === k.id && !KagazPlaces.room(d.id));
        if (!list.length) continue;
        shown.push(...list);
        root.append(kindBox(k, list));
      }
    } else {
      const more = here.filter((d) => !shown.includes(d)).length;
      if (more) {
        const b = button("link home-more");
        b.textContent = `${more} more device${more === 1 ? "" : "s"} in ${p.name}`;
        b.addEventListener("click", () => { KagazPlaces.setView("all"); show(); });
        root.append(b);
      }
    }
    if (only) shown.push(...fav.filter((d) => !shown.includes(d)));
    $("home-rooms").replaceChildren(root);

    // Many devices and no room yet: how to have them by room.
    const hint = !arranging && !p.rooms.length && here.length > 3 && !KagazPlaces.trouble();
    $("home-rooms-hint").classList.toggle("hidden", !hint);
    $("home-empty").classList.toggle("hidden", !bare);
    $("home-none").classList.toggle("hidden", bare || arranging || here.some((d) => KagazPlaces.spot(d.id).place === p.id));
    $("home-none").textContent = `Nothing at ${p.name} yet. Add a device, or move one here with Arrange.`;
    drawChips();
    tellShell(kinds);
    if (typeof KagazNearby !== "undefined") KagazNearby.homeShown();
    if (typeof KagazBluetooth !== "undefined") KagazBluetooth.homeShown();
    askLights();

    // The added printers' states; their addresses are refreshed by a quiet
    // search now and then (a router can hand them new ones).
    checkPrinters();
    if (savedPrinters.length && Date.now() - lastScan > 5 * 60 * 1000 && !$("rescan").disabled) {
      lastScan = Date.now();
      rescan();
    }
  }

  // While Home is looked at, the lights on it are kept true and the network
  // is watched for another place.
  const looking = () => !$("home").classList.contains("hidden") && document.visibilityState === "visible";
  function askLights(all) {
    if (looking()) KagazLights.home.refresh(shown.filter((d) => d.kind === "lights").map((d) => d.id.slice(7)), all);
  }
  async function watch(all) {
    if (!looking()) return;
    askLights(all);
    if (await KagazPlaces.look(all) && looking()) show();
  }
  setInterval(watch, 20 * 1000);
  document.addEventListener("visibilitychange", () => watch());
  $("home").addEventListener("refresh", () => watch(true));

  function arrange(on) {
    if (arranging === on) return;
    arranging = on;
    if (on) KagazNav.push("home-arrange", () => arrange(false)); else KagazNav.pop("home-arrange");
    show();
  }
  $("home-arrange").addEventListener("click", () => arrange(!arranging));
  $("home-rooms-start").addEventListener("click", () => arrange(true));
  $("home-view-all").addEventListener("click", () => { KagazPlaces.setView("all"); show(); });
  // The first time, and again when it is on already: which rooms are mine.
  $("home-view-mine").addEventListener("click", async () => {
    const v = KagazPlaces.view();
    if (!v.mine && v.rooms.length) KagazPlaces.setView("mine");
    else if (!(await KagazPlaces.chooseMine())) return;
    show();
  });

  // The navigation's kinds carry a short note ("2 devices", "none added
  // yet"); the sidebar shows it where it has room for it.
  const KIND_EMPTY = { doorbell: "not set up yet", cameras: "not signed in yet", print: "none added yet", fans: "none added yet", lights: "none added yet", purifiers: "none added yet", tvs: "none added yet", remote: "none added yet", society: "not signed in yet" };
  function kindNotes(kinds) {
    for (const [cat, empty] of Object.entries(KIND_EMPTY)) {
      const note = document.querySelector(`#categories li[data-cat="${cat}"] .cat-note`);
      if (!note || note.closest(".ringing")) continue;
      const k = kinds.find((x) => x.id === cat);
      note.textContent = !k ? empty : k.count ? `${k.count} device${k.count === 1 ? "" : "s"}` : k.status || "";
    }
  }

  // Something changed (a printer search finished, a purifier added): redraw
  // if Home is on screen; else the navigation alone hears of it.
  function devicesChanged() {
    if (!$("home").classList.contains("hidden")) show();
    else kinds();
  }

  // ---------- Add a device ----------

  function showKinds() {
    addKind = null;
    KagazNav.pop("add-brands");
    $("add-title").textContent = "Add a device";
    $("add-sub").textContent = "What kind of device?";
    $("add-back").textContent = "← Home";
    $("add-note").textContent = "";
    $("add-grid").className = "choice-grid kinds";
    // A kind not supported yet opens its planned brands; their page says so.
    KagazBrands.fillKinds($("add-grid"), (k) => showBrands(k));
  }

  function showBrands(kind) {
    addKind = kind;
    $("add-note").textContent = "";
    KagazNav.push("add-brands", showKinds);
    $("add-title").textContent = kind.name;
    $("add-sub").textContent = kind.supported ? "Choose the brand." : "Coming soon. These are the brands planned first.";
    $("add-back").textContent = "← All kinds";
    $("add-grid").className = "choice-grid brands";
    KagazBrands.fill($("add-grid"), kind.id, (b) => pick(kind, b));
    $("main").scrollTop = 0;
  }

  function pick(kind, b) {
    if (!b.supported) {
      $("add-note").textContent = `Coming soon: Kagaz does not work with ${b.name} ${kind.name.toLowerCase()} yet.`;
      return;
    }
    $("add-note").textContent = "";
    if (kind.id === "doorbell" && b.id === "onetouch") {
      selectCategory("doorbell");
      setTimeout(() => {
        if (typeof otStatus !== "undefined" && otStatus && !otStatus.logged_in) $("ot-signin").click();
      }, 600);
    } else if (kind.id === "doorbell") {
      selectCategory("doorbell");
      addLocalStation();
    } else if (kind.id === "security") {
      selectCategory("cameras");
      if (b.id === "xiaomi") {
        invoke("xiaomi_signed_in").then((on) => { if (!on) showXiaomi(true); }).catch(() => {});
      }
    } else if (kind.id === "print") {
      printBrand = b.id === "other" ? null : b.id;
      selectCategory("print");
      rescan();
    } else if (kind.id === "fan") {
      selectCategory("fans");
      KagazFans.rescan();
    } else if (kind.id === "light") {
      selectCategory("lights");
      KagazLights.rescan();
    } else if (kind.id === "purifier") {
      selectCategory("purifiers");
      KagazPurifiers.rescan();
    } else if (kind.id === "tv") {
      selectCategory("tvs");
      KagazTvs.rescan();
    } else if (kind.id === "computer") {
      selectCategory("remote");
      KagazRemote.openAdd();
    } else if (kind.id === "society") {
      selectCategory("society");
      KagazSociety.open(b.id === "parkplus" ? "vehicles" : "visitors");
    }
  }

  function openAdd() {
    if (arranging) arrange(false);
    selectCategory("add");
    showKinds();
  }

  $("home-add").addEventListener("click", openAdd);
  $("add-back").addEventListener("click", () => (addKind ? showKinds() : selectCategory("home")));

  return { show, changed, devicesChanged, openAdd, kinds, list: kindsNow, bare: () => bare, placeButton: () => placeBtn };
})();
