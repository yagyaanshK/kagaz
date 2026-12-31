// Places and rooms (places.js): where every device is. One list of places
// (home, an office, a parent's home), each with its rooms, shared by all
// kinds of device and kept by the app (kagaz-core places). Which place is
// looked at, and which rooms are "mine", is kept on this phone or computer
// alone, so two people see their own rooms of the same home.
//
// Kagaz goes to a place by itself only on arriving there, and only when the
// router itself says which place it is; otherwise it asks.
// Uses app.js's $ and invoke; ask.js's KagazAsk; icons.js's KagazIcons.

const KagazPlaces = (() => {
  const KEPT = "kz-places";
  const ANYWHERE = "*";
  const AWAY_FOR = 10 * 60 * 1000; // gone this long, coming back is arriving

  let data = null; // { places, devices }, once read
  let trouble = "";
  let here = { place: null, sure: false, unknown: false };
  let asked = 0; // when the network was last looked at
  const kept = (() => {
    let v = null;
    try { v = JSON.parse(localStorage.getItem(KEPT)); } catch (_) {}
    v = v && typeof v === "object" ? v : {};
    return { at: v.at || "", last: v.last || "", gone: v.gone || 0, views: v.views && typeof v.views === "object" ? v.views : {} };
  })();
  function keep() {
    try { localStorage.setItem(KEPT, JSON.stringify(kept)); } catch (_) {}
  }

  function el(tag, cls, text) {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text !== undefined) e.textContent = text;
    return e;
  }
  function icon(name) {
    const i = el("span", "ic");
    i.innerHTML = KagazIcons.svg(name);
    return i;
  }
  const count = (n, word) => `${n} ${word}${n === 1 ? "" : "s"}`;

  // ---------- the lists ----------

  // Before the list is read (or when it cannot be) there is one home with
  // no rooms, so every device still shows.
  const NONE = [{ id: "home", name: "Home", rooms: [], known: false }];
  const all = () => (data ? data.places : NONE);
  const find = (id) => all().find((p) => p.id === id) || null;
  const place = () => find(kept.at) || all()[0];
  const spot = (key) => (data && data.devices[key]) || { place: place().id, room: "" };
  const several = () => all().length > 1;
  // The device is at the place looked at (or goes along to any).
  const at = (key) => { const s = spot(key).place; return s === ANYWHERE || s === place().id; };
  function room(key) {
    const s = spot(key), p = find(s.place);
    return (p && p.rooms.find((r) => r.id === s.room)) || null;
  }
  const placeName = (key) => (find(spot(key).place) || { name: "" }).name;
  // Surely at another place than the device: what works only on its own
  // network cannot be reached now.
  const apart = (key) => !!(here.sure && here.place && spot(key).place !== ANYWHERE && spot(key).place !== here.place);

  function take(v) {
    data = { places: v.places, devices: v.devices || {} };
    trouble = "";
    if (!find(kept.at)) { kept.at = data.places[0].id; keep(); }
    return v;
  }

  // The places as they are now, with the devices of these keys in them.
  async function settle(keys) {
    try { take(await invoke("places_settle", { at: kept.at, keys: keys || [] })); } catch (e) { trouble = String(e); }
  }
  async function change(what) {
    const v = take(await invoke("place_change", { change: what }));
    return v.made || true;
  }

  // ---------- which rooms show ----------

  function view() {
    const p = place(), v = kept.views[p.id] || {};
    const rooms = (Array.isArray(v.rooms) ? v.rooms : []).filter((id) => p.rooms.some((r) => r.id === id));
    return { mine: v.mode === "mine" && rooms.length > 0, rooms };
  }
  function setView(mode, rooms) {
    const id = place().id;
    kept.views[id] = { mode, rooms: rooms || (kept.views[id] || {}).rooms || [] };
    keep();
  }

  // ---------- arriving ----------

  function go(id) {
    kept.at = id;
    keep();
  }
  // Looks at the network this device is on. True when Home should show
  // something else than before.
  async function look(now) {
    if (!now && Date.now() - asked < 20 * 1000) return false;
    asked = Date.now();
    let h;
    try { h = await invoke("places_here"); } catch (_) { return false; }
    const was = JSON.stringify([here, kept.at]);
    here = { place: h.place || null, sure: !!h.sure, unknown: !!h.unknown };
    if (here.place && here.sure) {
      const back = kept.gone && Date.now() - kept.gone > AWAY_FOR;
      if (here.place !== kept.last || back) kept.at = here.place;
      kept.last = here.place;
      kept.gone = 0;
      keep();
    } else if (!kept.gone && kept.last) {
      kept.gone = Date.now();
      keep();
    }
    return JSON.stringify([here, kept.at]) !== was;
  }

  // One line for Home when where this device is matters, or null.
  function line() {
    if (!several()) return null;
    const p = place();
    if (here.place && here.place !== p.id) {
      const h = find(here.place);
      return h && { text: here.sure ? `You're at ${h.name}.` : `This looks like ${h.name}'s network.`, action: `Show ${h.name}`, run: () => go(h.id) };
    }
    if (here.unknown) return { text: "Kagaz doesn't know this network yet.", action: "Which place is it?", run: () => whichPlace() };
    return null;
  }

  // ---------- sheets ----------

  // A sheet of rows, as the TVs' and the lights' sheets are.
  function sheet(title, sub, build) {
    return KagazAsk.ask((dlg, finish) => {
      dlg.classList.add("sheet", "tv-sheet", "place-sheet");
      dlg.appendChild(el("h3", "ask-title", title));
      if (sub) dlg.appendChild(el("p", "tv-sheet-state muted small", sub));
      const list = el("div", "tv-ways");
      const actions = el("div", "actions");
      const row = (ic, name, what, value, o = {}) => {
        const r = el("button", "tv-way" + (o.danger ? " danger-text" : ""));
        r.type = "button";
        const w = el("span", "tv-way-words");
        w.appendChild(el("span", "tv-way-name", name));
        if (what) w.appendChild(el("span", "tv-way-what", what));
        r.append(icon(ic), w);
        if (o.on !== undefined) {
          r.setAttribute("aria-pressed", String(!!o.on));
          if (o.on) r.appendChild(icon("check"));
        }
        r.addEventListener("click", () => (typeof value === "function" ? value(r) : finish(value)));
        list.appendChild(r);
        return r;
      };
      const head = (text) => list.appendChild(el("div", "tv-way-section", text));
      const press = (cls, text, value) => {
        const b = el("button", cls, text);
        b.type = "button";
        b.addEventListener("click", () => (typeof value === "function" ? value() : finish(value)));
        actions.appendChild(b);
        return b;
      };
      build({ row, head, press, list, dlg, finish });
      dlg.append(list, actions);
      if (!actions.children.length) press("", "Close", null);
    });
  }

  // A change the person asked for; what stops it is said where they are.
  async function attempt(what) {
    try {
      return await change(what);
    } catch (e) {
      const text = String(e);
      await KagazAsk.ask((dlg, finish) => {
        const ok = el("button", "accent", "OK");
        ok.type = "button";
        ok.addEventListener("click", () => finish(null));
        const row = el("div", "actions");
        row.appendChild(ok);
        dlg.append(el("p", "ask-title", text.replace(/^./, (c) => c.toUpperCase()) + (/[.?!]$/.test(text) ? "" : ".")), row);
      });
      return null;
    }
  }

  const roomsLine = (p) => (p.rooms.length ? count(p.rooms.length, "room") : "No rooms yet");
  const HERE_NOTE = "Kagaz opens this place by itself when this device is on this network.";

  // The place button's sheet: go to another place, and what can be done
  // with this one. True when anything changed.
  async function menu() {
    const p = place();
    const pick = await sheet("Places", "", ({ row, head }) => {
      for (const x of all()) row("home", x.name, [here.place === x.id ? "You're here" : "", roomsLine(x)].filter(Boolean).join(" · "), { go: x.id }, { on: x.id === p.id });
      row("plus", "Add a place", "An office, a parent's home", { add: true });
      head(p.name);
      if (p.rooms.length > 1) row("star", "Choose my rooms", "For My rooms, on this device only", { mine: true });
      row("tag", "Rename", "", { rename: true });
      if (here.place !== p.id) row("check", "I'm here now", HERE_NOTE, { here: true });
      if (several()) row("bin", "Remove this place", "", { remove: true }, { danger: true });
    });
    if (!pick) return false;
    if (pick.go) { go(pick.go); return true; }
    if (pick.add) return addPlace();
    if (pick.mine) return chooseMine();
    if (pick.here) return hereNow(p.id);
    if (pick.rename) {
      const name = await KagazAsk.name("Name this place", p.name, "Rename");
      return !!name && name !== p.name && !!(await attempt({ do: "place_rename", place: p.id, name }));
    }
    if (pick.remove && (await KagazAsk.confirm(`Remove ${p.name}?`, "Remove place", `Its rooms go. Its devices stay in Kagaz, under ${all().find((x) => x.id !== p.id).name}.`))) {
      const done = await attempt({ do: "place_remove", place: p.id });
      if (done) { delete kept.views[p.id]; keep(); }
      return !!done;
    }
    return false;
  }

  async function addPlace() {
    const name = await KagazAsk.name("Name the place", "", "Add place");
    if (!name) return false;
    const id = await attempt({ do: "place_add", name });
    if (!id) return false;
    go(id);
    if (!here.place && (await KagazAsk.confirm(`Are you at ${name} now?`, "Yes, I'm here", HERE_NOTE, "No"))) await hereNow(id);
    return true;
  }

  async function hereNow(id) {
    const done = await attempt({ do: "place_here", place: id });
    if (done) {
      await look(true);
      go(id);
    }
    return !!done;
  }

  async function whichPlace() {
    const pick = await sheet("Which place is this?", HERE_NOTE, ({ row }) => {
      for (const x of all()) row("home", x.name, roomsLine(x), { id: x.id });
      row("plus", "Another place", "", { add: true });
    });
    if (!pick) return false;
    return pick.add ? addPlace() : hereNow(pick.id);
  }

  // Which rooms "My rooms" shows. True when some were chosen.
  async function chooseMine() {
    const p = place(), chosen = new Set(view().rooms);
    const got = await sheet("My rooms", "Shown first on this device. Everyone's own phone keeps its own choice, and Everything is always one tap away.", ({ row, press, head, finish }) => {
      press("", "Cancel", null);
      const ok = press("accent", "Show these", () => finish([...chosen]));
      const dress = (r, on) => {
        r.setAttribute("aria-pressed", String(on));
        r.querySelector(".place-tick").classList.toggle("on", on);
        ok.disabled = !chosen.size;
      };
      for (const { floor, rooms } of floors(p)) {
        if (floor) head(floor);
        for (const r of rooms) {
          const b = row("home", r.name, "", (self) => {
            if (chosen.has(r.id)) chosen.delete(r.id); else chosen.add(r.id);
            dress(self, chosen.has(r.id));
          });
          const tick = el("span", "place-tick");
          tick.innerHTML = KagazIcons.svg("check");
          b.appendChild(tick);
          dress(b, chosen.has(r.id));
        }
      }
    });
    if (!got) return false;
    setView("mine", got);
    return true;
  }

  // The rooms of a place under their floors, in the order they are kept.
  function floors(p) {
    const out = [];
    for (const r of p.rooms) {
      let f = out.find((x) => x.floor === (r.floor || ""));
      if (!f) out.push((f = { floor: r.floor || "", rooms: [] }));
      f.rooms.push(r);
    }
    return out;
  }

  // One room's sheet: its name and floor, its place among the others, or
  // gone. True when anything changed.
  async function roomSheet(id) {
    const p = place(), r = p.rooms.find((x) => x.id === id);
    if (!r) return false;
    // Up and down among the rooms of its own floor.
    const near = p.rooms.filter((x) => (x.floor || "") === (r.floor || "")), i = near.indexOf(r);
    const pick = await sheet(r.name, r.floor || "", ({ row }) => {
      row("tag", "Name and floor", "", { edit: true });
      if (i > 0) row("up", "Move up", "", { move: -1 });
      if (i < near.length - 1) row("down", "Move down", "", { move: 1 });
      row("bin", "Remove room", "Its devices stay, in no room", { remove: true }, { danger: true });
    });
    if (!pick) return false;
    if (pick.move) {
      const order = p.rooms.map((x) => x.id);
      const a = order.indexOf(id), b = order.indexOf(near[i + pick.move].id);
      [order[a], order[b]] = [order[b], order[a]];
      return !!(await attempt({ do: "room_order", place: p.id, order }));
    }
    if (pick.remove) return !!(await attempt({ do: "room_remove", place: p.id, room: id }));
    const v = await askRoom("Name and floor", r.name, r.floor, "Save", p);
    return !!v && !!(await attempt({ do: "room_set", place: p.id, room: id, ...v }));
  }

  // A room's name, and its floor for homes that have several.
  function askRoom(title, name, floor, ok, p) {
    return KagazAsk.ask((dlg, finish) => {
      const form = el("form");
      form.method = "dialog";
      const field = (text, value, hint) => {
        const l = el("label", "ask-title place-field", text);
        const f = el("input");
        f.type = "text";
        f.value = value || "";
        f.autocomplete = "off";
        f.maxLength = 40;
        if (hint) f.placeholder = hint;
        l.appendChild(f);
        return [l, f];
      };
      const [nameL, nameF] = field("Name", name, "Bedroom");
      const [floorL, floorF] = field("Floor (optional)", floor, "Upstairs");
      const list = el("datalist");
      list.id = "place-floors";
      for (const f of new Set(p.rooms.map((x) => x.floor).filter(Boolean))) list.appendChild(Object.assign(el("option"), { value: f }));
      floorF.setAttribute("list", list.id);
      const row = el("div", "actions");
      const no = el("button", "", "Cancel"), yes = el("button", "accent", ok);
      no.type = "button";
      yes.type = "submit";
      no.addEventListener("click", () => finish(null));
      row.append(no, yes);
      form.append(el("h3", "ask-title", title), nameL, floorL, list, row);
      form.addEventListener("submit", (ev) => {
        ev.preventDefault();
        if (nameF.value.trim()) finish({ name: nameF.value.trim(), floor: floorF.value.trim() });
      });
      dlg.appendChild(form);
      setTimeout(() => nameF.focus(), 0);
    });
  }

  // A new room at a place (the one looked at): its id, or null.
  async function addRoom(placeId) {
    const p = find(placeId) || place();
    const v = await askRoom("New room", "", "", "Add room", p);
    return v && attempt({ do: "room_add", place: p.id, ...v });
  }

  // Where a device is: a room of its place, none, or another place. True
  // when it was moved.
  async function chooseSpot(key, name, startAt) {
    if (!data) await settle([key]);
    const s = spot(key);
    const p = find(startAt || s.place) || place();
    const mine = s.place === p.id;
    const pick = await sheet(`Room for ${name}`, several() ? p.name : "", ({ row, head }) => {
      for (const r of p.rooms) row("home", r.name, r.floor, { room: r.id }, { on: mine && s.room === r.id });
      row("minus", "No room", "", { room: "" }, { on: mine && !s.room });
      row("plus", "New room", "", { fresh: true });
      const others = all().filter((x) => x.id !== p.id);
      if (others.length || s.place === ANYWHERE || key.startsWith("remote:")) {
        head("Somewhere else");
        for (const x of others) row("forward", x.name, roomsLine(x), { other: x.id });
        row("globe", "Every place", "For one that goes along with you", { any: true }, { on: s.place === ANYWHERE });
      }
    });
    if (!pick) return false;
    if (pick.other) return chooseSpot(key, name, pick.other);
    if (pick.any) return !!(await attempt({ do: "put", key, place: ANYWHERE, room: "" }));
    const id = pick.fresh ? await addRoom(p.id) : pick.room;
    if (id === null || id === undefined || id === false) return false;
    return !!(await attempt({ do: "put", key, place: p.id, room: id }));
  }

  return {
    ANYWHERE, settle, look, line, place, all, several, find, spot, at, room, placeName, apart, floors,
    view, setView, chooseMine, menu, roomSheet, addRoom, chooseSpot, change, attempt, trouble: () => trouble, here: () => here,
  };
})();
