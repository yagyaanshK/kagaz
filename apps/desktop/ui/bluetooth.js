// The Bluetooth LE devices in range (bluetooth.js), for the one list of
// devices nearby that nearby.js draws: the look itself, what each device is
// called, its row and its sheet.
//
// It only listens to advertisements (kagaz-core bluetooth::sweep) — it never
// connects, so it touches nothing. One look when Home first shows and again
// on a refresh; nothing runs in the background. The look never asks by
// itself: on desktop it uses Bluetooth when the adapter is on; on Android a
// row asks once for the Nearby-devices permission, and only then does it
// look.

const KagazBluetooth = (() => {
  const OS = document.documentElement.dataset.os || "gnome";
  const PHONE = OS === "android" || OS === "ios";
  const ASK_KEY = "kz-bt-asked";

  const read = (k, d) => { try { const v = JSON.parse(localStorage.getItem(k)); return v ?? d; } catch (_) { return d; } };
  const write = (k, v) => { try { localStorage.setItem(k, JSON.stringify(v)); } catch (_) {} };

  let seen = [];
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

  // `marks`: the signs of how it was found (nearby.js).
  function knownRow(d, marks) {
    const li = el("li", "rc-row nearby-row");
    const text = el("span", "tile-text");
    text.append(el("span", "tile-name bt-known", deviceName(d)), el("span", "tile-sub", deviceLine(d)));
    const end = el("span", "bt-end");
    if (marks) end.appendChild(marks);
    end.appendChild(signalEl(d.rssi));
    const word = d.maker === "Tuya" ? "Set up" : "Add";
    end.appendChild(textButton("nearby-add", word, () => openTool(d), `${word} ${deviceName(d)}`));
    li.append(icon(KIND_ICON[d.kind] || "bulb"), text, end);
    return li;
  }

  function otherRow(d, marks, same) {
    const li = el("li", "rc-row nearby-row");
    li.tabIndex = 0;
    li.setAttribute("role", "button");
    li.setAttribute("aria-haspopup", "dialog");
    const text = el("span", "tile-text");
    text.append(el("span", "tile-name", deviceName(d)), el("span", "tile-sub", deviceLine(d)));
    const end = el("span", "bt-end");
    if (marks) end.appendChild(marks);
    end.appendChild(signalEl(d.rssi));
    const chev = el("span", "nearby-chev");
    chev.innerHTML = KagazIcons.svg("forward");
    end.appendChild(chev);
    li.append(icon(KIND_ICON[d.kind] || "device"), text, end);
    li.addEventListener("click", () => openDetails(d, same));
    li.addEventListener("keydown", (ev) => { if (ev.key === "Enter" || ev.key === " ") { ev.preventDefault(); openDetails(d, same); } });
    return li;
  }

  // One device's sheet: what it is, and that Kagaz doesn't control it yet.
  // `same`: devices on the network it may be ({ name, go }), for the person
  // to say so.
  function openDetails(d, same) {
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
      for (const s of same || []) {
        const b = el("button", "tv-way");
        b.type = "button";
        const w = el("span", "tv-way-words");
        w.append(el("span", "tv-way-name", `Same as ${s.name} on your network`), el("span", "tv-way-what", "Show the two as one device from now on"));
        b.append(icon("check"), w);
        b.addEventListener("click", () => { finish(null); s.go(); });
        list.appendChild(b);
      }
      dlg.appendChild(list);
      if (!PHONE) {
        const row = el("div", "actions");
        row.appendChild(textButton("", "Close", () => finish(null)));
        dlg.appendChild(row);
      }
    });
  }

  // ---------- drawing ----------

  // nearby.js draws the one list, these devices in it.
  function render() {
    if (typeof KagazNearby !== "undefined") KagazNearby.render();
  }

  // Home on screen: the first look of this run of the app.
  function homeShown() {
    if (PHONE) btReady = read(ASK_KEY, false) ? btReady : false;
    if (!searched && !searching && !(PHONE && !btReady)) search();
  }

  return {
    homeShown, search, render, allow, deviceName, deviceLine, kindWord, signalEl, knownRow, otherRow, openDetails,
    now: () => ({ seen, searching, searched, trouble, asks: PHONE && !btReady }),
  };
})();
