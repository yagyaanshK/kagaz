// Smart lights: the ones the person added, by room, each with a switch and
// its brightness; a tap on one opens the rest (warm to cool white, colour,
// name, room). A room with several has one switch for all of them.
//
// Lights are controlled on the home network. A light needs its key first;
// `connect` gets the keys of all of them in one go. One that is not on this
// network is reached through its account, when that is signed in, and says
// so. A light out of reach stays listed, as a printer does.
//
// While a finger or the mouse is on a slider the light follows it: one
// order at a time to a light, the newest next, those between dropped.
// Uses app.js's globals: $, invoke, selectCategory; ask.js's KagazAsk;
// icons.js's KagazIcons.

const KagazLights = (() => {
  const OS = window.__KAGAZ_OS__ || "gnome";
  const byName = (a, b) => a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: "base" });
  let rooms = [];
  let lights = [];
  let connected = new Set(); // ids Kagaz has the key of
  let found = []; // on the network, not listed
  let schedules = []; // every saved schedule
  let place = null; // the home's latitude and longitude, once set
  const away = new Map(); // id -> what is wrong ("away", "offline", "key", "other") and its words
  const through = new Map(); // id -> whose server reaches it, when it is not on this network
  let scanning = false;
  let accounts = []; // the accounts lights came from: { id, login, label, room, folded }
  let trouble = new Map(); // account id -> why its last sync failed
  let removed = []; // lights the person took off the list, still in their account: { id, name, room, account }
  const turned = new Map(); // account id -> whether the person opened or closed its group
  let accountTimer = null; // the periodic account sync, while the page is up
  let lastScan = 0;
  let held = false; // a slider is held: nothing is redrawn under it
  let redraw = false;
  const lines = new Map(); // id -> { busy, next } orders on their way
  let sheetPaint = null; // the open light's sheet, to keep it true

  const icon = (name) => {
    const i = el("span", "ic");
    i.innerHTML = KagazIcons.svg(name);
    return i;
  };
  function el(tag, cls, text) {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text !== undefined) e.textContent = text;
    return e;
  }

  // ---------- how a light is ----------

  // A white's tint, from a warm bulb's to daylight.
  function white(cool) {
    const at = (cool ?? 40) / 100, mix = (a, b) => Math.round(a + (b - a) * at);
    return `rgb(${mix(255, 205)}, ${mix(190, 226)}, ${mix(112, 255)})`;
  }
  const colour = (c) => `hsl(${c.hue} ${c.strength}% ${Math.round(100 - c.strength * 0.42)}%)`;
  const glow = (s) => (s.mode === "colour" && s.colour ? colour(s.colour) : white(s.cool));

  function whiteName(cool) {
    return cool < 25 ? "Warm white" : cool < 60 ? "Soft white" : cool < 85 ? "Cool white" : "Daylight";
  }
  const HUES = [[12, "Red"], [40, "Orange"], [68, "Yellow"], [160, "Green"], [195, "Cyan"], [255, "Blue"], [290, "Purple"], [335, "Pink"], [360, "Red"]];
  const hueName = (h) => HUES.find(([to]) => h <= to)[1];

  function words(s) {
    if (!s) return "";
    if (!s.on) return "Off";
    const look = s.mode === "colour" && s.colour ? (s.colour.strength < 12 ? "White" : hueName(s.colour.hue)) : s.mode === "scene" ? "Scene" : s.cool != null ? whiteName(s.cool) : "On";
    return s.brightness != null ? `${look} · ${s.brightness}%` : look;
  }
  function standing(l) {
    if (!connected.has(l.id)) return "Not connected yet";
    if (inMusic(l)) return "Moving with the music";
    if (inTheatre(l)) return "Following the screen";
    if (returning(l)) return "Going back to how it was\u2026";
    const w = away.get(l.id);
    if (w) return w.why === "key" ? "Connect it again" : w.why === "away" ? "Not on this network" : w.why === "offline" ? "Offline" : "Needs a look";
    if (!l.last_state) return "Checking…";
    const mode = modeOf(l);
    return (mode && l.last_state.on ? `${modeMoves(l) ? "Moving" : words(l.last_state)} \u00b7 ${mode.name}` : words(l.last_state)) + (through.has(l.id) ? ` \u00b7 via\u00a0${through.get(l.id)}` : "");
  }
  const usable = (l) => connected.has(l.id) && !away.has(l.id) && !!l.last_state;
  const accountName = (a) => a.label || (a.brand === "alexa" ? `Alexa · ${a.login}` : a.login);
  const some = (n) => `${n} light${n === 1 ? "" : "s"}`;
  const homeWords = (l) => [l.room, l.last_state ? words(l.last_state) : ""].filter(Boolean).join(" · ") || "Not reached yet";

  // ---------- telling a light ----------

  // What a change looks like before the light has confirmed it, so the
  // page moves with the finger. The light's own answer replaces it.
  function expect(s, c) {
    if (c.kind === "power") return { ...s, on: c.value };
    const on = { ...s, on: true };
    if (c.kind === "brightness") return { ...on, brightness: c.value, mode: s.mode === "scene" ? "white" : s.mode };
    if (c.kind === "cool") return { ...on, cool: c.value, mode: "white" };
    if (c.kind === "colour") return { ...on, colour: c.value, mode: "colour" };
    return s;
  }

  async function tell(l, command) {
    if (l.last_state) l.last_state = expect(l.last_state, command);
    paint(l);
    // Over the internet a light cannot keep up with a finger: it is told
    // where the slider was let go.
    if (held && through.has(l.id)) return;
    const line = lines.get(l.id) || { busy: false, next: null };
    lines.set(l.id, line);
    line.next = command;
    if (line.busy) return;
    line.busy = true;
    try {
      while (line.next) {
        const c = line.next;
        line.next = null;
        const { through: whose, ...now } = await invoke("light_send", { id: l.id, command: c });
        away.delete(l.id);
        if (whose) through.set(l.id, whose); else through.delete(l.id);
        if (c.kind !== "read" && follows(l)) askDaylight(); // its pause begins or ends
        if (c.kind !== "read" && modeOf(l)) askModes(); // it is out of it
        // Under a held slider what the finger shows stays.
        if (!line.next && !held) l.last_state = now;
      }
    } catch (e) {
      line.next = null;
      through.delete(l.id);
      away.set(l.id, { why: (e && e.why) || "other", text: (e && e.text) || String(e) });
      held = false;
      // How it stood is no longer known to be true: ask when it is back.
      later();
    } finally {
      line.busy = false;
      paint(l);
    }
  }
  const read = (l) => {
    const line = lines.get(l.id);
    return line && line.busy ? null : tell(l, { kind: "read" });
  };

  // ---------- parts ----------

  function toggle(on, label, onChange) {
    const i = el("input", "tv-switch");
    i.type = "checkbox";
    i.setAttribute("role", "switch");
    i.setAttribute("aria-label", label);
    i.checked = on;
    i.addEventListener("change", () => onChange(i.checked));
    return i;
  }

  // A slider that tells the light while it is dragged, at most ten times a
  // second, and once more where it was let go.
  function slider(cls, label, min, max, onMove) {
    const r = el("input", "light-slider " + cls);
    r.type = "range";
    r.min = String(min);
    r.max = String(max);
    r.setAttribute("aria-label", label);
    let last = 0, timer = null;
    const go = () => { last = Date.now(); timer = null; onMove(Number(r.value)); };
    r.addEventListener("pointerdown", () => { held = true; });
    r.addEventListener("input", () => {
      fill(r);
      if (timer) return;
      const wait = 100 - (Date.now() - last);
      if (wait <= 0) go(); else timer = setTimeout(go, wait);
    });
    const end = () => {
      if (!held) return;
      held = false;
      if (redraw) render();
    };
    r.addEventListener("change", () => { clearTimeout(timer); end(); go(); });
    r.addEventListener("pointerup", end);
    r.addEventListener("pointercancel", end);
    return r;
  }
  function fill(r) {
    const at = (r.value - r.min) / (r.max - r.min);
    r.style.setProperty("--at", String(at));
  }
  function setSlider(r, v) {
    if (held && r === document.activeElement) return;
    r.value = String(v);
    fill(r);
  }

  function bulb() {
    const b = el("span", "light-icon");
    b.appendChild(icon("bulb"));
    return b;
  }
  // Moving, a light is drawn in the first of its colours.
  const shown = (l) => (modeMoves(l) ? modeColours(modeOf(l).look)[0] : glow(l.last_state));
  function tint(b, l) {
    const lit = usable(l) && l.last_state.on;
    b.classList.toggle("lit", lit);
    b.style.setProperty("--glow", lit ? shown(l) : "transparent");
  }

  // ---------- the page ----------

  function card(l) {
    const c = el("article", "light-card");
    c.dataset.id = l.id;
    const top = el("div", "light-top");
    const main = el("button", "light-main");
    main.type = "button";
    const text = el("span", "light-words");
    text.append(el("strong", "light-name", l.name), el("span", "light-standing muted small"));
    main.append(bulb(), text);
    main.addEventListener("click", () => sheet(l));
    top.append(main, toggle(false, `${l.name} on or off`, (on) => tell(l, { kind: "power", value: on })));
    c.appendChild(top);
    const dim = slider("light-dim", `Brightness of ${l.name}`, 1, 100, (v) => tell(l, { kind: "brightness", value: v }));
    c.appendChild(dim);
    c._l = l;
    dress(c);
    return c;
  }
  // Brings a card up to date where it stands.
  function dress(c) {
    const l = c._l, s = l.last_state, ok = usable(l);
    c.classList.toggle("on", ok && s.on);
    c.classList.toggle("away", !ok);
    tint(c.querySelector(".light-icon"), l);
    const st = c.querySelector(".light-standing");
    st.textContent = standing(l);
    const sw = c.querySelector(".tv-switch");
    sw.checked = ok && s.on;
    sw.disabled = !ok;
    const dim = c.querySelector(".light-dim");
    dim.hidden = !ok || s.brightness == null || inShow(l) || modeMoves(l);
    dim.classList.toggle("off", ok && !s.on);
    if (!dim.hidden) setSlider(dim, s.brightness);
  }

  // One light changed: its card, its room's switch, its sheet.
  function paint(l) {
    const c = document.querySelector(`#lights .light-card[data-id="${CSS.escape(l.id)}"]`);
    if (c) dress(c);
    document.querySelectorAll("#lights .light-room").forEach((r) => r._dress && r._dress());
    if (typeof KagazHome !== "undefined" && KagazHome.changed) KagazHome.changed(`lights:${l.id}`);
    if (sheetPaint) sheetPaint(l.id);
    drawConnect();
  }

  function roomBox(name, inside, only, where) {
    const box = el("section", "light-room");
    const head = el("div", "light-room-head");
    const text = el("div", "light-room-words");
    const note = el("span", "muted small");
    text.append(el("h3", "", [name || (only ? "Your lights" : "No room"), where].filter(Boolean).join(" \u00b7 ")), note);
    head.appendChild(text);
    if (inside.length > 1) {
      head.appendChild(toggle(false, name ? `All lights in ${name}` : "All these lights", (on) => {
        for (const l of inside) if (usable(l) && l.last_state.on !== on) tell(l, { kind: "power", value: on });
      }));
    }
    const cards = el("div", "light-cards");
    for (const l of inside) cards.appendChild(card(l));
    box.append(head, cards);
    box._dress = () => {
      const can = inside.filter(usable), on = can.filter((l) => l.last_state.on).length;
      note.textContent = !can.length ? `${inside.length} light${inside.length === 1 ? "" : "s"}` : !on ? (can.length === 1 ? "Off" : "All off") : on === inside.length ? (on === 1 ? "On" : "All on") : `${on} of ${inside.length} on`;
      const sw = head.querySelector(".tv-switch");
      if (sw) { sw.checked = on > 0; sw.disabled = !can.length; }
    };
    box._dress();
    return box;
  }

  // Lights heard that Kagaz cannot switch yet: one button for all.
  function drawConnect() {
    const again = lights.filter((l) => !connected.has(l.id) || (away.get(l.id) || {}).why === "key").length;
    const n = found.length + again;
    const box = $("lights-connect");
    box.classList.toggle("hidden", !n);
    if (n) {
      box.querySelector("h3").textContent = !found.length ? `${n === 1 ? "A light needs" : `${n} lights need`} connecting again` : `${n} ${lights.length ? "more " : ""}light${n === 1 ? "" : "s"} found on this network`;
      box.querySelector("p").textContent = n === 1 ? "Connect it to control it from here." : "Connect them once, all together, and control them from here.";
    }
    return n;
  }

  // The lights by the account they came from: the signed-in ones in their
  // order, then those added without an account, then the folded-away ones.
  function grouped(all, from) {
    const of = (a) => ({ account: a, inside: all.filter((l) => l.account === a.id) });
    const loose = all.filter((l) => !from.some((a) => a.id === l.account));
    return [...from.filter((a) => !a.folded).map(of), { account: null, inside: loose }, ...from.filter((a) => a.folded).map(of)].filter((g) => g.inside.length);
  }

  // By room, in the rooms' order. Two places may each have a Bedroom: with
  // several places, a room of another than the one on show says which.
  function roomBoxes(inside) {
    const boxes = [], left = new Set(inside);
    const box = (name, of, only, where) => {
      if (!of.length) return;
      of.forEach((l) => left.delete(l));
      boxes.push(roomBox(name, of.sort(byName), only, where));
    };
    const several = KagazPlaces.several();
    for (const p of several ? KagazPlaces.all() : [null]) {
      const at = [...left].filter((l) => !p || KagazPlaces.spot(`lights:${l.id}`).place === p.id);
      const where = p && p.id !== KagazPlaces.place().id ? p.name : "";
      for (const r of p ? p.rooms.map((x) => x.name) : rooms) box(r, at.filter((l) => l.room === r), false, where);
      if (p) box("", at.filter((l) => left.has(l)), false, where);
    }
    box("", [...left], !boxes.length);
    return boxes;
  }

  // One account's lights under its name. A signed-out account's start folded
  // away; opened, they work as any other.
  function accountBox({ account: a, inside }) {
    const id = a ? a.id : "", name = a ? accountName(a) : "Added directly";
    const folded = !!(a && a.folded);
    const box = el("section", "home-group light-account" + (folded ? " folded" : ""));
    const head = el("div", "home-group-head");
    const toggle = el("button", "home-group-toggle");
    toggle.type = "button";
    const kind = el("span", "kind-icon");
    kind.innerHTML = KagazIcons.svg("bulb");
    const text = el("span", "home-group-words");
    const bad = a && !folded && trouble.has(id);
    text.append(
      el("span", "home-group-title", name),
      el("span", "small home-status " + (bad ? "cap-warn" : "muted"), folded ? `Signed out · ${some(inside.length)}` : bad ? "Could not be brought up to date" : some(inside.length)),
    );
    const chevron = el("span", "home-chevron");
    chevron.setAttribute("aria-hidden", "true");
    chevron.innerHTML = KagazIcons.svg("down");
    toggle.append(kind, text, chevron);
    head.appendChild(toggle);
    if (a) {
      const manage = el("button", "icon light-account-manage");
      manage.type = "button";
      manage.title = "Manage this account";
      manage.setAttribute("aria-label", `Manage ${name}`);
      manage.innerHTML = KagazIcons.svg("settings");
      manage.addEventListener("click", () => connect(a.id));
      head.appendChild(manage);
    }
    const body = el("div", "light-account-body");
    body.append(...roomBoxes(inside));
    const set = (open) => {
      box.classList.toggle("open", open);
      toggle.setAttribute("aria-expanded", String(open));
      body.hidden = !open;
    };
    toggle.addEventListener("click", () => {
      const open = !box.classList.contains("open");
      turned.set(id, open);
      set(open);
    });
    set(turned.has(id) ? turned.get(id) : !folded);
    box.append(head, body);
    return box;
  }

  function render() {
    if (held) { redraw = true; return; }
    redraw = false;
    const root = document.createDocumentFragment();
    const groups = grouped(lights, accounts);
    // One account's lights, or lights with none, need no heading over them.
    if (groups.length === 1 && !(groups[0].account && groups[0].account.folded)) root.append(...roomBoxes(groups[0].inside));
    else for (const g of groups) root.appendChild(accountBox(g));
    $("lights-rooms").replaceChildren(root);

    const n = drawConnect();
    drawModes();
    drawShows();
    drawDaylight();
    $("lights-empty").classList.toggle("hidden", !!(lights.length || n || scanning));
    // Once there are lights, a quiet way to add more stays, so another
    // account or a sign-in from a different network is always one tap away.
    $("lights-more").classList.toggle("hidden", !lights.length);
    $("lights-more").textContent = accounts.length ? "Accounts and more lights" : "Connect more lights";
    const note = $("lights-note");
    note.classList.toggle("working", scanning);
    note.textContent = scanning && !lights.length ? "Looking for lights on this network…" : note.dataset.trouble || "";
    $("lights-rescan").disabled = scanning;
  }

  // ---------- one light's sheet ----------

  const WHITES = [[0, "Warm"], [35, "Soft"], [70, "Cool"], [100, "Daylight"]];
  const COLOURS = [[0, 100], [28, 100], [50, 100], [120, 90], [175, 90], [215, 100], [265, 85], [315, 80]];

  function sheet(l) {
    KagazAsk.ask((dlg, finish) => {
      dlg.classList.add("sheet", "tv-sheet", "light-sheet");
      const head = el("div", "light-sheet-head");
      const title = el("div", "light-words");
      const state = el("p", "tv-sheet-state muted small");
      title.append(el("h3", "ask-title", l.name), state);
      const b = bulb();
      const power = toggle(false, "On or off", (on) => tell(l, { kind: "power", value: on }));
      head.append(b, title, power);
      dlg.appendChild(head);
      const why = el("p", "cap-warn small"), busy = el("p", "small muted");
      dlg.append(why, busy);

      const controls = el("div", "light-controls");
      const block = (name, ...parts) => {
        const d = el("div", "light-block");
        d.append(el("span", "light-label", name), ...parts);
        controls.appendChild(d);
        return d;
      };
      const bright = slider("light-bright", "Brightness", 1, 100, (v) => tell(l, { kind: "brightness", value: v }));
      const brightBox = block("Brightness", bright);

      // White or colour: which of the two sets of controls shows. Choosing
      // one only shows it; the light changes when something is picked.
      let side = null;
      const tabs = el("div", "light-tabs");
      tabs.setAttribute("role", "group");
      tabs.setAttribute("aria-label", "White or colour");
      const tab = (id, name) => {
        const t = el("button", "light-tab", name);
        t.type = "button";
        t.addEventListener("click", () => { side = id; dressSheet(); });
        tabs.appendChild(t);
        return t;
      };
      const tabWhite = tab("white", "White"), tabColour = tab("colour", "Colour");
      controls.appendChild(tabs);

      const cool = slider("light-cool", "Warm to cool", 0, 100, (v) => tell(l, { kind: "cool", value: v }));
      const whites = el("div", "light-picks");
      for (const [v, name] of WHITES) {
        const p = el("button", "light-pick-white");
        p.type = "button";
        const dot = el("span", "light-dot");
        dot.style.background = white(v);
        p.append(dot, el("span", "", name));
        p.addEventListener("click", () => tell(l, { kind: "cool", value: v }));
        p._is = (s) => s.mode === "white" && Math.abs(s.cool - v) <= 2;
        whites.appendChild(p);
      }
      const coolBox = block("Warm to cool", whites, cool);

      const now = () => (l.last_state && l.last_state.colour) || { hue: 0, strength: 100 };
      const say = (c) => tell(l, { kind: "colour", value: { ...now(), ...c } });
      const picks = el("div", "light-picks light-swatches");
      for (const [hue, strength] of COLOURS) {
        const p = el("button", "light-swatch");
        p.type = "button";
        p.setAttribute("aria-label", hueName(hue));
        p.title = hueName(hue);
        p.style.backgroundColor = colour({ hue, strength });
        p.addEventListener("click", () => say({ hue, strength }));
        p._is = (s) => s.mode === "colour" && Math.abs(s.colour.hue - hue) <= 2 && Math.abs(s.colour.strength - strength) <= 2;
        picks.appendChild(p);
      }
      const hue = slider("light-hue", "Colour", 0, 359, (v) => say({ hue: v }));
      const strong = slider("light-strong", "Strength of the colour", 0, 100, (v) => say({ strength: v }));
      const hueBox = block("Colour", picks, hue);
      const strongBox = block("Strength", strong);
      dlg.appendChild(controls);

      const list = el("div", "tv-ways");
      const row = (ic, name, what, go, danger) => {
        const r = el("button", "tv-way" + (danger ? " danger-text" : ""));
        r.type = "button";
        const w = el("span", "tv-way-words");
        w.appendChild(el("span", "tv-way-name", name));
        if (what) w.appendChild(el("span", "tv-way-what", what));
        r.append(icon(ic), w);
        if (!danger) r.appendChild(icon("forward"));
        r.addEventListener("click", () => { finish(null); go(); });
        list.appendChild(r);
      };
      list.appendChild(el("div", "tv-way-rule"));
      if (!connected.has(l.id) || (away.get(l.id) || {}).why === "key") row("plus", "Connect it", "So Kagaz can control it", () => connect());
      else if (away.has(l.id)) row("reload", "Try again", "", () => { away.delete(l.id); read(l); });
      row("tag", "Name", l.name, () => rename(l));
      row("home", "Room", l.room || "None yet", () => chooseRoom(l));
      const mine = schedulesFor(l);
      if (!l.id.startsWith("alexa:")) row("clock", "Schedules", [pausedUntil(l) ? `Daylight ${pauseText(pausedUntil(l)).replace("Paused", "paused")}` : follows(l) ? "Daylight" : "", mine.length ? `${mine.length} set` : ""].filter(Boolean).join(" \u00b7 ") || "At a time, sunrise or sunset", () => openSchedules(l));
      row("bin", "Remove from Kagaz", "", () => forget(l), true);
      dlg.appendChild(list);
      const actions = el("div", "actions");
      const close = el("button", "", "Close");
      close.type = "button";
      close.addEventListener("click", () => finish(null));
      actions.appendChild(close);
      dlg.appendChild(actions);

      function dressSheet() {
        const s = l.last_state, ok = usable(l);
        state.textContent = standing(l);
        tint(b, l);
        const w = away.get(l.id);
        why.textContent = w ? w.text : "";
        why.hidden = !w;
        power.checked = ok && s.on;
        power.disabled = !ok;
        // In a show a bar could only say how the light was before it.
        const show = inShow(l) || modeMoves(l), going = returning(l);
        busy.hidden = !show;
        busy.textContent = !inShow(l) ? `It moves through the colours of ${(modeOf(l) || {}).name}. Choosing a colour here, or switching it off, takes it out.` : inMusic(l) ? "Its brightness and colour follow the music. Choosing one here, or switching it off, takes it out." : "Its brightness and colour follow the screen. Choosing one here, or switching it off, takes it out.";
        controls.hidden = !ok || going;
        if (!ok || going) return;
        const both = s.cool != null && !!s.colour;
        const shown = side || (s.mode === "colour" ? "colour" : "white");
        tabs.hidden = !both;
        tabWhite.setAttribute("aria-pressed", String(shown === "white"));
        tabColour.setAttribute("aria-pressed", String(shown === "colour"));
        brightBox.hidden = s.brightness == null || show;
        coolBox.hidden = s.cool == null || (both && shown !== "white");
        hueBox.hidden = !s.colour || (both && shown !== "colour");
        strongBox.hidden = hueBox.hidden || show;
        cool.hidden = hue.hidden = show;
        if (s.brightness != null) setSlider(bright, s.brightness);
        bright.style.setProperty("--glow", glow(s));
        if (s.cool != null) setSlider(cool, s.cool);
        if (s.colour) {
          setSlider(hue, s.colour.hue);
          setSlider(strong, s.colour.strength);
          strong.style.setProperty("--full", `hsl(${s.colour.hue} 100% 58%)`);
        }
        for (const p of [...whites.children, ...picks.children]) p.setAttribute("aria-pressed", String(s.on && !show && p._is(s)));
      }
      dressSheet();
      sheetPaint = (id) => { if (id === l.id) dressSheet(); };
      // The light as it is now, and for as long as this is open: opened from
      // Home, nothing else asks it. Over the internet only once.
      const ask = () => {
        if (document.hidden || held || !connected.has(l.id) || (away.get(l.id) || {}).why === "key") return;
        if (inShow(l) || returning(l)) askShows(); else read(l);
      };
      ask();
      if (!modes) askModes();
      const asking = setInterval(() => { if (!visible() && !through.has(l.id)) ask(); }, 5000);
      dlg.addEventListener("close", () => { clearInterval(asking); sheetPaint = null; held = false; if (redraw) render(); });
    });
  }

  // ---------- music ----------

  // Lights that move with the sound, or with the screen (theatre, below): one
  // of the two at a time. Off until started here; what was chosen last is
  // offered again. The page asks how it goes while it shows.
  let shows = { music_can: false, music_from: [], music: null, theatre_can: false, theatre: null, returning: [], why: null };
  const PHONE = OS === "android" || OS === "ios", HERE = PHONE ? "phone" : "computer";
  const MUSIC_KEPT = "kagaz.lights.music";
  const showNow = () => shows.music || shows.theatre;
  const takesPart = (now, l) => !!now && now.lights.some(([id, s]) => id === l.id && s !== "left" && s !== "leaving" && s !== "plain");
  const inMusic = (l) => takesPart(shows.music, l);
  const inTheatre = (l) => takesPart(shows.theatre, l);
  const inShow = (l) => takesPart(showNow(), l);
  const returning = (l) => (shows.returning || []).includes(l.id) || (!!showNow() && showNow().lights.some(([id, s]) => id === l.id && s === "leaving"));

  function musicKept() {
    let k = {};
    try { k = JSON.parse(localStorage.getItem(MUSIC_KEPT)) || {}; } catch (_) {}
    const of = k.rooms && typeof k.rooms === "object" ? k.rooms : {};
    const picks = {};
    for (const [room, r] of Object.entries(of)) {
      // Rave is chosen anew each time, its warning in sight.
      if (r) picks[room] = { mood: r.mood === "party" || r.mood === "off" ? r.mood : "relaxed", out: Array.isArray(r.out) ? r.out : [], ...musicColours(r) };
    }
    const from = shows.music_from && shows.music_from.length ? shows.music_from : ["computer", "microphone"];
    return { source: from.includes(k.source) ? k.source : from[0], ...musicFine(k), rooms: picks };
  }
  // What was kept or is going on, made whole.
  // How the music shows, for all rooms. Safe unless it was switched off.
  const musicFine = (k) => ({
    style: STYLES.some(([id]) => id === k.style) ? k.style : "pitch", shift: musicShift(k.shift),
    beat: Number.isFinite(k.beat) ? Math.max(0, Math.min(100, Math.round(k.beat))) : 50, speed: musicShift(k.speed), fade: musicShift(k.fade), safe: k.safe !== false,
  });
  const STYLES = [["pitch", "Colour by pitch"], ["bands", "Bass, mids, treble"], ["random", "Random"]];
  const musicShift = (v) => (Number.isFinite(v) ? Math.max(-100, Math.min(100, Math.round(v))) : 0);
  function musicColours(r) {
    const own = Array.isArray(r.own) && r.own.length === 3 && r.own.every((h) => Number.isInteger(h) && h >= 0 && h < 360) ? r.own.slice() : [0, 35, 220];
    return { colours: PALETTES.some(([id]) => id === r.colours) ? r.colours : "mood", own, bright: musicShift(r.bright) };
  }
  // The colours to choose from, whatever the mood; the hues only draw the choice.
  const PALETTES = [
    ["mood", "Mood\u2019s own", null],
    ["sunset", "Sunset", [38, 8, 325]],
    ["ocean", "Ocean", [170, 215, 270]],
    ["rainbow", "Rainbow", [0, 60, 120, 200, 280]],
    ["own", "My colours", null],
  ];
  const ALL_HUES = [0, 72, 144, 216, 288, 324];
  const MOOD_HUES = { relaxed: [24, 35, 46], party: [170, 242, 315], rave: [120, 220, 320] };
  const hues = (l) => `linear-gradient(to right, ${l.map((h) => colour({ hue: h, strength: 90 })).join(", ")})`;
  // One each for bass, mids and treble, side by side.
  const blocksOf = (l) => `linear-gradient(to right, ${l.flatMap((h, i) => [i, i + 1].map((n) => `${colour({ hue: h, strength: 90 })} ${((n / l.length) * 100).toFixed(1)}%`)).join(", ")})`;
  const MOODS = [
    ["relaxed", "Relaxed", "Soft, and drifting slowly."],
    ["party", "Party", "Livelier, following the music at an easy pace."],
    ["rave", "Rave", "Full colours, fast and strong. Fast coloured light can bring on seizures: only when it is fine for everyone here."],
  ];
  const keepMusic = (m) => { try { localStorage.setItem(MUSIC_KEPT, JSON.stringify(m)); } catch (_) {} };
  // Lights with colours, that can be told often enough: here, or more slowly
  // through Wipro. Alexa takes a request now and then, not a show.
  const musical = () => lights.filter((l) => connected.has(l.id) && through.get(l.id) !== "Alexa" && l.last_state && l.last_state.colour && !["key", "offline"].includes((away.get(l.id) || {}).why));

  // The lights that can take part by room, those in none last.
  function musicRooms() {
    const all = musical().slice().sort(byName);
    return [...rooms.map((r) => [r, all.filter((l) => l.room === r)]), ["", all.filter((l) => !l.room || !rooms.includes(l.room))]].filter(([, x]) => x.length);
  }
  const roomTitle = (room, only) => room || (only ? "Your lights" : "No room");
  // What each room is to do: a room not chosen before stays as it is, unless
  // it is the only one.
  function musicPicks(kept, groups, now) {
    const picks = {};
    for (const [room, inside] of groups) {
      const k = kept.rooms[room] || { mood: groups.length === 1 ? "relaxed" : "off", out: [], ...musicColours({}) };
      picks[room] = { mood: k.mood === "off" && groups.length === 1 ? "relaxed" : k.mood, out: new Set(k.out.filter((id) => inside.some((l) => l.id === id))), colours: k.colours, own: k.own.slice(), bright: k.bright };
      if (!now) continue;
      const on = now.rooms.find((r) => r.room === room);
      picks[room].mood = on ? on.mood : groups.length === 1 ? picks[room].mood : "off";
      if (on) Object.assign(picks[room], musicColours({ ...on, own: on.colours === "own" ? on.own : k.own }));
      if (on) picks[room].out = new Set(inside.filter((l) => !inMusic(l)).map((l) => l.id));
      if (on && picks[room].out.size === inside.length) picks[room].out.clear();
    }
    return picks;
  }
  // The rooms as the app side takes them.
  const musicLook = (p, pick) => ({ style: pick.style, mood: p.mood, colours: p.colours, own: p.own, shift: pick.shift, bright: p.bright, beat: pick.beat, speed: pick.speed, fade: pick.fade, safe: pick.safe });
  const musicOrder = (groups, picks, pick) => groups
    .map(([room, inside]) => ({ room, ids: picks[room].mood === "off" ? [] : inside.filter((l) => !picks[room].out.has(l.id)).map((l) => l.id), look: musicLook(picks[room], pick) }))
    .filter((r) => r.ids.length);

  // The mood, or each room's when they differ.
  function moodName(now) {
    const name = (m) => (MOODS.find(([id]) => id === m) || ["", ""])[1];
    const of = now.quiet ? [] : now.rooms || [];
    if (!of.length) return "";
    const same = of.every((r) => r.mood === of[0].mood);
    return ` \u00b7 ${same ? name(of[0].mood) : of.map((r) => `${roomTitle(r.room)}: ${name(r.mood)}`).join(", ")}`;
  }
  // How soon a light answers, once Kagaz has seen it, and whether the others of
  // its room wait for it (seat.rs).
  function answerWords(now, l) {
    if (!now) return "";
    if (now.lights.some(([id, s]) => id === l.id && s === "away")) return "Not reachable. Trying again\u2026";
    const a = (now.answers || []).find((a) => a.id === l.id);
    if (!a) return "";
    if (a.ms === null) return "Not answering just now";
    if (a.far) return `Through Wipro, in ${a.ms} ms`;
    return `Answers in ${a.ms} ms${a.late ? ", too slow for the others to wait for" : ""}`;
  }
  // Said before it starts, so that nobody takes the slow lights for a fault.
  function slowWords(ids, now) {
    const far = (id) => { const a = ((now && now.answers) || []).find((a) => a.id === id); return a ? a.far : through.get(id) === "Wipro"; };
    const n = ids.filter(far).length;
    if (!n) return "";
    const some = n < ids.length;
    return `${some ? `${n} of these lights ${n === 1 ? "is" : "are"}` : n === 1 ? "This light is" : "These lights are"} not on this network. Through Wipro ${n === 1 ? "it follows" : "they follow"} more slowly, every second or two.`;
  }
  function answerLine(l) {
    const words = el("span", "light-words", l.name), line = el("span", "small muted light-answer");
    words.appendChild(line);
    words._dress = (now) => { line.textContent = answerWords(now, l); };
    return words;
  }
  function musicWords(now) {
    const playing = now.lights.filter(([, s]) => s === "playing").length;
    const gone = now.lights.filter(([, s]) => s === "away").length;
    if (!playing) return gone ? "The lights cannot be reached" : "Starting\u2026";
    const n = `${playing} light${playing === 1 ? "" : "s"}`;
    // `kept`: silence though something plays (this phone), or though a
    // microphone always gives some noise.
    const quiet = now.source === "computer"
      ? now.kept ? "the app that plays keeps its sound to itself. Try the microphone" : `nothing is playing on this ${HERE}`
      : now.kept ? "the microphone gives nothing. It may be switched off, or in use" : "the microphone hears nothing";
    return `${now.quiet ? `${n} waiting: ${quiet}` : `${n} moving with ${now.source === "computer" ? `this ${HERE}\u2019s sound` : "the microphone"}`}${moodName(now)}${now.tempo && !now.quiet ? ` \u00b7 ${now.tempo} beats a minute` : ""}${gone ? ` \u00b7 ${gone} not reachable` : ""}`;
  }
  function drawShows() {
    const back = lights.filter(returning).length;
    const why = shows.why ? `${shows.why[0].toUpperCase()}${shows.why.slice(1)}` : ""; // it ended by itself
    const going = [why, back ? `${back} light${back === 1 ? " is" : "s are"} going back to how ${back === 1 ? "it was" : "they were"}` : ""].filter(Boolean).join(" \u00b7 ");
    for (const [id, can, now, words, idle] of [
      ["lights-music", shows.music_can, shows.music, musicWords, "Lights that move with the sound"],
      ["lights-theatre", shows.theatre_can, shows.theatre, theatreWords, "Lights that take on the colours of a film"],
    ]) {
      const box = $(id), show = can && (!!now || musical().length > 0);
      box.classList.toggle("hidden", !show);
      if (!show) continue;
      box.classList.toggle("on", !!now);
      const text = now ? words(now) : (id === lastShow && going) || idle;
      const p = box.querySelector("p");
      if (p.textContent !== text) p.textContent = text;
      box.querySelector(".light-music-open").textContent = now ? "Change" : "Set up";
      box.querySelector(".light-music-stop").hidden = !now;
    }
  }

  let showTimer = null, showPaint = null, lastShow = "lights-music";
  function setShows(m) {
    const how = () => JSON.stringify(lights.map((l) => [inMusic(l), inTheatre(l), returning(l)]));
    const was = how();
    shows = m;
    if (showNow()) lastShow = shows.music ? "lights-music" : "lights-theatre";
    drawShows();
    if (how() !== was) lights.forEach((l) => paint(l));
    if (showPaint) showPaint();
    clearTimeout(showTimer);
    if ((showNow() || (shows.returning || []).length) && visible()) showTimer = setTimeout(askShows, showNow() && showPaint ? 200 : 1000);
  }
  async function askShows() {
    clearTimeout(showTimer);
    const was = !!showNow() || !!(shows.returning || []).length;
    try { setShows(await invoke("lights_shows")); } catch (_) { return; }
    // It ended by itself, or the last light is back as it was.
    if (was && !showNow() && !(shows.returning || []).length) refresh();
  }
  async function stopShow() {
    const all = document.querySelectorAll("#lights .light-music-stop");
    all.forEach((b) => { b.disabled = true; });
    try {
      const v = await invoke("lights_show_stop");
      for (const l of lights) if (inShow(l)) l.last_state = null; // as saved, below
      take(v);
      shows.returning = v.returning;
    } catch (e) {
      $("lights-note").dataset.trouble = String(e);
    }
    all.forEach((b) => { b.disabled = false; });
    setShows({ ...shows, music: null, theatre: null });
    render();
    refresh();
  }

  // What the sheets of the two have in common.
  function sheetBlock(body, name, ...parts) {
    const d = el("div", "light-block");
    d.append(el("span", "light-label", name), ...parts);
    body.appendChild(d);
    return d;
  }
  // Which lights, by room; a room of several has one switch for all of them.
  function lightPicker(all, chosen, changed) {
    const box = el("div", "light-music-lights"), boxes = [];
    const row = (name, control, cls) => {
      const r = el("label", "light-music-row" + (cls ? " " + cls : ""));
      r.append(el("span", "light-words", name), control);
      return r;
    };
    const groups = [...rooms.map((r) => [r, all.filter((l) => l.room === r)]), ["", all.filter((l) => !l.room || !rooms.includes(l.room))]].filter(([, x]) => x.length);
    for (const [room, inside] of groups) {
      const each = inside.map((l) => toggle(chosen.has(l.id), l.name, (v) => { if (v) chosen.add(l.id); else chosen.delete(l.id); changed(); }));
      if (groups.length > 1 && inside.length > 1) {
        const every = toggle(false, `All in ${roomTitle(room)}`, (v) => { inside.forEach((l) => (v ? chosen.add(l.id) : chosen.delete(l.id))); changed(); });
        boxes.push(() => { every.checked = inside.some((l) => chosen.has(l.id)); });
        box.appendChild(row(roomTitle(room), every, "light-day-room"));
      }
      inside.forEach((l, i) => {
        boxes.push(() => { each[i].checked = chosen.has(l.id); });
        box.appendChild(row(groups.length > 1 && inside.length === 1 && room ? `${l.name} \u00b7 ${room}` : l.name, each[i], groups.length > 1 && inside.length > 1 ? "light-day-inside" : ""));
      });
    }
    return { box, dress: () => boxes.forEach((b) => b()) };
  }
  // One of a few, `on[key]`.
  function sheetTabs(label, options, on, key, changed) {
    const t = el("div", "light-tabs");
    t.setAttribute("role", "group");
    t.setAttribute("aria-label", label);
    for (const [id, name] of options) {
      const b = el("button", "light-tab", name);
      b.type = "button";
      b._is = () => on[key] === id;
      b.addEventListener("click", () => { on[key] = id; changed(); });
      t.appendChild(b);
    }
    t._dress = () => { for (const b of t.children) b.setAttribute("aria-pressed", String(b._is())); };
    return t;
  }
  function sheetBrightness(label, p, changed) {
    const s = slider("light-shift", label, -100, 100, (v) => { p.bright = Math.abs(v) < 6 ? 0 : v; changed(); });
    const note = el("p", "small muted light-music-note"), ends = el("p", "small muted light-curve-times"), box = el("div", "light-block");
    ends.append(el("span", "", "Dimmer"), el("span", "", "Brighter"));
    box.append(el("span", "light-label", "Brightness"), s, ends, note);
    return { slider: s, note, box };
  }
  // The foot, which starts, changes and stops it. `live` shows what goes on;
  // `now`, `words`, `any` (is a light chosen) and `send` say how it stands.
  function sheetFoot(finish, live, { now, words, any, none, send, waiting, dress }) {
    const note = el("p", "small");
    note.setAttribute("role", "status");
    const actions = el("div", "actions");
    const close = el("button", "", "Close");
    close.type = "button";
    close.addEventListener("click", () => finish(null));
    const go = el("button", "accent", "Start");
    go.type = "button";
    let busy = false, again = false;
    async function apply() {
      if (busy) { again = true; return; }
      busy = true;
      note.classList.remove("cap-warn");
      dress();
      try {
        do {
          again = false;
          // The last room switched off: nothing is left to take part.
          if (any()) setShows(await send());
          else if (now()) await stopShow();
        } while (again);
      } catch (e) {
        note.textContent = String(e);
        note.classList.add("cap-warn");
        await askShows();
      }
      busy = false;
      dress();
    }
    go.addEventListener("click", async () => {
      if (!now()) return apply();
      go.disabled = true;
      await stopShow();
      dress();
    });
    actions.append(close, go);
    const foot = el("div", "light-music-foot");
    foot.append(live, note, actions);
    foot._apply = apply;
    foot._dress = () => {
      go.textContent = now() ? "Stop" : "Start";
      go.classList.toggle("accent", !now());
      go.disabled = busy || (!now() && !any());
      live.hidden = !now();
      if (!note.classList.contains("cap-warn")) note.textContent = now() ? words(now()) : busy ? waiting : any() ? "" : none;
    };
    return foot;
  }
  function openSheet(dress) {
    showPaint = dress;
    askShows();
    return () => { showPaint = null; held = false; if (redraw) render(); };
  }

  function musicSheet() {
    KagazAsk.ask((dlg, finish) => {
      dlg.classList.add("sheet", "tv-sheet", "light-sheet", "light-music-sheet");
      const kept = musicKept(), groups = musicRooms(), several = groups.length > 1;
      const pick = { source: kept.source, ...musicFine(kept) };
      if (shows.music) Object.assign(pick, { source: shows.music.source, ...musicFine(shows.music.rooms[0] || pick) });
      const picks = musicPicks(kept, groups, shows.music);
      const order = () => musicOrder(groups, picks, pick);

      const body = el("div", "light-controls");
      const block = (name, ...parts) => sheetBlock(body, name, ...parts);
      // Rooms not listed now keep what was chosen for them.
      const keep = () => keepMusic({ ...pick, rooms: { ...kept.rooms, ...Object.fromEntries(Object.entries(picks).map(([room, k]) => [room, { mood: k.mood, out: [...k.out], colours: k.colours, own: k.own, bright: k.bright }])) } });
      // While it goes on, a change shows at once; the other rooms go on.
      const changed = () => { keep(); dress(); if (shows.music) foot._apply(); };
      const tabs = (label, options, on, key) => sheetTabs(label, options, on, key, changed);
      const from = { computer: `This ${HERE}`, microphone: "Microphone" };
      const source = tabs("Listen to", (shows.music_from || []).map((id) => [id, from[id]]), pick, "source");
      source.hidden = source.children.length < 2; // an older phone has only its microphone
      const sourceNote = el("p", "small muted light-music-note");
      block("Listen to", source, sourceNote);
      const row = (words, name, on, change) => {
        const r = el("label", "light-music-row");
        r.append(words, toggle(on, name, change));
        return r;
      };
      // Each room: its mood, or Off, and which of its lights.
      const blocks = groups.map(([room, inside]) => {
        const p = picks[room], title = roomTitle(room, !several);
        const mood = tabs(several ? `Mood in ${title}` : "Mood", [...(several ? [["off", "Off"]] : []), ...MOODS.map(([id, name]) => [id, name])], p, "mood");
        const moodNote = el("p", "small muted light-music-note");
        moodNote.setAttribute("aria-live", "polite");
        const which = el("details", "light-music-which"), summary = el("summary", "");
        const list = el("div", "light-music-lights");
        const answers = inside.map(answerLine);
        inside.forEach((l, i) => list.appendChild(row(answers[i], l.name, !p.out.has(l.id), (v) => { if (v) p.out.delete(l.id); else p.out.add(l.id); changed(); })));
        which.append(summary, list);
        // Its colours, and below them which sounds get which.
        const palettes = el("div", "light-picks light-palettes");
        palettes.setAttribute("role", "group");
        palettes.setAttribute("aria-label", several ? `Colours in ${title}` : "Colours");
        for (const [id, name] of PALETTES) {
          const b = el("button", "light-pick-white");
          b.type = "button";
          b.append(el("span", "light-palette"), el("span", "", name));
          b._id = id;
          b.addEventListener("click", () => { p.colours = id; changed(); });
          palettes.appendChild(b);
        }
        const own = el("div", "light-own");
        const each = ["Bass", "Mids", "Treble"].map((name, i) => {
          const s = slider("light-hue", several ? `${name} colour in ${title}` : `${name} colour`, 0, 359, (v) => { p.own[i] = v; changed(); });
          const line = el("div", "light-own-row");
          line.append(el("span", "light-words", name), s);
          own.appendChild(line);
          return s;
        });
        const strip = el("div", "light-scale"), ends = el("p", "small muted light-curve-times");
        strip.setAttribute("aria-hidden", "true");
        let scaled = "", asked = 0;
        async function scale() {
          const look = musicLook(p, pick), as = JSON.stringify(look);
          if (as === scaled) return;
          scaled = as;
          const mine = ++asked;
          try {
            const l = await invoke("lights_music_scale", { look });
            if (mine !== asked) return;
            strip.style.background = pick.style === "pitch" ? hues(l.hues) : blocksOf(l.hues);
            brightness.note.textContent = `Between ${l.bright[0]}% and ${l.bright[1]}%, with the loudness.`;
          } catch (_) { scaled = ""; }
        }
        const colours = el("div", "light-block light-music-colours");
        colours.append(el("span", "light-label", "Colours"), palettes, own, strip, ends);
        // How bright, around the mood's own.
        const brightness = sheetBrightness(several ? `Brightness in ${title}` : "Brightness", p, changed);
        block(several ? title : "Mood", mood, moodNote, brightness.box, colours, which);
        return () => {
          colours.hidden = brightness.box.hidden = p.mood === "off";
          setSlider(brightness.slider, p.bright);
          own.hidden = p.colours !== "own";
          for (const b of palettes.children) {
            b.setAttribute("aria-pressed", String(b._id === p.colours));
            const l = b._id === "mood" ? (pick.style === "random" ? ALL_HUES : MOOD_HUES[p.mood]) : b._id === "own" ? null : PALETTES.find(([id]) => id === b._id)[2];
            b.firstChild.style.background = l ? hues(l) : blocksOf(p.own);
          }
          each.forEach((s, i) => setSlider(s, p.own[i]));
          answers.forEach((a) => a._dress(shows.music));
          ends.replaceChildren(...(pick.style === "bands" ? ["Bass", "Mids", "Treble"] : pick.style === "random" ? ["Soft", "Loud"] : ["Low sounds", "High sounds"]).map((w) => el("span", "", w)));
          if (!colours.hidden) scale();
          const m = MOODS.find(([id]) => id === p.mood), n = inside.length - p.out.size;
          mood._dress();
          moodNote.textContent = m ? m[2] : "Its lights stay as they are.";
          moodNote.classList.toggle("cap-warn", p.mood === "rave");
          moodNote.classList.toggle("muted", p.mood !== "rave");
          which.hidden = !m || inside.length < 2;
          summary.textContent = n === inside.length ? (n === 2 ? "Both lights" : `All ${n} lights`) : `${n} of ${inside.length} lights`;
        };
      });
      const style = tabs("Style", STYLES, pick, "style");
      const styleNote = el("p", "small muted light-music-note");
      // By pitch, the colours can lean to those of the low or the high sounds.
      const shift = slider("light-shift", "Shift the colours", -100, 100, (v) => { pick.shift = Math.abs(v) < 6 ? 0 : v; changed(); });
      const shiftBox = el("div", "light-block"), shiftEnds = el("p", "small muted light-curve-times");
      shiftEnds.append(el("span", "", "More low-sound colours"), el("span", "", "More high-sound colours"));
      shiftBox.append(el("span", "light-label", "Shift"), shift, shiftEnds);
      block("Style", style, styleNote, shiftBox);
      // The person's own hand on it: each around the mood's own, but the beat.
      const fine = (words, key, min, from, to) => {
        const s = slider("light-shift", words, min, 100, (v) => { pick[key] = min < 0 && Math.abs(v) < 6 ? 0 : v; changed(); });
        const box = el("div", "light-block"), ends = el("p", "small muted light-curve-times");
        ends.append(el("span", "", from), el("span", "", to));
        box.append(el("span", "light-label", words), s, ends);
        box._dress = () => setSlider(s, pick[key]);
        return box;
      };
      const beat = fine("Follow the beat", "beat", 0, "Not at all", "Fully"), speed = fine("Colours change", "speed", -100, "Seldom", "Often"), fade = fine("Fades", "fade", -100, "Soft", "Sharp");
      block("Fine control", beat, speed, fade);
      const safe = toggle(pick.safe, "Seizure safety", (v) => { pick.safe = v; changed(); }), safeRow = el("label", "light-music-row");
      safeRow.append(el("span", "light-words", "Seizure safety"), safe);
      const safeNote = el("p", "small light-music-note");
      safeNote.setAttribute("aria-live", "polite");
      block("Safety", safeRow, safeNote);
      const slow = el("p", "small muted light-music-slow");
      const meter = el("div", "light-music-meter");
      meter.setAttribute("aria-hidden", "true");
      meter.appendChild(el("span"));
      const foot = sheetFoot(finish, meter, {
        now: () => shows.music, words: musicWords, any: () => order().length > 0, none: several ? "Choose a mood for a room to begin." : "Choose at least one light.",
        send: async () => {
          try { return await invoke("lights_music_set", { source: pick.source, rooms: order() }); } catch (e) {
            // Not allowed to hear the other: the one before goes on.
            if (shows.music) { pick.source = shows.music.source; keep(); }
            throw e;
          }
        },
        waiting: PHONE ? "Your phone may ask you first." : "", dress: () => dress(),
      });
      dlg.append(el("h3", "ask-title", "Music"), el("p", "small muted light-music-intro", `Lights that move with the sound, which is only listened to, never kept or sent. ${several ? "Each room can have its own mood. " : ""}Stop puts each light back as it was.`), slow, body, foot);

      function dress() {
        blocks.forEach((b) => b());
        source._dress();
        style._dress();
        shiftBox.hidden = pick.style !== "pitch";
        setSlider(shift, pick.shift);
        beat.hidden = pick.style === "random";
        [beat, speed, fade].forEach((b) => b._dress());
        safe.checked = pick.safe;
        safeNote.textContent = pick.safe ? "No light flashes more than twice a second, and colours never change too fast, whatever is chosen above." : "Off: lights may flash as fast as the music goes. That can bring on a seizure in someone sensitive to it, also in someone who never had one. Only when it is fine for everyone here.";
        safeNote.classList.toggle("cap-warn", !pick.safe);
        safeNote.classList.toggle("muted", pick.safe);
        sourceNote.textContent = pick.source === "microphone" ? `What the room hears, from this ${HERE}\u2019s microphone.${PHONE ? " Any music works, from a speaker or a TV too." : ""}`
          : PHONE ? "Whatever plays on this phone, with headphones too. Android asks each time as if to share your screen: Kagaz takes only the sound. Some apps keep their sound to themselves."
          : "Whatever plays here: music, films, a browser tab.";
        styleNote.textContent = pick.style === "pitch" ? "All lights together: colour by how high the sound is for that music, brightness by how loud." : pick.style === "random" ? "All lights together, hopping between ten colours with every change in loudness. Any sound does it: talking, clapping, music." : order().some((r) => r.ids.length > 1) ? "The lights of a room take turns, each its own colour: bass, mids, treble." : "A colour each for bass, mids and treble, whichever stands out.";
        slow.textContent = slowWords(order().flatMap((r) => r.ids), shows.music);
        slow.hidden = !slow.textContent;
        if (shows.music) meter.firstChild.style.transform = `scaleX(${shows.music.quiet ? 0 : Math.max(0.02, shows.music.level)})`;
        foot._dress();
      }
      dress();
      dlg.addEventListener("close", openSheet(dress));
    });
  }

  // ---------- theatre ----------

  // Lights that take on the colours of what plays on this computer's screen.
  const THEATRE_KEPT = "kagaz.lights.theatre";
  const FEELS = [
    ["subtle", "Subtle", "Pale and slow, at the edge of what you notice."],
    ["vivid", "Vivid", "The film\u2019s colours in full, close behind it. Never flashing, but not for someone sensitive to changing light."],
  ];
  const SIDES = [["left", "Left"], ["whole", "Whole"], ["right", "Right"], ["off", "Off"]];
  const sideOf = (v) => (SIDES.some(([id]) => id === v) ? v : "whole");

  function theatreKept() {
    let k = {};
    try { k = JSON.parse(localStorage.getItem(THEATRE_KEPT)) || {}; } catch (_) {}
    const picks = {};
    for (const [room, r] of Object.entries(k.rooms && typeof k.rooms === "object" ? k.rooms : {})) {
      if (!r) continue;
      const sides = Object.entries(r.sides && typeof r.sides === "object" ? r.sides : {}).map(([id, v]) => [id, sideOf(v)]);
      picks[room] = { feel: r.feel === "vivid" || r.feel === "off" ? r.feel : "subtle", bright: musicShift(r.bright), sides: Object.fromEntries(sides) };
    }
    return picks;
  }
  // As `musicPicks`; each light also has the side of the picture it shows.
  function theatrePicks(kept, groups, now) {
    const picks = {};
    for (const [room, inside] of groups) {
      const k = kept[room] || { feel: groups.length === 1 ? "subtle" : "off", bright: 0, sides: {} };
      const p = { feel: k.feel === "off" && groups.length === 1 ? "subtle" : k.feel, bright: k.bright, sides: Object.fromEntries(inside.map((l) => [l.id, sideOf(k.sides[l.id])])) };
      picks[room] = p;
      if (!now) continue;
      const on = now.rooms.find((r) => r.room === room);
      if (!on) {
        if (groups.length > 1) p.feel = "off";
        continue;
      }
      Object.assign(p, { feel: on.feel, bright: musicShift(on.bright) });
      for (const l of inside) p.sides[l.id] = takesPart(now, l) ? (now.sides.find(([id]) => id === l.id) || ["", "whole"])[1] : "off";
    }
    return picks;
  }
  const theatreOrder = (groups, picks) => groups
    .map(([room, inside]) => {
      const p = picks[room];
      return { room, look: { feel: p.feel, bright: p.bright }, lights: p.feel === "off" ? [] : inside.filter((l) => p.sides[l.id] !== "off").map((l) => [l.id, p.sides[l.id]]) };
    })
    .filter((r) => r.lights.length);

  function theatreWords(now) {
    const playing = now.lights.filter(([, s]) => s === "playing").length;
    const gone = now.lights.filter(([, s]) => s === "away").length;
    if (!playing) return gone ? "The lights cannot be reached" : "Starting\u2026";
    const n = `${playing} light${playing === 1 ? "" : "s"}`;
    const text = {
      waiting: `${n} waiting for the first picture`,
      playing: `${n} following the screen`,
      paused: `${n} glowing softly while the picture stands still`,
      black: `${n} glowing softly: the picture is all black. Some streaming apps do not let others see their films.`,
    }[now.now];
    return `${text}${gone ? ` \u00b7 ${gone} not reachable` : ""}`;
  }
  const seen = (t) => `hsl(${Math.round(t.hue)} ${Math.round(t.strength * 100)}% ${Math.round(8 + t.light * 52)}%)`;

  function theatreSheet() {
    KagazAsk.ask((dlg, finish) => {
      dlg.classList.add("sheet", "tv-sheet", "light-sheet", "light-music-sheet");
      const kept = theatreKept(), groups = musicRooms(), several = groups.length > 1;
      const picks = theatrePicks(kept, groups, shows.theatre);
      const order = () => theatreOrder(groups, picks);
      const body = el("div", "light-controls");
      const changed = () => {
        try { localStorage.setItem(THEATRE_KEPT, JSON.stringify({ rooms: { ...kept, ...picks } })); } catch (_) {}
        dress();
        if (shows.theatre) foot._apply();
      };
      sheetBlock(body, "Picture", el("p", "small muted light-music-note", "What plays on this computer\u2019s screen. At Start your desktop asks which screen or window to share; share the one the film is on."));
      const blocks = groups.map(([room, inside]) => {
        const p = picks[room], title = roomTitle(room, !several);
        const feel = sheetTabs(several ? `Feel in ${title}` : "Feel", [...(several ? [["off", "Off"]] : []), ...FEELS.map(([id, name]) => [id, name])], p, "feel", changed);
        const feelNote = el("p", "small muted light-music-note");
        feelNote.setAttribute("aria-live", "polite");
        const brightness = sheetBrightness(several ? `Brightness in ${title}` : "Brightness", p, changed);
        // Which side of the picture each light shows.
        const which = el("details", "light-music-which"), summary = el("summary", ""), list = el("div", "light-music-lights");
        const answers = inside.map(answerLine);
        const tabs = inside.map((l, i) => {
          const t = sheetTabs(`What ${l.name} shows`, SIDES, p.sides, l.id, changed), line = el("div", "light-side");
          line.append(answers[i], t);
          list.appendChild(line);
          return t;
        });
        which.append(summary, el("p", "small muted light-music-note", "A light to the left of the screen can show its left side, one to the right its right."), list);
        sheetBlock(body, several ? title : "Feel", feel, feelNote, brightness.box, which);
        let ranged = "";
        async function range() {
          const look = { feel: p.feel, bright: p.bright }, as = JSON.stringify(look);
          if (as === ranged) return;
          ranged = as;
          try {
            const [lo, hi] = await invoke("lights_theatre_range", { look });
            if (as === ranged) brightness.note.textContent = `${lo}% in the dark, up to ${hi}% in bright scenes.`;
          } catch (_) { ranged = ""; }
        }
        return () => {
          const f = FEELS.find(([id]) => id === p.feel), n = inside.filter((l) => p.sides[l.id] !== "off").length;
          brightness.box.hidden = which.hidden = !f;
          feel._dress();
          tabs.forEach((t) => t._dress());
          answers.forEach((a) => a._dress(shows.theatre));
          setSlider(brightness.slider, p.bright);
          feelNote.textContent = f ? f[2] : "Its lights stay as they are.";
          summary.textContent = n !== inside.length ? `${n} of ${inside.length} lights` : n === 1 ? "Side of the picture" : n === 2 ? "Both lights" : `All ${n} lights`;
          if (f) range();
        };
      });
      const slow = el("p", "small muted light-music-slow");
      const live = el("div", "light-scale light-seen");
      live.setAttribute("aria-hidden", "true");
      const foot = sheetFoot(finish, live, {
        now: () => shows.theatre, words: theatreWords, any: () => order().length > 0, none: several ? "Choose a feel for a room to begin." : "Choose at least one light.",
        send: () => invoke("lights_theatre_set", { rooms: order() }), waiting: "Choose the screen or window in your desktop\u2019s own dialog.", dress: () => dress(),
      });
      dlg.append(el("h3", "ask-title", "Theatre"), el("p", "small muted light-music-intro", "Lights that take on the colours of a film. The picture is only looked at, never kept or sent. Stop puts each light back as it was."), slow, body, foot);

      function dress() {
        blocks.forEach((b) => b());
        slow.textContent = slowWords(order().flatMap((r) => r.lights.map(([id]) => id)), shows.theatre);
        slow.hidden = !slow.textContent;
        if (shows.theatre) {
          const t = shows.theatre.tints;
          live.style.background = `linear-gradient(to right, ${[t.left, t.whole, t.right].map(seen).join(", ")})`;
        }
        foot._dress();
      }
      dress();
      dlg.addEventListener("close", openSheet(dress));
    });
  }

  // ---------- daylight ----------

  // Lights that follow the sun: what was chosen, and today's curve.
  let daylight = null;
  const follows = (l) => !!daylight && daylight.can && daylight.set.on && daylight.set.lights.includes(l.id);
  const pausedUntil = (l) => (follows(l) && daylight.set.paused[l.id]) || 0;
  const dayable = () => lights.filter((l) => connected.has(l.id) && !l.id.startsWith("alexa:")).sort(byName);
  const minuteText = (t) => clockText(((Math.round(t) % 1440) + 1440) % 1440);
  const toneName = (t) => (t.amber ? "Amber" : whiteName(t.cool));
  function pauseText(until) {
    const d = new Date(until * 1000);
    return `Paused until ${minuteText(d.getHours() * 60 + d.getMinutes())}`;
  }
  function daylightWords() {
    const on = lights.filter(follows);
    if (!on.length) return daylight.curve.length ? "Lights that follow the sun, from sunrise to bedtime" : "Lights that follow the sun. Set where you are to see your day.";
    const n = on.filter(pausedUntil).length;
    const t = daylight.now;
    return `${on.length} light${on.length === 1 ? " follows" : "s follow"} the sun${t ? ` \u00b7 now ${toneName(t).toLowerCase()}, ${t.brightness}%` : ""}${n ? ` \u00b7 ${n} paused` : ""}`;
  }
  function drawDaylight() {
    const box = $("lights-daylight");
    const show = !!daylight && daylight.can && dayable().length > 0;
    box.classList.toggle("hidden", !show);
    if (!show) return;
    const on = lights.some(follows);
    box.classList.toggle("on", on);
    box.querySelector("p").textContent = daylightWords();
    box.querySelector("button").textContent = on ? "Change" : "Set up";
    showDay(box.querySelector(".light-curve"), daylight);
  }
  async function askDaylight() {
    try { daylight = await invoke("lights_daylight"); } catch (_) { return; }
    drawDaylight();
  }

  // The curve as an area as high as it is bright, in the colours of the day.
  function dayPicture(curve) {
    const ns = "http://www.w3.org/2000/svg";
    const make = (tag, at) => { const n = document.createElementNS(ns, tag); for (const [k, v] of Object.entries(at)) n.setAttribute(k, String(v)); return n; };
    const svg = make("svg", { viewBox: "0 0 96 100", preserveAspectRatio: "none" });
    curve.forEach((t, i) => svg.appendChild(make("rect", { x: i, y: 100 - Math.max(6, t.brightness * 0.94), width: 1.2, height: 100, fill: t.amber ? colour(t.amber) : white(t.cool) })));
    return svg;
  }
  // Fills a box with the day and a line where it is now, or hides it when
  // Kagaz can't know the sun's times yet. Gives those times in words.
  function showDay(box, v) {
    box.hidden = !v.curve.length;
    if (box.hidden) return [];
    const now = new Date(), mark = el("span", "light-curve-now");
    mark.style.left = `${((now.getHours() * 60 + now.getMinutes()) / 14.4).toFixed(2)}%`;
    box.replaceChildren(dayPicture(v.curve), mark);
    const words = [`Sunrise ${minuteText(v.sunrise)}`, `Sunset ${minuteText(v.sunset)}`, `Bedtime ${minuteText(v.set.bedtime)}`];
    box.setAttribute("aria-label", `Your day: ${words.join(", ")}`);
    return words;
  }

  function daylightSheet() {
    KagazAsk.ask((dlg, finish) => {
      dlg.classList.add("sheet", "tv-sheet", "light-sheet", "light-day-sheet");
      const was = daylight.set;
      const pick = { ...was, on: true, lights: was.lights.length ? was.lights.slice() : dayable().map((l) => l.id) };
      const chosen = new Set(pick.lights);
      const body = el("div", "light-controls");
      const block = (name, ...parts) => {
        const d = el("div", "light-block");
        d.append(el("span", "light-label", name), ...parts);
        body.appendChild(d);
        return d;
      };
      const row = (name, control, cls) => {
        const r = el("label", "light-music-row" + (cls ? " " + cls : ""));
        r.append(el("span", "light-words", name), control);
        return r;
      };

      const picture = el("div", "light-curve");
      picture.setAttribute("role", "img");
      const times = el("p", "small muted light-curve-times");
      // Without a place there is no sunrise to draw, so that is asked first.
      const spot = placeForm("Save");
      const spotNote = el("p", "small muted light-music-note", PLACE_WORDS);
      const move = el("button", "link light-place-move", "Change where you are");
      move.type = "button";
      const askSpot = (open) => { spot.form.hidden = spotNote.hidden = !open; move.hidden = open; };
      move.addEventListener("click", () => { askSpot(true); spot.focus(); });
      spot.saved = () => { askSpot(false); look(); askDaylight(); };
      block("Your day", picture, times, spotNote, spot.form, move);
      askSpot(!place);
      function paintDay(v) {
        const words = showDay(picture, v);
        times.hidden = !words.length;
        times.replaceChildren(...words.map((w) => el("span", "", w)));
      }
      let asked = 0;
      async function look() {
        const mine = ++asked;
        try { const v = await invoke("lights_daylight_look", { daylight: pick }); if (mine === asked) paintDay(v); } catch (_) {}
      }

      const which = lightPicker(dayable(), chosen, () => dress());
      const boxes = [which.dress];
      block("Lights", which.box);

      const bed = el("input", "light-time");
      bed.type = "time";
      bed.value = `${String(Math.floor(pick.bedtime / 60)).padStart(2, "0")}:${String(pick.bedtime % 60).padStart(2, "0")}`;
      bed.addEventListener("change", () => { const [h, m] = bed.value.split(":").map(Number); if (Number.isFinite(h)) { pick.bedtime = h * 60 + m; look(); } });
      block("Evening", row("Dimmest from bedtime", bed), el("p", "small muted light-music-note", "Warm and bright enough at sunset, then slowly warmer and dimmer until bedtime, and a faint amber until sunrise."));

      block("Sunrise", row("Switch lights on at sunrise", toggle(pick.wake, "Switch lights on at sunrise", (v) => { pick.wake = v; dress(); })), (() => { const p = el("p", "small muted light-music-note"); boxes.push(() => { p.textContent = pick.wake ? "Every light chosen above comes on, very dim, and brightens slowly like a wake-up light." : "Only lights that are on already follow the sun."; }); return p; })());

      const hold = el("div", "light-tabs");
      hold.setAttribute("role", "group");
      hold.setAttribute("aria-label", "When you change a light yourself");
      for (const [id, name] of [["sunrise", "Until sunrise"], ["hour", "For an hour"]]) {
        const b = el("button", "light-tab", name);
        b.type = "button";
        b.addEventListener("click", () => { pick.hold = id; dress(); });
        boxes.push(() => b.setAttribute("aria-pressed", String(pick.hold === id)));
        hold.appendChild(b);
      }
      const holdNote = el("p", "small muted light-music-note");
      boxes.push(() => { holdNote.textContent = `A light you change keeps that ${pick.hold === "hour" ? "for an hour" : "until the next sunrise"}, or until it is switched off and on again.`; });
      block("When you change a light yourself, it stays so", hold, holdNote);

      const most = slider("light-bright", "Brightness at noon", 20, 100, (v) => { pick.most = v; look(); });
      const least = slider("light-bright", "Brightness at night", 1, 15, (v) => { pick.least = v; look(); });
      setSlider(most, pick.most); setSlider(least, pick.least);
      most.style.setProperty("--glow", white(100)); least.style.setProperty("--glow", colour({ hue: 28, strength: 90 }));
      block("Brightness at noon", most);
      block("Brightness at night", least);

      const note = el("p", "small");
      note.setAttribute("role", "status");
      const actions = el("div", "actions");
      const close = el("button", "", "Cancel");
      close.type = "button";
      close.addEventListener("click", () => finish(null));
      const save = el("button", "accent", was.on ? "Save" : "Turn on");
      save.type = "button";
      const keep = async (d, b) => {
        b.disabled = true;
        note.textContent = "";
        note.classList.remove("cap-warn");
        try {
          if (d.on && !spot.form.hidden && !(await spot.save())) { b.disabled = false; spot.focus(); return; }
          daylight = await invoke("lights_daylight_set", { daylight: d });
          finish(null);
          render();
        } catch (e) {
          b.disabled = false;
          note.textContent = String(e);
          note.classList.add("cap-warn");
        }
      };
      save.addEventListener("click", () => keep({ ...pick, lights: [...chosen] }, save));
      if (was.on) {
        const off = el("button", "danger-text", "Turn off");
        off.type = "button";
        off.style.marginRight = "auto";
        off.addEventListener("click", () => keep({ ...was, on: false }, off));
        actions.append(off);
      }
      actions.append(close, save);
      const foot = el("div", "light-music-foot");
      foot.append(note, actions);
      dlg.append(el("h3", "ask-title", "Daylight"), el("p", "small muted light-music-intro", "Lights that follow the sun: soft at sunrise, cool and bright at noon, warm by evening. It runs while Kagaz is open on this computer and awake, on your lights\u2019 Wi-Fi or through their signed-in Wipro account."), body, foot);
      function dress() {
        boxes.forEach((b) => b());
        save.disabled = !chosen.size;
      }
      dress();
      paintDay(daylight);
      look();
      dlg.addEventListener("close", () => { held = false; if (redraw) render(); });
    });
  }

  // ---------- modes ----------

  // Looks with a name, for chosen lights: a white, a colour, or colours the
  // lights move through by themselves. Tapped on and off; off puts each light
  // back as it was. What a mode holds is the app side's (lights/modes.rs).
  let modes = null; // { modes, on: mode id -> light ids, moved }
  const modeBusy = new Map(); // mode id -> what is being done
  const modeOn = (m) => ((modes && modes.on[m.id]) || []).filter((id) => lights.some((l) => l.id === id));
  const modeOf = (l) => (modes && modes.modes.find((m) => (modes.on[m.id] || []).includes(l.id))) || null;
  const modeMoves = (l) => { const m = modeOf(l); return !!m && m.look.kind === "moving"; };
  const modeColours = (look) => (look.kind === "white" ? [white(look.cool)] : look.kind === "colour" ? [colour(look.colour)] : look.colours.map(colour));
  const modePicture = (look) => { const c = modeColours(look); return c.length === 1 ? c[0] : `conic-gradient(${[...c, c[0]].join(", ")})`; };

  function modeWords(m) {
    if (modeBusy.has(m.id)) return modeBusy.get(m.id);
    const on = modeOn(m).length, of = m.lights.filter((id) => lights.some((l) => l.id === id)).length;
    if (on) return `On \u00b7 ${on < of ? `${on} of ${of}` : some(on)}`;
    return of ? some(of) : "Choose lights";
  }
  function missedWords(ids) {
    const names = lights.filter((l) => ids.includes(l.id)).map((l) => l.name);
    if (!names.length) return "";
    const all = names.length > 3 ? `${names.length} lights` : names.length === 1 ? names[0] : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
    return `${all} could not be reached.`;
  }
  function drawModes() {
    const box = $("lights-modes");
    const show = !!modes && dayable().length > 0;
    box.classList.toggle("hidden", !show);
    if (!show) return;
    const tiles = modes.modes.map((m) => {
      const on = modeOn(m).length > 0;
      const t = el("div", "light-mode" + (on ? " on" : ""));
      const main = el("button", "light-mode-main");
      main.type = "button";
      main.dataset.mode = m.id;
      main.setAttribute("aria-pressed", String(on));
      main.disabled = modeBusy.size > 0;
      const dot = el("span", "light-mode-dot"), text = el("span", "light-words");
      dot.style.background = modePicture(m.look);
      text.append(el("strong", "light-name", m.name), el("span", "muted small", modeWords(m)));
      main.append(dot, text);
      main.addEventListener("click", () => (on || m.lights.length ? setMode(m, !on) : modeSheet(m, true)));
      const more = el("button", "icon light-mode-more");
      more.type = "button";
      more.title = `Change ${m.name}`;
      more.setAttribute("aria-label", `Change ${m.name}`);
      more.appendChild(icon("more"));
      more.disabled = modeBusy.size > 0;
      more.addEventListener("click", () => modeSheet(m, false));
      t.append(main, more);
      return t;
    });
    const add = el("button", "light-mode light-mode-new");
    add.type = "button";
    add.dataset.mode = "new";
    add.append(icon("plus"), el("span", "", "New mode"));
    add.addEventListener("click", () => modeSheet(null, true));
    // Drawn anew under the keyboard, which stays where it was.
    const list = box.querySelector(".light-mode-tiles"), at = list.contains(document.activeElement) && document.activeElement.dataset.mode;
    list.replaceChildren(...tiles, add);
    if (at) [...list.querySelectorAll("[data-mode]")].find((b) => b.dataset.mode === at)?.focus();
    const moved = modes.moved.length;
    const stays = moved ? `Kagaz has to stay open for ${moved === 1 ? "a light" : `${moved} lights`} to keep moving.` : "";
    const note = box.querySelector("p");
    note.textContent = [note.dataset.trouble, stays].filter(Boolean).join(" ");
  }
  function setModes(v) {
    const how = () => JSON.stringify([modes && modes.modes, lights.map((l) => (modeOf(l) || {}).id)]);
    const was = how();
    modes = v;
    drawModes();
    if (how() !== was) lights.forEach((l) => paint(l));
  }
  async function askModes() {
    if (modeBusy.size) return;
    try { const v = await invoke("lights_modes"); if (!modeBusy.size) setModes(v); } catch (_) {}
  }
  // Whatever changes lights through a mode: its tile says so meanwhile.
  async function changeModes(id, words, run) {
    const note = $("lights-modes").querySelector("p");
    delete note.dataset.trouble;
    modeBusy.set(id, words);
    drawModes();
    try {
      const got = await run();
      for (const l of lights) if (modeOf(l) || Object.values(got.modes.on).some((ids) => ids.includes(l.id))) l.last_state = null; // as saved, below
      take(got.view);
      note.dataset.trouble = missedWords(got.missed);
      modeBusy.delete(id);
      setModes(got.modes);
      render();
    } finally {
      modeBusy.delete(id);
      drawModes();
    }
  }
  async function setMode(m, on) {
    try {
      await changeModes(m.id, on ? "Turning on\u2026" : "Turning off\u2026", () => invoke("lights_mode_set", { id: m.id, on }));
    } catch (e) {
      $("lights-modes").querySelector("p").dataset.trouble = String(e);
      drawModes();
    }
    askShows();
  }

  // What is being made, from a mode or from nothing, and back.
  const MOST_COLOURS = 6;
  function modePick(m) {
    const look = m ? m.look : { kind: "colour", colour: { hue: 28, strength: 90 } };
    const all = dayable().map((l) => l.id), had = m ? m.lights.filter((id) => all.includes(id)) : [];
    return {
      id: m ? m.id : "", name: m ? m.name : "", brightness: m ? m.brightness : 60, kind: look.kind,
      lights: new Set(had.length ? had : all), gone: m ? m.lights.filter((id) => !all.includes(id)) : [],
      cool: look.kind === "white" ? look.cool : 35,
      colour: look.kind === "colour" ? { ...look.colour } : { hue: 28, strength: 90 },
      colours: look.kind === "moving" ? look.colours.map((c) => ({ ...c })) : [315, 265, 215, 170].map((hue) => ({ hue, strength: 90 })),
      speed: look.kind === "moving" ? look.speed : 55, fade: look.kind === "moving" && look.fade ? look.fade : 55, together: look.kind === "moving" ? look.together : false,
    };
  }
  function modeMade(p) {
    const look = p.kind === "white" ? { kind: "white", cool: p.cool } : p.kind === "colour" ? { kind: "colour", colour: p.colour } : { kind: "moving", colours: p.colours, speed: p.speed, fade: p.fade, together: p.together };
    return { id: p.id, name: p.name.trim(), brightness: p.brightness, lights: [...p.lights, ...p.gone], look };
  }

  // `start`: it is being set up to be turned on.
  function modeSheet(m, start) {
    KagazAsk.ask((dlg, finish) => {
      dlg.classList.add("sheet", "tv-sheet", "light-sheet", "light-day-sheet", "light-mode-sheet");
      const p = modePick(m), on = !!m && modeOn(m).length > 0;
      const body = el("div", "light-controls");
      const block = (name, ...parts) => sheetBlock(body, name, ...parts);

      const name = el("input", "light-mode-name");
      name.type = "text";
      name.maxLength = 40;
      name.value = p.name;
      name.placeholder = "Film night, Reading\u2026";
      name.setAttribute("aria-label", "Name");
      name.addEventListener("input", () => { p.name = name.value; dress(); });
      block("Name", name);

      const kind = sheetTabs("Look", [["white", "White"], ["colour", "Colour"], ["moving", "Moving"]], p, "kind", () => dress());
      const whites = el("div", "light-picks");
      for (const [v, words] of WHITES) {
        const b = el("button", "light-pick-white"), dot = el("span", "light-dot");
        b.type = "button";
        dot.style.background = white(v);
        b.append(dot, el("span", "", words));
        b._is = () => Math.abs(p.cool - v) <= 2;
        b.addEventListener("click", () => { p.cool = v; dress(); });
        whites.appendChild(b);
      }
      const cool = slider("light-cool", "Warm to cool", 0, 100, (v) => { p.cool = v; dress(); });
      const whiteBox = el("div", "light-block");
      whiteBox.append(whites, cool);

      // The moving colours in their order; the sliders change the chosen one.
      let at = 0;
      const row = el("div", "light-mode-colours"), moveNote = el("p", "small muted light-music-note");
      row.setAttribute("role", "group");
      row.setAttribute("aria-label", "Its colours, in order");
      const ready = el("div", "light-picks light-palettes");
      for (const [id, words, l] of PALETTES.filter(([, , l]) => l)) {
        const b = el("button", "light-pick-white"), strip = el("span", "light-palette");
        b.type = "button";
        strip.style.background = hues(l);
        b.append(strip, el("span", "", words));
        b._is = () => JSON.stringify(p.colours.map((c) => c.hue)) === JSON.stringify(l);
        b.addEventListener("click", () => { p.colours = l.map((hue) => ({ hue, strength: 90 })); at = 0; dress(); });
        b.dataset.palette = id;
        ready.appendChild(b);
      }
      const now = () => (p.kind === "moving" ? p.colours[at] : p.colour);
      const say = (c) => { Object.assign(now(), c); dress(); };
      const swatches = el("div", "light-picks light-swatches");
      for (const [hue, strength] of COLOURS) {
        const b = el("button", "light-swatch");
        b.type = "button";
        b.title = hueName(hue);
        b.setAttribute("aria-label", hueName(hue));
        b.style.backgroundColor = colour({ hue, strength });
        b._is = () => now().hue === hue && Math.abs(now().strength - strength) <= 2;
        b.addEventListener("click", () => say({ hue, strength }));
        swatches.appendChild(b);
      }
      const hue = slider("light-hue", "Colour", 0, 359, (v) => say({ hue: v }));
      const strong = slider("light-strong", "Strength of the colour", 0, 100, (v) => say({ strength: v }));
      const remove = el("button", "link light-mode-drop", "Remove this colour");
      remove.type = "button";
      remove.addEventListener("click", () => { p.colours.splice(at, 1); at = Math.max(0, at - 1); dress(); });
      const colourBox = el("div", "light-block");
      const order = el("span", "light-label", "Its colours, in order"), one = el("span", "light-label", "Change the chosen one");
      colourBox.append(ready, order, row, one, swatches, hue, el("span", "light-label", "Strength"), strong, remove);
      function dressColours() {
        const dots = p.colours.map((c, i) => {
          const b = el("button", "light-swatch");
          b.type = "button";
          b.setAttribute("aria-label", `Colour ${i + 1}: ${hueName(c.hue)}`);
          b.setAttribute("aria-pressed", String(i === at));
          b.style.backgroundColor = colour(c);
          b.addEventListener("click", () => { at = i; dress(); row.children[i].focus(); });
          return b;
        });
        if (p.colours.length < MOST_COLOURS) {
          const b = el("button", "light-swatch light-mode-add");
          b.type = "button";
          b.title = "Add a colour";
          b.setAttribute("aria-label", "Add a colour");
          b.appendChild(icon("plus"));
          b.addEventListener("click", () => { p.colours.push({ hue: (p.colours[p.colours.length - 1].hue + 60) % 360, strength: 90 }); at = p.colours.length - 1; dress(); row.children[at].focus(); });
          dots.push(b);
        }
        row.replaceChildren(...dots);
      }
      block("Look", kind, whiteBox, colourBox);

      const paced = (words, key, from, to) => {
        const s = slider("light-shift light-mode-speed", words, 1, 100, (v) => { p[key] = v; dress(); }), ends = el("p", "small muted light-curve-times"), box = el("div", "light-block");
        ends.append(el("span", "", from), el("span", "", to));
        box.append(el("span", "light-label", words), s, ends);
        box._dress = () => setSlider(s, p[key]);
        return box;
      };
      const speed = paced("Colours change", "speed", "Seldom", "Often"), fade = paced("Fades", "fade", "Soft", "Sharp");
      const fast = el("p", "small cap-warn light-music-note", "This fast, coloured light can bring on a seizure in someone sensitive to it. Only when it is fine for everyone there.");
      const speedBox = block("Speed", speed, fade, fast);
      const same = { it: p.together ? "same" : "own" };
      const together = sheetTabs("The lights", [["own", "Each its own colour"], ["same", "All the same"]], same, "it", () => { p.together = same.it === "same"; dress(); });
      moveNote.textContent = "Most lights move by themselves, so this goes on with Kagaz closed.";
      const togetherBox = block("Lights", together, moveNote);

      const bright = slider("light-bright", "Brightness", 1, 100, (v) => { p.brightness = v; dress(); });
      const percent = el("span", "small muted"), brightBox = block("Brightness", bright);
      brightBox.firstChild.append(" ", percent);
      const which = lightPicker(dayable(), p.lights, () => dress());
      block("Which lights", which.box);

      const note = el("p", "small");
      note.setAttribute("role", "status");
      const actions = el("div", "actions");
      const close = el("button", "", "Cancel");
      close.type = "button";
      close.addEventListener("click", () => finish(null));
      const save = el("button", start ? "" : "accent", "Save"), go = el("button", "accent", "Turn on");
      save.type = go.type = "button";
      const keep = async (turnOn, b) => {
        b.disabled = true;
        note.textContent = turnOn || on ? "Telling your lights\u2026" : "";
        note.classList.remove("cap-warn");
        try {
          await changeModes(p.id || "new", "Saving\u2026", () => invoke("lights_mode_save", { mode: modeMade(p), start: turnOn }));
          finish(null);
          askShows();
        } catch (e) {
          note.textContent = String(e);
          note.classList.add("cap-warn");
          dress();
        }
      };
      save.addEventListener("click", () => keep(false, save));
      go.addEventListener("click", () => keep(true, go));
      if (m) {
        const drop = el("button", "danger-text", "Delete");
        drop.type = "button";
        drop.style.marginRight = "auto";
        drop.addEventListener("click", async () => {
          finish(null);
          if (!(await KagazAsk.confirm(`Delete ${m.name}?`, "Delete", on ? "Its lights go back to how they were." : "Your lights stay as they are."))) return;
          try { await changeModes(m.id, "Deleting\u2026", () => invoke("lights_mode_remove", { id: m.id })); } catch (e) { $("lights-modes").querySelector("p").dataset.trouble = String(e); drawModes(); }
        });
        actions.append(drop);
      }
      actions.append(close, save);
      if (start) actions.append(go);
      const foot = el("div", "light-music-foot");
      foot.append(note, actions);
      const title = el("h3", "ask-title", m ? m.name : "New mode");
      // So a phone's keyboard does not cover what there is to choose.
      if (m || PHONE) { title.tabIndex = -1; title.autofocus = true; }
      dlg.append(title, el("p", "small muted light-music-intro", "One tap gives these lights this look. Turned off, each goes back to how it was."), body, foot);

      function dress() {
        kind._dress();
        together._dress();
        const moving = p.kind === "moving", c = now();
        whiteBox.hidden = p.kind !== "white";
        colourBox.hidden = !whiteBox.hidden;
        ready.hidden = row.hidden = order.hidden = one.hidden = speedBox.hidden = togetherBox.hidden = !moving;
        remove.hidden = !moving || p.colours.length < 3;
        if (moving) dressColours();
        for (const b of [...whites.children, ...ready.children, ...swatches.children]) b.setAttribute("aria-pressed", String(b._is()));
        setSlider(cool, p.cool);
        setSlider(hue, c.hue);
        setSlider(strong, c.strength);
        strong.style.setProperty("--full", `hsl(${c.hue} 100% 58%)`);
        speed._dress();
        fade._dress();
        fast.hidden = Math.max(p.speed, p.fade) < 85;
        setSlider(bright, p.brightness);
        bright.style.setProperty("--glow", p.kind === "white" ? white(p.cool) : colour(c));
        percent.textContent = `${p.brightness}%`;
        which.dress();
        save.disabled = !p.name.trim();
        go.disabled = save.disabled || !p.lights.size;
      }
      dress();
      dlg.addEventListener("close", () => { held = false; if (redraw) render(); });
    });
  }

  // ---------- schedules ----------

  const DAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
  // The schedules that touch this light: its own, and its room's.
  const schedulesFor = (l) => schedules.filter((s) => (s.target.of === "light" && s.target.name === l.id) || (s.target.of === "room" && !!l.room && s.target.name === l.room && (s.place || KagazPlaces.all()[0].id) === KagazPlaces.spot(`lights:${l.id}`).place));

  function clockText(minute) {
    const h = Math.floor(minute / 60), m = minute % 60;
    const h12 = ((h + 11) % 12) + 1;
    return `${h12}:${String(m).padStart(2, "0")} ${h < 12 ? "AM" : "PM"}`;
  }
  function whenText(when) {
    if (when.at === "clock") return clockText(when.minute);
    const base = when.at === "sunrise" ? "Sunrise" : "Sunset";
    const o = when.offset;
    if (!o) return `At ${base.toLowerCase()}`;
    const mins = Math.abs(o), h = Math.floor(mins / 60), m = mins % 60;
    const span = [h ? `${h} h` : "", m ? `${m} min` : ""].filter(Boolean).join(" ");
    return `${span} ${o < 0 ? "before" : "after"} ${base.toLowerCase()}`;
  }
  function daysText(days) {
    if (!days || days === 0x7f) return "Every day";
    if (days === 0b0111110) return "Weekdays";
    if (days === 0b1000001) return "Weekends";
    return [...Array(7)].map((_, i) => (days & (1 << i) ? DAYS[i] : null)).filter(Boolean).join(" ");
  }
  function sceneText(scene) {
    if (!scene.on) return "Turn off";
    const bits = [];
    if (scene.colour) bits.push(hueName(scene.colour.hue));
    else if (scene.white != null) bits.push(whiteName(scene.white));
    if (scene.brightness != null) bits.push(`${scene.brightness}%`);
    return "Turn on" + (bits.length ? " · " + bits.join(" · ") : "");
  }

  async function saveSchedule(s) {
    schedules = await invoke("light_schedule_set", { schedule: s });
  }
  async function removeSchedule(id) {
    schedules = await invoke("light_schedule_remove", { id });
  }

  // The list of a light's schedules, with a switch, edit and Add.
  function openSchedules(l) {
    KagazAsk.ask((dlg, finish) => {
      dlg.classList.add("sheet", "tv-sheet", "light-scheds");
      const title = el("h3", "ask-title", `Schedules · ${l.name}`);
      const body = el("div", "light-sched-list");
      const note = el("p", "small muted");
      const actions = el("div", "actions");
      dlg.append(title, body, note, actions);
      function paint() {
        const mine = schedulesFor(l);
        body.replaceChildren();
        if (follows(l)) {
          const r = el("div", "light-sched"), left = el("button", "light-sched-main"), words = el("span", "light-sched-words");
          left.type = "button";
          const until = pausedUntil(l);
          words.append(el("span", "light-sched-when", "Daylight"), el("span", "light-sched-what", until ? pauseText(until) : "Follows the sun"));
          left.append(icon("sunrise"), words);
          left.addEventListener("click", () => { finish(null); daylightSheet(); });
          r.append(left);
          if (until) {
            const go = el("button", "", "Resume");
            go.type = "button";
            go.addEventListener("click", async () => { go.disabled = true; try { daylight = await invoke("light_daylight_resume", { id: l.id }); drawDaylight(); } catch (e) { note.textContent = String(e); } paint(); });
            r.append(go);
          }
          body.appendChild(r);
        }
        if (!mine.length && !follows(l)) body.append(el("p", "muted light-sched-empty", "No schedules yet. Add one to turn this light on or off, or change its shade, at a time of day or at sunrise and sunset."));
        for (const s of mine) {
          const r = el("div", "light-sched" + (s.on ? "" : " off"));
          const left = el("button", "light-sched-main");
          left.type = "button";
          const ic = s.when.at === "clock" ? "clock" : s.when.at;
          const words = el("span", "light-sched-words");
          words.append(el("span", "light-sched-when", whenText(s.when)), el("span", "light-sched-what", `${sceneText(s.scene)} · ${daysText(s.days)}${s.target.of === "room" ? " · whole room" : ""}`));
          left.append(icon(ic), words);
          left.addEventListener("click", () => { finish(null); editSchedule(l, s); });
          const on = toggle(s.on, "On or off", async (v) => { try { await saveSchedule({ ...s, on: v }); } catch (e) { note.textContent = String(e); } paint(); });
          r.append(left, on);
          body.appendChild(r);
        }
        note.textContent = place ? "" : "Set where you are (in Add) for sunrise and sunset. Schedules run while Kagaz is open, on your lights' Wi-Fi or through their signed-in Wipro account.";
      }
      const add = el("button", "accent", "Add a schedule");
      add.type = "button";
      add.addEventListener("click", () => { finish(null); editSchedule(l, null); });
      const close = el("button", "", "Close");
      close.type = "button";
      close.addEventListener("click", () => finish(null));
      actions.append(close, add);
      paint();
    });
  }

  // Add or change one schedule.
  function editSchedule(l, existing) {
    KagazAsk.ask((dlg, finish) => {
      dlg.classList.add("sheet", "tv-sheet", "light-sched-edit");
      const s = existing
        ? JSON.parse(JSON.stringify(existing))
        : { id: "", name: "", target: { of: "light", name: l.id }, when: { at: "clock", minute: 7 * 60 }, days: 0x7f, scene: { on: true, brightness: 80, white: 35, colour: null }, on: true };
      // Remember both triggers so switching tabs keeps what was typed.
      let sunOffset = s.when.at === "clock" ? 0 : s.when.offset;
      let clockMin = s.when.at === "clock" ? s.when.minute : 7 * 60;
      let sunKind = s.when.at === "clock" ? "sunset" : s.when.at;

      const title = el("h3", "ask-title", existing ? "Change schedule" : "Add a schedule");
      const body = el("div", "light-edit-body");
      const note = el("p", "small cap-warn");
      note.hidden = true;
      const actions = el("div", "actions");
      dlg.append(title, body, note, actions);

      const field = (name, ...parts) => {
        const d = el("div", "light-edit-field");
        d.append(el("span", "light-label", name), ...parts);
        return d;
      };

      // --- when ---
      const whenTabs = el("div", "light-seg");
      whenTabs.setAttribute("role", "group");
      const whenBtns = {};
      for (const [k, name] of [["clock", "Time"], ["sunrise", "Sunrise"], ["sunset", "Sunset"]]) {
        const b = el("button", "light-seg-btn", name);
        b.type = "button";
        b.addEventListener("click", () => { s.when.at = k; dress(); });
        whenBtns[k] = b;
        whenTabs.appendChild(b);
      }
      const time = el("input", "light-time");
      time.type = "time";
      time.addEventListener("change", () => { const [h, m] = time.value.split(":").map(Number); clockMin = h * 60 + m; });
      const offWrap = el("div", "light-offset");
      const offMinus = el("button", "light-step", "−"); offMinus.type = "button";
      const offPlus = el("button", "light-step", "+"); offPlus.type = "button";
      const offText = el("span", "light-offset-text");
      offMinus.addEventListener("click", () => { sunOffset = Math.max(-120, sunOffset - 15); dress(); });
      offPlus.addEventListener("click", () => { sunOffset = Math.min(120, sunOffset + 15); dress(); });
      offWrap.append(offMinus, offText, offPlus);
      body.append(field("When", whenTabs, time, offWrap));

      // --- days ---
      const dayRow = el("div", "light-days");
      const dayBtns = DAYS.map((d, i) => {
        const b = el("button", "light-day", d[0]);
        b.type = "button";
        b.setAttribute("aria-label", d);
        b.addEventListener("click", () => { s.days ^= 1 << i; if (!(s.days & 0x7f)) s.days = 1 << i; dress(); });
        dayRow.appendChild(b);
        return b;
      });
      body.append(field("On these days", dayRow));

      // --- action ---
      const onOff = el("div", "light-seg");
      const onBtn = el("button", "light-seg-btn", "Turn on"); onBtn.type = "button";
      const offBtn = el("button", "light-seg-btn", "Turn off"); offBtn.type = "button";
      onBtn.addEventListener("click", () => { s.scene.on = true; dress(); });
      offBtn.addEventListener("click", () => { s.scene.on = false; dress(); });
      onOff.append(onBtn, offBtn);
      body.append(field("Do", onOff));

      const sceneBox = el("div", "light-edit-scene");
      // brightness
      const bright = slider("light-bright", "Brightness", 1, 100, (v) => { s.scene.brightness = v; bright.style.setProperty("--glow", sceneGlow()); });
      const brightBox = el("div", "light-block"); brightBox.append(el("span", "light-label", "Brightness"), bright);
      // white or colour
      const seg = el("div", "light-seg");
      const whiteTab = el("button", "light-seg-btn", "White"); whiteTab.type = "button";
      const colourTab = el("button", "light-seg-btn", "Colour"); colourTab.type = "button";
      whiteTab.addEventListener("click", () => { s.scene.colour = null; if (s.scene.white == null) s.scene.white = 35; dress(); });
      colourTab.addEventListener("click", () => { if (!s.scene.colour) s.scene.colour = { hue: 40, strength: 100 }; s.scene.white = null; dress(); });
      seg.append(whiteTab, colourTab);
      const whites = el("div", "light-picks");
      for (const [v, name] of WHITES) {
        const p = el("button", "light-pick-white"); p.type = "button";
        const dot = el("span", "light-dot"); dot.style.background = white(v);
        p.append(dot, el("span", "", name));
        p.addEventListener("click", () => { s.scene.white = v; s.scene.colour = null; dress(); });
        p._v = v;
        whites.appendChild(p);
      }
      const swatches = el("div", "light-picks light-swatches");
      for (const [hue, strength] of COLOURS) {
        const p = el("button", "light-swatch"); p.type = "button";
        p.title = hueName(hue); p.setAttribute("aria-label", hueName(hue));
        p.style.backgroundColor = colour({ hue, strength });
        p.addEventListener("click", () => { s.scene.colour = { hue, strength }; s.scene.white = null; dress(); });
        p._c = { hue, strength };
        swatches.appendChild(p);
      }
      sceneBox.append(brightBox, seg, whites, swatches);
      body.appendChild(sceneBox);

      // --- whole room ---
      let roomWrap = null;
      if (l.room) {
        const toRoom = toggle(s.target.of === "room", "Whole room", (v) => {
          s.target = v ? { of: "room", name: l.room } : { of: "light", name: l.id };
          s.place = v ? KagazPlaces.spot(`lights:${l.id}`).place : "";
        });
        roomWrap = field(`Apply to the whole ${l.room}`, toRoom);
        roomWrap.classList.add("light-edit-room");
        body.appendChild(roomWrap);
      }

      const sceneGlow = () => (s.scene.colour ? colour(s.scene.colour) : white(s.scene.white ?? 35));
      function dress() {
        for (const [k, b] of Object.entries(whenBtns)) b.setAttribute("aria-pressed", String(s.when.at === k));
        time.hidden = s.when.at !== "clock";
        offWrap.hidden = s.when.at === "clock";
        if (s.when.at === "clock") time.value = `${String(Math.floor(clockMin / 60)).padStart(2, "0")}:${String(clockMin % 60).padStart(2, "0")}`;
        else { sunKind = s.when.at; offText.textContent = whenText({ at: s.when.at, offset: sunOffset }); }
        dayBtns.forEach((b, i) => b.setAttribute("aria-pressed", String(!!(s.days & (1 << i)))));
        onBtn.setAttribute("aria-pressed", String(s.scene.on));
        offBtn.setAttribute("aria-pressed", String(!s.scene.on));
        sceneBox.hidden = !s.scene.on;
        const isColour = !!s.scene.colour;
        whiteTab.setAttribute("aria-pressed", String(!isColour));
        colourTab.setAttribute("aria-pressed", String(isColour));
        whites.hidden = isColour;
        swatches.hidden = !isColour;
        setSlider(bright, s.scene.brightness ?? 80);
        bright.style.setProperty("--glow", sceneGlow());
        for (const p of whites.children) p.setAttribute("aria-pressed", String(!isColour && s.scene.white != null && Math.abs(s.scene.white - p._v) <= 2));
        for (const p of swatches.children) p.setAttribute("aria-pressed", String(isColour && Math.abs(s.scene.colour.hue - p._c.hue) <= 2 && Math.abs(s.scene.colour.strength - p._c.strength) <= 2));
      }
      dress();

      const save = el("button", "accent", "Save");
      save.type = "button";
      save.addEventListener("click", async () => {
        s.when = s.when.at === "clock" ? { at: "clock", minute: clockMin } : { at: sunKind, offset: sunOffset };
        if (s.scene.on && s.scene.brightness == null) s.scene.brightness = 80;
        save.disabled = true;
        note.hidden = true;
        try {
          // A sunrise or sunset schedule needs the home's place first.
          if (s.when.at !== "clock" && !place && !(await askPlace())) { save.disabled = false; return; }
          await saveSchedule(s);
          finish(null);
          if (sheetPaint) sheetPaint(l.id);
        } catch (e) {
          save.disabled = false;
          note.textContent = String(e);
          note.hidden = false;
        }
      });
      const buttons = [el("button", "", "Cancel")];
      buttons[0].type = "button";
      buttons[0].addEventListener("click", () => finish(null));
      if (existing) {
        const del = el("button", "danger-text", "Delete");
        del.type = "button";
        del.addEventListener("click", async () => { try { await removeSchedule(existing.id); finish(null); } catch (e) { note.textContent = String(e); note.hidden = false; } });
        buttons.unshift(del);
      }
      actions.append(...buttons, save);
      actions.querySelector(".danger-text")?.style.setProperty("margin-right", "auto");
    });
  }

  // The home's latitude and longitude, for sunrise and sunset. The longitude is
  // prefilled from the time zone (no network, no location permission).
  const PLACE_WORDS = "Sunrise and sunset depend on where you are. Type your latitude and longitude \u2014 search your city's name with \u201clat long\u201d to find them. Kagaz keeps these only on this device.";
  function placeForm(name, ...others) {
    const lat = Object.assign(el("input"), { type: "number", step: "any", placeholder: "e.g. 28.6" });
    const lon = Object.assign(el("input"), { type: "number", step: "any", placeholder: "e.g. 77.2" });
    if (place) { lat.value = place.lat; lon.value = place.lon; }
    else lon.value = (-new Date().getTimezoneOffset() / 4).toFixed(1); // rough east longitude from the time zone
    const note = el("p", "small cap-warn"); note.hidden = true;
    note.setAttribute("role", "status");
    const field = (words, input) => { const l = el("label", "light-field", words); l.appendChild(input); return l; };
    const save = el("button", "accent", name); save.type = "submit";
    const actions = el("div", "actions"); actions.append(...others, save);
    const form = el("form", "light-place-form");
    form.noValidate = true;
    form.append(field("Latitude", lat), field("Longitude", lon), note, actions);
    const it = {
      form,
      saved: () => {},
      focus: () => { lat.focus(); lat.scrollIntoView({ block: "center" }); },
      // True once the place is kept; otherwise the form says why not.
      async save() {
        const la = parseFloat(lat.value), lo = parseFloat(lon.value);
        note.hidden = true;
        try {
          if (!Number.isFinite(la) || !Number.isFinite(lo)) throw "Type both numbers.";
          await invoke("lights_location_set", { lat: la, lon: lo });
        } catch (e) { note.textContent = String(e); note.hidden = false; return false; }
        place = { lat: la, lon: lo };
        it.saved();
        return true;
      },
    };
    form.addEventListener("submit", (ev) => { ev.preventDefault(); it.save(); });
    return it;
  }

  // Asks for the place in a window of its own. Resolves true once it is saved.
  function askPlace() {
    return new Promise((resolve) => {
      KagazAsk.ask((dlg, finish) => {
        dlg.classList.add("light-place");
        const cancel = el("button", "", "Cancel"); cancel.type = "button";
        cancel.addEventListener("click", () => { finish(null); resolve(false); });
        const it = placeForm("Save", cancel);
        it.saved = () => { finish(null); resolve(true); };
        dlg.append(el("h3", "ask-title", "Where are you?"), el("p", "small muted", PLACE_WORDS), it.form);
      });
    });
  }

  async function change(run) {
    try {
      take(await run());
      delete $("lights-note").dataset.trouble;
    } catch (e) {
      $("lights-note").dataset.trouble = String(e);
    }
    render();
    if (typeof KagazHome !== "undefined" && KagazHome.devicesChanged) KagazHome.devicesChanged();
  }
  async function rename(l) {
    const name = await KagazAsk.name("Name the light", l.name, "Rename");
    if (name && name !== l.name) await change(() => invoke("light_rename", { id: l.id, name }));
  }
  async function chooseRoom(l) {
    if (await KagazPlaces.chooseSpot(`lights:${l.id}`, l.name)) await change(() => invoke("lights_saved"));
  }
  async function forget(l) {
    const again = accounts.some((a) => a.id === l.account) ? "To have it here again, open its account under Accounts and more lights." : "To have it here again it has to be connected again.";
    if (await KagazAsk.confirm(`Remove ${l.name}?`, "Remove", `The light itself stays as it is, in its own app and Alexa too. ${again}`)) {
      away.delete(l.id);
      await change(() => invoke("light_forget", { id: l.id }));
      if (typeof KagazHome !== "undefined" && KagazHome.devicesChanged) KagazHome.devicesChanged();
    }
  }

  // ---------- connecting ----------

  // Tuya's device-sharing QR sign-in is for Smart Life / Tuya Smart.
  // Branded apps have separate accounts and may reject its authorization.
  // `open` is an account's id, to go straight to it.
  function connect(open) {
    KagazAsk.ask((dlg, finish) => {
      dlg.classList.add("sheet", "tv-sheet", "light-join");
      const title = el("h3", "ask-title", "Connect your lights");
      const body = el("div", "light-join-body");
      const note = el("p", "small light-join-note");
      note.setAttribute("role", "status");
      const actions = el("div", "actions");
      dlg.append(title, body, note, actions);
      let step = 0; // answers that come after the step they were for are dropped
      let poll = null;
      let alexaAttempt = null;
      const stopAlexa = () => {
        if (alexaAttempt) invoke("lights_alexa_cancel", { attempt: alexaAttempt });
        alexaAttempt = null;
      };
      const press = (cls, text, go) => {
        const b = el("button", cls, text);
        b.type = "button";
        b.addEventListener("click", go);
        return b;
      };
      const tellNote = (text, bad, working) => {
        note.textContent = text || "";
        note.classList.toggle("cap-warn", !!bad);
        note.classList.toggle("working", !!working);
      };
      function page(name, parts, buttons) {
        stopAlexa();
        step++;
        clearTimeout(poll);
        title.textContent = name;
        body.replaceChildren(...parts);
        actions.replaceChildren(...buttons);
        tellNote("");
        return step;
      }
      const steps = (...lines) => {
        const ol = el("ol", "light-steps");
        for (const line of lines) {
          const li = el("li");
          // *so* is what to look for on the phone.
          line.split("*").forEach((t, i) => li.append(i % 2 ? el("strong", "", t) : t));
          ol.appendChild(li);
        }
        return ol;
      };
      function field(name, secret) {
        const label = el("label", "light-field", name);
        const input = el("input");
        input.type = secret ? "password" : "text";
        input.autocomplete = "off";
        input.autocapitalize = "off";
        input.spellcheck = false;
        label.appendChild(input);
        return { label, input };
      }
      const form = (parts, go) => {
        const f = el("form", "light-form");
        f.append(...parts);
        f.addEventListener("submit", (ev) => { ev.preventDefault(); go(); });
        return f;
      };
      const cancel = () => press("", "Cancel", () => finish(null));

      let code = "";
      function first(why) {
        const f = field("User code");
        f.input.value = code;
        const ok = press("accent", "Continue", () => go());
        const go = async () => {
          code = f.input.value.trim();
          if (!code) { tellNote("Type the user code from the app.", true); f.input.focus(); return; }
          ok.disabled = true;
          tellNote("Asking for a code to scan…", false, true);
          const mine = step;
          try {
            const picture = await invoke("lights_qr_start", { userCode: code });
            if (mine === step) scan(picture);
          } catch (e) {
            if (mine !== step) return;
            ok.disabled = false;
            tellNote(e === "code" ? "That user code was not accepted. Check it: big and small letters count." : String(e), true);
            f.input.focus();
          }
        };
        page("Connect your lights", [
          steps("On your phone, open *Smart Life* or *Tuya Smart*: use the app and account that already list these lights.", "Go to *Me*, then *Settings*, then *Account and Security*.", "Type the *User Code* you see there:"),
          form([f.label], go),
          press("light-other", "My lights are in the Wipro app", () => wiproSignIn()),
        ], [press("light-other", "Other ways", () => others()), cancel(), ok]);
        if (why) tellNote(why, true);
        setTimeout(() => f.input.focus(), 0);
      }

      function scan(picture) {
        const img = el("img", "light-qr");
        img.src = picture;
        img.alt = "Code for the lights' app to scan";
        const help = el("details", "light-help");
        help.append(el("summary", "", "\u201cPlease use the designated app\u201d?"), el("p", "small muted", "This code is for the Smart Life or Tuya Smart app. If your lights are in the Wipro app, sign in to Wipro directly instead."), press("light-other", "Sign in to your Wipro account", () => wiproSignIn()));
        const parts = [steps("In the same app, go to *Me* and tap the *scan* icon at the top.", "Point the phone at this code, then tap *Confirm*."), img, help];
        if (OS === "android" || OS === "ios") parts.splice(2, 0, el("p", "small muted", "This phone cannot scan its own screen: open Kagaz on a computer or another phone for this."));
        const mine = page("Scan this code", parts, [press("", "Back", () => { invoke("lights_qr_stop"); first(); }), press("", "New code", () => again())]);
        tellNote("Waiting for the scan…", false, true);
        const until = Date.now() + 3 * 60 * 1000;
        const look = async () => {
          if (Date.now() > until) { tellNote("This code has run out. Press New code.", true); return; }
          try {
            const got = await invoke("lights_qr_check");
            if (mine !== step) return;
            if (got) { done(got, "account"); return; }
          } catch (e) {
            if (mine === step) tellNote(String(e), true);
            return;
          }
          poll = setTimeout(look, 2000);
        };
        poll = setTimeout(look, 2000);
        async function again() {
          tellNote("Asking for a new code…", false, true);
          clearTimeout(poll);
          try {
            const next = await invoke("lights_qr_start", { userCode: code });
            if (mine === step) scan(next);
          } catch (e) {
            if (mine === step) first(e === "code" ? "That user code was not accepted." : String(e));
          }
        }
      }

      // mode: "account" (QR sign-in, signed out after), "stay" (Wipro account,
      // kept signed in and synced), or falsy (a single light's own key).
      function done(got, mode) {
        settle(got);
        if (mode === "stay") accountLater();
        const n = got.lights_now;
        const kept = mode === "stay" ? "Kagaz stays signed in on this device and adds new lights from your account on its own." : mode === "account" ? "Kagaz has signed out of your account and keeps only the lights' keys, on this device." : "Their keys are kept on this device only.";
        const lines = [el("p", "light-done", n ? "Keys saved for local control. Kagaz will now try these lights on your Wi-Fi. " + kept : "That account has no Wi-Fi lights. Is it the one your lights are in?")];
        if (got.keys_missing) lines.push(el("p", "small cap-warn", `${got.keys_missing} other light${got.keys_missing === 1 ? " was" : "s were"} listed without usable local-control keys and could not be connected.`));
        if (got.others) lines.push(el("p", "small muted", `${got.others} other device${got.others === 1 ? "" : "s"} in the same account ${got.others === 1 ? "is" : "are"} of a kind Kagaz does not control yet.`));
        const ok = press("accent", "Done", () => finish(null));
        page(n ? `${some(n)} ${mode === "stay" ? "in this account" : "added"}` : "No lights there", lines, n ? [ok] : [press("", "Try another", () => (mode === "stay" ? wiproSignIn() : first())), ok]);
        render();
        rescan();
        if (typeof KagazHome !== "undefined" && KagazHome.devicesChanged) KagazHome.devicesChanged();
      }

      function others() {
        invoke("lights_qr_stop");
        const list = el("div", "tv-ways");
        const row = (ic, name, what, go) => {
          const r = press("tv-way", "", go);
          const w = el("span", "tv-way-words");
          w.append(el("span", "tv-way-name", name), el("span", "tv-way-what", what));
          r.append(icon(ic), w, icon("forward"));
          list.appendChild(r);
        };
        row("tools", "Your Tuya developer project", "With its Access ID and Access Secret", project);
        row("lock", "A light's own key", "If you already have it, one light at a time", byKey);
        page("Other ways to connect", [list], [press("", "Back", () => chooseConnect())]);
      }

      function waiting(ok, run, mode) {
        ok.disabled = true;
        tellNote("Connecting…", false, true);
        const mine = step;
        run().then((got) => { if (mine === step) done(got, mode); }, (e) => {
          if (mine !== step) return;
          ok.disabled = false;
          tellNote(String(e), true);
        });
      }
      function project() {
        const id = field("Access ID"), secret = field("Access Secret", true);
        const ok = press("accent", "Connect", () => go());
        const go = () => waiting(ok, () => invoke("lights_project", { id: id.input.value, secret: secret.input.value }));
        page("Your Tuya developer project", [el("p", "small muted", "The project needs your app account linked to it. Kagaz uses these once and does not keep them."), form([id.label, secret.label, hiddenSubmit()], go)], [press("", "Back", () => others()), ok]);
        setTimeout(() => id.input.focus(), 0);
      }
      function byKey() {
        const pick = el("label", "light-field", "Light");
        const sel = el("select");
        const open = [...found.map((f) => [f.id, `${f.address} (${f.id.slice(-4)})`]), ...lights.filter((l) => !l.id.startsWith("alexa:")).map((l) => [l.id, l.name])];
        for (const [id, name] of open) sel.appendChild(Object.assign(el("option", "", name), { value: id }));
        pick.appendChild(sel);
        const key = field("Its key (16 characters)", true);
        const ok = press("accent", "Connect", () => go());
        const go = () => waiting(ok, () => invoke("light_key", { id: sel.value, key: key.input.value }));
        page("A light's own key", open.length ? [form([pick, key.label, hiddenSubmit()], go)] : [el("p", "muted", "No light has been found on this network yet.")], open.length ? [press("", "Back", () => others()), ok] : [press("", "Back", () => others())]);
      }
      // Enter sends a form of several fields only when it has a submit button.
      const hiddenSubmit = () => Object.assign(el("button"), { type: "submit", hidden: true });

      const rows = () => {
        const list = el("div", "tv-ways");
        const row = (ic, name, what, go, bad) => {
          const r = press("tv-way", "", go);
          const w = el("span", "tv-way-words");
          w.appendChild(el("span", "tv-way-name", name));
          if (what) w.appendChild(el("span", "tv-way-what" + (bad ? " cap-warn" : ""), what));
          r.append(icon(ic), w, icon("forward"));
          list.appendChild(r);
        };
        return { list, row };
      };
      const lightsOf = (a) => lights.filter((l) => l.account === a.id).length;

      // The accounts there are, and the ways to more lights: Wipro first,
      // since Kagaz signs in to it directly, then the Smart Life / Tuya code,
      // then the rest.
      function chooseConnect(says, bad) {
        invoke("lights_qr_stop");
        const { list, row } = rows();
        if (accounts.length) {
          list.appendChild(el("div", "tv-way-section", "Your accounts"));
          for (const a of accounts) {
            const wrong = !a.folded && trouble.has(a.id);
            row("bulb", accountName(a), wrong ? "Could not be brought up to date" : `${a.folded ? "Signed out" : "Signed in"} · ${some(lightsOf(a))}`, () => accountPage(a.id), wrong);
          }
          list.appendChild(el("div", "tv-way-section", "Add lights"));
        }
        if (accounts.some((a) => !a.folded && a.brand !== "alexa")) row("plus", "Set up a new light", "Out of its box, or reset: put it on your Wi-Fi", () => newLight());
        row(accounts.length ? "enter" : "bulb", accounts.length ? "Another Wipro account" : "Your Wipro account", "Email and password — Kagaz stays signed in and syncs", () => wiproSignIn());
        if (OS === "gnome" || OS === "linux") row("enter", "Connect with Alexa", "Lights already linked to Alexa · keeps your current pairings", () => alexaSignIn());
        row("qr", "Smart Life or Tuya Smart app", "Scan a code from the app that has your lights", () => first());
        row("tools", "Other ways", "A light's own key, or a Tuya developer project", others);
        const buttons = [cancel()];
        if (accounts.some((a) => !a.folded)) {
          const again = press("accent", "Refresh now", async () => {
            again.disabled = true;
            tellNote("Checking your accounts…", false, true);
            const mine = step, before = lights.length;
            let words = "", failed = false;
            try {
              await syncAccounts();
              const more = lights.length - before;
              failed = trouble.size > 0;
              words = more > 0 ? `${some(more)} added.` : failed ? "" : "Everything is up to date.";
            } catch (e) {
              [words, failed] = [String(e), true];
            }
            if (mine === step) chooseConnect(words, failed);
          });
          buttons.push(again);
        }
        page(accounts.length ? "Accounts and lights" : "Connect your lights", [list], buttons);
        if (says) tellNote(says, bad);
      }

      function alexaSignIn(a) {
        invoke("lights_qr_stop");
        const email = field("Amazon account email or phone number");
        email.input.autocomplete = "username";
        if (a) { email.input.value = a.login; email.input.readOnly = true; }
        const market = el("select");
        market.setAttribute("aria-label", "Amazon marketplace");
        for (const name of ["amazon.in", "amazon.com", "amazon.co.uk", "amazon.de", "amazon.ca", "amazon.com.au", "amazon.fr", "amazon.it", "amazon.es", "amazon.co.jp", "amazon.com.br", "amazon.com.mx"]) market.appendChild(Object.assign(el("option", "", name), { value: name }));
        market.value = (a && a.marketplace) || "amazon.in";
        const marketLabel = el("label", "light-field", "Amazon marketplace");
        marketLabel.appendChild(market);
        const room = field("Room for new lights (optional)");
        if (a) room.input.value = a.room || "";
        const ok = press("accent", "Continue in browser", () => go());
        const go = async () => {
          if (!email.input.value.trim()) { tellNote("Enter your Amazon account email or phone number.", true); return; }
          ok.disabled = true;
          const mine = step;
          tellNote("Opening Amazon sign-in…", false, true);
          let started;
          try {
            started = await invoke("lights_alexa_start", { email: email.input.value.trim(), marketplace: market.value, room: room.input.value.trim() });
            if (mine !== step) { invoke("lights_alexa_cancel", { attempt: started.attempt }); return; }
            alexaAttempt = started.attempt;
            await invoke("open_web", { url: started.url });
            if (mine !== step) return;
            tellNote("Complete Amazon sign-in in your browser, then return here. Your lights will appear automatically.", false, true);
            const check = async () => {
              try {
                const got = await invoke("lights_alexa_check", { attempt: started.attempt });
                if (mine !== step) return;
                if (!got) { poll = setTimeout(check, 1500); return; }
                alexaAttempt = null;
                settle(got);
                accountLater();
                page("Alexa connected", [el("p", "light-done", `${some(got.lights_now)} available through Alexa. On/off and brightness work over the internet. Your existing bulb pairings stay in place.`), el("p", "small muted", "Your Alexa session is saved in this device’s secure credential store. Kagaz does not save your Amazon password. Colour, Daylight and light shows require a local light connection.")], [press("accent", "Done", () => finish(null))]);
                render(); refresh();
                if (typeof KagazHome !== "undefined" && KagazHome.devicesChanged) KagazHome.devicesChanged();
              } catch (e) {
                if (mine !== step) return;
                stopAlexa(); ok.disabled = false; tellNote(String(e), true);
              }
            };
            poll = setTimeout(check, 1500);
          } catch (e) {
            if (mine !== step) return;
            stopAlexa(); ok.disabled = false; tellNote(String(e), true);
          }
        };
        page(a ? "Reconnect Alexa" : "Connect with Alexa", [el("p", "small muted", "Use the Amazon account that already controls your lights in Alexa. Sign in and complete any verification in your browser. Kagaz saves the authorized session securely, without changing your Wipro or other bulb pairings."), form([marketLabel, email.label, room.label, hiddenSubmit()], go)], [press("", "Back", () => a ? accountPage(a.id) : chooseConnect()), ok]);
        setTimeout(() => email.input.focus(), 0);
      }

      // `a` is an account to sign in to again; none for another one.
      function wiproSignIn(a) {
        invoke("lights_qr_stop");
        const email = field("Email");
        email.input.type = "email";
        email.input.autocomplete = "username";
        if (a) { email.input.value = a.login; email.input.readOnly = true; }
        const pass = field("Password", true);
        const roomF = field("Room for new lights (optional)");
        if (a && a.room) roomF.input.value = a.room;
        const ok = press("accent", "Sign in", () => go());
        const go = () => {
          if (!email.input.value.trim() || !pass.input.value) { tellNote("Enter your Wipro email and password.", true); return; }
          waiting(ok, () => invoke("lights_wipro_signin", { email: email.input.value.trim(), password: pass.input.value, country: "91", room: roomF.input.value.trim() }).then((got) => {
            const now = (got.accounts || []).find((x) => x.login.toLowerCase() === email.input.value.trim().toLowerCase());
            if (now) { trouble.delete(now.id); turned.delete(now.id); }
            return got;
          }), "stay");
        };
        page(a ? "Sign in again" : accounts.length ? "Add a Wipro account" : "Sign in to your Wipro account", [
          el("p", "small muted", "Use the email and password for the Wipro app that has your lights. Kagaz keeps you signed in on this device and adds new lights from your account on its own. Your password is kept in this device's secure store, not in Kagaz's files."),
          form([email.label, pass.label, roomF.label, hiddenSubmit()], go),
        ], [press("", "Back", () => (a ? accountPage(a.id) : chooseConnect())), ok]);
        setTimeout(() => (a ? pass : email).input.focus(), 0);
      }

      function accountPage(id) {
        const a = accounts.find((x) => x.id === id);
        if (!a) { chooseConnect(); return; }
        const wrong = !a.folded && trouble.get(id);
        const parts = [el("p", "", `${a.label ? `${a.login} · ` : ""}${a.folded ? "Signed out" : "Signed in"} · ${some(lightsOf(a))}`)];
        if (wrong) parts.push(el("p", "small cap-warn", wrong));
        parts.push(el("p", "small muted", a.brand === "alexa"
          ? "These lights are controlled through Alexa over the internet. Signing out removes the saved Alexa session; reconnect to control them again. Their original pairings stay in place."
          : a.folded
          ? "Its lights are folded away on the Lights page and still work. Sign in to bring them back and keep them up to date."
          : "New lights in this account appear here on their own. If you sign out, its lights are folded away and still work."));
        const { list, row } = rows();
        row("tag", "Name", a.label || "Shown by its email", () => nameAccount(a));
        if (a.folded || wrong || a.brand === "alexa") row("enter", a.folded || wrong ? "Sign in again" : "Reconnect Alexa", a.brand === "alexa" ? "In your browser" : "With its password", () => a.brand === "alexa" ? alexaSignIn(a) : wiproSignIn(a));
        if (a.brand === "alexa" && !a.folded) row("clock", "What your routines do", "Night mode and others, as Alexa has them", () => routinesPage(a));
        if (!a.folded) row("leave", "Sign out", "Keeps its lights, folded away", () => signOut(a));
        parts.push(list);
        const gone = a.folded ? [] : removed.filter((l) => l.account === a.id);
        if (gone.length) {
          list.appendChild(el("div", "tv-way-section", "Removed from Kagaz"));
          for (const l of gone) row("plus", l.name, l.room ? `Add it back to ${l.room}` : "Add it back", () => bringBack(a, l));
        }
        page(accountName(a), parts, [press("", "Back", () => chooseConnect()), press("accent", "Done", () => finish(null))]);
      }

      // The routines that do something in the home, as Alexa has them: to see
      // why a light did what it did. Nothing is run.
      function routinesPage(a) {
        const back = () => press("", "Back", () => accountPage(a.id));
        const mine = page("Your Alexa routines", [el("p", "small muted", "Kagaz only reads them. Nothing is run or changed.")], [back()]);
        tellNote("Asking Alexa…", false, true);
        invoke("lights_alexa_routines", { id: a.id }).then((all) => {
          if (mine !== step) return;
          const home = all.filter((r) => r.steps.some((s) => s.home));
          const parts = [el("p", "small muted", home.length
            ? `Kagaz only reads them. Nothing is run or changed.${all.length > home.length ? ` ${all.length - home.length} more ${all.length - home.length === 1 ? "does" : "do"} nothing in your home.` : ""}`
            : all.length ? "None of your routines does something in your home. “Night mode” may be a scene in the Wipro app." : "Alexa has no routines in this account.")];
          const list = el("ul", "light-routines");
          for (const r of home) {
            const item = el("li");
            item.appendChild(el("strong", "", r.name || r.says[0] || "Without a name"));
            const when = [...r.says.map((s) => `“${s}”`), ...r.starts].join(", ");
            item.appendChild(el("p", "small muted", `${r.on ? "" : "Turned off · "}${when ? `Starts with ${when}` : "Started in the Alexa app"}`));
            const does = el("ul");
            for (const s of r.steps.filter((x) => x.home)) does.appendChild(el("li", "", `${s.who.join(", ") || "Your home"}: ${s.does.join("; ") || s.what}`));
            item.appendChild(does);
            list.appendChild(item);
          }
          if (home.length) parts.push(list);
          page("Your Alexa routines", parts, [back()]);
        }, (e) => { if (mine === step) tellNote(String(e), true); });
      }

      // A change to an account, then its page as it is now.
      function changeAccount(a, run) {
        const mine = step;
        run().then((v) => {
          take(v);
          render();
          if (mine === step) accountPage(a.id);
        }, (e) => { if (mine === step) tellNote(String(e), true); });
      }

      // A removed light, back with its name and room. Its key was forgotten
      // with it, so the account is asked for that again.
      async function bringBack(a, l) {
        const mine = step;
        tellNote(`Adding ${l.name} back…`, false, true);
        let bad = "";
        try {
          take(await invoke("light_bring_back", { id: l.id }));
          render();
          await syncAccounts();
          bad = trouble.get(a.id) || "";
        } catch (e) { bad = String(e); }
        if (mine !== step) return;
        accountPage(a.id);
        if (bad) tellNote(bad, true);
      }

      function nameAccount(a) {
        const name = field("Name");
        name.input.value = a.label;
        name.input.placeholder = a.login;
        const go = () => changeAccount(a, () => invoke("lights_account_rename", { id: a.id, label: name.input.value.trim() }));
        page("Name this account", [el("p", "small muted", "Such as Home or Office. Leave it empty to show the email."), form([name.label, hiddenSubmit()], go)], [press("", "Back", () => accountPage(a.id)), press("accent", "Save", go)]);
        setTimeout(() => name.input.focus(), 0);
      }

      function signOut(a) {
        changeAccount(a, () => invoke("lights_account_fold", { id: a.id }).then((v) => {
          trouble.delete(a.id);
          turned.delete(a.id);
          return v;
        }));
      }

      // A light that is on no Wi-Fi yet, into one of the accounts: asked
      // each time when there are several.
      function newLight() {
        const mine = accounts.filter((a) => !a.folded && a.brand !== "alexa");
        if (mine.length === 1) { setUp(mine[0], () => chooseConnect()); return; }
        const { list, row } = rows();
        for (const a of mine) row("bulb", accountName(a), some(lightsOf(a)), () => setUp(a, () => newLight()));
        page("Which account is it for?", [list], [press("", "Back", () => chooseConnect())]);
      }

      // `typed` is what was filled in before, when it is tried again.
      function setUp(a, back, typed) {
        const wifi = field("Wi-Fi name"), pass = field("Wi-Fi password", true);
        const home = el("label", "light-field", "Home in the Wipro app");
        const sel = el("select");
        home.hidden = true;
        home.appendChild(sel);
        const band = el("p", "small muted light-hint");
        band.hidden = true;
        if (typed) [wifi.input.value, pass.input.value] = [typed.wifi, typed.password];
        const ok = press("accent", "Set up", () => go());
        let homes = null;
        const go = async () => {
          const was = { wifi: wifi.input.value, password: pass.input.value };
          if (!was.wifi) { tellNote("Type the name of your Wi-Fi.", true); wifi.input.focus(); return; }
          ok.disabled = true;
          const here = step;
          try {
            if (!homes) {
              tellNote("Signing in to your account…", false, true);
              homes = await invoke("lights_setup_homes", { account: a.id });
              if (here !== step) return;
              if (!homes.length) throw "This account has no home yet. Make one in the Wipro app first.";
              // Only with several is there something to choose.
              for (const h of homes) sel.appendChild(Object.assign(el("option", "", h.name || "Home"), { value: h.id }));
              if (homes.length > 1) {
                home.hidden = false;
                ok.disabled = false;
                tellNote("Choose the home it is for, then press Set up.");
                sel.focus();
                return;
              }
              sel.value = homes[0].id;
            }
            await invoke("lights_setup_start", { account: a.id, home: sel.value, ...was });
            if (here === step) calling(a, back, was); else invoke("lights_setup_stop");
          } catch (e) {
            if (here !== step) return;
            ok.disabled = false;
            tellNote(String(e), true);
          }
        };
        const here = page("Set up a new light", [
          steps("Switch the light on, close to your Wi-Fi.", "Switch it off and on *three times*, about a second each, until it *blinks fast*.", "Type the Wi-Fi it is to use. Lights need the *2.4 GHz* band."),
          form([wifi.label, band, pass.label, home, hiddenSubmit()], go),
          el("p", "small muted", `The light goes into the account ${accountName(a)}, so the Wipro app shows it too. Kagaz tells it the Wi-Fi password and does not keep that.`),
        ], [press("", "Back", back), ok]);
        if (!typed) {
          invoke("lights_wifi_now").then((now) => {
            if (here !== step || !now) return;
            if (!wifi.input.value) { wifi.input.value = now.name; if (!pass.input.value) pass.input.focus(); }
            band.hidden = !now.fast;
            band.textContent = `This device is on the 5 GHz band of ${now.name}. If your 2.4 GHz Wi-Fi has another name, type that one.`;
          }, () => {});
        }
        setTimeout(() => (wifi.input.value ? pass : wifi).input.focus(), 0);
      }

      function calling(a, back, was) {
        const here = page("Looking for the light", [
          el("p", "", "Keep the light on and this window open. It stops blinking once it has joined, usually within a minute."),
        ], [press("", "Stop", () => { invoke("lights_setup_stop"); setUp(a, back, was); })]);
        const look = async () => {
          let now;
          try { now = await invoke("lights_setup_check"); } catch (e) { now = { stage: "failed", why: String(e) }; }
          if (here !== step) return;
          if (now && now.stage === "added") { added(now.ids); return; }
          if (!now || now.stage === "failed") { notAdded(a, back, was, now ? now.why : "nobody"); return; }
          tellNote(now.stage === "asking" ? "Asking Wipro for a setup code…" : "Telling the light your Wi-Fi…", false, true);
          poll = setTimeout(look, 1000);
        };
        look();
      }

      function notAdded(a, back, was, why) {
        const parts = why === "nobody" ? [
          el("p", "", "No light joined in two minutes. Check these, then try again:"),
          steps("The light still *blinks fast*. If not, switch it off and on three times again.", "The Wi-Fi *name and password* are right: big and small letters count.", "The Wi-Fi has a *2.4 GHz* band, and this device is on the same network."),
        ] : [el("p", "cap-warn", why)];
        page("The light was not added", parts, [press("", "Close", () => finish(null)), press("accent", "Try again", () => setUp(a, back, was))]);
      }

      async function added(ids) {
        const here = step;
        try { take(await invoke("lights_saved")); } catch (e) { if (here === step) tellNote(String(e), true); return; }
        render();
        rescan();
        if (typeof KagazHome !== "undefined" && KagazHome.devicesChanged) KagazHome.devicesChanged();
        if (here !== step) return;
        const fresh = lights.filter((l) => ids.includes(l.id));
        const each = fresh.map((l) => {
          const name = field(fresh.length > 1 ? `Name of ${l.name}` : "Name"), room = field("Room (optional)");
          [name.input.value, room.input.value] = [l.name, l.room || ""];
          return { l, name, room };
        });
        const ok = press("accent", "Done", () => go());
        const go = async () => {
          ok.disabled = true;
          try {
            let v = null;
            for (const { l, name, room } of each) {
              const [n, r] = [name.input.value.trim(), room.input.value.trim()];
              if (n && n !== l.name) v = await invoke("light_rename", { id: l.id, name: n });
              if (r !== (l.room || "")) v = await invoke("light_set_room", { id: l.id, room: r });
            }
            if (v) { take(v); render(); }
            finish(null);
          } catch (e) {
            ok.disabled = false;
            tellNote(String(e), true);
          }
        };
        page(fresh.length === 1 ? "Your new light is ready" : `${some(fresh.length)} ready`, [form([...each.flatMap((x) => [x.name.label, x.room.label]), hiddenSubmit()], go)], [ok]);
      }

      if (open) accountPage(open); else chooseConnect();
      dlg.addEventListener("close", () => { step++; clearTimeout(poll); stopAlexa(); invoke("lights_qr_stop"); invoke("lights_setup_stop"); });
    });
  }

  // ---------- looking around ----------

  // Takes the saved list, keeping what the page knows that is newer.
  function take(v) {
    const old = new Map(lights.map((l) => [l.id, l]));
    rooms = v.rooms;
    accounts = v.accounts || [];
    removed = v.removed || [];
    connected = new Set(v.connected);
    lights = v.lights.map((l) => {
      if (l.id.startsWith("alexa:")) through.set(l.id, "Alexa");
      const o = old.get(l.id);
      return o ? Object.assign(o, l, { last_state: o.last_state || l.last_state }) : l;
    });
  }

  // A list with new keys in it: every light with one gets another try.
  function settle(v) {
    take(v);
    found = found.filter((f) => !lights.some((l) => l.id === f.id));
    for (const l of lights) if (connected.has(l.id)) away.delete(l.id);
  }

  const visible = () => !$("lights").classList.contains("hidden") && !document.hidden;

  async function rescan() {
    if (scanning) return;
    scanning = true;
    delete $("lights-note").dataset.trouble;
    render();
    try {
      const v = await invoke("lights_scan", { seconds: lights.length ? 5 : 7 });
      take(v);
      found = v.found;
      lastScan = Date.now();
      // One that was away and is heard again gets another try.
      for (const id of v.here) if (["away", "offline"].includes((away.get(id) || {}).why)) away.delete(id);
    } catch (e) {
      $("lights-note").dataset.trouble = String(e);
    } finally {
      scanning = false;
      render();
    }
    refresh();
  }

  // Reads every light that can be, each by itself. They may be changed by
  // Alexa or their own app meanwhile, so while the page shows this goes on.
  let timer = null;
  function later() {
    clearTimeout(timer);
    if (visible()) timer = setTimeout(refresh, 8000);
  }
  async function refresh() {
    clearTimeout(timer);
    if (!visible()) return;
    if (!held) await Promise.all(lights.filter((l) => connected.has(l.id) && (away.get(l.id) || {}).why !== "key").map((l) => read(l)));
    if (modes && Object.keys(modes.on).length) askModes(); // one may be changed elsewhere
    later();
  }
  document.addEventListener("visibilitychange", () => {
    if (visible()) { askShows(); refresh(); accountLater(); }
    else clearTimeout(accountTimer);
  });

  async function loadSchedules() {
    try {
      [schedules, place] = await Promise.all([invoke("light_schedules"), invoke("lights_location")]);
    } catch (_) {}
  }

  // Keeps the lights of every signed-in account up to date: on opening the
  // page, every so often while it is up, and on a manual refresh. New lights
  // the person added in their app appear here on their own. An account that
  // fails is marked and holds up neither the others nor its own lights. One
  // sync at a time: a second call waits for the one on its way.
  let syncing = null;
  function syncAccounts() {
    if (!syncing) syncing = syncOnce().finally(() => { syncing = null; });
    return syncing;
  }
  async function syncOnce() {
    const before = lights.length;
    try {
      const got = await invoke("lights_accounts_sync");
      settle(got);
      trouble = new Map(got.trouble.map((t) => [t.id, t.text]));
    } catch (e) {
      if (e === "not-signed-in") return;
      throw e;
    }
    render();
    if (lights.length !== before && typeof KagazHome !== "undefined" && KagazHome.devicesChanged) KagazHome.devicesChanged();
  }
  function accountLater() {
    clearTimeout(accountTimer);
    if (visible() && accounts.some((a) => !a.folded)) {
      accountTimer = setTimeout(syncQuietly, 15 * 60 * 1000);
    }
  }
  // Nobody asked for this one, so a failure is not put in their way.
  const syncQuietly = () => syncAccounts().catch(() => {}).finally(accountLater);

  async function show() {
    await KagazPlaces.settle([]);
    try {
      take(await invoke("lights_saved"));
    } catch (e) {
      $("lights-note").dataset.trouble = String(e);
    }
    await Promise.all([loadSchedules(), askDaylight(), askModes()]);
    render();
    askShows();
    refresh();
    syncQuietly();
    if (Date.now() - lastScan > 2 * 60 * 1000) rescan();
  }

  // When a schedule fires, the engine tells the page: freshen the lights.
  try {
    window.__TAURI__.event.listen("lights-schedule-ran", () => { if (visible()) refresh(); });
  } catch (_) {}

  // The lights that follow the sun moved: they are shown as they are now.
  try {
    window.__TAURI__.event.listen("lights-daylight", async () => {
      if (!visible() || held) return;
      try {
        const v = await invoke("lights_saved");
        for (const l of lights) if (follows(l) && v.lights.some((n) => n.id === l.id && n.last_state)) l.last_state = null; // as saved
        take(v);
      } catch (_) { return; }
      await askDaylight();
      render();
    });
  } catch (_) {}
  $("lights-daylight").querySelector("button").addEventListener("click", daylightSheet);
  // The line on the day moves on while the page is looked at.
  setInterval(() => { if (visible() && !held && daylight && daylight.can) askDaylight(); }, 60 * 1000);

  $("lights-rescan").addEventListener("click", rescan);
  $("lights-music").querySelector(".light-music-open").addEventListener("click", musicSheet);
  $("lights-theatre").querySelector(".light-music-open").addEventListener("click", theatreSheet);
  document.querySelectorAll("#lights .light-music-stop").forEach((b) => b.addEventListener("click", stopShow));
  $("lights-connect").querySelector("button").addEventListener("click", () => connect());
  $("lights-empty-connect").addEventListener("click", () => connect());
  $("lights-more").addEventListener("click", () => connect());

  // ---------- for Home ----------

  // Home shows the lights as this page knows them, and its switches go
  // through here, so both always say the same.
  const home = {
    // What Home's tile says and can do, for the light of this id.
    tile(id) {
      const l = lights.find((x) => x.id === id);
      if (!l) return null;
      const s = l.last_state, w = away.get(id), line = lines.get(id);
      const known = connected.has(id) && !!s;
      return {
        on: known && s.on && !w, can: connected.has(id) && !(w && w.why === "key"), busy: !!(line && line.busy),
        why: w ? w.why : "", tint: known && s.on && !w ? shown(l) : "", words: w || !known || inShow(l) || modeMoves(l) ? standing(l) : words(s),
      };
    },
    take,
    power(id, on) {
      const l = lights.find((x) => x.id === id);
      return l ? tell(l, { kind: "power", value: on }) : null;
    },
    open(id) {
      const l = lights.find((x) => x.id === id);
      if (l) sheet(l);
    },
    // Asks these lights how they are; those just asked in vain, or
    // over the internet, rest a while, unless the person asked.
    refresh(ids, now) {
      const t = Date.now();
      for (const l of lights) {
        if (!ids.includes(l.id) || !connected.has(l.id)) continue;
        const w = away.get(l.id), rest = w ? (w.why === "key" ? Infinity : 3 * 60 * 1000) : through.has(l.id) ? 5 * 60 * 1000 : 20 * 1000;
        if (!(now === true && rest !== Infinity) && t - (homeAsked.get(l.id) || 0) < rest) continue;
        homeAsked.set(l.id, t);
        read(l);
      }
    },
  };
  const homeAsked = new Map(); // id -> when Home last asked it

  return { show, rescan, homeWords, connect, home };
})();
