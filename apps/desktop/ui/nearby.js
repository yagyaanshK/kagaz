// Devices nearby (nearby.js): one list of what is on this network and what
// is in Bluetooth range, each device once, with the signs of how it was
// found (Wi-Fi, Bluetooth, Tailscale). First those Kagaz can use and that
// are not added yet, each with Add; then everything else that answered
// (phones, the router, computers), so the person sees what Kagaz can do
// here without knowing where to look. Home shows one line of it; the list
// itself stands on Home only while nothing is set up yet.
//
// One look when the app opens (Home's first showing) and again on the
// bar's refresh or Look again; nothing runs in the background. Each tool's
// own search runs at once (printers, TVs, purifiers, fans, computers that
// show their screen, door stations), beside a sweep of every address
// (nearby_sweep). Bluetooth (bluetooth.js) is used only when it is already
// allowed and on: the look never asks anything by itself; a row asks once.
// On an iPhone and a Mac the system asks before an app may look on the
// local network, so there the first look waits for a tap.

const KagazNearby = (() => {
  const OS = document.documentElement.dataset.os || "gnome";
  const PHONE = OS === "android" || OS === "ios";
  const ASKS_FIRST = OS === "ios" || OS === "macos";
  const HIDDEN_KEY = "kz-nearby-hidden";
  const SAME_KEY = "kz-same";
  const OK_KEY = "kz-nearby-ok";

  const read = (k, d) => { try { const v = JSON.parse(localStorage.getItem(k)); return v ?? d; } catch (_) { return d; } };
  const write = (k, v) => { try { localStorage.setItem(k, JSON.stringify(v)); } catch (_) {} };

  let usable = [];   // devices Kagaz can add: { key, kind, icon, name, sub, ip, add }
  let hosts = [];    // every address that answered (nearby_sweep)
  let known = new Map(); // address → what it is in Kagaz already ("Your printer")
  let savedNames = new Set(); // the names of computers and phones added already
  // A name as compared: any case, without ".local" or a domain's dot.
  const bareName = (n) => String(n || "").trim().toLowerCase().replace(/\.$/, "").replace(/\.local$/, "");
  let searching = false;
  let searched = false;
  let lastRun = 0;
  let trouble = "";
  let ownFans = new Set(); // the Bluetooth addresses of the fans added already
  let same = read(SAME_KEY, []); // pairs the person said are one device
  let anonOpen = false;
  let hidden = new Set(read(HIDDEN_KEY, []));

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
  const ipNum = (ip) => (ip || "").split(".").reduce((n, p) => n * 256 + (+p || 0), 0);

  // ---------- what each kind is called ----------

  const KIND = {
    this: [PHONE ? "This phone" : "This computer", PHONE ? "mobile" : "computer"],
    router: ["Router", "device"],
    phone: ["Phone", "mobile"],
    tablet: ["Tablet", "mobile"],
    mobile: ["Phone or tablet", "mobile"],
    computer: ["Computer", "computer"],
    tv: ["TV or streaming box", "tv"],
    speaker: ["Speaker", "speaker"],
    printer: ["Printer", "print"],
    camera: ["Camera", "cameras"],
    intercom: ["Door station", "doorbell"],
    console: ["Game console", "device"],
    storage: ["Network storage", "device"],
    "smart-home": ["Smart home device", "device"],
    unknown: ["Device", "device"],
  };
  const FORM = { laptop: "Laptop", desktop: "Desktop" };
  const kindWord = (h) => (h.kind === "phone" && h.os === "iOS" ? "iPhone" : h.kind === "tablet" && h.os === "iPadOS" ? "iPad" : "") || (h.kind === "computer" && FORM[h.form]) || (KIND[h.kind] || KIND.unknown)[0];
  const kindIcon = (h) => (KIND[h.kind] || KIND.unknown)[1];
  const systemWord = (h) => h.os ? (h.os_guessed ? `Likely ${h.os}` : h.os) : (h.kind === "computer" ? "Unknown system" : "");
  // Its own name, else what it is by its maker ("Samsung phone").
  function hostName(h) {
    if (h.this_device) return kindWord(h);
    if (h.name) return h.name;
    if (h.router) return h.maker ? `${h.maker} router` : "Router";
    const word = kindWord(h);
    if (h.maker) return `${h.maker} ${h.kind === "unknown" ? "device" : word.toLowerCase()}`;
    return word;
  }
  // What it is to the person (a device of theirs in Kagaz): a TV saved at a
  // computer's address is Kagaz there, taking screens, not a TV.
  function knownFor(h) {
    const k = known.get(h.ip) || "";
    return k === "Your TV" && (h.kind === "computer" || h.model === "Kagaz") ? "Your Kagaz screen" : k;
  }
  function hostLine(h) {
    const parts = [];
    if (!h.this_device && (h.name || h.maker)) parts.push(kindWord(h));
    if (h.this_device && !PHONE && FORM[h.form]) parts.push(FORM[h.form]);
    if (systemWord(h)) parts.push(systemWord(h));
    if (h.name && h.maker) parts.push(h.maker);
    if (h.model && h.model !== "Kagaz" && !(h.name || "").includes(h.model)) parts.push(h.model);
    if (h.private_mac && !h.this_device) parts.push("private address");
    parts.push(h.ip);
    const k = knownFor(h);
    if (k) parts.unshift(k);
    return parts.join(" · ");
  }

  // What each port's service is called on a label: short, and the same
  // for one service on several ports (web pages on 80 and 8080).
  const SHORT = {
    "web page": "Web page", "web page (https)": "Web page", "VNC screen sharing": "VNC",
    "SMB file sharing": "File sharing", "Windows file sharing": "File sharing", "Apple file sharing": "File sharing", "NFS file sharing": "File sharing",
    "IPP printing": "Printing", "printing": "Printing", "LPD printing": "Printing",
    "camera video (RTSP)": "Camera video", "ONVIF camera control": "ONVIF", "Google Cast": "Cast",
    "Android debugging (adb)": "adb", "media sharing and control (UPnP)": "UPnP",
  };
  // Not ways to connect, only signs of what it is.
  const QUIET = new Set(["unknown", "Windows remote calls", "Windows network discovery", "iPhone or iPad sync", "DNS"]);
  function protocols(h) {
    const out = [];
    for (const p of h.ports || []) {
      if (QUIET.has(p.what)) continue;
      const w = SHORT[p.what] || p.what.replace(/^./, (c) => c.toUpperCase());
      if (!out.includes(w)) out.push(w);
    }
    return out;
  }
  // Its protocols as small labels under a row's text (a few, then "+n").
  function tagsEl(h, all) {
    const list = protocols(h);
    if (!list.length) return null;
    const box = el("span", "nearby-tags");
    const shown = all ? list : list.slice(0, 4);
    for (const w of shown) box.appendChild(el("span", "nearby-tag", w));
    if (shown.length < list.length) box.appendChild(el("span", "nearby-tag nearby-tag-more", `+${list.length - shown.length}`));
    box.setAttribute("aria-label", "Takes connections for " + list.join(", "));
    return box;
  }

  // ---------- looking ----------

  // Computers in the person's Tailscale network that are on now, and the
  // one of them with this name (a computer found here and there too).
  let tsPeers = [];
  function peerNamed(name) {
    const n = (name || "").toLowerCase();
    return n ? tsPeers.find((p) => p.name.toLowerCase() === n) || null : null;
  }
  const BOTH = "on this network and Tailscale";

  // Each tool's own search, all at once: what it found and has not added.
  async function lookForUsable() {
    const out = [];
    const ok = (p) => p.catch(() => null);
    const [printers, tvs, tvSaved, purifiers, fans, remote, door, cams, onetouch, remoteSaved, lit] = await Promise.all([
      ok(invoke("discover", { timeout: 3 })),
      ok(invoke("tvs_search")),
      ok(invoke("tvs_saved")),
      ok(invoke("purifiers_scan", { seconds: 4 })),
      ok(invoke("fans_scan", { seconds: 5, fresh: false, quiet: true })),
      ok(invoke("remote_nearby")),
      ok(invoke("doorbell_stations").then((s) => invoke("doorbell_discover", { port: s.listen_port }).then((f) => ({ saved: s.stations || [], found: f })))),
      ok(invoke("cameras_status")),
      ok(invoke("onetouch_peek")),
      ok(invoke("remote_saved")),
      ok(invoke("lights_scan", { seconds: 6 })),
    ]);

    known = new Map();
    tsPeers = ((remote && remote.peers) || []).filter((p) => p.online && /^(windows|linux|macos)$/i.test(p.os));
    const knownAs = (addr, words) => { if (addr && !known.has(addr)) known.set(addr, words); };

    // Computers and phones already in Computers & phones: by each address
    // they are reached at, and by name, as one may be saved by its name
    // (or found here at an address other than the one saved).
    savedNames = new Set();
    for (const d of (remoteSaved && remoteSaved.devices) || []) {
      const words = d.shape === "phone" ? "Your phone" : "Your computer";
      for (const p of d.paths || []) {
        knownAs(p.host, words);
        savedNames.add(bareName(p.host));
      }
      savedNames.add(bareName(d.name));
      if (d.identity && d.identity.name) savedNames.add(bareName(d.identity.name));
    }
    savedNames.delete("");

    // Printers and scanners, as their page lists them.
    if (typeof savedPrinters !== "undefined") for (const p of savedPrinters) for (const a of p.addresses || []) knownAs(a, "Your printer");
    const seenPrinter = new Set();
    for (const d of printers || []) {
      if (typeof isSaved === "function" && isSaved(d)) continue;
      const key = "printer:" + printerKey(d);
      if (seenPrinter.has(key)) continue;
      seenPrinter.add(key);
      const ip = (d.addresses || [])[0] || "";
      const scans = typeof has === "function" && has(d, "Escl", "Escls", "WsdScan", "SaneNet");
      const prints = typeof has === "function" && has(d, "Ipp", "Ipps", "WsdPrint", "IppUsb", "PdlDataStream", "Lpd", "UsbPrinter");
      out.push({
        key, kind: "print", icon: "print", ip,
        name: title(d),
        sub: [prints && scans ? "Printer and scanner" : scans ? "Scanner" : "Printer", d.usb ? "USB" : ip].filter(Boolean).join(" · "),
        add: async () => {
          await addPrinter(d);
          return typeof isSaved === "function" && isSaved(d) ? "In your printers" : null;
        },
      });
    }

    // TVs (Cast, Miracast, AirPlay), not the ones added nor Kagaz itself.
    // Kagaz on another computer, added as a screen: a computer, not a TV.
    for (const t of tvSaved || []) knownAs(t.address, /^Kagaz\b/.test(t.model || "") ? "Your Kagaz screen" : "Your TV");
    for (const f of tvs || []) {
      if (f.added || (tvSaved || []).some((s) => s.name === f.name) || f.model === "Kagaz") continue;
      out.push({
        key: "tv:" + f.name, kind: "tvs", icon: "tv", ip: f.address || "",
        name: f.name,
        sub: ["TV", f.model, f.address].filter(Boolean).join(" · "),
        add: async () => {
          await invoke("tv_add", { name: f.name, model: f.model, address: f.address });
          return "In your TVs";
        },
      });
    }

    // Air purifiers.
    if (purifiers) {
      for (const p of (purifiers.purifiers && purifiers.purifiers.purifiers) || []) knownAs(p.address, "Your purifier");
      for (const f of purifiers.found || []) {
        out.push({
          key: "purifier:" + f.id, kind: "purifiers", icon: "purifier", ip: f.address,
          name: f.name,
          sub: ["Air purifier", f.model, f.address].filter(Boolean).join(" · "),
          add: async () => {
            await invoke("purifier_add", { found: f, name: null });
            return "In your purifiers";
          },
        });
      }
    }

    // Smart lights: one row for all of them, as one sign-in connects all.
    if (lit) {
      for (const l of lit.lights || []) knownAs(l.address, "Your light");
      const fresh = lit.found || [];
      for (const f of fresh) knownAs(f.address, "Smart light");
      if (fresh.length) {
        out.push({
          key: "lights:" + fresh.map((f) => f.id).sort().join(","), kind: "lights", icon: "bulb", ip: fresh.length === 1 ? fresh[0].address : "",
          name: fresh.length === 1 ? "Smart light" : `${fresh.length} smart lights`,
          sub: ["Lights", fresh.length === 1 ? fresh[0].address : "connected together"].join(" · "),
          add: async () => {
            selectCategory("lights");
            KagazLights.connect();
            return null;
          },
        });
      }
    }

    // Fans: over Wi-Fi always, over Bluetooth when already allowed.
    if (fans) {
      ownFans = new Set(((fans.fans && fans.fans.fans) || []).map((f) => String(f.ble_address || "").toUpperCase()).filter(Boolean));
      for (const x of fans.found || []) {
        const product = (KagazBrands.fanProduct || (() => "Atomberg fan"))(x.series);
        const name = `${product} ${x.id.slice(-4)}`;
        out.push({
          key: "fan:" + x.id, kind: "fans", icon: "fan", ip: x.ip || "", ble: x.ble_address || "",
          name,
          sub: ["Ceiling fan", x.ip || ""].filter(Boolean).join(" · "),
          add: async () => {
            selectCategory("fans");
            if (KagazFans.addFound) KagazFans.addFound(x, name);
            return null;
          },
        });
      }
    }

    // Computers and phones that show their screen (Remote Desktop, VNC).
    if (remote) {
      for (const n of remote.network || []) {
        if (n.name && savedNames.has(bareName(n.name))) continue;
        const peer = peerNamed(n.name);
        out.push({
          key: "remote:" + n.address, kind: "remote", icon: n.way && n.way.speaks === "vnc" ? "mobile" : "computer", ip: n.address,
          name: n.name || `A ${n.words} device`,
          sub: [n.words, peer ? BOTH : "", n.address].filter(Boolean).join(" · "),
          // Found both ways: its sheet asks which way to connect.
          add: async () => {
            if (peer) {
              const h = hosts.find((x) => x.ip === n.address) || { ip: n.address, kind: "computer", services: [], open: [] };
              openHost({ ...h, name: h.name || n.name, kind: "computer", open: [...new Set([...(h.open || []), n.way && n.way.speaks === "vnc" ? 5900 : 3389])] });
              return null;
            }
            selectCategory("remote");
            KagazRemote.openAdd(n.address, n.name || "");
            return null;
          },
        });
      }
    }
    if (typeof KagazRemote !== "undefined" && KagazRemote.saved) {
      for (const d of KagazRemote.saved() || []) for (const p of d.paths || []) knownAs(p.host, "Your computer");
    }

    // Door stations that ring this device directly (Direct IP, SIP).
    if (door) {
      for (const s of door.saved) knownAs(s.address, "Your door station");
      // Not Kagaz on another device (it answers the same way), and not a
      // OneTouch station while the OneTouch account is signed in: those are
      // in Kagaz through the account already.
      const viaAccount = (f) => onetouch && onetouch.logged_in && /^(OT[-_ ]?IP|OTIPVDP|OneTouch)/i.test(f.agent || "");
      for (const f of door.found || []) {
        if (door.saved.some((s) => s.address === f.address)) continue;
        if (/^Kagaz\b/i.test(f.agent || "")) { knownAs(f.address, "Runs Kagaz"); continue; }
        if (viaAccount(f)) { knownAs(f.address, `Your door station (${onetouch.service_name || "OneTouch"})`); continue; }
        out.push({
          key: "door:" + f.address, kind: "doorbell", icon: "doorbell", ip: f.address,
          name: f.agent ? f.agent.split(/[\s/]/)[0] + " door station" : "Door station",
          sub: ["Door station", "rings here directly", f.address].join(" · "),
          add: async () => {
            selectCategory("doorbell");
            openStation({ name: "", address: f.address, port: f.port, saved: false });
            $("door-station-name").focus();
            return null;
          },
        });
      }
    }

    // Cameras added already, by where they play from.
    for (const c of (cams && cams.cameras) || []) knownAs(c.local_address, "Your camera");
    return { list: out, cams, peers: tsPeers };
  }

  // A camera from the sweep that Kagaz's brands cover (Tapo, Xiaomi) and
  // that is not one of the cameras already signed in.
  function cameraSuggestions(sweep, cams) {
    const out = [];
    // A brand signed in to: its cameras are the account's, already here.
    const brands = new Set([...((cams && cams.signed_in) || []), ...((cams && cams.cameras) || []).map((c) => c.brand)]);
    for (const h of sweep) {
      if (h.kind !== "camera" || known.has(h.ip)) continue;
      const tapo = h.maker === "TP-Link" || /tapo/i.test(h.name || "");
      const xiaomi = h.maker === "Xiaomi" || /chuangmi|mijia|xiaomi/i.test(h.name || "");
      const brand = tapo ? "tapo" : xiaomi ? "xiaomi" : null;
      if (!brand || brands.has(brand)) continue;
      const word = tapo ? "TP-Link Tapo" : "Xiaomi";
      out.push({
        key: "camera:" + h.ip, kind: "cameras", icon: "cameras", ip: h.ip,
        name: h.model ? `${word} ${h.model}` : `${word} camera`,
        sub: ["Camera", `with a ${tapo ? "TP-Link" : "Xiaomi"} account`, h.ip].join(" · "),
        add: async () => {
          selectCategory("cameras");
          if (brand === "xiaomi" && typeof showXiaomi === "function") {
            invoke("xiaomi_signed_in").then((on) => { if (!on) showXiaomi(true); }).catch(() => {});
          }
          return null;
        },
      });
    }
    return out;
  }

  // Computers the sweep saw (by their Windows or network name) that did not
  // take a Remote Desktop or VNC connection: listed too, saying so, and
  // their sheet says how to reach them.
  function computerSuggestions(sweep, list) {
    const taken = new Set(list.map((u) => u.ip));
    return sweep
      .filter((h) => h.kind === "computer" && !h.this_device && !taken.has(h.ip) && !known.has(h.ip) && !savedNames.has(bareName(h.name)))
      .map((h) => ({
        key: "computer:" + h.ip, kind: "remote", icon: "computer", ip: h.ip,
        name: hostName(h),
        sub: [
          kindWord(h), systemWord(h),
          peerNamed(h.name) ? BOTH : "",
          (h.open || []).includes(3389) || (h.open || []).includes(5900) ? "" : "Remote Desktop isn't on there",
          h.ip,
        ].filter(Boolean).join(" · "),
        add: async () => { openHost(h); return null; },
      }));
  }

  // Computers in the person's Tailscale network that are on now and not
  // added yet, wherever they are: one found on this network too is listed
  // once, as found here. Phones and tablets there don't share a screen.
  function tailscaleSuggestions(peers, sweep, list) {
    const here = new Set([
      ...sweep.filter((h) => h.name).map((h) => hostName(h).toLowerCase()),
      ...list.map((u) => (u.name || "").toLowerCase()),
    ]);
    return peers
      .filter((p) => !here.has(p.name.toLowerCase()) && !known.has(p.address) && !savedNames.has(bareName(p.name)))
      .map((p) => ({
        key: "tailscale:" + p.address, far: true, kind: "remote", icon: "computer", ip: p.address,
        name: p.name,
        sub: ["Computer", "on Tailscale, not this network", p.address].join(" · "),
        add: async () => {
          selectCategory("remote");
          KagazRemote.openAdd(p.address, p.name);
          return null;
        },
      }));
  }

  async function search(opts = {}) {
    if (searching) return;
    if (ASKS_FIRST && !read(OK_KEY, false) && !opts.asked) { render(); return; }
    if (opts.asked) write(OK_KEY, true);
    searching = true;
    trouble = "";
    render();
    try {
      const [found, sweep] = await Promise.all([
        lookForUsable(),
        invoke("nearby_sweep", { seconds: 4 }).catch((e) => { trouble = String(e); return []; }),
      ]);
      hosts = sweep || [];
      // A computer's system from Tailscale, where the network didn't say.
      const TS_OS = { linux: "Linux", windows: "Windows", macos: "macOS" };
      for (const h of hosts) {
        const p = h.kind === "computer" && (!h.os || h.os_guessed) && peerNamed(h.name);
        if (p && TS_OS[p.os.toLowerCase()]) {
          h.os = TS_OS[p.os.toLowerCase()];
          h.os_guessed = p.address !== h.ip;
          h.os_evidence = h.os_guessed ? "A Tailscale device with the same name reports this system; the identity match is a guess" : "Reported by Tailscale";
        }
      }
      usable = [
        ...found.list,
        ...cameraSuggestions(hosts, found.cams),
        ...computerSuggestions(hosts, found.list),
        ...tailscaleSuggestions(found.peers, hosts, found.list),
      ];
      usable.sort((a, b) => a.kind.localeCompare(b.kind) || a.name.localeCompare(b.name));
    } catch (e) {
      trouble = String(e);
    }
    searching = false;
    searched = true;
    lastRun = Date.now();
    render();
  }

  // ---------- one device, found two ways ----------

  const bytes = (a) => { const h = String(a || "").replace(/[^0-9a-f]/gi, ""); return h.length === 12 ? parseInt(h, 16) : NaN; };
  // A maker's own address (not one the device made up for privacy).
  const makers = (a) => { const n = bytes(a); return n > 0 && !(Math.floor(n / 2 ** 41) % 2) && !(Math.floor(n / 2 ** 40) % 2); };
  // One chip's Wi-Fi and Bluetooth addresses are neighbours: the same but
  // for the last two bits.
  const neighbours = (a, b) => makers(a) && makers(b) && Math.floor(bytes(a) / 4) === Math.floor(bytes(b) / 4);
  // A name many devices share: the model, not one person's device.
  const MODEL = /^(samsung |google |xiaomi |oneplus|galaxy|iphone|ipad|macbook|imac|pixel|redmi|poco|moto|vivo|oppo|realme|nokia|nothing|android|sm-|mi |tv$|\[tv\]|chromecast|unknown)/i;
  const telling = (n) => bareName(n).length > 3 && !MODEL.test(bareName(n));
  const PHONES = new Set(["phone", "tablet", "mobile"]);
  // Two kinds that can be the same thing: one of them says little, or both
  // say the same.
  const VAGUE = new Set(["unknown", "smart-home", undefined, null, ""]);
  const agree = (a, b) => VAGUE.has(a) || VAGUE.has(b) || a === b || (PHONES.has(a) && PHONES.has(b));
  const netKey = (h) => h.mac || (h.name ? "name:" + bareName(h.name) : "ip:" + h.ip);
  const btKey = (d) => (d.name ? "name:" + bareName(d.name) : d.address);

  // Which device on the network each Bluetooth one is, only where that is
  // sure: the person said so, the two addresses are one chip's, or both
  // give the same name that no other device here has. Never a guess: two of
  // the same phone would become one.
  function pairUp(net, near, told) {
    const pairs = new Map(); // Bluetooth device -> network device
    const taken = new Set();
    const pair = (d, h) => { pairs.set(d, h); taken.add(h); };
    const sole = (test) => {
      for (const d of near) {
        if (pairs.has(d)) continue;
        const h = net.filter((x) => !x.this_device && !taken.has(x) && test(d, x));
        if (h.length === 1 && near.filter((x) => !pairs.has(x) && test(x, h[0])).length === 1) pair(d, h[0]);
      }
    };
    sole((d, h) => told.some((t) => t.net === netKey(h) && t.bt === btKey(d)));
    sole((d, h) => !d.private_address && !h.private_mac && neighbours(d.address, h.mac) && agree(d.kind, h.kind));
    sole((d, h) => !!d.name && !!h.name && telling(d.name) && h.model !== h.name && bareName(d.name) === bareName(h.name) && agree(d.kind, h.kind));
    return pairs;
  }
  // Those it may be, for the person to say: the same name (a model's, such
  // as two phones of one kind have), or a phone and a phone of one maker.
  const maybe = (d, h) => !h.this_device && ((!!d.name && !!h.name && bareName(d.name) === bareName(h.name)) || (PHONES.has(d.kind) && PHONES.has(h.kind) && !!d.maker && d.maker === h.maker));

  function sayTold(d, h, yes) {
    const t = { net: netKey(h), bt: btKey(d) };
    same = same.filter((x) => !(x.net === t.net && x.bt === t.bt));
    if (yes) same.push(t);
    write(SAME_KEY, same);
    render();
  }

  // Everything nearby as one list: each entry the network's side, the
  // Bluetooth side, or both.
  function together() {
    const bt = typeof KagazBluetooth !== "undefined" ? KagazBluetooth.now() : { seen: [] };
    // A fan Kagaz has already is not news.
    const near = bt.seen.filter((d) => !ownFans.has(String(d.address).toUpperCase()));
    const pairs = pairUp(hosts, near, same);
    const of = new Map([...pairs].map(([d, h]) => [h.ip, d]));
    // A fan found by its own search, over Bluetooth.
    const fanAt = new Map(usable.filter((u) => u.ble).map((u) => [u.ble.toUpperCase(), u]));
    const loose = near.filter((d) => !pairs.has(d) && !fanAt.has(String(d.address).toUpperCase()));
    return {
      bt, of, fan: (u) => (u.ble ? near.find((d) => String(d.address).toUpperCase() === u.ble.toUpperCase()) : null),
      known: loose.filter((d) => d.known_to_kagaz), named: loose.filter((d) => !d.known_to_kagaz && d.name), anon: loose.filter((d) => !d.known_to_kagaz && !d.name),
    };
  }

  // The signs of how a device was found, said in words too.
  function marks({ net, bt, ts }) {
    const box = el("span", "nearby-ways");
    const words = [net && "on your network", bt && "over Bluetooth", ts && "in your Tailscale network"].filter(Boolean);
    for (const [on, name] of [[net, "wifi"], [bt, "bluetooth"], [ts, "globe"]]) {
      if (on) box.insertAdjacentHTML("beforeend", KagazIcons.svg(name));
    }
    const text = "Found " + (words.length > 2 ? `${words.slice(0, -1).join(", ")} and ${words[words.length - 1]}` : words.join(" and "));
    box.setAttribute("role", "img");
    box.setAttribute("aria-label", text);
    box.title = text;
    return box;
  }

  // ---------- the rows ----------

  // One device Kagaz can add: icon, name and a line, Add, and a menu with
  // Not mine.
  function usableRow(u, inPage, all) {
    const li = el("li", "rc-row nearby-row");
    const text = el("span", "tile-text");
    text.append(el("span", "tile-name", u.name), el("span", "tile-sub", u.sub));
    const sweepHost = u.ip && hosts.find((x) => x.ip === u.ip);
    const tags = sweepHost && tagsEl(sweepHost);
    if (tags) text.append(tags);
    const add = textButton("nearby-add", "Add", async (b) => {
      b.disabled = true;
      try {
        // Added here (a word back), or its own form opened (null): the
        // row stays until the device is added there.
        const done = await u.add();
        if (done) {
          usable = usable.filter((x) => x.key !== u.key);
          snack(`${u.name}: ${done.toLowerCase()}.`);
          render();
          if (typeof KagazHome !== "undefined") KagazHome.devicesChanged();
        } else {
          b.disabled = false;
        }
      } catch (e) {
        snack("Could not add it: " + e);
        b.disabled = false;
      }
    }, `Add ${u.name}`);
    const isHidden = hidden.has(u.key);
    const more = textButton("icon-btn nearby-more", null, (b) => menu(b, [
      isHidden
        ? { text: "Show on Home", go: () => unhide(u) }
        : { text: "Not mine", note: "Hide it from Home", go: () => hide(u) },
    ]), `More for ${u.name}`);
    more.innerHTML = `<span class="ic" data-icon="more">${KagazIcons.svg("more")}</span>`;
    more.setAttribute("aria-haspopup", "menu");
    const d = (u.ip && all.of.get(u.ip)) || all.fan(u);
    li.append(icon(u.icon), text, marks({ net: !!u.ip && !u.far, bt: !!d || !!u.ble, ts: !!u.far || !!peerNamed(u.name) }), add, more);
    if (inPage && isHidden) li.classList.add("is-hidden");
    return li;
  }

  function hostRow(h, all) {
    const li = el("li", "rc-row nearby-row nearby-host");
    const text = el("span", "tile-text");
    text.append(el("span", "tile-name", hostName(h)), el("span", "tile-sub", hostLine(h)));
    const tags = tagsEl(h);
    if (tags) text.append(tags);
    li.append(icon(kindIcon(h)), text);
    if (!PHONE && h.mac && !h.private_mac) li.title = h.mac;
    if (!h.this_device) {
      const d = all.of.get(h.ip);
      li.appendChild(marks({ net: true, bt: !!d, ts: h.kind === "computer" && !!peerNamed(h.name) }));
      if (d) li.appendChild(KagazBluetooth.signalEl(d.rssi));
      li.tabIndex = 0;
      li.setAttribute("role", "button");
      li.setAttribute("aria-haspopup", "dialog");
      const chev = el("span", "nearby-chev");
      chev.innerHTML = KagazIcons.svg("forward");
      li.appendChild(chev);
      li.addEventListener("click", () => openHost(h));
      li.addEventListener("keydown", (ev) => { if (ev.key === "Enter" || ev.key === " ") { ev.preventDefault(); openHost(h); } });
    }
    return li;
  }

  // ---------- one device's sheet: what to do with it ----------

  const PAGE_OF = { "Your printer": "print", "Your TV": "tvs", "Your Kagaz screen": "tvs", "Your purifier": "purifiers", "Your computer": "remote", "Your door station": "doorbell", "Your camera": "cameras", "Your light": "lights", "Smart light": "lights" };
  const PAGE_NAME = { print: "Printers & scanners", tvs: "TVs & displays", purifiers: "Air purifiers", remote: "Computers & phones", doorbell: "Doorbell", cameras: "Security cameras", lights: "Lights" };

  // What can be done with a device, the likeliest first: what Kagaz does
  // with its kind, then its web page, then asking it what it is.
  function actions(h, closer) {
    const open = new Set(h.open || []);
    const out = [];
    const name = hostName(h);
    const k = knownFor(h);
    const page = Object.entries(PAGE_OF).find(([w]) => k.startsWith(w));
    if (page) out.push({ icon: "forward", name: `Open in ${PAGE_NAME[page[1]]}`, what: k, go: () => selectCategory(page[1]) });
    // Found here and in Tailscale too: one way each, this network's first
    // (the quicker at home), and the person picks.
    const peer = h.kind === "computer" ? peerNamed(h.name) : null;
    const remote = (speaks, words) => {
      const add = (address) => () => { selectCategory("remote"); KagazRemote.openAdd(address, h.name || ""); };
      const anyway = /anyway$/.test(words);
      const way = words.replace(/ anyway$/, "");
      if (!peer) return [{ icon: "computer", name: `Connect with ${words}`, what: "See and use its screen here", go: add(h.ip) }];
      return [
        { icon: "computer", name: `Connect on this network${anyway ? " anyway" : ""}`, what: `${way} · ${h.ip} · the quickest at home`, go: add(h.ip) },
        { icon: "globe", name: `Connect over Tailscale${anyway ? " anyway" : ""}`, what: `${way} · ${peer.address} · works away from home too`, go: add(peer.address) },
      ];
    };
    if (!page) {
      if (open.has(3389)) out.push(...remote("rdp", "Remote Desktop"));
      if (open.has(5900)) out.push(...remote("vnc", "VNC"));
      switch (h.kind) {
        case "computer":
          if (!open.has(3389) && !open.has(5900)) {
            out.push({ icon: "info", name: "Remote Desktop isn't on there", what: "On Windows Pro or Ubuntu: Settings › System › Remote Desktop, then turn it on. On a Mac: Screen Sharing in System Settings › General › Sharing.", info: true });
            out.push(...remote("rdp", "Remote Desktop anyway"));
          }
          break;
        case "printer":
          out.push({ icon: "print", name: "Add this printer", what: "Print and scan from Kagaz", go: () => { selectCategory("print"); rescan(); } });
          break;
        case "tv": case "speaker":
          if ((h.services || []).some((x) => x === "googlecast" || x === "airplay" || x === "upnp-tv")) {
            out.push({ icon: "tv", name: "Add as a TV or display", what: "Show this device's screen on it", go: () => { selectCategory("tvs"); KagazTvs.rescan(); } });
          }
          break;
        case "camera":
          out.push({ icon: "cameras", name: "Watch it in Kagaz", what: h.maker === "Xiaomi" ? "Sign in to your Xiaomi account" : "Sign in to the camera's account (TP-Link, Xiaomi)", go: () => selectCategory("cameras") });
          break;
        case "intercom":
          out.push({ icon: "doorbell", name: "Add as a door station", what: "Rings this device directly, no account", go: () => { selectCategory("doorbell"); openStation({ name: "", address: h.ip, port: 5060, saved: false }); } });
          break;
        case "smart-home": case "console": case "storage":
          out.push({ icon: "info", name: "Kagaz doesn't work with this yet", what: `${kindWord(h)}s like this one aren't among the devices Kagaz controls.`, info: true });
          break;
        case "phone": case "tablet": case "mobile":
          if (!open.has(3389) && !open.has(5900)) out.push({ icon: "info", name: "No screen sharing detected", what: "A screen-sharing service must be enabled on this device before its screen can be viewed here.", info: true });
          break;
      }
    }
    if (open.has(22)) {
      // Kagaz has no SSH of its own: how to reach it.
      out.push({ icon: "computer", name: "Connect with SSH", what: `From a terminal or an SSH app: ssh ${h.ip}`, info: true });
    }
    const web = webPorts(h)[0];
    if (web) {
      out.push({ icon: "globe", name: h.router ? "Open the router's settings" : "Open its web page", what: web.title || web.url, go: () => openWeb(web.url) });
    }
    if (!closer) {
      const ask = { icon: "search", name: "Ask it what it is", what: "Checks which connections it takes and reads its page", go: () => lookCloser(h) };
      // For a device Kagaz cannot place, the first thing to do.
      if (["unknown", "smart-home", "phone", "tablet", "mobile"].includes(h.kind) && !page) out.unshift(ask); else out.push(ask);
    }
    if (!closer || closer.checked < 65535) {
      out.push({ icon: "search", name: "Check every port", what: "All 65,535, each asked what it is: up to a minute", go: () => lookCloser(h, true) });
    }
    return out;
  }

  // What a port's service said of itself, tidied: an SSH greeting
  // ("SSH-2.0-OpenSSH_10.2p1 Ubuntu-2ubuntu3.8") as "OpenSSH 10.2p1 ·
  // Ubuntu".
  function said(p) {
    const ssh = /^SSH-[\d.]+-(\S+)(?:\s+(.*))?$/.exec(p.detail || "");
    if (!ssh) return p.detail || "";
    const soft = ssh[1].replace(/_/g, " ").replace(/^OpenSSH for Windows/, "OpenSSH (Windows)");
    const os = (ssh[2] || "").split(/[-\s]/)[0];
    return [soft, os].filter(Boolean).join(" · ");
  }

  // Its web pages: each port that serves one, with its address and title,
  // the usual ports first.
  function webPorts(h) {
    const usual = [80, 443, 8080, 8443];
    return (h.ports || [])
      .filter((p) => /^web page/.test(p.what))
      .map((p) => {
        const https = / \(https\)$/.test(p.what) || p.port === 443 || p.port === 8443;
        const title = p.detail ? p.detail.split(" · server: ")[0].replace(/^server: .*/, "") : "";
        return { port: p.port, url: `${https ? "https" : "http"}://${h.ip}${p.port === 80 || p.port === 443 ? "" : ":" + p.port}/`, title };
      })
      .sort((a, b) => (usual.indexOf(a.port) + 1 || 99) - (usual.indexOf(b.port) + 1 || 99) || a.port - b.port);
  }
  const openWeb = (url) => invoke("open_web", { url }).catch((e) => snack(String(e)));

  async function lookCloser(h, every) {
    // Closed while it looks (Back, a tap outside): the answer updates the
    // list and does not open the sheet again by itself.
    let shut = false;
    openHost(h, null, every ? "every" : "ask").then(() => { shut = true; });
    let closer = null;
    try {
      closer = await invoke(every ? "nearby_every_port" : "nearby_look_closer", { host: h });
    } catch (e) {
      snack("Could not ask it: " + e);
      return;
    }
    const i = hosts.findIndex((x) => x.ip === h.ip);
    if (i >= 0) hosts[i] = closer.host;
    render();
    if (!shut) openHost(closer.host, closer);
  }

  function openHost(h, closer, asking) {
    return KagazAsk.ask((dlg, finish) => {
      dlg.classList.add("sheet", "tv-sheet", "nearby-sheet");
      dlg.appendChild(el("h3", "ask-title", hostName(h)));
      const facts = [kindWord(h), systemWord(h), h.maker, h.model === "Kagaz" ? "" : h.model, h.ip, !PHONE && h.mac && !h.private_mac ? h.mac : ""].filter((x, i, a) => x && a.indexOf(x) === i);
      dlg.appendChild(el("p", "tv-sheet-state muted small", facts.join(" · ")));
      if (h.os_evidence) dlg.appendChild(el("p", "muted small", h.os_evidence + "."));
      if (h.dns_name && h.dns_name !== h.name) dlg.appendChild(el("p", "muted small", "Network name: " + h.dns_name));
      if (h.kind === "unknown" && h.private_mac && !h.os) dlg.appendChild(el("p", "muted small", "This device uses a private Wi-Fi address and has not shared an identifiable model or operating system."));
      const all = together(), twin = all.of.get(h.ip);
      if (twin) dlg.appendChild(el("p", "muted small", `Found over Bluetooth too${twin.name ? `, as \u201c${twin.name}\u201d` : ""}${twin.rssi == null ? "" : ` (${twin.rssi} dBm)`}.`));
      const tags = tagsEl(h, true);
      if (tags) dlg.appendChild(tags);
      if (closer && !(h.ports || []).length) {
        dlg.appendChild(el("p", "small", closer.checked >= 65535 ? "It took no connection on any port; it keeps to itself." : "It took no connection on the usual ports; it may keep to itself."));
      }
      const list = el("div", "tv-ways");
      if (asking) {
        const r = el("div", "tv-way tv-way-info");
        const words = el("span", "tv-way-words");
        if (asking === "every") words.append(el("span", "tv-way-name", "Checking all 65,535 ports…"), el("span", "tv-way-what", "Up to a minute"));
        else words.append(el("span", "tv-way-name", "Asking it what it is…"), el("span", "tv-way-what", "A few seconds"));
        const bar = el("div", "nearby-progress");
        r.append(icon("search"), words);
        list.append(bar, r);
      } else {
        list.appendChild(el("div", "tv-way-section", "What you can do"));
        for (const a of actions(h, closer)) {
          const r = el(a.info ? "div" : "button", "tv-way" + (a.info ? " tv-way-info" : ""));
          if (!a.info) r.type = "button";
          const words = el("span", "tv-way-words");
          words.append(el("span", "tv-way-name", a.name), el("span", "tv-way-what", a.what));
          r.append(icon(a.icon), words);
          if (!a.info) {
            const chev = el("span", "nearby-chev");
            chev.innerHTML = KagazIcons.svg("forward");
            r.appendChild(chev);
            r.addEventListener("click", () => { finish(null); a.go(); });
          }
          list.appendChild(r);
        }
        // One device found two ways: the person can say so, and take it back.
        const say = (text, what, d, yes) => {
          const r = el("button", "tv-way");
          r.type = "button";
          const words = el("span", "tv-way-words");
          words.append(el("span", "tv-way-name", text), el("span", "tv-way-what", what));
          r.append(icon("bluetooth"), words);
          r.addEventListener("click", () => { finish(null); sayTold(d, h, yes); });
          list.appendChild(r);
        };
        if (twin && same.some((t) => t.net === netKey(h) && t.bt === btKey(twin))) say("Not the same device", `Show \u201c${KagazBluetooth.deviceName(twin)}\u201d over Bluetooth by itself again`, twin, false);
        if (!twin) for (const d of all.named.filter((x) => maybe(x, h)).slice(0, 3)) say(`Same as \u201c${KagazBluetooth.deviceName(d)}\u201d over Bluetooth`, "Show the two as one device from now on", d, true);
        // Every port that takes a connection, and what answers there; a web
        // page's opens in the browser.
        const ports = h.ports || [];
        if (ports.length) {
          const all = closer && closer.checked >= 65535;
          list.appendChild(el("div", "tv-way-section", all ? `Listening ports: all ${ports.length}` : "Listening ports"));
          const webs = new Map(webPorts(h).map((w) => [w.port, w]));
          for (const p of ports) {
            const w = webs.get(p.port);
            const r = el(w ? "button" : "div", "tv-way nearby-port" + (w ? "" : " tv-way-info"));
            if (w) r.type = "button";
            const words = el("span", "tv-way-words");
            const what = p.what === "unknown" ? "Something Kagaz doesn't know" : p.what.replace(/^./, (c) => c.toUpperCase());
            words.append(el("span", "tv-way-name", what), el("span", "tv-way-what", said(p) || (w ? w.url : "")));
            const num = el("span", "tile-icon nearby-port-num", String(p.port));
            r.append(num, words);
            if (w) {
              const chev = el("span", "nearby-chev");
              chev.innerHTML = KagazIcons.svg("forward");
              r.appendChild(chev);
              r.addEventListener("click", () => { finish(null); openWeb(w.url); });
            }
            list.appendChild(r);
          }
          if (!all) list.appendChild(el("p", "muted small nearby-port-note", "The usual ports only. Check every port for the rest."));
        }
      }
      dlg.appendChild(list);
      if (!PHONE) {
        const actionsRow = el("div", "actions");
        actionsRow.appendChild(textButton("", "Close", () => finish(null)));
        dlg.appendChild(actionsRow);
      }
    });
  }

  function hide(u) {
    hidden.add(u.key);
    write(HIDDEN_KEY, [...hidden]);
    render();
    snack(`${u.name} is hidden from Home.`, () => unhide(u));
  }
  function unhide(u) {
    hidden.delete(u.key);
    write(HIDDEN_KEY, [...hidden]);
    render();
  }

  // ---------- a small menu, and the snackbar ----------

  let openMenu = null;
  function closeMenu() {
    if (!openMenu) return;
    openMenu.remove();
    openMenu = null;
    KagazNav.pop("nearby-menu");
    document.removeEventListener("pointerdown", outside, true);
  }
  function outside(ev) {
    if (openMenu && !openMenu.contains(ev.target)) closeMenu();
  }
  function menu(anchor, items) {
    closeMenu();
    const m = el("div", "kz-menu");
    m.setAttribute("role", "menu");
    for (const it of items) {
      const b = el("button", "kz-menu-item");
      b.type = "button";
      b.setAttribute("role", "menuitem");
      b.appendChild(el("span", "kz-menu-text", it.text));
      if (it.note) b.appendChild(el("span", "kz-menu-note", it.note));
      b.addEventListener("click", () => { closeMenu(); it.go(); });
      m.appendChild(b);
    }
    m.addEventListener("keydown", (ev) => { if (ev.key === "Escape") { closeMenu(); anchor.focus(); } });
    document.body.appendChild(m);
    const r = anchor.getBoundingClientRect();
    const w = m.offsetWidth, h = m.offsetHeight;
    const left = Math.max(8, Math.min(r.right - w, window.innerWidth - w - 8));
    const top = r.bottom + 4 + h > window.innerHeight - 8 ? r.top - h - 4 : r.bottom + 4;
    m.style.left = left + "px";
    m.style.top = Math.max(8, top) + "px";
    openMenu = m;
    KagazNav.push("nearby-menu", closeMenu);
    setTimeout(() => document.addEventListener("pointerdown", outside, true), 0);
    m.querySelector("button").focus();
  }

  let snackTimer = null;
  function snack(text, undo) {
    const s = $("nearby-snack");
    s.replaceChildren(el("span", "", text));
    if (undo) s.appendChild(textButton("link", "Undo", () => { undo(); s.classList.add("hidden"); }));
    s.classList.remove("hidden");
    clearTimeout(snackTimer);
    snackTimer = setTimeout(() => s.classList.add("hidden"), undo ? 6000 : 4000);
  }

  // ---------- drawing ----------

  // Others: everything that answered that is not one of the usable ones;
  // this device and the router first, then by kind and address.
  function others() {
    const taken = new Set(usable.map((u) => u.ip).filter(Boolean));
    const rank = (h) => (h.this_device ? 0 : h.router ? 1 : 2);
    // This device once, with every address it has (a phone's Wi-Fi and its
    // hotspot are two networks).
    const mine = hosts.filter((h) => h.this_device);
    const me = mine.length ? [{ ...mine[0], ip: mine.map((h) => h.ip).join(", ") }] : [];
    return [...me, ...hosts.filter((h) => !h.this_device)]
      .filter((h) => !taken.has(h.ip))
      .sort((a, b) => rank(a) - rank(b) || kindWord(a).localeCompare(kindWord(b)) || ipNum(a.ip) - ipNum(b.ip));
  }

  function render() {
    drawHome();
    if (!$("nearby").classList.contains("hidden")) renderPage();
  }

  const waiting = () => ASKS_FIRST && !read(OK_KEY, false) && !searched && !searching;
  const count = (n, word) => `${n} ${word}${n === 1 ? "" : "s"}`;

  // What the person can be asked: to look at all (an iPhone, a Mac), and
  // for Bluetooth (Android).
  function askRows(all) {
    const rows = [];
    if (waiting()) {
      const li = el("li", "nearby-cta");
      li.appendChild(textButton("accent nearby-look", "Look now", () => search({ asked: true })));
      rows.push(li);
    }
    if (all.bt.asks) {
      const li = el("li", "rc-row nearby-row nearby-ask");
      const text = el("span", "tile-text");
      text.append(el("span", "tile-name", "Find devices over Bluetooth too"), el("span", "tile-sub", OS === "ios" ? "Your iPhone asks to allow Bluetooth for Kagaz." : "Android asks to allow Nearby devices for Kagaz."));
      li.append(icon("bluetooth"), text, textButton("nearby-add", "Allow", (b) => allowBluetooth(b), "Allow Bluetooth to find devices"));
      rows.push(li);
    }
    return rows;
  }
  // Allowed once: the look over Bluetooth, and the fans' own search again.
  async function allowBluetooth(b) {
    await KagazBluetooth.allow(b);
    if (!searching) search({ asked: true });
  }
  const ASK_WORDS = () => `Kagaz can look on this Wi-Fi for printers, TVs, fans, door stations and more. ${OS === "ios" ? "Your iPhone" : "Your Mac"} asks you first.`;

  // Home: one quiet line, or the list itself while nothing is set up.
  function drawHome() {
    const all = together();
    const fresh = usable.filter((u) => !hidden.has(u.key));
    const n = fresh.length + all.known.length;
    const bare = typeof KagazHome !== "undefined" && KagazHome.bare && KagazHome.bare();
    const card = $("home-nearby"), line = $("home-nearby-line");
    const busy = searching || all.bt.searching;
    card.classList.toggle("hidden", !bare);
    if (bare) {
      card.setAttribute("aria-busy", busy ? "true" : "false");
      $("home-nearby-progress").classList.toggle("hidden", !busy);
      $("home-nearby-sub").textContent = waiting() ? ASK_WORDS()
        : n ? "Kagaz can work with these. Add one to use it here."
          : busy ? "Looking for devices Kagaz can use\u2026" : trouble ? "Could not look on this network." : "Nothing for Kagaz nearby yet.";
      $("home-nearby-list").replaceChildren(...askRows(all), ...fresh.map((u) => usableRow(u, false, all)), ...all.known.map((d) => KagazBluetooth.knownRow(d, marks({ bt: true }))));
    }
    line.classList.toggle("hidden", !searched && !waiting() && !all.bt.searched && !all.bt.asks);
    line.classList.toggle("news", n > 0 && !bare);
    line.innerHTML = KagazIcons.svg("search");
    const words = n && !bare ? `${count(n, "new device")} found nearby` : waiting() ? "Look for devices nearby" : "Everything nearby";
    line.append(el("span", "", words));
    line.insertAdjacentHTML("beforeend", KagazIcons.svg("forward"));
  }

  function renderPage() {
    const all = together();
    const shown = usable.filter((u) => !hidden.has(u.key));
    const hid = usable.filter((u) => hidden.has(u.key));
    const rest = others();
    $("nearby-ask").replaceChildren(...askRows(all));
    $("nearby-usable").replaceChildren(...shown.map((u) => usableRow(u, true, all)), ...all.known.map((d) => KagazBluetooth.knownRow(d, marks({ bt: true }))));
    $("nearby-usable-head").classList.toggle("hidden", !shown.length && !all.known.length);
    $("nearby-hidden").replaceChildren(...hid.map((u) => usableRow(u, true, all)));
    $("nearby-hidden-head").classList.toggle("hidden", !hid.length);
    const asOne = (d) => hosts.filter((h) => !all.of.has(h.ip) && maybe(d, h)).slice(0, 3).map((h) => ({ name: hostName(h), go: () => sayTold(d, h, true) }));
    const bt = all.named.map((d) => KagazBluetooth.otherRow(d, marks({ bt: true }), asOne(d)));
    $("nearby-others").replaceChildren(...rest.map((h) => hostRow(h, all)), ...bt, ...anonRows(all));
    $("nearby-others-head").classList.toggle("hidden", !rest.length && !bt.length && !all.anon.length);
    const busy = searching || all.bt.searching;
    $("nearby-progress").classList.toggle("hidden", !busy);
    const ago = lastRun ? Math.round((Date.now() - lastRun) / 60000) : null;
    // Each device once, however many ways it was found.
    const lone = all.known.length + all.named.length + all.anon.length;
    const said = [
      hosts.length ? `${count(hosts.length, "device")} on this network` : "",
      lone ? `${lone}${hosts.length ? " more" : ""} over Bluetooth` : "",
    ].filter(Boolean).join(", ");
    $("nearby-note").textContent = waiting() ? ASK_WORDS() : busy ? "Looking on this network and over Bluetooth\u2026"
      : !searched ? "" : `${said || "Nothing answered"}${ago ? `, ${ago} min ago` : ""}.`
        + (trouble ? ` Could not look on this network: ${trouble}.` : "")
        + (all.bt.trouble ? ` Could not look over Bluetooth: ${all.bt.trouble}.` : "")
        + (OS === "android" ? " Android keeps other devices' hardware addresses from apps, so a maker shows only when a device names itself." : "");
  }

  // Bluetooth devices that give no name, folded into one row.
  function anonRows(all) {
    if (!all.anon.length) return [];
    const li = el("li", "rc-row nearby-row nearby-all");
    li.tabIndex = 0;
    li.setAttribute("role", "button");
    li.setAttribute("aria-expanded", String(anonOpen));
    const text = el("span", "tile-text");
    text.append(el("span", "tile-name", count(all.anon.length, "unnamed device")), el("span", "tile-sub", "Phones, watches and beacons that give no name."));
    const chev = el("span", "nearby-chev" + (anonOpen ? " is-open" : ""));
    chev.innerHTML = KagazIcons.svg("forward");
    li.append(icon("device"), text, marks({ bt: true }), chev);
    const turn = () => { anonOpen = !anonOpen; render(); };
    li.addEventListener("click", turn);
    li.addEventListener("keydown", (ev) => { if (ev.key === "Enter" || ev.key === " ") { ev.preventDefault(); turn(); } });
    return [li, ...(anonOpen ? all.anon.map((d) => KagazBluetooth.otherRow(d, marks({ bt: true }))) : [])];
  }

  function openPage() {
    selectCategory("nearby");
    renderPage();
  }

  // Home on screen: the first time in this run of the app, a look.
  function homeShown() {
    drawHome();
    if (!searched && !searching) search();
  }

  const again = () => {
    search({ asked: ASKS_FIRST });
    if (typeof KagazBluetooth !== "undefined" && !KagazBluetooth.now().asks) KagazBluetooth.search();
  };
  $("home").addEventListener("refresh", again);
  $("nearby").addEventListener("refresh", again);
  $("home-nearby-line").addEventListener("click", openPage);
  window.addEventListener("resize", closeMenu);
  $("main").addEventListener("scroll", closeMenu, { passive: true });

  return { homeShown, search, render };
})();
