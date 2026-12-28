// Found over Bluetooth (bluetooth.js): Home's card of the Bluetooth LE
// devices in range — the Bluetooth counterpart of "Found on your network".
// The ones Kagaz can use (a Tuya light, an Atomberg fan) come first with a
// way in; then the named devices by signal strength, strongest first; then
// the anonymous beacons (phones, watches, trackers) folded into one row the
// person can open. Tapping a device Kagaz doesn't control shows a small
// sheet of what it is.
//
// It only listens to advertisements (kagaz-core bluetooth::sweep) — it never
// connects, so it touches nothing. One look when Home first shows and again
// on the bar's refresh; nothing runs in the background. Like the network
// card, the look never asks by itself: on desktop it uses Bluetooth when the
// adapter is on; on Android a row asks once for the Nearby-devices
// permission, and only then does it look.

const KagazBluetooth = (() => {
  const OS = document.documentElement.dataset.os || "gnome";
  const PHONE = OS === "android" || OS === "ios";
  const ASK_KEY = "kz-bt-asked";

  const read = (k, d) => { try { const v = JSON.parse(localStorage.getItem(k)); return v ?? d; } catch (_) { return d; } };
  const write = (k, v) => { try { localStorage.setItem(k, JSON.stringify(v)); } catch (_) {} };

  let seen = [];
  let anonOpen = false;
  let searching = false;
  let searched = false;
  let trouble = "";
  let btReady = true;

  function el(tag, cls, text) {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text != null) e.textContent = text;
    return e;
  }
  function icon(name) {
    const s = el("span", "tile-icon");
    s.innerHTML = KagazIcons.svg(name);
    return s;
  }
  function textButton(cls, text, onClick, label) {
    const b = el("button", cls, text);
    b.type = "button";
    if (label) b.setAttribute("aria-label", label);
    b.addEventListener("click", (ev) => { ev.stopPropagation(); onClick(b); });
    return b;
  }

  // ---------- what each device is called ----------

  const KIND_WORD = {
    "smart-home": "Smart home device", light: "Smart light", fan: "Ceiling fan",
    phone: "Phone", computer: "Computer", watch: "Watch", clock: "Clock",
    tv: "TV or streaming box", remote: "Remote", headphones: "Headphones",
    speaker: "Speaker", tracker: "Fitness tracker", wearable: "Wearable",
    beacon: "Beacon", tag: "Tracker tag", thermostat: "Thermostat", unknown: "Device",
  };
  const KIND_ICON = {
    "smart-home": "bulb", light: "bulb", fan: "fan", phone: "mobile",
    computer: "computer", watch: "device", clock: "device", tv: "tv",
    remote: "device", headphones: "speaker", speaker: "speaker",
    tracker: "device", wearable: "device", beacon: "device", tag: "device",
    thermostat: "device", unknown: "device",
  };
  const kindWord = (d) => KIND_WORD[d.kind] || KIND_WORD.unknown;

  // Its own name, else what it is by its maker ("Samsung watch"), else the kind.
  function deviceName(d) {
    if (d.known_to_kagaz && d.maker === "Tuya") return d.name || "Smart light";
    if (d.name) return d.name;
    if (d.maker) return `${d.maker} ${d.kind === "unknown" ? "device" : kindWord(d).toLowerCase()}`;
    return kindWord(d);
  }
  function deviceLine(d) {
    const parts = [kindWord(d)];
    if (d.maker && d.name) parts.push(d.maker);
    if (d.known_to_kagaz && d.maker === "Tuya") parts.push("in pairing mode");
    if (d.private_address) parts.push("private address");
    return parts.join(" · ");
  }

  // dBm → 0..4 bars; nearer zero is a stronger, closer signal.
  function bars(rssi) {
    if (rssi == null) return 0;
    if (rssi >= -55) return 4;
    if (rssi >= -70) return 3;
    if (rssi >= -85) return 2;
    return 1;
  }
  function signalEl(rssi) {
    const s = el("span", "bt-signal");
    s.dataset.bars = bars(rssi);
    const words = rssi == null ? "Signal unknown" : `Signal ${rssi} dBm`;
    s.setAttribute("aria-label", words);
    s.title = words;
    for (let i = 0; i < 4; i++) s.appendChild(el("i"));
    return s;
  }

  // ---------- looking ----------

  async function search(opts = {}) {
    if (searching) return;
    // On Android, don't look until the person has allowed Bluetooth once.
    if (PHONE && !btReady && !opts.ask) { render(); return; }
    searching = true;
    trouble = "";
    render();
    try {
      // quiet unless the person just tapped Allow (then Android may ask).
      seen = await invoke("ble_nearby", { seconds: 6, quiet: !opts.ask });
      btReady = true;
    } catch (e) {
      const msg = String(e);
      // Bluetooth off or no adapter: not an error to shout about; the card
      // just stays away. A denied permission on the phone shows the Allow row.
      if (/permission/i.test(msg)) btReady = false;
      else if (!/turned off|no Bluetooth adapter/i.test(msg)) trouble = msg;
      seen = [];
    }
    searching = false;
    searched = true;
    render();
  }

  // Android asks for the Nearby-devices permission the first time the person
  // taps Allow; after that the look runs on its own.
  async function allow(b) {
    write(ASK_KEY, true);
    b.disabled = true;
    await search({ ask: true });
  }

  // ---------- the recognised devices' way in ----------

  function openTool(d) {
    if (d.maker === "Tuya") { selectCategory("lights"); return; }
    if (d.maker === "Atomberg") { selectCategory("fans"); return; }
  }

  // ---------- rows ----------

  function knownRow(d) {
    const li = el("li", "rc-row nearby-row");
    const text = el("span", "tile-text");
    text.append(el("span", "tile-name bt-known", deviceName(d)), el("span", "tile-sub", deviceLine(d)));
    const end = el("span", "bt-end");
    end.appendChild(signalEl(d.rssi));
    const word = d.maker === "Tuya" ? "Set up" : "Add";
    end.appendChild(textButton("nearby-add", word, () => openTool(d), `${word} ${deviceName(d)}`));
    li.append(icon(KIND_ICON[d.kind] || "bulb"), text, end);
    return li;
  }

  function otherRow(d) {
    const li = el("li", "rc-row nearby-row");
    li.tabIndex = 0;
    li.setAttribute("role", "button");
    li.setAttribute("aria-haspopup", "dialog");
    const text = el("span", "tile-text");
    text.append(el("span", "tile-name", deviceName(d)), el("span", "tile-sub", deviceLine(d)));
    const end = el("span", "bt-end");
    end.appendChild(signalEl(d.rssi));
    const chev = el("span", "nearby-chev");
    chev.innerHTML = KagazIcons.svg("forward");
    end.appendChild(chev);
    li.append(icon(KIND_ICON[d.kind] || "device"), text, end);
    li.addEventListener("click", () => openDetails(d));
    li.addEventListener("keydown", (ev) => { if (ev.key === "Enter" || ev.key === " ") { ev.preventDefault(); openDetails(d); } });
    return li;
  }

  // One device's sheet: what it is, and that Kagaz doesn't control it yet.
  function openDetails(d) {
    return KagazAsk.ask((dlg, finish) => {
      dlg.classList.add("sheet", "tv-sheet", "nearby-sheet");
      dlg.appendChild(el("h3", "ask-title", deviceName(d)));
      const facts = [kindWord(d), d.maker, d.rssi == null ? "" : `${d.rssi} dBm`, !PHONE ? d.address : ""].filter(Boolean);
      dlg.appendChild(el("p", "tv-sheet-state muted small", facts.join(" · ")));
      if (d.private_address) dlg.appendChild(el("p", "muted small", "This device uses a private address that rotates, so its maker can't be told from the address alone."));
      if (!d.maker && d.company_ids && d.company_ids.length) {
        const ids = d.company_ids.map((n) => "0x" + n.toString(16).padStart(4, "0")).join(", ");
        dlg.appendChild(el("p", "muted small", "Advertised company id: " + ids));
      }
      const list = el("div", "tv-ways");
      const r = el("div", "tv-way tv-way-info");
      const words = el("span", "tv-way-words");
      words.append(el("span", "tv-way-name", "Kagaz doesn't control this yet"), el("span", "tv-way-what", `${kindWord(d)}s like this aren't among the devices Kagaz works with over Bluetooth.`));
      r.append(icon("info"), words);
      list.appendChild(r);
      dlg.appendChild(list);
      if (!PHONE) {
        const row = el("div", "actions");
        row.appendChild(textButton("", "Close", () => finish(null)));
        dlg.appendChild(row);
      }
    });
  }

  // ---------- drawing ----------

  function render() {
    const card = $("home-bluetooth");
    const list = $("home-bluetooth-list");
    if (!card || !list) return;
    $("home-bluetooth-progress").classList.toggle("hidden", !searching);
    card.setAttribute("aria-busy", searching ? "true" : "false");

    const known = seen.filter((d) => d.known_to_kagaz);
    const named = seen.filter((d) => !d.known_to_kagaz && d.name);
    const anon = seen.filter((d) => !d.known_to_kagaz && !d.name);

    $("home-bluetooth-sub").textContent = searching && !searched
      ? "Listening for Bluetooth devices…"
      : (known.length || named.length)
        ? "Bluetooth devices near this device. The ones Kagaz can use come first."
        : trouble ? "Could not look over Bluetooth: " + trouble : "No Bluetooth devices nearby.";

    const rows = [];

    // Android: ask once before looking at all.
    if (PHONE && !btReady) {
      $("home-bluetooth-sub").textContent = "See the Bluetooth devices around you.";
      const li = el("li", "rc-row nearby-row nearby-ask");
      const text = el("span", "tile-text");
      text.append(el("span", "tile-name", "Find devices over Bluetooth"), el("span", "tile-sub", "Android asks to allow Nearby devices for Kagaz."));
      li.append(icon("bulb"), text, textButton("nearby-add", "Allow", (b) => allow(b), "Allow Bluetooth to find devices"));
      rows.push(li);
      list.replaceChildren(...rows);
      card.classList.remove("hidden");
      return;
    }

    rows.push(...known.map(knownRow), ...named.map(otherRow));

    if (anon.length) {
      const li = el("li", "rc-row nearby-row nearby-all");
      li.tabIndex = 0;
      li.setAttribute("role", "button");
      li.setAttribute("aria-expanded", anonOpen ? "true" : "false");
      const text = el("span", "tile-text");
      text.append(
        el("span", "tile-name", `${anon.length} unnamed device${anon.length === 1 ? "" : "s"}`),
        el("span", "tile-sub", anonOpen ? "Phones, watches and beacons with no name." : "Phones, watches and beacons with no name. Tap to show.")
      );
      const chev = el("span", "nearby-chev" + (anonOpen ? " is-open" : ""));
      chev.innerHTML = KagazIcons.svg("forward");
      li.append(icon("device"), text, chev);
      const toggle = () => { anonOpen = !anonOpen; render(); };
      li.addEventListener("click", toggle);
      li.addEventListener("keydown", (ev) => { if (ev.key === "Enter" || ev.key === " ") { ev.preventDefault(); toggle(); } });
      rows.push(li);
      if (anonOpen) rows.push(...anon.map(otherRow));
    }

    list.replaceChildren(...rows);
    // Nothing found and nothing coming: no card at all.
    const empty = !searching && searched && !known.length && !named.length && !anon.length && !trouble;
    card.classList.toggle("hidden", empty);
  }

  // Home on screen: the first look of this run of the app.
  function homeShown() {
    if (PHONE) btReady = read(ASK_KEY, false) ? btReady : false;
    render();
    if (!searched && !searching && !(PHONE && !btReady)) search();
  }

  const home = $("home");
  if (home) home.addEventListener("refresh", () => search());

  return { homeShown, search, render };
})();
