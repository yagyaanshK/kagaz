// Smart lights: the ones the person added, by room, each with a switch and
// its brightness; a tap on one opens the rest (warm to cool white, colour,
// name, room). A room with several has one switch for all of them.
//
// Lights are controlled on the home network. A light needs its key first;
// `connect` gets the keys of all of them in one go. A light out of reach
// stays listed, as a printer does.
//
// While a finger or the mouse is on a slider the light follows it: one
// order at a time to a light, the newest next, those between dropped.
// Uses app.js's globals: $, invoke, selectCategory; ask.js's KagazAsk;
// icons.js's KagazIcons.

const KagazLights = (() => {
  const OS = window.__KAGAZ_OS__ || "gnome";
  let rooms = [];
  let lights = [];
  let connected = new Set(); // ids Kagaz has the key of
  let found = []; // on the network, not listed
  const away = new Map(); // id -> what is wrong ("away", "key", "other") and its words
  let scanning = false;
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
    const w = away.get(l.id);
    if (w) return w.why === "key" ? "Connect it again" : w.why === "away" ? "Not reachable" : "Needs a look";
    return l.last_state ? words(l.last_state) : "Checking…";
  }
  const usable = (l) => connected.has(l.id) && !away.has(l.id) && !!l.last_state;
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
    const line = lines.get(l.id) || { busy: false, next: null };
    lines.set(l.id, line);
    line.next = command;
    if (line.busy) return;
    line.busy = true;
    try {
      while (line.next) {
        const c = line.next;
        line.next = null;
        const now = await invoke("light_send", { id: l.id, command: c });
        away.delete(l.id);
        // Under a held slider what the finger shows stays.
        if (!line.next && !held) l.last_state = now;
      }
    } catch (e) {
      line.next = null;
      away.set(l.id, { why: (e && e.why) || "other", text: (e && e.text) || String(e) });
      held = false;
      // How it stood is no longer known to be true: ask when it is back.
      later();
    } finally {
      line.busy = false;
      paint(l);
      if (typeof KagazHome !== "undefined" && KagazHome.devicesChanged) KagazHome.devicesChanged();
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
  function tint(b, l) {
    const lit = usable(l) && l.last_state.on;
    b.classList.toggle("lit", lit);
    b.style.setProperty("--glow", lit ? glow(l.last_state) : "transparent");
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
    dim.hidden = !ok || s.brightness == null;
    dim.classList.toggle("off", ok && !s.on);
    if (!dim.hidden) setSlider(dim, s.brightness);
  }

  // One light changed: its card, its room's switch, its sheet.
  function paint(l) {
    const c = document.querySelector(`#lights .light-card[data-id="${CSS.escape(l.id)}"]`);
    if (c) dress(c);
    document.querySelectorAll("#lights .light-room").forEach((r) => r._dress && r._dress());
    if (sheetPaint) sheetPaint(l.id);
    drawConnect();
  }

  function roomBox(name, inside, only) {
    const box = el("section", "light-room");
    const head = el("div", "light-room-head");
    const text = el("div", "light-room-words");
    const note = el("span", "muted small");
    text.append(el("h3", "", name || (only ? "Your lights" : "No room")), note);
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

  function render() {
    if (held) { redraw = true; return; }
    redraw = false;
    const byName = (a, b) => a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: "base" });
    const root = document.createDocumentFragment();
    const loose = lights.filter((l) => !l.room || !rooms.includes(l.room)).sort(byName);
    const named = rooms.map((r) => [r, lights.filter((l) => l.room === r).sort(byName)]).filter(([, x]) => x.length);
    for (const [r, inside] of named) root.appendChild(roomBox(r, inside));
    if (loose.length) root.appendChild(roomBox("", loose, !named.length));
    $("lights-rooms").replaceChildren(root);

    const n = drawConnect();
    $("lights-empty").classList.toggle("hidden", !!(lights.length || n || scanning));
    // Once there are lights, a quiet way to add more stays, so another
    // account or a sign-in from a different network is always one tap away.
    $("lights-more").classList.toggle("hidden", !lights.length);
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
      const why = el("p", "cap-warn small");
      dlg.appendChild(why);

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
        controls.hidden = !ok;
        if (!ok) return;
        const both = s.cool != null && !!s.colour;
        const shown = side || (s.mode === "colour" ? "colour" : "white");
        tabs.hidden = !both;
        tabWhite.setAttribute("aria-pressed", String(shown === "white"));
        tabColour.setAttribute("aria-pressed", String(shown === "colour"));
        brightBox.hidden = s.brightness == null;
        coolBox.hidden = s.cool == null || (both && shown !== "white");
        hueBox.hidden = strongBox.hidden = !s.colour || (both && shown !== "colour");
        if (s.brightness != null) setSlider(bright, s.brightness);
        bright.style.setProperty("--glow", glow(s));
        if (s.cool != null) setSlider(cool, s.cool);
        if (s.colour) {
          setSlider(hue, s.colour.hue);
          setSlider(strong, s.colour.strength);
          strong.style.setProperty("--full", `hsl(${s.colour.hue} 100% 58%)`);
        }
        for (const p of [...whites.children, ...picks.children]) p.setAttribute("aria-pressed", String(s.on && p._is(s)));
      }
      dressSheet();
      sheetPaint = (id) => { if (id === l.id) dressSheet(); };
      dlg.addEventListener("close", () => { sheetPaint = null; held = false; if (redraw) render(); });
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
  }
  async function rename(l) {
    const name = await KagazAsk.name("Name the light", l.name, "Rename");
    if (name && name !== l.name) await change(() => invoke("light_rename", { id: l.id, name }));
  }
  async function chooseRoom(l) {
    const room = await KagazAsk.ask((dlg, finish) => {
      dlg.classList.add("sheet", "tv-sheet");
      dlg.appendChild(el("h3", "ask-title", `Room for ${l.name}`));
      const list = el("div", "tv-ways");
      const row = (ic, name, value, on) => {
        const r = el("button", "tv-way");
        r.type = "button";
        const w = el("span", "tv-way-words");
        w.appendChild(el("span", "tv-way-name", name));
        r.append(icon(ic), w);
        if (on) r.appendChild(icon("check"));
        r.setAttribute("aria-pressed", String(!!on));
        r.addEventListener("click", () => finish(value));
        list.appendChild(r);
      };
      for (const r of rooms) row("home", r, { room: r }, l.room === r);
      if (l.room) row("minus", "No room", { room: "" });
      row("plus", "New room", { fresh: true });
      dlg.appendChild(list);
      const actions = el("div", "actions");
      const close = el("button", "", "Cancel");
      close.type = "button";
      close.addEventListener("click", () => finish(null));
      actions.appendChild(close);
      dlg.appendChild(actions);
    });
    if (!room) return;
    const name = room.fresh ? await KagazAsk.name("Name the room", "", "Add room") : room.room;
    if (name === null || name === undefined || (room.fresh && !name)) return;
    await change(() => invoke("light_set_room", { id: l.id, room: name }));
  }
  async function forget(l) {
    if (await KagazAsk.confirm(`Remove ${l.name}?`, "Remove", "The light itself stays as it is, in its own app and Alexa too. To have it here again it has to be connected again.")) {
      away.delete(l.id);
      await change(() => invoke("light_forget", { id: l.id }));
      if (typeof KagazHome !== "undefined" && KagazHome.devicesChanged) KagazHome.devicesChanged();
    }
  }

  // ---------- connecting ----------

  // One sheet, one step at a time. First what works for most: the user
  // code of the app the lights are in, then a picture that app scans.
  function connect() {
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
          steps("On your phone, open the app your lights are in: *Wipro Next*, *Smart Life*, *Tuya Smart* or another.", "Go to *Me*, then *Settings*, then *Account and Security*.", "Type the *User Code* you see there:"),
          form([f.label], go),
        ], [press("light-other", "Other ways", () => others()), cancel(), ok]);
        if (why) tellNote(why, true);
        setTimeout(() => f.input.focus(), 0);
      }

      function scan(picture) {
        const img = el("img", "light-qr");
        img.src = picture;
        img.alt = "Code for the lights' app to scan";
        const help = el("details", "light-help");
        help.append(el("summary", "", "\u201cPlease use the designated app\u201d?"), el("p", "small muted", "Some brands' own apps (Wipro among them) allow only their own kind to scan. Install the Tuya Smart app, sign in to the same account, and scan with it instead \u2014 your lights stay where they are. Then type that app's user code here. Smart Life works the same way."));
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
            if (got) { done(got, true); return; }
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

      function done(got, account) {
        take(got);
        found = found.filter((f) => !lights.some((l) => l.id === f.id));
        for (const l of lights) if (connected.has(l.id)) away.delete(l.id);
        const n = got.lights_now;
        const lines = [el("p", "light-done", n ? "Controlled on your own Wi-Fi from here on. " + (account ? "Kagaz has signed out of your account and keeps only the lights' keys, on this device." : "Their keys are kept on this device only.") : "That account has no Wi-Fi lights. Is it the one your lights are in?")];
        if (got.others) lines.push(el("p", "small muted", `${got.others} other device${got.others === 1 ? "" : "s"} in the same account ${got.others === 1 ? "is" : "are"} of a kind Kagaz does not control yet.`));
        const ok = press("accent", "Done", () => finish(null));
        page(n ? `${n} light${n === 1 ? "" : "s"} connected` : "No lights there", lines, n ? [ok] : [press("", "Try another", () => first()), ok]);
        render();
        rescan();
        if (typeof KagazHome !== "undefined" && KagazHome.devicesChanged) KagazHome.devicesChanged();
      }

      function others() {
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
        page("Other ways to connect", [list], [press("", "Back", () => first())]);
      }

      function waiting(ok, run) {
        ok.disabled = true;
        tellNote("Connecting…", false, true);
        const mine = step;
        run().then((got) => { if (mine === step) done(got); }, (e) => {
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
        const open = [...found.map((f) => [f.id, `${f.address} (${f.id.slice(-4)})`]), ...lights.map((l) => [l.id, l.name])];
        for (const [id, name] of open) sel.appendChild(Object.assign(el("option", "", name), { value: id }));
        pick.appendChild(sel);
        const key = field("Its key (16 characters)", true);
        const ok = press("accent", "Connect", () => go());
        const go = () => waiting(ok, () => invoke("light_key", { id: sel.value, key: key.input.value }));
        page("A light's own key", open.length ? [form([pick, key.label, hiddenSubmit()], go)] : [el("p", "muted", "No light has been found on this network yet.")], open.length ? [press("", "Back", () => others()), ok] : [press("", "Back", () => others())]);
      }
      // Enter sends a form of several fields only when it has a submit button.
      const hiddenSubmit = () => Object.assign(el("button"), { type: "submit", hidden: true });

      first();
      dlg.addEventListener("close", () => { step++; clearTimeout(poll); invoke("lights_qr_stop"); });
    });
  }

  // ---------- looking around ----------

  // Takes the saved list, keeping what the page knows that is newer.
  function take(v) {
    const old = new Map(lights.map((l) => [l.id, l]));
    rooms = v.rooms;
    connected = new Set(v.connected);
    lights = v.lights.map((l) => {
      const o = old.get(l.id);
      return o ? Object.assign(o, l, { last_state: o.last_state || l.last_state }) : l;
    });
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
      for (const id of v.here) if ((away.get(id) || {}).why === "away") away.delete(id);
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
    later();
  }
  document.addEventListener("visibilitychange", () => { if (visible()) refresh(); });

  async function show() {
    try {
      take(await invoke("lights_saved"));
    } catch (e) {
      $("lights-note").dataset.trouble = String(e);
    }
    render();
    refresh();
    if (Date.now() - lastScan > 2 * 60 * 1000) rescan();
  }

  $("lights-rescan").addEventListener("click", rescan);
  $("lights-connect").querySelector("button").addEventListener("click", () => connect());
  $("lights-empty-connect").addEventListener("click", () => connect());
  $("lights-more").addEventListener("click", () => connect());

  return { show, rescan, homeWords, connect };
})();
