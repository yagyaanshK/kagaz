// The Kagaz window. No framework: a device list, an "About" pane that shows
// kagaz explain, and a "Scan" pane that mirrors kagaz scan.

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
// The page's player says in the stream log when it shows its first picture
// or cannot, next to Rust's own lines, so a blank tile can be diagnosed.
KagazPlayer.report = (line) => invoke("page_log", { line }).catch(() => {});

// What the printer page lists: the printers the person added first (kept by
// Rust in printers.json, with how to reach them), then the ones the latest
// search found that are not added. `current` indexes it.
let devices = [];
let current = null;
let savedPrinters = [];
let foundDevices = [];
let lastSearch = 0; // when the network was last searched (ms)
const printerStates = new Map(); // printerKey -> { state, reason }, or "checking"

// What stays the same about a printer when its address changes (as
// printers.rs's key(): its UUID, else USB identity, else host name, else name).
function printerKey(d) {
  if (d.uuid) return "uuid:" + d.uuid.replace(/^urn:uuid:/, "").toLowerCase();
  if (d.usb) return `usb:${hex(d.usb.vendor_id)}:${hex(d.usb.product_id)}${d.usb.serial ? ":" + d.usb.serial : ""}`;
  if (d.hostname) return "host:" + d.hostname.replace(/\.$/, "").toLowerCase();
  return "name:" + (d.name || "").toLowerCase();
}

function isSaved(d) {
  const k = printerKey(d);
  return savedPrinters.some((s) => printerKey(s) === k);
}

// Rebuild the list from the saved and found printers, keeping the one open.
function rebuildDevices() {
  const open = current !== null && devices[current] ? printerKey(devices[current]) : null;
  const saved = new Set(savedPrinters.map(printerKey));
  devices = [...savedPrinters, ...foundDevices.filter((d) => !saved.has(printerKey(d)))];
  current = open === null ? null : devices.findIndex((d) => printerKey(d) === open);
  if (current < 0) current = null;
}

// A saved printer's state in words: [class, text].
function stateLine(d) {
  const st = printerStates.get(printerKey(d));
  if (!st || st === "checking") return ["muted", "Checking…"];
  const why = st.reason ? `: ${st.reason}` : "";
  switch (st.state) {
    case "ready": return ["cap-ok", "Ready" + (st.reason ? ` · ${st.reason}` : "")];
    case "printing": return ["cap-ok", "Printing" + (st.reason ? ` · ${st.reason}` : "")];
    case "attention": return ["cap-warn", "Needs attention" + why];
    case "online": return ["cap-ok", "On the network"];
    case "usb": return ["muted", "Connected by USB"];
    default: return ["cap-bad", "Offline"];
  }
}

// Ask the saved printers whose state is not known (or was let go to be
// asked again) how they are, together, redrawing as answers come.
let statesBusy = false;
async function checkPrinters() {
  const todo = savedPrinters.filter((d) => !printerStates.has(printerKey(d)));
  if (statesBusy || !todo.length) return;
  statesBusy = true;
  try {
    for (const d of todo) printerStates.set(printerKey(d), "checking");
    printersChanged();
    await Promise.all(todo.map(async (d) => {
      try {
        printerStates.set(printerKey(d), await invoke("printer_state", { device: d }));
      } catch (e) {
        printerStates.set(printerKey(d), { state: "offline", reason: "" });
      }
      printersChanged();
    }));
  } finally {
    statesBusy = false;
  }
  // Asked again while this ran (a search, the minute's refresh): go again.
  if (savedPrinters.some((d) => !printerStates.has(printerKey(d)))) checkPrinters();
}

function printersChanged() {
  renderList();
  if (typeof KagazHome !== "undefined") KagazHome.devicesChanged();
}

async function addPrinter(d) {
  try {
    savedPrinters = await invoke("printer_add", { device: d });
  } catch (e) {
    $("search-note").textContent = "Could not add it: " + e;
    return;
  }
  printerStates.delete(printerKey(d));
  rebuildDevices();
  printersChanged();
  checkPrinters();
}

async function forgetPrinter(d) {
  if (!(await KagazAsk.confirm(`Remove ${title(d)} from your printers?`, "Remove printer",
    "It stays on the network; a search finds it again, and Add brings it back."))) return false;
  try {
    savedPrinters = await invoke("printer_forget", { device: d });
  } catch (e) {
    $("search-note").textContent = "Could not remove it: " + e;
    return false;
  }
  printerStates.delete(printerKey(d));
  rebuildDevices();
  printersChanged();
  return true;
}

// The saved printers, at start: listed at once, before any search.
invoke("printers_saved").then((list) => {
  savedPrinters = list || [];
  rebuildDevices();
  printersChanged();
  checkPrinters();
}).catch(() => {});
// While the printers show (their page or Home), their states stay fresh.
setInterval(() => {
  if (document.visibilityState === "visible" && ["print", "home"].includes(currentView)) {
    for (const d of savedPrinters) printerStates.delete(printerKey(d));
    checkPrinters();
  }
}, 60000);

// ---------- device list ----------

function title(d) {
  return d.name || d.model || "Unknown device";
}

function where(d) {
  if (d.addresses && d.addresses.length) return d.addresses[0] + (d.hostname ? "  " + d.hostname : "");
  if (d.usb) return `USB ${hex(d.usb.vendor_id)}:${hex(d.usb.product_id)}`;
  return "";
}

function hex(n) {
  return n.toString(16).padStart(4, "0");
}

function protocols(d) {
  return (d.services || []).map((s) => s.protocol);
}

function has(d, ...names) {
  const p = protocols(d);
  return names.some((n) => p.includes(n));
}

function capLine(d) {
  const print = has(d, "Ipp", "Ipps", "WsdPrint", "IppUsb")
    ? ["cap-ok", "prints without a driver"]
    : has(d, "PdlDataStream", "Lpd", "UsbPrinter")
      ? ["cap-warn", "printing needs a driver"]
      : has(d, "Snmp") && protocols(d).length === 1
        ? ["cap-warn", "found over SNMP only"]
        : ["cap-bad", "no printing advertised"];
  const scan = has(d, "Escl", "Escls", "WsdScan")
    ? ["cap-ok", "scans without a driver"]
    : has(d, "IppUsb")
      ? ["cap-warn", "may scan over IPP-USB"]
      : has(d, "SaneNet")
        ? ["cap-warn", "scanning needs the vendor's driver"]
        : null;
  return [print, scan].filter(Boolean);
}

// The brand chosen (Add a device, or the chips above the list); null for all.
let printBrand = null;

// The brand a found printer belongs to, from what it says of itself;
// null when none of the known brands' words appear.
function printerBrand(d) {
  return typeof KagazBrands === "undefined" ? null : KagazBrands.match("print", [d.manufacturer, d.model, title(d)].join(" "));
}

function renderBrandChips() {
  const box = $("print-brands");
  if (!box) return;
  box.innerHTML = "";
  const seen = new Map();
  for (const d of devices) { const b = printerBrand(d); if (b) seen.set(b.id, b); }
  if (printBrand && typeof KagazBrands !== "undefined") { const b = KagazBrands.byId("print", printBrand); if (b) seen.set(b.id, b); }
  if (seen.size < 1) return;
  const chip = (label, id) => {
    const c = document.createElement("button");
    c.type = "button";
    c.className = "chip" + (printBrand === id ? " active" : "");
    c.textContent = label;
    c.addEventListener("click", () => { printBrand = id; renderList(); });
    box.appendChild(c);
  };
  chip("All", null);
  for (const b of seen.values()) chip(b.name, b.id);
}

// List entries that open something (the sidebar, printers, stations) are
// buttons to the keyboard as well: Tab reaches them, Enter or Space opens.
document.addEventListener("keydown", (ev) => {
  const li = ev.target.closest && ev.target.closest('li[role="button"]');
  if (!li || ev.target !== li || (ev.key !== "Enter" && ev.key !== " ")) return;
  ev.preventDefault();
  li.click();
});

function renderList() {
  const mine = $("devices");
  const found = $("found-devices");
  mine.innerHTML = "";
  found.innerHTML = "";
  renderBrandChips();
  let mineShown = 0;
  let foundShown = 0;
  devices.forEach((d, i) => {
    if (printBrand && (printerBrand(d) || {}).id !== printBrand) return;
    const saved = isSaved(d);
    const li = document.createElement("li");
    li.dataset.index = i;
    if (current === i) li.classList.add("active");
    // Mine: how it is now. Found: what it can do, and Add.
    const caps = (saved ? [stateLine(d)] : capLine(d))
      .map(([cls, text]) => `<span class="${cls}">${text}</span>`)
      .join(" · ");
    li.innerHTML = `<div class="name"></div><div class="where"></div><div class="caps">${caps}</div>`;
    li.querySelector(".name").textContent = title(d);
    if (!saved) {
      const add = document.createElement("button");
      add.type = "button";
      add.className = "add-printer";
      add.textContent = "Add";
      add.setAttribute("aria-label", `Add ${title(d)} to your printers`);
      add.addEventListener("click", (ev) => { ev.stopPropagation(); addPrinter(d); });
      li.appendChild(add);
    }
    const brand = printerBrand(d);
    if (brand && brand.logo) {
      const img = document.createElement("img");
      img.className = "brand-mark";
      img.src = brand.logo;
      img.alt = "";
      li.prepend(img);
    }
    li.querySelector(".where").textContent = saved ? [d.manufacturer, d.model].filter(Boolean).join(" ") || where(d) : where(d);
    li.tabIndex = 0;
    li.setAttribute("role", "button");
    li.addEventListener("click", () => select(i));
    if (saved) { mine.appendChild(li); mineShown++; } else { found.appendChild(li); foundShown++; }
  });
  $("mine-empty").classList.toggle("hidden", savedPrinters.length > 0);
  $("devices").classList.toggle("hidden", mineShown === 0);
  $("found-head").classList.toggle("hidden", foundShown === 0 && !$("rescan").disabled && !lastSearch);
}

// Search the network (and USB) for printers and scanners. The saved ones it
// sees take their fresh addresses; the rest are listed under Found nearby.
async function rescan() {
  $("rescan").disabled = true;
  $("search-note").textContent = "Looking for printers and scanners nearby…";
  $("search-note").classList.remove("hidden");
  $("search-note").classList.add("working");
  renderList();
  try {
    foundDevices = await invoke("discover", { timeout: 3 });
    lastSearch = Date.now();
    try {
      savedPrinters = (await invoke("printers_seen", { found: foundDevices })) || savedPrinters;
    } catch (_) {}
    rebuildDevices();
    const others = devices.filter((d) => !isSaved(d));
    const shown = printBrand ? others.filter((d) => (printerBrand(d) || {}).id === printBrand).length : others.length;
    $("search-note").textContent = others.length
      ? printBrand && !shown
        ? `No other ${(KagazBrands.byId("print", printBrand) || {}).name || "such"} printer answered; ${others.length} other${others.length === 1 ? "" : "s"} found (All).`
        : `${shown} found. Add one to keep it in your printers.`
      : foundDevices.length || savedPrinters.length
        ? "No other printers answered."
        : "Nothing answered. Is the printer on, and on the same network?";
  } catch (e) {
    foundDevices = [];
    rebuildDevices();
    $("search-note").textContent = "Could not search: " + e;
  }
  $("search-note").classList.remove("working");
  $("rescan").disabled = false;
  printersChanged();
  // Addresses may have changed: ask the saved printers again.
  for (const d of savedPrinters) printerStates.delete(printerKey(d));
  checkPrinters();
}

// ---------- detail ----------

function canScan(d) {
  return has(d, "Escl", "WsdScan", "SaneNet");
}

async function select(i) {
  current = i;
  const d = devices[i];
  renderList();
  for (const id of PANES) $(id).classList.toggle("hidden", id !== "detail");
  document.querySelectorAll("#categories li[data-cat]").forEach((el) => el.classList.toggle("active", el.dataset.cat === "print"));
  KagazNav.push("print-detail", () => $("detail-back").click());
  $("main").scrollTop = 0;
  $("d-title").textContent = title(d);
  // Its name in the app bar too (on Android the page's own heading gives
  // way to it, skins.css).
  if (/^(android|ios)$/.test(document.documentElement.dataset.os || "")) $("detail").dataset.title = title(d);
  if (typeof KagazShell !== "undefined" && KagazShell.refresh) KagazShell.refresh();
  $("d-sub").textContent = [d.manufacturer, d.model, where(d)].filter(Boolean).join(" · ");
  showSavedButton(d);
  scanId.reset();
  $("scan-log").innerHTML = "";
  $("scan-state").textContent = "";
  showTab("about");
  const scannable = canScan(d);
  $("scan-unavailable").classList.toggle("hidden", scannable);
  $("scan-form").classList.toggle("hidden", !scannable);
  if (!scannable) {
    $("scan-unavailable-text").textContent = has(d, "SaneNet")
      ? "Only the vendor's own scanning protocol was seen, which needs its driver (see About). No driverless scan service (eSCL or WSD) answered this time."
      : "No driverless scan service (eSCL or WSD) was seen on this device, so Kagaz cannot scan from it.";
  }

  document.dispatchEvent(new CustomEvent("kagaz-device", { detail: { device: d, index: i } }));
  $("button-state").textContent = "";
  loadButtonSettings(d);
  if (canScan(d)) loadCapabilities(d, i);
  $("about-loading").classList.remove("hidden");
  $("about-body").classList.add("hidden");
  try {
    const e = await invoke("explain_device", { device: d });
    if (current !== i) return; // moved on
    fillList("about-print-details", e.print.details);
    fillList("about-scan-details", e.scan.details);
    fillList("about-notes", e.notes);
    $("about-notes-head").classList.toggle("hidden", e.notes.length === 0);
    $("about-print-summary").textContent = e.print.summary;
    $("about-scan-summary").textContent = e.scan.summary;
    $("about-print-badge").innerHTML = Pictures.verdict(e.print.status);
    $("about-scan-badge").innerHTML = Pictures.verdict(e.scan.status);
    $("about-loading").classList.add("hidden");
    $("about-body").classList.remove("hidden");
  } catch (err) {
    $("about-loading").textContent = "Could not work it out: " + err;
  }
}

// The device page's Add to my printers, or Remove for an added one.
function showSavedButton(d) {
  const b = $("d-saved");
  const saved = isSaved(d);
  b.textContent = saved ? "Remove from my printers" : "Add to my printers";
  b.className = saved ? "" : "accent";
  b.onclick = async () => {
    if (isSaved(d)) {
      if (await forgetPrinter(d)) showSavedButton(d);
    } else {
      await addPrinter(d);
      showSavedButton(d);
    }
  };
}

function fillList(id, items) {
  const ul = $(id);
  ul.innerHTML = "";
  for (const text of items) {
    const li = document.createElement("li");
    li.textContent = text;
    ul.appendChild(li);
  }
}

function showTab(name) {
  document.querySelectorAll(".tab").forEach((b) => {
    b.classList.toggle("active", b.dataset.tab === name);
    b.setAttribute("aria-selected", String(b.dataset.tab === name));
  });
  document.querySelectorAll("#detail .tab-pane").forEach((p) => p.classList.toggle("hidden", p.id !== "tab-" + name));
  document.dispatchEvent(new CustomEvent("kagaz-tab", { detail: name }));
}

// ---------- the printer's own Scan button (Brother scan-key tool) ----------

const RESOLUTIONS = [100, 150, 200, 300, 400, 600, 1200];
const SIZES = ["A4", "Letter", "Legal", "A5", "A6", "A3", "MAX"];

function renderButtonSettings(list) {
  const tbody = $("button-table").querySelector("tbody");
  tbody.innerHTML = "";
  for (const a of list) {
    const tr = document.createElement("tr");
    const opts = (values, current) =>
      values.map((v) => `<option value="${v}" ${String(v) === String(current) ? "selected" : ""}>${v}</option>`).join("");
    const origin = { User: "your setting", System: "Brother's default", BuiltIn: "built-in default" }[a.origin] || a.origin;
    tr.innerHTML = `<td>${a.action}</td>
      <td><select data-key="resolution" aria-label="Resolution for ${a.action}">${opts(RESOLUTIONS.includes(a.resolution) ? RESOLUTIONS : [a.resolution, ...RESOLUTIONS], a.resolution)}</select> dpi</td>
      <td><select data-key="size" aria-label="Paper size for ${a.action}">${opts(SIZES.includes(a.size) ? SIZES : [a.size, ...SIZES], a.size)}</select></td>
      <td><select data-key="duplex" aria-label="Both sides for ${a.action}"><option value="false" ${!a.duplex ? "selected" : ""}>no</option><option value="true" ${a.duplex ? "selected" : ""}>yes</option></select></td>
      <td class="muted">${origin}</td>
      <td>${a.origin === "User" ? '<button type="button" data-reset>Reset to Brother’s default</button>' : ""}</td>`;
    tr.querySelectorAll("select").forEach((sel) =>
      sel.addEventListener("change", async () => {
        const get = (k) => tr.querySelector(`select[data-key="${k}"]`).value;
        try {
          const updated = await invoke("button_settings_set", {
            change: { action: a.action, resolution: Number(get("resolution")), size: get("size"), duplex: get("duplex") === "true" },
          });
          $("button-state").textContent = `Saved for "${a.action}" in your ~/.brscan-skey copy.`;
          renderButtonSettings(updated);
        } catch (e) {
          $("button-state").textContent = "Could not save: " + e;
        }
      })
    );
    const reset = tr.querySelector("button[data-reset]");
    if (reset)
      reset.addEventListener("click", async () => {
        try {
          const updated = await invoke("button_settings_reset", { action: a.action });
          $("button-state").textContent = `"${a.action}" is back to Brother's default.`;
          renderButtonSettings(updated);
        } catch (e) {
          $("button-state").textContent = "Could not reset: " + e;
        }
      });
    tbody.appendChild(tr);
  }
}

async function loadButtonSettings(d) {
  const panel = $("button-panel");
  const brother = (d.manufacturer || "").toLowerCase() === "brother";
  let list = null;
  if (brother) {
    try { list = await invoke("button_settings"); } catch (_) { list = null; }
  }
  panel.classList.toggle("hidden", !list);
  if (list) renderButtonSettings(list);
}

// ---------- what this scanner offers ----------

function dpiLabel(dpi) {
  const hint = dpi <= 150 ? "quick" : dpi <= 300 ? "documents" : "photos, slow";
  return `${dpi} dpi (${hint})`;
}

let caps = null; // what the selected device offers, per engine
let formatEngine = null; // the engine the format was last picked for

// The largest page a scan may be once opened (kagaz_core MAX_IMAGE_BYTES):
// resolutions beyond it are greyed out, as the scan would refuse them.
let scanMaxBytes = 700e6;
invoke("scan_max_bytes").then((n) => { if (n) scanMaxBytes = n; }).catch(() => {});
const PAPER_MILS = { A4: [8268, 11693], Letter: [8500, 11000], Legal: [8500, 14000], Max: [8500, 14000] };
function scanBytes(dpi) {
  const f = new FormData($("scan-form"));
  const [w, h] = PAPER_MILS[f.get("paper")] || PAPER_MILS.A4;
  const half = f.get("what") === "id" ? 2 : 1;
  const px = (mils) => Math.floor((mils * dpi) / 1000);
  return px(w) * px(Math.floor(h / half)) * (f.get("color") === "Color" ? 3 : 1);
}

function engineCaps() {
  if (!caps) return null;
  const engine = $("scan-form").querySelector('select[name="engine"]').value;
  return engine === "Driver" ? caps.driver : caps.driverless;
}

// The resolution list always shows every value either engine offers; the
// note says which engine takes the chosen one. The choice stays with you.
function renderResolutions() {
  const dpiSel = $("scan-form").querySelector('select[name="dpi"]');
  const srcSel = $("scan-form").querySelector('select[name="source"]');
  const engSel = $("scan-form").querySelector('select[name="engine"]');
  if (!caps) return;
  const dl = caps.driverless ? caps.driverless.resolutions : [];
  const dr = caps.driver ? caps.driver.resolutions : [];
  const all = [...new Set([...dl, ...dr])].sort((a, b) => a - b);
  const current = Number(dpiSel.value) || 300;
  const fits = (r) => scanBytes(r) <= scanMaxBytes;
  let chosen = all.includes(current) ? current : all.includes(300) ? 300 : all[all.length - 1];
  // Too big for this paper and colour: the largest that fits instead.
  if (!fits(chosen)) chosen = all.filter(fits).pop() || all[0];
  dpiSel.innerHTML = all
    .map((r) => {
      const who = dl.includes(r) && dr.includes(r) ? "" : dl.includes(r) ? " · no driver" : " · driver";
      const big = fits(r) ? "" : " · too big for this page";
      return `<option value="${r}" ${r === chosen ? "selected" : ""} ${big ? "disabled" : ""}>${dpiLabel(r)}${who}${big}</option>`;
    })
    .join("");
  for (const opt of engSel.options) {
    opt.disabled = (opt.value === "Driver" && !caps.driver) || (opt.value === "Driverless" && !caps.driverless);
  }
  if (engSel.selectedOptions[0]?.disabled) engSel.value = caps.driverless ? "Driverless" : "Driver";
  // Each engine's own format, picked when the engine changes (yours to
  // change after): the driver hands over the scan as it is (PNG, nothing
  // lost); without one, scanners send JPEG (Brother's WSD offers only that).
  if (engSel.value !== formatEngine) {
    formatEngine = engSel.value;
    $("scan-form").querySelector('select[name="format"]').value = engSel.value === "Driver" ? "Png" : "Jpeg";
    Pictures.update($("scan-form"));
  }
  const ec = engineCaps();
  for (const opt of srcSel.options) {
    const needsFeeder = opt.value === "Feeder" || opt.value === "FeederDuplex";
    opt.disabled = !ec || (needsFeeder && !ec.feeder) || (opt.value === "Glass" && !ec.glass) || (opt.value === "FeederDuplex" && !ec.duplex);
  }
  if (srcSel.selectedOptions[0]?.disabled) srcSel.value = ec && ec.glass ? "Glass" : "Feeder";
  const dpi = Number(dpiSel.value);
  const note = $("engine-note");
  if (ec && !ec.resolutions.includes(dpi)) {
    const other = engSel.value === "Driver" ? "no driver" : "the installed vendor driver";
    note.textContent = `${dpi} dpi is not offered via ${ec.via}, only with "${other}". Scanning will refuse as set.`;
    note.classList.add("cap-warn");
  } else if (ec) {
    note.textContent = `via ${ec.via}: ${ec.resolutions.join(", ")} dpi` + (ec.feeder ? ", glass and feeder" : ", glass only") + (ec.duplex ? ", both sides" : "");
    note.classList.remove("cap-warn");
  } else {
    note.textContent = "";
  }
}

async function loadCapabilities(d, i) {
  caps = null;
  formatEngine = null;
  $("engine-note").textContent = "asking the scanner what it offers…";
  try {
    const c = await invoke("scan_capabilities", { device: d });
    if (current !== i) return;
    caps = c;
    renderResolutions();
  } catch (e) {
    $("engine-note").textContent = "Could not ask the scanner what it offers: " + e;
  }
  Pictures.update($("scan-form"));
}

document.querySelectorAll(".tab").forEach((b) =>
  b.addEventListener("click", () => {
    if (!b.disabled) showTab(b.dataset.tab);
  })
);

// ---------- scan ----------

function log(text, cls) {
  const li = document.createElement("li");
  li.textContent = text;
  if (cls) li.classList.add(cls);
  $("scan-log").appendChild(li);
}

function describeEvent(ev) {
  switch (ev.kind) {
    case "starting": {
      const src = { Glass: "the glass", Feeder: "the feeder", FeederDuplex: "the feeder, both sides", Auto: "the scanner" }[ev.source] || ev.source;
      return [`Scanning from ${src} at ${ev.dpi} dpi…`];
    }
    case "feeder_empty":
      return ["The feeder is empty; using the glass instead.", "warn"];
    case "page":
      return [`Page ${ev.number} received (${human(ev.bytes)})`];
    case "substituted":
      return ["Note: " + ev.note, "warn"];
    default:
      return [JSON.stringify(ev)];
  }
}

function human(bytes) {
  if (bytes >= 1e6) return (bytes / 1e6).toFixed(1) + " MB";
  if (bytes >= 1e3) return Math.round(bytes / 1e3) + " KB";
  return bytes + " B";
}

listen("scan-progress", (e) => {
  const [text, cls] = describeEvent(e.payload);
  log(text, cls);
});

// ID card or passport page: both sides on one page, saved as a scan is.
const scanId = KagazId.attach({
  form: $("scan-form"),
  kind: "scan",
  device: () => devices[current],
  request: () => {
    const f = new FormData($("scan-form"));
    return { source: "Glass", dpi: Number(f.get("dpi")), color: f.get("color"), paper: f.get("paper"), engine: f.get("engine"), half_page: true };
  },
  // The ID page is saved as a scan is: the format and size chosen above,
  // or the one Compress made.
  finish: [{
    label: "Save…",
    accent: true,
    run: async (view, { compressed }) => {
      const f = new FormData($("scan-form"));
      const format = compressed || f.get("format");
      const ext = { Pdf: "pdf", Jpeg: "jpg", Png: "png" }[format];
      const suggested = await invoke("default_scan_name", { extension: ext });
      const out = await invoke("choose_save_path", { suggestedName: suggested, extension: ext });
      if (!out) return "";
      const maxBytes = compressed ? null : f.get("max") ? Number(f.get("max")) : null;
      const written = await invoke("bench_save", { bench: "id", out, maxBytes });
      for (const w of written) {
        log(`Saved ${w.path} (${human(w.bytes)})`, "ok");
        if (w.warning) log("Warning: " + w.warning, "warn");
      }
      return written.length ? { text: `Saved ${written[0].path}.`, path: written[0].path } : "";
    },
  }],
});

// Stop the scan under way: the scanner is told to stop.
$("scan-cancel").addEventListener("click", () => {
  $("scan-cancel").disabled = true;
  $("scan-state").textContent = "Cancelling…";
  invoke("scan_cancel").catch(() => {});
});

// A scan lands on the "scan" workbench: look at it, use the tools (Tidy,
// Crop, Compress: bench.js), then Save in the format and size chosen above
// (or the one Compress made).
const scanPanel = KagazBench.attach($("scan-bench"), {
  bench: "scan",
  paper: () => new FormData($("scan-form")).get("paper"),
  finish: [{
    label: "Save…",
    accent: true,
    run: async (view, { compressed }) => {
      const f = new FormData($("scan-form"));
      const format = compressed || f.get("format");
      const ext = { Pdf: "pdf", Jpeg: "jpg", Png: "png" }[format];
      const suggested = await invoke("default_scan_name", { extension: ext });
      const out = await invoke("choose_save_path", { suggestedName: suggested, extension: ext });
      if (!out) return "";
      const maxBytes = compressed ? null : f.get("max") ? Number(f.get("max")) : null;
      const written = await invoke("bench_save", { bench: "scan", out, maxBytes });
      for (const w of written) {
        log(`Saved ${w.path} (${w.pages} page${w.pages === 1 ? "" : "s"}, ${human(w.bytes)})`, "ok");
        if (w.warning) log("Warning: " + w.warning, "warn");
      }
      return written.length ? { text: `Saved ${written.map((w) => w.path).join(", ")}.`, path: written[0].path } : "";
    },
  }],
});

$("scan-form").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  if (current === null || scanId.active()) return;
  const d = devices[current];
  const f = new FormData(ev.target);
  $("scan-log").innerHTML = "";
  $("scan-go").disabled = true;
  $("scan-state").textContent = "Scanning…";
  $("scan-state").classList.add("working");
  $("scan-cancel").classList.remove("hidden");
  $("scan-cancel").disabled = false;
  try {
    const view = await invoke("scan_to_bench", {
      device: d,
      request: {
        source: f.get("source"),
        dpi: Number(f.get("dpi")),
        color: f.get("color"),
        paper: f.get("paper"),
        engine: f.get("engine"),
      },
    });
    $("scan-bench").classList.remove("hidden");
    scanPanel.fresh(view);
    $("scan-state").textContent = "Scanned. Look it over, then Save.";
  } catch (err) {
    if (/cancelled/.test(String(err))) log("Scan cancelled.");
    else log("Failed: " + err, "bad");
    $("scan-state").textContent = "";
  }
  $("scan-cancel").classList.add("hidden");
  $("scan-state").classList.remove("working");
  $("scan-go").disabled = false;
});

// ---------- cameras (Tapo through the account, go2rtc as the engine) ----------

let camStatus = null;
// Groups ("rooms"): { groups: [{name, cameras: [id], collapsed}], ungrouped: [id], brand_collapsed: [brand] }.
// Cameras in none of the person's groups show in a group per brand.
let layout = { groups: [], ungrouped: [], ungrouped_collapsed: false, brand_collapsed: [] };
let rearranging = false;
// null = every group; "brand:<id>" = one brand's group; otherwise an index into layout.groups
let viewGroup = null;
// Playback: per camera, the clips of the chosen day; and each tile's running playback
let pbDays = {};      // device_id -> { utc_offset_minutes, dates, today }
let pbClips = {};     // device_id -> { day_start, clips: [{start,end,video_type}], utc_offset_minutes }
let pbOffset = 0;     // the cameras' clock, minutes east of UTC (first camera asked)

function showCameras() {
  // Pictures held while away: back where they were, else a fresh look.
  if (camerasHeld && camStatus && camStatus.running) resumeCameras();
  else refreshCameras();
}

// The views: Home, Add a device, Settings, and one page per kind of
// device (each with its own settings). The sidebar (wide windows) and the
// bottom bar (phones) switch between them; every kind's page has a way
// back to Home.
const PANES = ["empty", "home", "add", "settings", "tools", "picker", "detail", "cameras", "doorbell", "fans", "lights", "purifiers", "tvs", "society", "remote", "nearby", "private"];
let currentView = null;

function selectCategory(cat) {
  document.querySelectorAll(".kz-full").forEach((el) => KagazPlayer.fullscreen(el, false));
  if (cat !== "doorbell" && typeof stopOneTouch === "function") stopOneTouch();
  const was = currentView;
  currentView = cat;
  // Away from the cameras their pictures stop (sparing the connection);
  // downloads go on. They come back where they were.
  if (was === "cameras" && cat !== "cameras") holdCameras();
  // A session with a computer or phone goes on while another page shows
  // (a call at the door); its bar and full-window layout wait for it.
  if (typeof KagazRemoteView !== "undefined") KagazRemoteView.shown(cat === "remote");
  // Back from any page goes to Home.
  KagazNav.root(cat === "home" ? null : cat, () => selectCategory("home"));
  // The sidebar and the bottom bar mark the section on screen, and only
  // it. Add a device has an entry of its own in the sidebar; a phone's
  // bar has none, and there it is part of Home, as is each device's page.
  document.querySelectorAll("#categories li[data-cat], #bottom-nav button").forEach((el) => {
    // On a phone's bar a page reached from Home keeps Home marked, as
    // Android's navigation bar does (it marked nothing, or Tools).
    // Everything on your network is Home's own page: Home stays marked.
    const bar = cat === "nearby" || (el.tagName === "BUTTON" && !["home", "tools", "settings"].includes(cat)) ? "home" : cat;
    const on = el.dataset.cat === bar;
    el.classList.toggle("active", on);
    if (on) el.setAttribute("aria-current", "page");
    else el.removeAttribute("aria-current");
  });
  if (typeof KagazShell !== "undefined") KagazShell.place(cat);
  if (cat === "cameras") {
    for (const id of PANES) $(id).classList.toggle("hidden", id !== "cameras");
    showCameras();
    return;
  }
  // Back on Printers with a printer's page left open (a scan under way,
  // say): that page, as it was.
  const backToPrinter = cat === "print" && KagazNav.has("print-detail") && current !== null;
  const pane = backToPrinter ? "detail" : { print: "picker" }[cat] || cat;
  for (const id of PANES) $(id).classList.toggle("hidden", id !== pane);
  // The saved printers show at once; a search for new ones runs alongside
  // (again only after a couple of minutes).
  if (cat === "print") {
    if (!backToPrinter) current = null;
    renderList();
    checkPrinters();
    if (Date.now() - lastSearch > 2 * 60 * 1000 && !$("rescan").disabled) rescan();
  }
  if (cat === "doorbell") {
    if (!KagazNav.has("door-settings")) doorSettings(false);
    refreshDoorbell();
    checkRings();
  }
  if (cat === "fans" && typeof KagazFans !== "undefined") KagazFans.show();
  if (cat === "lights" && typeof KagazLights !== "undefined") KagazLights.show();
  if (cat === "purifiers" && typeof KagazPurifiers !== "undefined") KagazPurifiers.show();
  if (cat === "tvs" && typeof KagazTvs !== "undefined") KagazTvs.show();
  if (cat === "private" && typeof KagazPrivate !== "undefined") KagazPrivate.show();
  if (cat === "society" && typeof KagazSociety !== "undefined") KagazSociety.show();
  if (cat === "remote" && typeof KagazRemote !== "undefined") KagazRemote.show();
  if (cat === "home" && typeof KagazHome !== "undefined") KagazHome.show();
  if (cat === "settings" && typeof KagazSettings !== "undefined") KagazSettings.show();
  $("main").scrollTop = 0;
}

document.querySelectorAll("#categories li[data-cat], #bottom-nav button").forEach((el) =>
  el.addEventListener("click", () => (el.dataset.cat === "add" ? KagazHome.openAdd() : selectCategory(el.dataset.cat))));
document.querySelectorAll(".to-home").forEach((el) => el.addEventListener("click", () => selectCategory("home")));

// Reload all, Sound on all and Rearrange: only with cameras showing, and
// not while rearranging (Reload not in playback).
function camToolsShown() {
  const on = !!(camStatus && camStatus.running) && !rearranging;
  $("cam-reload-all").classList.toggle("hidden", !on || isPlayback());
  $("cam-sound-all").classList.toggle("hidden", !on);
  $("cam-rearrange").classList.toggle("hidden", !on);
}

async function refreshCameras() {
  try {
    camStatus = await invoke("cameras_status");
  } catch (e) {
    $("cam-message").textContent = "Could not check the cameras: " + e;
    return;
  }
  $("cam-message").textContent = camStatus.message || "";
  // Signed in: the cameras start by themselves when their page opens.
  if (camStatus.logged_in && !camStatus.running && currentView === "cameras") startCameras();
  // Without the helper (a phone), the window's own player is the only way.
  const helper = !camStatus.running || !!camStatus.player_script;
  for (const o of $("cam-mode").options) o.disabled = !helper && o.value !== "builtin";
  if (!helper) $("cam-mode").value = "builtin";
  $("cam-login").classList.toggle("hidden", camStatus.logged_in);
  // Signed out: the brands to choose from, and Tapo's sign-in right there.
  $("cam-signin").classList.toggle("hidden", camStatus.logged_in);
  $("cam-when").classList.toggle("hidden", !camStatus.logged_in);
  if (!camStatus.logged_in) {
    // Tapo's sign-in first, the brands (most coming soon) under it.
    $("cam-signin").prepend($("cam-login-form"));
    if (typeof KagazBrands !== "undefined") KagazBrands.fill($("cam-brands"), "security", (b) => {
      if (b.id === "tapo") { showXiaomi(false); showLogin(true, ""); }
      if (b.id === "xiaomi") showXiaomi(true);
    });
    showLogin(true, $("cam-login-note").textContent);
    $("cam-message").textContent = "";
  }
  $("cam-logout").classList.toggle("hidden", !camStatus.logged_in || camStatus.running);
  const xiaomi = await invoke("xiaomi_signed_in").catch(() => false);
  $("xm-add").classList.toggle("hidden", xiaomi || !camStatus.logged_in);
  $("xm-logout").classList.toggle("hidden", !xiaomi);
  camToolsShown();
  if (camStatus.running) {
    await loadLayout();
    renderCameraGrid();
  }
}

// ---- TP-Link account: log in from the window, the same steps as the CLI ----

function showLogin(show, note) {
  $("cam-login-form").classList.toggle("hidden", !show);
  if (!show) KagazReveal.hide($("cam-login-password"));
  $("cam-login-note").textContent = note || "";
  loginStep("account");
}

// The sign-in's steps. "account": email and password, Log in. "code":
// TP-Link sent a code; the account is locked in and Confirm is the one
// action (with a quiet way back to another account). "code-failed": the
// code was refused; try it again, or Log in again for a new one.
function loginStep(step) {
  const code = step !== "account";
  $("cam-login-code-row").classList.toggle("hidden", !code);
  $("cam-login-go").classList.toggle("hidden", step === "code");
  $("cam-login-go").textContent = step === "code-failed" ? "Log in again" : "Log in";
  // After a refused code, Confirm stays the main button.
  $("cam-login-go").classList.toggle("accent", step === "account");
  for (const id of ["cam-login-email", "cam-login-password"]) $(id).disabled = step === "code";
  $("cam-login-other").classList.toggle("hidden", step !== "code");
}
$("cam-login-other").addEventListener("click", () => {
  $("cam-login-code").value = "";
  $("cam-login-note").textContent = "";
  loginStep("account");
  $("cam-login-email").focus();
});

$("cam-login").addEventListener("click", () => showLogin(true, ""));
// The keyboard's Enter key: email → password → sign in; the code → confirm.
for (const [field, next] of [["cam-login-email", () => $("cam-login-password").focus()],
                             ["cam-login-password", () => $("cam-login-go").click()],
                             ["cam-login-code", () => $("cam-login-code-go").click()]]) {
  $(field).addEventListener("keydown", (ev) => {
    if (ev.key === "Enter") { ev.preventDefault(); next(); }
  });
}
$("cam-login-email").setAttribute("enterkeyhint", "next");
$("cam-login-password").setAttribute("enterkeyhint", "go");
$("cam-login-code").setAttribute("enterkeyhint", "go");
$("cam-login-cancel").addEventListener("click", () => showLogin(false, ""));
$("cam-login-go").addEventListener("click", async () => {
  const email = $("cam-login-email").value.trim();
  const password = $("cam-login-password").value;
  if (!email || !password) {
    $("cam-login-note").textContent = !email ? "Enter your TP-Link email." : "Enter your TP-Link password.";
    $(!email ? "cam-login-email" : "cam-login-password").focus();
    return;
  }
  $("cam-login-go").disabled = true;
  $("cam-login-note").textContent = "asking TP-Link…";
  try {
    const r = await invoke("tapo_login", { email, password });
    if (r.code_needed) {
      $("cam-login-note").textContent = r.message;
      $("cam-login-code").value = "";
      loginStep("code");
      $("cam-login-code").focus();
    } else {
      showLogin(false, "");
      $("cam-login-password").value = "";
      refreshCameras();
    }
  } catch (e) {
    $("cam-login-note").textContent = "" + e;
  }
  $("cam-login-go").disabled = false;
});
$("cam-login-code-go").addEventListener("click", async () => {
  const code = $("cam-login-code").value.trim();
  if (!code) {
    $("cam-login-note").textContent = "Enter the code from TP-Link's email.";
    $("cam-login-code").focus();
    return;
  }
  $("cam-login-code-go").disabled = true;
  $("cam-login-note").textContent = "checking the code\u2026";
  try {
    await invoke("tapo_login_code", { code });
    showLogin(false, "");
    $("cam-login-password").value = "";
    $("cam-login-code").value = "";
    refreshCameras();
  } catch (e) {
    $("cam-login-note").textContent = `${e} Check the code and confirm again, or log in again for a new code.`;
    loginStep("code-failed");
    $("cam-login-code").select();
  }
  $("cam-login-code-go").disabled = false;
});
$("cam-logout").addEventListener("click", async () => {
  try { await invoke("tapo_logout"); } catch (e) { $("cam-message").textContent = "" + e; }
  refreshCameras();
});

// ---- Xiaomi account: a texted code, a password or a QR code; Xiaomi's
// own page in a window of its own when it wants one ----

let xmWay = "phone";
let xmPageUrl = "";

function showXiaomi(show) {
  $("xm-login-form").classList.toggle("hidden", !show);
  if (!show) {
    invoke("xiaomi_cancel").catch(() => {});
    KagazReveal.hide($("xm-password"));
    xmStep(null);
    $("xm-note").textContent = "";
    return;
  }
  $("cam-login-form").classList.add("hidden");
  xmChoose(xmWay);
  $("xm-login-form").scrollIntoView({ block: "nearest" });
}

function xmChoose(way) {
  xmWay = way;
  document.querySelectorAll("#xm-login-form .tab").forEach((t) => {
    const on = t.dataset.way === way;
    t.classList.toggle("active", on);
    t.setAttribute("aria-selected", String(on));
  });
  document.querySelectorAll("#xm-login-form [data-pane]").forEach((p) => p.classList.toggle("hidden", p.dataset.pane !== way));
  xmStep(null);
  $("xm-note").textContent = "";
  if (way === "qr") { xmQr(); return; }
  invoke("xiaomi_cancel").catch(() => {});
  $(way === "phone" ? "xm-phone" : "xm-user").focus();
}
document.querySelectorAll("#xm-login-form .tab").forEach((t) => t.addEventListener("click", () => xmChoose(t.dataset.way)));

// The step after the first: a captcha, a code, or Xiaomi's own page.
function xmStep(step, r) {
  $("xm-captcha-row").classList.toggle("hidden", step !== "captcha");
  $("xm-code-row").classList.toggle("hidden", step !== "code");
  $("xm-page-row").classList.toggle("hidden", step !== "page");
  // While a step is open, the first one's fields stay as they were sent.
  for (const id of ["xm-phone", "xm-phone-go", "xm-user", "xm-password", "xm-password-go"]) $(id).disabled = step === "code" || step === "page";
  if (step === "captcha") {
    $("xm-captcha-image").src = r.image;
    $("xm-captcha").value = "";
    $("xm-note").textContent = "Xiaomi wants the characters in the picture first (capitals count).";
    $("xm-captcha").focus();
  } else if (step === "code") {
    const to = r.to ? ` to ${r.to}` : "";
    $("xm-code-label").textContent = r.by_email ? "Code from Xiaomi's email" : "Code from Xiaomi's text message";
    $("xm-restart").textContent = xmWay === "phone" ? "Use another number" : "Use another account";
    $("xm-note").textContent = `Xiaomi sent a code by ${r.by_email ? "email" : "text message"}${to}.`;
    $("xm-code").value = "";
    $("xm-code").focus();
  } else if (step === "page") {
    xmPageUrl = r.url;
    $("xm-note").textContent = /security information/.test(r.title)
      ? "Xiaomi wants an email address on the account before it lets a new device in. Add it on Xiaomi's page; Kagaz carries on by itself when you are done."
      : `Xiaomi wants this finished on its own page${r.title ? ` (${r.title})` : ""}; Kagaz carries on by itself when you are done.`;
  }
}

async function xmRun(button, call, args, busy) {
  button.disabled = true;
  $("xm-note").textContent = busy;
  try {
    const r = await invoke(call, args);
    if (r.step === "done") await xmSignedIn();
    else xmStep(r.step, r);
  } catch (e) {
    $("xm-note").textContent = "" + e;
  }
  button.disabled = false;
}

async function xmSignedIn() {
  showXiaomi(false);
  $("xm-password").value = "";
  $("xm-code").value = "";
  $("cam-message").textContent = "Signed in to Xiaomi; looking for its cameras…";
  if (camStatus && camStatus.running) {
    grid().querySelectorAll(".cam-tile").forEach(teardownTile);
    try {
      camStatus = await invoke("cameras_restart");
      await loadLayout();
    } catch (e) {
      $("cam-message").textContent = "Could not connect to the cameras: " + e;
    }
  }
  refreshCameras();
}
function grid() { return $("cam-grid"); }

$("xm-phone-go").addEventListener("click", () => {
  const phone = $("xm-phone").value.trim();
  if (!phone) { $("xm-note").textContent = "Enter the phone number, with its country code."; $("xm-phone").focus(); return; }
  xmRun($("xm-phone-go"), "xiaomi_login_phone", { phone }, "asking Xiaomi to send a code…");
});
$("xm-password-go").addEventListener("click", () => {
  const user = $("xm-user").value.trim();
  const password = $("xm-password").value;
  if (!user || !password) {
    $("xm-note").textContent = !user ? "Enter the account's email, phone number or Xiaomi ID." : "Enter the password.";
    $(!user ? "xm-user" : "xm-password").focus();
    return;
  }
  xmRun($("xm-password-go"), "xiaomi_login_password", { user, password }, "asking Xiaomi…");
});
$("xm-captcha-go").addEventListener("click", () => {
  const text = $("xm-captcha").value.trim();
  if (!text) { $("xm-captcha").focus(); return; }
  xmRun($("xm-captcha-go"), "xiaomi_login_captcha", { text }, "checking…");
});
$("xm-code-go").addEventListener("click", () => {
  const code = $("xm-code").value.trim();
  if (!code) { $("xm-code").focus(); return; }
  xmRun($("xm-code-go"), "xiaomi_login_code", { code }, "checking the code…");
});
$("xm-page-go").addEventListener("click", async () => {
  try {
    await invoke("xiaomi_open_page", { url: xmPageUrl });
    $("xm-note").textContent = "Finish on Xiaomi's page in the new window; Kagaz carries on by itself when it is done.";
  } catch (e) {
    $("xm-note").textContent = "" + e;
  }
});
// Enter moves on: number → send; account → password → sign in; captcha and code → confirm.
for (const [field, next] of [["xm-phone", () => $("xm-phone-go").click()],
                             ["xm-user", () => $("xm-password").focus()],
                             ["xm-password", () => $("xm-password-go").click()],
                             ["xm-captcha", () => $("xm-captcha-go").click()],
                             ["xm-code", () => $("xm-code-go").click()]]) {
  $(field).addEventListener("keydown", (ev) => { if (ev.key === "Enter") { ev.preventDefault(); next(); } });
  $(field).setAttribute("enterkeyhint", field === "xm-user" ? "next" : "go");
}

async function xmQr() {
  $("xm-qr-image").removeAttribute("src");
  $("xm-qr-tips").textContent = "";
  $("xm-note").textContent = "asking Xiaomi for a code…";
  try {
    const r = await invoke("xiaomi_qr_start");
    if (xmWay !== "qr") return;
    $("xm-qr-image").src = r.image;
    $("xm-qr-link").href = r.login_url;
    $("xm-qr-tips").textContent = r.tips ? `Xiaomi says: ${r.tips}` : "";
    $("xm-note").textContent = "Waiting for the scan…";
  } catch (e) {
    $("xm-note").textContent = "" + e;
  }
}
$("xm-qr-new").addEventListener("click", xmQr);
$("xm-qr-link").addEventListener("click", (ev) => {
  ev.preventDefault();
  if (navigator.clipboard) navigator.clipboard.writeText($("xm-qr-link").href).then(() => { $("xm-note").textContent = "Link copied."; }, () => {});
});
listen("xiaomi-signed-in", () => xmSignedIn());
listen("xiaomi-qr-failed", (e) => {
  if ($("xm-login-form").classList.contains("hidden")) return;
  $("xm-note").textContent = `${e.payload} Press New code to try again.`;
});
$("xm-cancel").addEventListener("click", () => showXiaomi(false));
// A different number or account: back to the first step.
$("xm-restart").addEventListener("click", () => {
  invoke("xiaomi_cancel").catch(() => {});
  xmChoose(xmWay);
});
$("xm-add").addEventListener("click", () => showXiaomi(true));
$("xm-logout").addEventListener("click", async () => {
  try {
    await invoke("xiaomi_logout");
    if (camStatus && camStatus.running) {
      grid().querySelectorAll(".cam-tile").forEach(teardownTile);
      camStatus = await invoke("cameras_restart");
      await loadLayout();
    }
  } catch (e) {
    $("cam-message").textContent = "" + e;
  }
  refreshCameras();
});

async function loadLayout() {
  try {
    layout = await invoke("camera_layout");
  } catch (e) {
    $("cam-message").textContent = "Could not read the camera groups: " + e;
  }
}

async function saveLayout() {
  try {
    await invoke("save_camera_layout", { layout });
  } catch (e) {
    $("cam-message").textContent = "Could not save the camera groups: " + e;
  }
}

function loadPlayer(src) {
  return new Promise((resolve, reject) => {
    if (customElements.get("video-stream")) return resolve();
    const s = document.createElement("script");
    s.type = "module";
    s.src = src;
    s.onload = () => resolve();
    s.onerror = () => reject(new Error("could not load the player from the video engine"));
    document.head.appendChild(s);
  });
}

function isPlayback() {
  return $("cam-when").value === "playback";
}

// ---- talking through a camera's speaker: one camera at a time ----

let camTalk = null; // { tile, cam, stream, ctx }

async function startTalk(tile, cam) {
  stopTalk();
  if (isPlayback()) { setNote(tile, "Talking works in the live view."); return; }
  const mine = { tile, cam, stream: null, ctx: null };
  camTalk = mine;
  cpRefresh();
  try {
    if (!navigator.mediaDevices || !navigator.mediaDevices.getUserMedia) throw new Error("this window cannot use the microphone");
    const stream = await navigator.mediaDevices.getUserMedia({
      audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true, channelCount: 1 },
    });
    if (camTalk !== mine) { stream.getTracks().forEach((t) => t.stop()); return; }
    const ctx = new AudioContext();
    await ctx.audioWorklet.addModule("call-mic.js");
    const source = ctx.createMediaStreamSource(stream);
    const node = new AudioWorkletNode(ctx, "kagaz-mic");
    // Worklets run only while connected to the output; this one is silent.
    const sink = ctx.createGain();
    sink.gain.value = 0;
    node.port.onmessage = (e) => {
      if (camTalk !== mine) return;
      const bytes = new Uint8Array(e.data.buffer);
      let bin = "";
      for (let i = 0; i < bytes.length; i++) bin += String.fromCharCode(bytes[i]);
      invoke("camera_talk", { deviceId: cam.device_id, data: btoa(bin) }).catch((err) => { setNote(tile, "" + err); stopTalk(); });
    };
    source.connect(node);
    node.connect(sink);
    sink.connect(ctx.destination);
    Object.assign(mine, { stream, ctx });
    // The microphone puts a phone in call mode (earpiece); the camera's sound belongs on the loudspeaker.
    if (ON_PHONE) invoke("phone_speaker", { on: true }).catch(() => {});
  } catch (e) {
    const where = /Android/i.test(navigator.userAgent) ? "Settings › Apps › Kagaz › Permissions" : "the system's privacy settings";
    setNote(tile, e && e.name === "NotAllowedError"
      ? `Kagaz may not use the microphone. Allow it in ${where}.`
      : "The microphone is not available: " + ((e && e.message) || e));
    stopTalk();
  }
}

function stopTalk() {
  const t = camTalk;
  if (!t) return;
  camTalk = null;
  if (t.stream) t.stream.getTracks().forEach((x) => x.stop());
  if (t.ctx) t.ctx.close().catch(() => {});
  invoke("camera_talk_stop", { deviceId: t.cam.device_id }).catch(() => {});
  if (ON_PHONE && t.stream) invoke("phone_speaker", { on: false }).catch(() => {});
  cpRefresh();
}

// A short line over a tile, gone after a while.
function setNote(tile, text) {
  let n = tile.querySelector(".cam-note");
  if (!n) { n = document.createElement("div"); n.className = "cam-note"; tile.appendChild(n); }
  n.textContent = text;
  clearTimeout(n._t);
  n._t = setTimeout(() => n.remove(), 6000);
}

// Release a tile's player, its connection and any playback it holds.
function teardownTile(tile) {
  if (camTalk && camTalk.tile === tile) stopTalk();
  const v = tile.querySelector("video");
  if (v) {
    try { v.pause(); v.removeAttribute("src"); v.load(); } catch (_) {}
  }
  const vs = tile.querySelector("video-stream");
  if (vs) {
    try { vs.src = ""; } catch (_) {}
  }
  tile.querySelector("video, video-stream")?.remove();
  tile._audioWanted = !!tile.querySelector("audio") || !!tile._fileSound || !!(tile._player && tile._player.sound);
  stopAudio(tile);
  if (tile._watchHandle) { tile._watchHandle.stop(); tile._watchHandle = null; }
  if (tile._player) { tile._player.stop(); tile._player = null; }
  tile.querySelector(".kz-player")?.remove();
  if (tile._watch) { clearInterval(tile._watch); tile._watch = null; }
  if (tile._retryTimer) { clearTimeout(tile._retryTimer); tile._retryTimer = null; }
  if (tile._playback) {
    const pb = tile._playback;
    tile._playback = null;
    if (pb.token) invoke("playback_stop", { token: pb.token, stream: pb.stream }).catch(() => {});
  }
}

// What plays in a tile: the window's own player, or a <video>-like element.
function tileVideo(tile) {
  return tile._player || tile.querySelector("video") || tile.querySelector("video-stream")?.video;
}

// The window's own player in a tile (player.js): Rust takes the stream
// apart, the page decodes the pictures. Works on every platform, no helper.
function mountBuiltin(tile, cam, paced) {
  const player = new KagazPlayer.Player(tile, { sound: !!tile._audioWanted, paced, volume: volumeOf(cam) / 100, level: false, label: cam.name, turn: turnOf(cam), mirror: mirroredOf(cam) });
  tile.insertBefore(player.box, tile.firstChild);
  tile._player = player;
  player.onended = (why) => {
    if (tile._player !== player) return;
    if (why) setState(tile, "lost", why);
    else if (paced) tile._ended = true;
  };
  return player;
}

// Watch the clock: if it stops advancing, say so over the last frame.
function watchTile(tile, onTick) {
  let lastT = -1, stalledSince = 0, started = Date.now();
  tile._watch = setInterval(() => {
    const v = tileVideo(tile);
    if (!v) return;
    const t = v.currentTime || 0;
    const now = Date.now();
    if (onTick && onTick(v, t, lastT)) return;
    // Paused on purpose to wait for the other cameras: not a stall.
    if (tile._held) {
      lastT = t; stalledSince = 0;
      // Show the waiting frame, unless it is a recording fetched ahead of a gap's end.
      if (t > 0 && (tile.dataset.state === "connecting" || tile.dataset.state === "waiting")) setState(tile, "live", "");
      return;
    }
    if (v.error) {
      setState(tile, "lost", "no data from the camera");
      return;
    }
    // A clock still at 0 is no picture yet, not a live one.
    if (t > 0 && t > lastT + 0.05) {
      lastT = t; stalledSince = 0;
      setState(tile, "live", "");
      return;
    }
    if (!stalledSince) stalledSince = now;
    const quiet = (now - stalledSince) / 1000;
    const total = (now - started) / 1000;
    // The window's own player can say what it got and could not show.
    const why = tile._player ? tile._player.note() || "no data from the camera" : "no data from the camera";
    if (lastT < 0 && total > 20) {
      const detail = why && !/^waiting|^no data/i.test(why) ? `: ${why}` : "";
      setState(tile, "lost", `No picture from the camera${detail}. Tap to try again.`);
    }
    else if (lastT < 0) setState(tile, "connecting", "connecting…");
    else if (quiet > 15) setState(tile, "lost", why);
    else if (quiet > 2) setState(tile, "waiting", "waiting for the camera…");
  }, 1000);
}


function mountTile(tile, cam, big) {
  teardownTile(tile);
  // Cameras Kagaz speaks to itself (Xiaomi) play only in its own player.
  const mode = cam.ts_url ? $("cam-mode").value : "builtin";
  const quality = qualityNow(tile, cam, big);
  const hd = quality !== "low";
  tile._quality = quality;
  let player = null;
  if (mode === "builtin") {
    const p = mountBuiltin(tile, cam, false);
    KagazPlayer.watch(p, "camera_watch", { deviceId: cam.device_id, hd, quality })
      .then((h) => { if (tile._player === p) tile._watchHandle = h; else h.stop(); })
      .catch((e) => { if (tile._player === p) setState(tile, "lost", "could not start: " + e); });
  } else if (mode === "ts") {
    // MPEG-TS over HTTP in a plain <video>: measured as the route this
    // webview decodes at real time (its MP4 input is refused).
    player = document.createElement("video");
    player.autoplay = true;
    player.muted = true;
    player.playsInline = true;
    player.src = hd ? cam.ts_url : cam.ts_url_vga;
  } else {
    player = document.createElement("video-stream");
    player.setAttribute("mode", mode);
    player.src = hd ? cam.ws_url : cam.ws_url_vga;
  }
  if (player) {
    // A plain <video>: turned and mirrored by CSS (sideways pictures fit
    // less well than in the window's own player).
    const t = turnOf(cam);
    if (t || mirroredOf(cam)) player.style.transform = `rotate(${t}deg)${mirroredOf(cam) ? " scaleX(-1)" : ""}`;
    tile.insertBefore(player, tile.firstChild);
  }
  showQuality(tile, cam);
  setState(tile, "connecting", "connecting…");
  // After a long silence, reconnect by itself: a few times, spaced out.
  let lostSince = 0;
  tile._retries = tile._retries || 0;
  watchTile(tile, (v, t, lastT) => {
    const lost = tile.dataset.state === "lost";
    if (!lost) { lostSince = 0; if (t > 0.05 && t > lastT) tile._retries = 0; return false; }
    if (!lostSince) lostSince = Date.now();
    const wait = Math.min(60, 5 * 2 ** tile._retries);
    if ((Date.now() - lostSince) / 1000 > wait && tile._retries < 6) {
      tile._retries += 1;
      mountTile(tile, cam, big);
      return true;
    }
    return false;
  });
}

// Play recorded footage from `from` (unix) to the end of that camera-day.
// Recording spans of a camera's day: its clips with the hairline seams
// between chunks (a second or two) closed up. A camera's stream skips its
// own gaps, so a playback is only ever asked for within one span.
function spansOf(id) {
  const c = pbClips[id];
  if (!c) return null;
  if (!c.spans) {
    const out = [];
    for (const clip of c.clips) {
      const last = out[out.length - 1];
      if (last && clip.start - last.end <= 2) last.end = Math.max(last.end, clip.end);
      else out.push({ start: clip.start, end: clip.end });
    }
    c.spans = out;
  }
  return c.spans;
}
function spanAt(id, t) { const sp = spansOf(id); return sp ? sp.find((x) => x.start <= t && t < x.end) || null : null; }
function nextSpan(id, t) { const sp = spansOf(id); return sp ? sp.find((x) => x.start > t) || null : null; }

// Each tile keeps its own playback clock: where it is in the camera's day,
// running at the chosen speed. The video sets it while it plays; through a
// gap it runs on by itself.
function setClock(tile, at) { tile._clock = { at, wall: Date.now(), speed: tile._sync ? tile._sync.speed : speedValue() }; }
function tileNow(tile) {
  if (tile._sync) return clockNow(tile._sync);
  const c = tile._clock;
  return c ? c.at + ((Date.now() - c.wall) / 1000) * c.speed : null;
}

// Hold a camera in a gap: last frame frozen under the veil, its slot freed.
function enterGap(tile, cam, clock) {
  const v = tile.querySelector("video");
  if (v) { try { v.pause(); } catch (_) {} }
  if (tile._watch) { clearInterval(tile._watch); tile._watch = null; }
  if (tile._playback) {
    const pb = tile._playback; tile._playback = null;
    invoke("playback_stop", { token: pb.token, stream: pb.stream }).catch(() => {});
  }
  stopAudio(tile);
  tile._gap = true;
  gapText(tile, cam, clock);
}
function gapText(tile, cam, clock) {
  const next = nextSpan(cam.device_id, clock);
  setState(tile, "gap", next ? `no recording for this time; resumes at ${clockText(next.start)}` : "no recording for the rest of the day");
}

// Playback failures in a row for one camera. Each one is retried after a
// growing wait; after ten the tile stops and waits for a click.
const MAX_FAILS = 10;
function failPlayback(tile, cam, reason, at) {
  teardownTile(tile);
  tile._fails = (tile._fails || 0) + 1;
  tile._clock = { at, wall: Date.now(), speed: 0 }; // hold the clock where it failed
  // A camera that refuses recorded playback outright (first-generation
  // C100s answer -52402 to every request) will not change its mind.
  // The camera's user slots are full (it is busy): wait long, not short.
  if (/-71101/.test(String(reason)) && tile._fails < MAX_FAILS) {
    const wait = 120;
    setState(tile, "lost", `The camera is busy (no free playback slots). Trying again in ${wait / 60} min; click to try now.`);
    tile._retryTimer = setTimeout(() => { tile._retryTimer = null; mountPlayback(tile, cam, at, { retry: true }); }, wait * 1000);
    return;
  }
  if (/-52402/.test(String(reason))) {
    tile._paused = true;
    setState(tile, "lost", "This camera refuses to play its recordings over the internet. Click to try again.");
    return;
  }
  if (tile._fails >= MAX_FAILS) {
    tile._paused = true;
    setState(tile, "lost", `${reason}. Stopped after ${MAX_FAILS} failed tries in a row; click to try again.`);
    return;
  }
  const wait = Math.min(30, 3 * 2 ** (tile._fails - 1));
  setState(tile, "lost", `${reason}. Trying again in ${wait} s (try ${tile._fails + 1} of ${MAX_FAILS}); click to try now.`);
  tile._retryTimer = setTimeout(() => {
    tile._retryTimer = null;
    mountPlayback(tile, cam, at, { retry: true });
  }, wait * 1000);
}

async function mountPlayback(tile, cam, from, opts = {}) {
  from = Math.floor(from);
  teardownTile(tile);
  tile._askedAt = Date.now();
  tile._held = false;
  // Anything but an automatic retry is a fresh start: the count begins again.
  if (!opts.retry) { tile._fails = 0; tile._paused = false; }
  tile._gap = false;
  tile._ended = false;
  setClock(tile, from);
  const clips = pbClips[cam.device_id];
  let to;
  if (clips) {
    const span = spanAt(cam.device_id, from);
    if (!span) { enterGap(tile, cam, from); return; }
    to = span.end;
  } else {
    // No list from the camera, saved, or from downloaded footage: only the
    // camera can say whether it has anything (it skips its own gaps).
    const day = seekDayStart();
    to = day !== null ? day + 86400 : from + 3600;
  }
  if (from >= to) { setState(tile, "lost", "that time is after the end of the day"); return; }
  // Hold the clock until the picture moves, so the cursor does not run ahead while connecting.
  tile._clock = { at: from, wall: Date.now(), speed: 0 };
  setState(tile, "connecting", "loading the recording…");
  let handle;
  const speed = tile._sync ? tile._sync.speed : speedValue();
  const mountId = (tile._mountId = (tile._mountId || 0) + 1);
  // Downloaded footage plays as an MP4 file: the player's own speed, seek,
  // pause and sound all work on it (they do not on the camera's stream).
  let clip = null;
  try { clip = await invoke("playback_clip", { deviceId: cam.device_id, at: from }); } catch (_) { clip = null; }
  if (tile._mountId !== mountId || !tile.isConnected) return;
  if (clip) { mountFile(tile, cam, from, clip, speed); return; }
  // Cameras Kagaz speaks to itself (Xiaomi) play only in its own player.
  const builtin = !cam.ts_url || $("cam-mode").value === "builtin";
  try {
    if (builtin) {
      const p = mountBuiltin(tile, cam, true);
      const h = await KagazPlayer.watch(p, "playback_watch", { deviceId: cam.device_id, from, to, speed });
      handle = { token: h.result.token, stream: "", cached: h.result.cached, watch: h };
      if (tile._player === p) tile._watchHandle = h; else h.stop();
    } else {
      handle = await invoke("playback_start", { deviceId: cam.device_id, from, to, speed });
    }
  } catch (e) {
    if (tile._mountId !== mountId) return;
    failPlayback(tile, cam, "could not start: " + e, from);
    return;
  }
  if (tile._mountId !== mountId || !tile.isConnected) {
    // Another seek came in meanwhile, or the grid was redrawn: drop this one.
    if (handle.watch) handle.watch.stop();
    invoke("playback_stop", { token: handle.token, stream: handle.stream }).catch(() => {});
    return;
  }
  tile._playback = { token: handle.token, stream: handle.stream, from, to, speed, asked: tile._askedAt || Date.now(), firstFrame: false };
  setState(tile, "connecting", handle.cached ? "loading from your disk…"
    : clips ? "asking the camera for its recording…"
    : "no recording list for this camera; asking it whether it has this time…");
  if (!builtin) {
    const player = document.createElement("video");
    player.autoplay = true;
    player.muted = true;
    player.playsInline = true;
    player.src = handle.ts_url;
    tile.insertBefore(player, tile.firstChild);
  }
  let finished = null, lastPoll = 0;
  watchTile(tile, (v, t, lastT) => {
    // The stream's clock runs at 1/speed of the camera's.
    if (t > lastT + 0.05) {
      tile._clock = { at: from + t * speed, wall: Date.now(), speed };
      // Only real playback counts as success: a few frames before the relay
      // drops the stream must not reset the count of failed tries.
      if (t >= 5) tile._fails = 0;
      if (tile._playback && !tile._playback.firstFrame) {
        tile._playback.firstFrame = true;
        // How long this camera takes from asking to picture, to start it early next time.
        tile._delay = (Date.now() - tile._playback.asked) / 1000;
        // Synchronised: wait on this first frame until the shared clock gets here.
        if (tile._sync) { try { v.pause(); } catch (_) {} tile._held = true; }
      }
    }
    const now = Date.now();
    if (now - lastPoll > 2000 && tile._playback) {
      lastPoll = now;
      invoke("playback_state", { token: tile._playback.token }).then((st) => {
        if (st.finished) finished = st.error ? { error: st.error } : { done: true };
      }).catch(() => {});
    }
    if (finished && t <= lastT + 0.05) {
      if (finished.done) {
        // The span is over; the tile's clock carries on into the gap (or,
        // without a list, the recording simply ends here).
        tile._ended = true;
        if (!pbClips[cam.device_id]) setState(tile, "ended", "end of the recording");
        return true;
      }
      failPlayback(tile, cam, "camera: " + finished.error, Math.floor(tileNow(tile)));
      return true;
    }
    // No picture for too long (the watcher has said "no data").
    if (tile.dataset.state === "lost") {
      failPlayback(tile, cam, "no data from the camera", Math.floor(tileNow(tile)));
      return true;
    }
    return !!finished;
  });
}

// Play a downloaded clip's MP4 from moment `from`. The position is exact:
// the clip's first-frame time plus the player's own position.
function mountFile(tile, cam, from, clip, speed) {
  const player = document.createElement("video");
  player.muted = true;
  player.playsInline = true;
  player.preload = "auto";
  player.src = clip.url;
  tile.insertBefore(player, tile.firstChild);
  setState(tile, "connecting", "loading from your disk…");
  tile._playback = { kind: "file", from, clipStart: clip.start, clipEnd: clip.end, speed, asked: tile._askedAt || Date.now(), firstFrame: false };
  const pb = tile._playback;
  player.addEventListener("loadedmetadata", () => {
    player.currentTime = Math.max(0, from - clip.start);
    player.playbackRate = speed;
  }, { once: true });
  player.addEventListener("seeked", () => {
    if (pb.firstFrame) return;
    pb.firstFrame = true;
    tile._delay = (Date.now() - pb.asked) / 1000;
    tile._fails = 0;
    setState(tile, "live", "");
    // On a shared clock: wait on this frame until the clock gets here.
    if (tile._sync) { tile._held = true; }
    else { player.play().catch(() => {}); }
  }, { once: true });
  player.addEventListener("error", () => {
    if (tile._playback === pb) failPlayback(tile, cam, "could not play the downloaded clip", Math.floor(tileNow(tile) ?? from));
  });
  // The clip is over: the once-a-second check moves on to the next one (or a gap).
  player.addEventListener("ended", () => { tile._ended = true; });
  watchTile(tile, (v, t, lastT) => {
    if (!tile._sync && t > lastT + 0.05) tile._clock = { at: clip.start + t, wall: Date.now(), speed: v.playbackRate || speed };
    if (clip.start + t >= clip.end - 0.5) tile._ended = true;
    // A file does not stall like a stream: only report a real error.
    return true;
  });
}

// States: connecting, waiting (spinner), live (no overlay), lost (error:
// reload icon, retried by itself), ended (a recording is over: reload icon
// plays it again, no automatic retry).
function setState(tile, state, text) {
  // A live picture that starts stalling: Auto may step down.
  if (state === "waiting" && tile.dataset.state === "live") {
    const cam = cameraById(tile.closest(".cam-cell")?.dataset.id);
    if (cam) autoStall(tile, cam);
  }
  tile.dataset.state = state;
  const o = tile.querySelector(".cam-overlay");
  if (!o) return;
  o.querySelector(".cam-overlay-text").textContent = text;
  o.querySelector(".cam-reload").classList.toggle("hidden", state !== "lost" && state !== "ended");
  o.classList.toggle("hidden", state === "live");
  if (state === "live" && tile._audioWanted && !tile.querySelector("audio")) {
    tile._audioWanted = false;
    const cam = cameraById(tile.closest(".cam-cell")?.dataset.id);
    if (cam) { startAudio(tile, cam); refreshSoundAll(); }
  }
}

// ---- sound: a streamed WAV from the stream server, tapped off the tile's own session ----

function audioBase(cam) {
  // The stream server on this tile's own loopback host (same host and port as its video).
  return cam.ts_url.replace(/\/engine\/.*$/, "");
}

function stopAudio(tile) {
  if (tile._player) tile._player.sound = false;
  if (tile._fileSound) {
    const fv = tile.querySelector("video");
    if (fv) fv.muted = true;
    tile._fileSound = false;
  }
  const a = tile.querySelector("audio");
  if (a) {
    try { a.pause(); a.removeAttribute("src"); a.load(); } catch (_) {}
    a.remove();
  }
  const b = tile.querySelector(".cam-speaker");
  if (b) { b.innerHTML = SOUND_ICON.off; b.classList.remove("on"); b.setAttribute("aria-pressed", "false"); }
  tile.classList.remove("sound-on");
}

const SOUND_ICON = {
  on: KagazIcons.svg("speaker"),
  off: KagazIcons.svg("mute"),
};

function volumeOf(cam) {
  const v = layout.volume && layout.volume[cam.device_id];
  return typeof v === "number" ? v : 100;
}

// The name shown in Kagaz: the person's own, else the camera's.
function camName(cam) {
  return (layout.names && layout.names[cam.device_id]) || cam.name;
}
function turnOf(cam) { return (layout.turn && layout.turn[cam.device_id]) || 0; }
function mirroredOf(cam) { return (layout.mirror || []).includes(cam.device_id); }

// The picture sizes a camera offers, by brand, with Auto first.
function qualityChoices(cam) {
  const sizes = cam.brand === "xiaomi" ? [["high", "1080p"], ["low", "360p"]] : [["high", "HD"], ["low", "360p"]];
  return [["auto", "Auto"], ...sizes];
}
// What the person chose: "auto", "high" or "low".
function qualityOf(cam) {
  const q = layout.quality && layout.quality[cam.device_id];
  if (q) return q;
  return (layout.hd || []).includes(cam.device_id) ? "high" : "auto";
}
// What to ask the camera for now. Auto: the small stream for a small tile;
// for an enlarged or full-screen one, the camera's own choice (Xiaomi
// adapts to the network itself) or HD, stepping down to 360p for a while
// after the picture keeps stalling.
function qualityNow(tile, cam, big) {
  const q = qualityOf(cam);
  if (q !== "auto") return q;
  if (!big && !tile.classList.contains("kz-full")) return "low";
  if (cam.brand === "xiaomi") return "auto";
  return tile._autoLowUntil && Date.now() < tile._autoLowUntil ? "low" : "high";
}

// Sound for one camera; any number of cameras can be heard at once.
function startAudio(tile, cam) {
  // The window's own player carries the sound with the picture.
  if (tile._player) {
    KagazPlayer.audioContext();
    tile._player.volume = volumeOf(cam) / 100;
    tile._player.sound = true;
    const b = tile.querySelector(".cam-speaker");
    if (b) { b.innerHTML = SOUND_ICON.on; b.classList.add("on"); b.setAttribute("aria-pressed", "true"); }
    tile.classList.add("sound-on");
    return true;
  }
  // A downloaded clip carries its sound: just turn it up (in step at any speed).
  const fv = tile._playback && tile._playback.kind === "file" ? tile.querySelector("video") : null;
  if (fv) {
    fv.muted = false;
    fv.volume = volumeOf(cam) / 100;
    tile._fileSound = true;
    const b = tile.querySelector(".cam-speaker");
    if (b) { b.innerHTML = SOUND_ICON.on; b.classList.add("on"); b.setAttribute("aria-pressed", "true"); }
    tile.classList.add("sound-on");
    return true;
  }
  if (tile.querySelector("audio")) return true;
  const key = isPlayback() ? (tile._playback && tile._playback.token) : cam.device_id;
  if (!key) return false;

  const a = document.createElement("audio");
  a.autoplay = true;
  a.volume = volumeOf(cam) / 100;
  a.src = `${audioBase(cam)}/audio/${key}.wav?t=${Date.now()}`;
  a.addEventListener("error", () => stopAudio(tile));
  tile.appendChild(a);
  const b = tile.querySelector(".cam-speaker");
  if (b) { b.innerHTML = SOUND_ICON.on; b.classList.add("on"); b.setAttribute("aria-pressed", "true"); }
  tile.classList.add("sound-on");
  return true;
}

function toggleAudio(tile, cam) {
  if (tile.querySelector("audio") || tile._fileSound || (tile._player && tile._player.sound)) { stopAudio(tile); tile._audioWanted = false; }
  else startAudio(tile, cam);
  refreshSoundAll();
}

// The top row's button: sound on every camera shown, or off on all.
function refreshSoundAll() {
  const tiles = [...$("cam-grid").querySelectorAll(".cam-tile:not(.placeholder)")];
  const anyOff = !tiles.length || tiles.some((t) => !t.querySelector("audio") && !t._fileSound && !(t._player && t._player.sound));
  $("cam-sound-all").innerHTML = anyOff ? KagazIcons.label("speaker", "Sound on all") : KagazIcons.label("mute", "Mute all");
}

function cameraById(id) {
  return camStatus.cameras.find((c) => c.device_id === id);
}

const BRAND_NAMES = { tapo: "Tapo", xiaomi: "Xiaomi" };
function brandOf(id) { const c = cameraById(id); return (c && c.brand) || "other"; }
function brandName(b) { return BRAND_NAMES[b] || "Other cameras"; }
// A group's key for "View": the person's groups by index, brand groups by brand.
function viewKey(g) { return g.key === -1 ? "brand:" + g.brand : g.key; }

// The groups to show, in order: the person's own, then one per brand for
// the cameras in none of them; each as { key, brand, name, ids, collapsed }
// (key -1 for a brand's group).
function visibleGroups() {
  let all = layout.groups.map((g, i) => ({ key: i, name: g.name, ids: g.cameras, collapsed: g.collapsed }));
  const brands = [...new Set(camStatus.cameras.map((c) => c.brand || "other"))];
  for (const b of brands) {
    const ids = layout.ungrouped.filter((id) => brandOf(id) === b);
    if (ids.length || rearranging) {
      all.push({ key: -1, brand: b, name: brandName(b), ids, collapsed: (layout.brand_collapsed || []).includes(b) });
    }
  }
  if (viewGroup === null) return all;
  return all.filter((g) => viewKey(g) === viewGroup);
}

function groupList(key) {
  return key === -1 ? layout.ungrouped : layout.groups[key].cameras;
}

// ---- building the grid ----

function buildTile(cam) {
  const tile = document.createElement("div");
  tile.className = "cam-tile";
  tile.dataset.brand = cam.brand || "tapo";
  const name = document.createElement("div");
  name.className = "cam-name";
  name.textContent = camName(cam);
  tile.appendChild(name);
  const quality = document.createElement("select");
  quality.className = "cam-quality";
  quality.setAttribute("aria-label", `Picture quality for ${camName(cam)}`);
  for (const [value, label] of qualityChoices(cam)) {
    const o = document.createElement("option");
    o.value = value;
    o.textContent = label;
    quality.appendChild(o);
  }
  quality.value = qualityOf(cam);
  for (const ev of ["click", "mousedown", "pointerdown"]) quality.addEventListener(ev, (e) => e.stopPropagation());
  quality.addEventListener("change", () => {
    layout.quality = layout.quality || {};
    layout.quality[cam.device_id] = quality.value;
    layout.hd = (layout.hd || []).filter((x) => x !== cam.device_id);
    tile._autoLowUntil = 0;
    saveLayout();
    if (!isPlayback()) mountTile(tile, cam, tile.classList.contains("big"));
    else showQuality(tile, cam);
  });
  // Each camera's own settings: name, group, how its picture is turned, details.
  const more = document.createElement("button");
  more.type = "button";
  more.className = "cam-more";
  more.textContent = "\u22EE";
  more.title = `Settings for ${camName(cam)}`;
  more.setAttribute("aria-label", `Settings for ${camName(cam)}`);
  more.addEventListener("click", (ev) => { ev.stopPropagation(); cameraSettings(cam); });
  tile.appendChild(more);
  // With a mouse, a right click on the picture opens the same settings.
  tile.addEventListener("contextmenu", (ev) => {
    if (rearranging || !window.matchMedia("(pointer: fine)").matches) return;
    ev.preventDefault();
    cameraSettings(cam);
  });
  // Over the picture on the camera's own screen (campage.js): sound,
  // volume, quality and full screen in one bar.
  const ctrl = document.createElement("div");
  ctrl.className = "cam-ctrl";
  const speaker = document.createElement("button");
  speaker.type = "button";
  speaker.className = "cam-speaker";
  speaker.title = "Hear this camera (one at a time)";
  speaker.innerHTML = SOUND_ICON.off;
  speaker.setAttribute("aria-label", `Sound from ${camName(cam)}`);
  speaker.setAttribute("aria-pressed", "false");
  speaker.addEventListener("click", (ev) => {
    ev.stopPropagation();
    toggleAudio(tile, cam);
  });
  ctrl.appendChild(speaker);
  const volume = document.createElement("input");
  volume.type = "range";
  volume.className = "cam-volume";
  volume.min = "0"; volume.max = "100"; volume.step = "1";
  volume.value = String(volumeOf(cam));
  volume.title = `Volume for ${cam.name}`;
  volume.setAttribute("aria-label", `Volume for ${cam.name}`);
  let saveTimer = null;
  volume.addEventListener("input", (ev) => {
    ev.stopPropagation();
    const v = Number(volume.value);
    const a = tile.querySelector("audio");
    if (a) a.volume = v / 100;
    if (tile._player) tile._player.volume = v / 100;
    if (tile._fileSound) { const fv = tile.querySelector("video"); if (fv) fv.volume = v / 100; }
    layout.volume = layout.volume || {};
    layout.volume[cam.device_id] = v;
    clearTimeout(saveTimer);
    saveTimer = setTimeout(saveLayout, 600);
  });
  volume.addEventListener("click", (ev) => ev.stopPropagation());
  volume.addEventListener("mousedown", (ev) => ev.stopPropagation());
  ctrl.appendChild(volume);
  const gap = document.createElement("span");
  gap.className = "cam-ctrl-gap";
  ctrl.append(gap, quality);
  const overlay = document.createElement("div");
  overlay.className = "cam-overlay hidden";
  overlay.innerHTML = '<div class="spinner"></div><button type="button" class="cam-reload" title="Reload this camera">&#x21bb;</button><div class="cam-overlay-text"></div>';
  overlay.querySelector(".cam-reload").addEventListener("click", (ev) => {
    ev.stopPropagation();
    remount(tile, cam);
  });
  // A failed or finished tile: a click anywhere on it reloads (not enlarges).
  overlay.addEventListener("click", (ev) => {
    if (tile.dataset.state !== "lost" && tile.dataset.state !== "ended") return;
    ev.stopPropagation();
    remount(tile, cam);
  });
  tile.appendChild(overlay);
  // Full screen, in HD; a wide picture turns on its side on an upright phone.
  const full = document.createElement("button");
  full.type = "button";
  full.className = "cam-full";
  full.title = "Full screen";
  full.setAttribute("aria-label", "Full screen");
  full.innerHTML = KagazPlayer.ICON.full;
  full.addEventListener("click", (ev) => {
    ev.stopPropagation();
    tile.dataset.shape = (tile._player && tile._player.box.dataset.shape) || "wide";
    if (KagazPlayer.fullscreen(tile) && !tile.classList.contains("big")) setBig(tile, cam, true);
  });
  tile._onfull = (on) => {
    full.innerHTML = on ? KagazPlayer.ICON.unfull : KagazPlayer.ICON.full;
    full.title = on ? "Leave full screen (Esc)" : "Full screen";
  };
  ctrl.appendChild(full);
  tile.appendChild(ctrl);
  // In the list a tap opens the camera's own screen; there, it shows or
  // hides the controls (a pinch or a drag is not a tap).
  tile.addEventListener("click", (ev) => {
    if (ev.target.closest(".cam-reload")) return;
    if (tile._noClick) { tile._noClick = false; return; }
    if (camFocus) tilePeek(tile);
    else openCamera(cam);
  });
  return tile;
}

// The quality list on a tile: what was chosen, and for Auto what plays now.
function showQuality(tile, cam) {
  const q = tile.querySelector(".cam-quality");
  if (!q) return;
  q.value = qualityOf(cam);
  const auto = q.querySelector('option[value="auto"]');
  // Xiaomi's Auto is the camera's own choice: nothing more to say.
  const now = { high: cam.brand === "xiaomi" ? "1080p" : "HD", low: "360p" }[tile._quality] || "";
  if (auto) auto.textContent = qualityOf(cam) === "auto" && now ? `Auto (${now})` : "Auto";
  q.title = qualityOf(cam) === "auto"
    ? "Auto: 360p in a small tile; the best the network carries when enlarged or full screen"
    : "This camera always plays at this size";
}

// Auto on an enlarged tile: when the picture keeps stalling, step down to
// 360p for three minutes, as the vendors' apps do on a slow network.
function autoStall(tile, cam) {
  if (qualityOf(cam) !== "auto" || tile._quality !== "high" || isPlayback()) return;
  const now = Date.now();
  tile._stalls = (tile._stalls || []).filter((t) => now - t < 30000);
  tile._stalls.push(now);
  if (tile._stalls.length >= 3) {
    tile._stalls = [];
    tile._autoLowUntil = now + 180000;
    mountTile(tile, cam, tile.classList.contains("big"));
  }
}

// A camera's own settings, in one dialog.
async function cameraSettings(cam) {
  const id = cam.device_id;
  const brand = brandName(cam.brand || "tapo");
  const saved = await KagazAsk.ask((dlg, finish) => {
    const form = document.createElement("form");
    form.method = "dialog";
    form.className = "cam-settings-form";
    const title = document.createElement("p");
    title.className = "ask-title";
    title.textContent = camName(cam);
    form.appendChild(title);
    const field = (label, control) => {
      const l = document.createElement("label");
      l.className = "ask-field";
      l.textContent = label;
      l.appendChild(control);
      form.appendChild(l);
      return control;
    };
    const name = document.createElement("input");
    name.type = "text";
    name.value = (layout.names && layout.names[id]) || "";
    name.placeholder = cam.name;
    name.autocomplete = "off";
    field("Name in Kagaz", name);
    const group = document.createElement("select");
    const here = layout.groups.findIndex((g) => g.cameras.includes(id));
    for (const [key, label] of [...layout.groups.map((g, i) => [String(i), g.name]), ["-1", `No group (with the other ${brand} cameras)`], ["new", "New group…"]]) {
      const o = document.createElement("option");
      o.value = key;
      o.textContent = label;
      o.selected = key === String(here);
      group.appendChild(o);
    }
    field("Group", group);
    const turnRow = document.createElement("div");
    turnRow.className = "turn-row";
    turnRow.setAttribute("role", "radiogroup");
    turnRow.setAttribute("aria-label", "Turn the picture");
    let turn = turnOf(cam);
    const turnButtons = [0, 90, 180, 270].map((deg) => {
      const b = document.createElement("button");
      b.type = "button";
      b.textContent = `${deg}\u00B0`;
      b.setAttribute("role", "radio");
      b.addEventListener("click", () => { turn = deg; mark(); });
      turnRow.appendChild(b);
      return [deg, b];
    });
    const mark = () => turnButtons.forEach(([deg, b]) => { b.classList.toggle("accent", deg === turn); b.setAttribute("aria-checked", String(deg === turn)); });
    mark();
    const tl = document.createElement("p");
    tl.className = "ask-field";
    tl.textContent = "Turn the picture (clockwise)";
    form.append(tl, turnRow);
    const mirrorLabel = document.createElement("label");
    mirrorLabel.className = "check-row";
    const mirror = document.createElement("input");
    mirror.type = "checkbox";
    mirror.checked = mirroredOf(cam);
    mirrorLabel.append(mirror, document.createTextNode(" Mirror the picture"));
    form.appendChild(mirrorLabel);
    const details = document.createElement("details");
    const sum = document.createElement("summary");
    sum.textContent = "Details";
    const how = cam.brand === "xiaomi"
      ? (cam.local_address ? "Straight from the camera on this network (keys from Xiaomi)" : "Not found on this network: Xiaomi cameras play only on the same network")
      : (cam.local_address ? "Straight from the camera on this network" : "Through TP-Link's cloud relay");
    const rows = [["Brand", brand], ["Model", cam.model], ["Its own name", cam.name], ["Address on this network", cam.local_address || "not found"], ["Plays", how], ["ID", id.replace(/^xiaomi:/, "")]];
    const dl = document.createElement("dl");
    dl.className = "cam-details";
    for (const [k, v] of rows) {
      const dt = document.createElement("dt");
      dt.textContent = k;
      const dd = document.createElement("dd");
      dd.textContent = v || "—";
      dl.append(dt, dd);
    }
    details.append(sum, dl);
    form.appendChild(details);
    const actions = document.createElement("div");
    actions.className = "actions";
    const cancel = document.createElement("button");
    cancel.type = "button";
    cancel.textContent = "Cancel";
    cancel.addEventListener("click", () => finish(null));
    const save = document.createElement("button");
    save.type = "submit";
    save.className = "accent";
    save.textContent = "Save";
    actions.append(cancel, save);
    form.appendChild(actions);
    dlg.appendChild(form);
    form.addEventListener("submit", (e) => {
      e.preventDefault();
      finish({ name: name.value.trim(), group: group.value, turn, mirror: mirror.checked });
    });
    setTimeout(() => name.focus(), 0);
  });
  if (!saved) return;
  layout.names = layout.names || {};
  if (saved.name && saved.name !== cam.name) layout.names[id] = saved.name; else delete layout.names[id];
  layout.turn = layout.turn || {};
  if (saved.turn) layout.turn[id] = saved.turn; else delete layout.turn[id];
  layout.mirror = (layout.mirror || []).filter((x) => x !== id);
  if (saved.mirror) layout.mirror.push(id);
  let to = saved.group;
  if (to === "new") {
    const n = await KagazAsk.name("Name the new group", "", "Create group");
    if (n) { layout.groups.push({ name: n, cameras: [], collapsed: false }); to = String(layout.groups.length - 1); }
    else to = null;
  }
  if (to !== null) {
    const here = layout.groups.findIndex((g) => g.cameras.includes(id));
    if (Number(to) !== here) moveCamera(id, Number(to), null);
  }
  await saveLayout();
  renderCameraGrid();
}

// Enlarge a tile to the full width (HD), or bring it back (its own quality).
function setBig(tile, cam, big) {
  const cell = tile.closest(".cam-cell");
  if (!cell) return;
  cell.classList.toggle("big", big);
  tile.classList.toggle("big", big);
  const size = tile.querySelector(".cam-size");
  if (size) { size.innerHTML = big ? "&#x2921;" : "&#x2922;"; size.title = big ? "Back to the grid (Esc)" : "Enlarge"; }
  if (!isPlayback()) mountTile(tile, cam, big);
  if (big) cell.scrollIntoView({ block: "nearest", behavior: "smooth" });
}

// Esc leaves a camera's own screen (full screen, a menu or a question first).
document.addEventListener("keydown", (ev) => {
  if (ev.key !== "Escape" || !camFocus || currentView !== "cameras") return;
  if (document.querySelector("dialog[open], .cp-menu, .kz-full") || !$("cam-settings").classList.contains("hidden")) return;
  closeCamera();
});

function remount(tile, cam) {
  const big = tile.classList.contains("big");
  if (isPlayback()) {
    const from = tileNow(tile) ?? chosenTime();
    tile._retries = 0;
    if (from !== null) mountPlayback(tile, cam, from);
    else setState(tile, "lost", "pick a date first");
  } else {
    tile._retries = 0;
    mountTile(tile, cam, big);
  }
}

function buildCell(cam) {
  const cell = document.createElement("div");
  cell.className = "cam-cell";
  cell.dataset.id = cam.device_id;
  const tile = buildTile(cam);
  cell.appendChild(tile);
  if (isPlayback()) cell.appendChild(buildTimeline(cam, tile));
  return cell;
}

function buildPlaceholder(cam) {
  const cell = document.createElement("div");
  cell.className = "cam-cell";
  cell.dataset.id = cam.device_id;
  const tile = document.createElement("div");
  tile.className = "cam-tile placeholder";
  tile.textContent = cam.name;
  tile.draggable = true;
  tile.addEventListener("dragstart", (ev) => {
    ev.dataTransfer.setData("text/plain", cam.device_id);
    ev.dataTransfer.effectAllowed = "move";
    tile.classList.add("dragging");
  });
  tile.addEventListener("dragend", () => tile.classList.remove("dragging"));
  cell.appendChild(tile);
  // Dragging needs a mouse; this works with a finger and the keyboard too.
  const move = document.createElement("select");
  move.className = "cam-move";
  move.setAttribute("aria-label", `Group for ${cam.name}`);
  const here = layout.groups.findIndex((g) => g.cameras.includes(cam.device_id));
  for (const [key, name] of [...layout.groups.map((g, i) => [i, g.name]), [-1, `${brandName(cam.brand)} (no group)`]]) {
    const o = document.createElement("option");
    o.value = String(key);
    o.textContent = name;
    o.selected = key === here;
    move.appendChild(o);
  }
  move.addEventListener("change", () => {
    moveCamera(cam.device_id, Number(move.value), null);
    saveLayout();
    renderCameraGrid();
  });
  cell.appendChild(move);
  return cell;
}

function draggingGroup() { return !!document.querySelector(".cam-group.dragging"); }
function clearDropMarks() {
  document.querySelectorAll(".cam-group.drop-before, .cam-group.drop-after").forEach((b) => b.classList.remove("drop-before", "drop-after"));
}

// Where a camera dragged over `inner` would be inserted: the cell it goes
// before (null = at the end) and the place for the vertical marker, in the
// grid's own coordinates.
function dropPosition(inner, x, y) {
  const base = inner.getBoundingClientRect();
  const cells = [...inner.querySelectorAll(".cam-cell")].filter((c) => !c.querySelector(".dragging"));
  if (!cells.length) return { beforeId: null, x: 0, top: 0, height: base.height };
  // Cells on the row under the cursor; otherwise the nearest row.
  let row = cells.filter((c) => { const r = c.getBoundingClientRect(); return y >= r.top && y <= r.bottom; });
  if (!row.length) {
    const last = cells[cells.length - 1].getBoundingClientRect();
    if (y > last.bottom) row = cells.filter((c) => c.getBoundingClientRect().top === last.top);
    else {
      const first = cells[0].getBoundingClientRect();
      row = cells.filter((c) => c.getBoundingClientRect().top === first.top);
    }
  }
  for (const c of row) {
    const r = c.getBoundingClientRect();
    if (x < r.left + r.width / 2) {
      return { beforeId: c.dataset.id, x: r.left - base.left - 4, top: r.top - base.top, height: r.height };
    }
  }
  const last = row[row.length - 1];
  const r = last.getBoundingClientRect();
  const next = cells[cells.indexOf(last) + 1];
  return { beforeId: next ? next.dataset.id : null, x: r.right - base.left, top: r.top - base.top, height: r.height };
}

function moveCamera(id, toKey, beforeId) {
  for (const g of layout.groups) g.cameras = g.cameras.filter((x) => x !== id);
  layout.ungrouped = layout.ungrouped.filter((x) => x !== id);
  const list = groupList(toKey);
  const at = beforeId ? list.indexOf(beforeId) : -1;
  if (at >= 0) list.splice(at, 0, id); else list.push(id);
}

// A group's own playback row: pause, a bar for its cameras, speed.
function buildGroupControls(box) {
  const row = document.createElement("div");
  row.className = "grp-controls";
  row.innerHTML = '<button type="button" class="grp-pause" title="Pause or resume this group" aria-label="Pause">' + KagazIcons.svg("pause") + '</button>'
    + '<div class="grp-tl" title="This group: recordings and detections. Click or drag to move its cameras together; scroll to zoom"></div>'
    + '<span class="grp-at muted">—</span>'
    + '<input type="range" class="grp-speed" aria-label="Speed for this group" min="-2" max="3" step="0.05" value="0" title="Speed for this group">'
    + '<span class="grp-speed-label">1x</span>';
  row.querySelector(".grp-pause").addEventListener("click", () => togglePause(cellsOf(box)));
  const sl = row.querySelector(".grp-speed");
  sl.addEventListener("input", () => { row.querySelector(".grp-speed-label").textContent = speedText(sliderSpeed(sl.value)); });
  sl.addEventListener("change", () => speedCells(cellsOf(box), sliderSpeed(sl.value)));
  box._tl = makeTimeline(row.querySelector(".grp-tl"), {
    dayStart: () => seekDayStart(),
    spans: () => tlSpans(cellIds(box)),
    detections: () => tlDetections(cellIds(box)),
    dataKey: () => tlKey(cellIds(box)),
    bands: () => tlBands(cellIds(box)),
    marks: () => tlMarks(cellIds(box)),
    cursor: () => cellsNow(cellsOf(box)),
    onSeek: (t) => {
      const first = cellsOf(box).map((c) => c.querySelector(".cam-tile")).find((x) => x._sync);
      startSynced(cellsOf(box), t, first ? first._sync.speed : speedValue());
    },
    clock: (t) => clockText(t),
  });
  return row;
}

// Redraw a group's bar and say where its cameras are.
function drawGroupBar(box) {
  if (!box._tl) return;
  box._tl.draw();
  const at = cellsNow(cellsOf(box));
  const label = box.querySelector(".grp-at");
  if (label) label.textContent = at === null ? "—" : clockText(Math.floor(at));
}

function buildGroup(g) {
  const box = document.createElement("div");
  box.className = "cam-group" + (g.collapsed ? " collapsed" : "");
  box.dataset.key = g.key;
  const head = document.createElement("div");
  head.className = "cam-group-head";
  if (rearranging && g.key !== -1) {
    head.draggable = true;
    head.title = "Drag to move this group above or below another";
    head.addEventListener("dragstart", (ev) => {
      ev.dataTransfer.setData("text/plain", "group:" + g.key);
      ev.dataTransfer.effectAllowed = "move";
      box.classList.add("dragging");
    });
    head.addEventListener("dragend", () => {
      box.classList.remove("dragging");
      clearDropMarks();
    });
  }
  const collapse = document.createElement("button");
  collapse.className = "collapse";
  collapse.type = "button";
  collapse.textContent = g.collapsed ? "▸" : "▾";
  collapse.title = g.collapsed ? "Show this group" : "Hide this group";
  collapse.addEventListener("click", () => {
    if (g.key === -1) {
      const c = layout.brand_collapsed || [];
      layout.brand_collapsed = c.includes(g.brand) ? c.filter((b) => b !== g.brand) : [...c, g.brand];
    } else layout.groups[g.key].collapsed = !layout.groups[g.key].collapsed;
    saveLayout();
    renderCameraGrid();
  });
  head.appendChild(collapse);
  const title = document.createElement("span");
  title.textContent = `${g.name} (${g.ids.length})`;
  head.appendChild(title);
  const tools = document.createElement("div");
  tools.className = "cam-group-tools";
  const small = (text, titleText, onClick) => {
    const b = document.createElement("button");
    b.type = "button"; b.className = "small"; b.textContent = text; b.title = titleText; b.setAttribute("aria-label", titleText);
    b.addEventListener("click", onClick);
    tools.appendChild(b);
  };
  if (rearranging) {
    if (g.key !== -1) {
      if (g.key > 0) small("\u2191", `Move ${g.name} up`, () => {
        const [moved] = layout.groups.splice(g.key, 1);
        layout.groups.splice(g.key - 1, 0, moved);
        saveLayout();
        renderCameraGrid();
      });
      small("Rename", "Rename this group", async () => {
        const name = await KagazAsk.name("Group name", g.name, "Rename group");
        if (name) { layout.groups[g.key].name = name; saveLayout(); renderCameraGrid(); }
      });
      small("Remove", "Remove the group; its cameras go back to their brand's group", () => {
        layout.ungrouped.push(...layout.groups[g.key].cameras);
        layout.groups.splice(g.key, 1);
        if (viewGroup === g.key) viewGroup = null;
        saveLayout(); renderCameraGrid();
      });
    }
  } else {
    if (viewGroup === null && visibleGroups().length > 1) {
      small("View", "Show only this group", () => { viewGroup = viewKey(g); renderCameraGrid(); });
    }
    if (isPlayback()) {
      small("Play group", "Play every camera in this group from the chosen time", () => playGroup(box));
    }
  }
  head.appendChild(tools);
  box.appendChild(head);
  if (isPlayback() && !rearranging) box.appendChild(buildGroupControls(box));
  const inner = document.createElement("div");
  inner.className = "cam-grid-inner";
  if (rearranging) {
    // A dragged group lands above or below this group (by cursor half).
    box.addEventListener("dragover", (ev) => {
      if (!draggingGroup() || g.key === -1) return;
      ev.preventDefault();
      ev.dataTransfer.dropEffect = "move";
      const r = box.getBoundingClientRect();
      const after = ev.clientY > r.top + r.height / 2;
      clearDropMarks();
      box.classList.add(after ? "drop-after" : "drop-before");
    });
    box.addEventListener("drop", (ev) => {
      const data = ev.dataTransfer.getData("text/plain");
      if (!data.startsWith("group:")) return;
      ev.preventDefault();
      ev.stopPropagation();
      const from = Number(data.slice(6));
      const after = box.classList.contains("drop-after");
      clearDropMarks();
      if (g.key === -1 || from === g.key) return;
      const [moved] = layout.groups.splice(from, 1);
      const to = g.key > from ? g.key - 1 : g.key;
      layout.groups.splice(after ? to + 1 : to, 0, moved);
      saveLayout();
      renderCameraGrid();
    });
    // A dragged camera: show where it will land, then put it there.
    const line = document.createElement("div");
    line.className = "drop-line hidden";
    inner.appendChild(line);
    inner.addEventListener("dragover", (ev) => {
      if (draggingGroup()) return;
      ev.preventDefault();
      ev.dataTransfer.dropEffect = "move";
      inner.classList.add("drop-target");
      const at = dropPosition(inner, ev.clientX, ev.clientY);
      inner._beforeId = at.beforeId;
      line.classList.remove("hidden");
      line.style.left = `${at.x}px`;
      line.style.top = `${at.top}px`;
      line.style.height = `${at.height}px`;
    });
    inner.addEventListener("dragleave", (ev) => {
      if (ev.relatedTarget && inner.contains(ev.relatedTarget)) return;
      inner.classList.remove("drop-target");
      line.classList.add("hidden");
    });
    inner.addEventListener("drop", (ev) => {
      const id = ev.dataTransfer.getData("text/plain");
      if (!id || id.startsWith("group:")) return;
      ev.preventDefault();
      ev.stopPropagation();
      inner.classList.remove("drop-target");
      line.classList.add("hidden");
      moveCamera(id, g.key, inner._beforeId || null);
      saveLayout();
      renderCameraGrid();
    });
  }
  for (const id of g.ids) {
    const cam = cameraById(id);
    if (!cam) continue;
    inner.appendChild(rearranging ? buildPlaceholder(cam) : buildCell(cam));
  }
  box.appendChild(inner);
  return box;
}

async function renderCameraGrid() {
  const grid = $("cam-grid");
  grid.style.setProperty("--cols", $("cam-layout").value);
  if (!isPlayback() && !rearranging && !["ts", "builtin"].includes($("cam-mode").value)) {
    try {
      await loadPlayer(camStatus.player_script);
    } catch (e) {
      $("cam-message").textContent = e.message;
      return;
    }
  }
  grid.querySelectorAll(".cam-tile").forEach(teardownTile);
  grid.innerHTML = "";
  const focus = camFocus && !rearranging ? cameraById(camFocus.id) : null;
  if (camFocus && !focus) { camFocus = null; KagazNav.pop("cam-page"); }
  $("cameras").classList.toggle("cam-page-open", !!focus);
  grid.classList.toggle("cam-focus", !!focus);
  grid.classList.toggle("cam-past", isPlayback());
  $("cam-rearrange-bar").classList.toggle("hidden", !rearranging);
  $("cam-viewing").classList.toggle("hidden", viewGroup === null || !!focus);
  $("pb-controls").classList.toggle("hidden", !isPlayback() || !!focus);
  if (!isPlayback()) { pbMaster = null; updateSeekBar(); allTiles().forEach((t) => { t._sync = null; }); }
  camToolsShown();
  if (!camStatus.cameras.length && !rearranging) {
    const empty = document.createElement("div");
    empty.className = "empty-state";
    empty.innerHTML = "<p><strong>No cameras on your accounts yet</strong></p><p class=\"muted\">Add them in the Tapo or Mi Home app, then press Reload.</p>";
    const reload = document.createElement("button");
    reload.type = "button";
    reload.textContent = "Reload";
    reload.addEventListener("click", () => refreshCameras());
    empty.appendChild(reload);
    grid.appendChild(empty);
    return;
  }
  if (focus) grid.appendChild(buildCameraPage(focus));
  else for (const g of visibleGroups()) grid.appendChild(buildGroup(g));
  if (!rearranging) {
    if (isPlayback()) {
      await preparePlayback();
      if (focus && camFocus && camFocus.id === focus.device_id && cpRoot()) cpStartPlayback();
    } else {
      grid.querySelectorAll(".cam-cell").forEach((cell) => {
        const tile = cell.querySelector(".cam-tile");
        mountTile(tile, cameraById(cell.dataset.id), !!focus);
      });
    }
  }
  $("cam-state").textContent = `${camStatus.cameras.length} cameras`;
  refreshSoundAll();
}

// ---- playback ----

// The speed slider is logarithmic: -2 → 0.25x, 0 → 1x, 3 → 8x.
function speedValue() {
  const v = Math.pow(2, Number($("pb-speed").value));
  return Math.round(v * 20) / 20;
}
function speedText(v) {
  return (v >= 1 ? v.toFixed(v % 1 ? 1 : 0) : v.toFixed(2).replace(/0+$/, "")) + "x";
}

// What a camera's bar shows: its recordings (event recordings marked) and
// what it detected that day.
function tlSpans(ids) {
  return ids.flatMap((id) => (pbClips[id] ? pbClips[id].clips.map((c) => ({ start: c.start, end: c.end, event: c.video_type === 2 })) : []));
}
function tlDetections(ids) {
  return ids.flatMap((id) => {
    const list = pbClips[id];
    if (!list || !list.detections) return [];
    const name = ids.length > 1 ? (cameraById(id)?.name || "") : "";
    return list.detections.map((d) => ({ ...d, camera: name }));
  });
}
function tlKey(ids) {
  return ids.map((id) => {
    const l = pbClips[id];
    return l ? l.date + l.clips.length + ":" + (l.corrections || []).map((c) => c.from + "+" + c.offset).join(";") : "-";
  }).join(",");
}

// "+1 h 15 min", "-40 s": how far a camera's clock was off.
function offsetText(sec) {
  const sign = sec < 0 ? "-" : "+";
  const a = Math.abs(sec);
  const h = Math.floor(a / 3600), m = Math.floor((a % 3600) / 60), s = a % 60;
  return sign + [h ? `${h} h` : "", m ? `${m} min` : "", s || (!h && !m) ? `${s} s` : ""].filter(Boolean).join(" ");
}

const isSet = (v) => v !== null && v !== undefined;

// Where a camera restarted, and the stretches after it whose times may be
// wrong (striped) or were corrected (tinted).
function tlBands(ids) {
  return ids.flatMap((id) => {
    const l = pbClips[id];
    if (!l) return [];
    const who = ids.length > 1 ? (cameraById(id)?.name || "") + ": " : "";
    const out = [];
    for (const r of l.restarts || []) {
      if (isSet(r.offset) || isSet(r.corrected_at) || r.unsure_until <= r.resumed) continue;
      out.push({ start: r.resumed, end: r.unsure_until, kind: "unsure",
        title: `${who}the camera restarted at ${clockText(r.stopped)} without setting its clock from the internet: times from here to ${clockText(r.unsure_until)} may be wrong. Correct them with Clock… under the camera.` });
    }
    for (const c of l.corrections || []) {
      out.push({ start: c.from, end: c.until, kind: "fixed",
        title: `${who}times corrected by ${offsetText(c.offset)}` + (c.note ? ` (${c.note})` : "") + (c.source === "watcher" ? ", measured by the clock watcher" : "") });
    }
    return out;
  });
}
function tlMarks(ids) {
  return ids.flatMap((id) => (pbClips[id]?.restarts || []).map((r) => {
    const who = ids.length > 1 ? (cameraById(id)?.name || "") + ": " : "";
    return { at: r.stopped, title: `${who}camera restarted at ${clockText(r.stopped)}, recording again at ${clockText(r.resumed)}`
      + (isSet(r.corrected_at) ? `; it set its clock from the internet at ${clockText(r.corrected_at)}` : "; it did not set its clock from the internet that day") };
  }));
}

// The note a tile shows while its moment is in such a stretch.
function clockNoteAt(id, at) {
  const l = pbClips[id];
  if (!l || at === null) return null;
  const c = (l.corrections || []).find((x) => x.from <= at && at < x.until);
  if (c) return { text: `clock corrected ${offsetText(c.offset)}`, fixed: true };
  const r = (l.restarts || []).find((x) => !isSet(x.offset) && !isSet(x.corrected_at) && x.resumed <= at && at < x.unsure_until);
  if (r) return { text: `clock unsure: camera restarted at ${clockText(r.stopped)}`, fixed: false };
  return null;
}
const cellIds = (root) => cellsOf(root).map((c) => c.dataset.id);

// The top bar: every camera shown.
let topAt = null;
const topTimeline = makeTimeline($("pb-seek"), {
  dayStart: () => seekDayStart(),
  spans: () => tlSpans(cellIds($("cam-grid"))),
  detections: () => tlDetections(cellIds($("cam-grid"))),
  dataKey: () => tlKey(cellIds($("cam-grid"))),
  bands: () => tlBands(cellIds($("cam-grid"))),
  marks: () => tlMarks(cellIds($("cam-grid"))),
  cursor: () => topAt,
  onSeek: (t) => seekAll(t),
  clock: (t) => clockText(t),
});
function fillSeekBar() { topTimeline.draw(); }

// The start of the day picked, on the cameras' clock.
function seekDayStart() {
  const d = $("pb-date").value;
  if (!d) return null;
  const [y, m, dd] = d.split("-").map(Number);
  return Date.UTC(y, m - 1, dd) / 1000 - pbOffset * 60;
}

function updateSeekBar(at) {
  topAt = at === undefined ? null : at;
  $("pb-seek-at").textContent = topAt === null ? "—" : clockText(Math.floor(topAt));
  topTimeline.draw();
}

// ---- playback clocks ----
// A clock carries a moment of the day forward at a speed. Every playing
// camera follows one: the whole grid's, its group's, or its own. A new
// clock waits until all its cameras have their first picture (or 15 s),
// so they start from the same instant; it can be paused and resumed.
let pbMaster = null; // the clock the top bar shows (set by Play all / the top bar)

function newClock(at, speed) {
  return { at, wall: Date.now(), speed, running: false, since: Date.now(), paused: false, pausedSince: 0 };
}
function clockNow(c) {
  if (!c) return null;
  if (!c.running || c.paused) return c.at;
  return c.at + ((Date.now() - c.wall) / 1000) * c.speed;
}
function runClock(c) { if (!c.running) { c.running = true; c.wall = Date.now(); } }
function masterNow() { return clockNow(pbMaster); }
function allTiles() { return [...$("cam-grid").querySelectorAll(".cam-tile:not(.placeholder)")]; }
function tilesOn(c) { return allTiles().filter((t) => t._sync === c); }
function cellsOf(root) { return [...root.querySelectorAll(".cam-cell")]; }
function camOf(tile) { return cameraById(tile.closest(".cam-cell").dataset.id); }

// Put these cameras on one new clock at `at` and start them together.
function startSynced(cells, at, speed) {
  const c = newClock(Math.floor(at), speed ?? speedValue());
  for (const cell of cells) {
    const tile = cell.querySelector(".cam-tile");
    tile._sync = c;
    tile._behind = 0;
    tile._frozen = false;
    mountPlayback(tile, cameraById(cell.dataset.id), c.at);
  }
  refreshPlaybackControls();
  return c;
}

// Move every visible camera to `at`, together, on the grid's clock.
function seekAll(at) {
  setPickerTime(clock24(at));
  pbMaster = startSynced(cellsOf($("cam-grid")), at, speedValue());
  updateSeekBar(at);
}

// The clocks these cameras follow; a clock shared with cameras outside the
// set is split off first (same moment, same speed), so only these change.
function ownClocks(cells) {
  const tiles = cells.map((c) => c.querySelector(".cam-tile")).filter((t) => t._sync);
  const clocks = new Set();
  for (const c of new Set(tiles.map((t) => t._sync))) {
    const inside = tiles.filter((t) => t._sync === c);
    if (tilesOn(c).length === inside.length) { clocks.add(c); continue; }
    const split = { ...c, at: clockNow(c), wall: Date.now() };
    inside.forEach((t) => { t._sync = split; });
    clocks.add(split);
  }
  return [...clocks];
}

function pauseClock(c) {
  if (c.paused) return;
  c.at = clockNow(c);
  c.paused = true;
  c.pausedSince = Date.now();
  for (const t of tilesOn(c)) {
    const v = t.querySelector("video");
    if (v && !v.paused) { try { v.pause(); } catch (_) {} }
    t._held = true;
    stopAudio(t);
  }
}
function resumeClock(c) {
  if (!c.paused) return;
  c.paused = false;
  const frozen = tilesOn(c).filter((t) => t._frozen);
  if (frozen.length) {
    // Their connections were let go during a long pause: fetch again, start together.
    c.running = false;
    c.since = Date.now();
    frozen.forEach((t) => { t._frozen = false; mountPlayback(t, camOf(t), c.at); });
  } else {
    c.wall = Date.now();
  }
}
function pauseCells(cells) { ownClocks(cells).forEach(pauseClock); refreshPlaybackControls(); }
function resumeCells(cells) { ownClocks(cells).forEach(resumeClock); refreshPlaybackControls(); }
function cellsPaused(cells) {
  const tiles = cells.map((c) => c.querySelector(".cam-tile")).filter((t) => t._sync);
  return tiles.length > 0 && tiles.every((t) => t._sync.paused);
}
function togglePause(cells) { if (cellsPaused(cells)) resumeCells(cells); else pauseCells(cells); }

// The moment these cameras are at (the first one that has a clock).
function cellsNow(cells) {
  for (const cell of cells) {
    const t = tileNow(cell.querySelector(".cam-tile"));
    if (t !== null) return t;
  }
  return null;
}

// A new speed for these cameras: they restart together from where they are.
function speedCells(cells, speed) {
  const at = cellsNow(cells);
  if (at === null) return;
  const c = startSynced(cells, at, speed);
  if (cells.length === cellsOf($("cam-grid")).length) pbMaster = c;
}

// Let a long-paused camera's connection go, keeping its last frame.
function freezeTile(tile) {
  if (tile._watch) { clearInterval(tile._watch); tile._watch = null; }
  if (tile._playback) {
    const pb = tile._playback; tile._playback = null;
    invoke("playback_stop", { token: pb.token, stream: pb.stream }).catch(() => {});
  }
  if (tile._watchHandle) {
    const id = tile._watchHandle.id;
    tile._watchHandle = null;
    invoke("media_unwatch", { id }).catch(() => {});
  }
  if (tile._player) tile._player.freeze();
  tile._frozen = true;
}

// Four times a second: keep every camera on its clock.
setInterval(() => {
  if (!isPlayback()) return;
  const tiles = allTiles().filter((t) => t._sync);
  for (const c of new Set(tiles.map((t) => t._sync))) {
    const mine = tiles.filter((t) => t._sync === c);
    if (c.paused) {
      for (const t of mine) {
        const v = tileVideo(t);
        if (v && !v.paused) { try { v.pause(); } catch (_) {} }
        t._held = true;
      }
      if (Date.now() - c.pausedSince > 20000) mine.forEach((t) => { if (t._playback && t._playback.kind !== "file") freezeTile(t); });
      continue;
    }
    if (!c.running) {
      // Start when each camera has its first picture, is in a gap, or has failed.
      const waiting = mine.filter((t) => !(t._held || t._gap || t.dataset.state === "lost" || t._paused));
      if (waiting.length === 0 || Date.now() - c.since > 15000) runClock(c);
      else continue;
    }
    const m = clockNow(c);
    // The limits are in seconds of footage, so they scale with the speed:
    // at 5x half a second of real time is 2.5 seconds of footage.
    const sp = c.speed || 1;
    for (const tile of mine) {
      const v = tileVideo(tile);
      const pb = tile._playback;
      if (!v || !pb || !pb.firstFrame || tile._gap) continue;
      if (pb.kind === "file") {
        // Exact position; a jump fixes any drift at once (no re-fetch).
        if (v.playbackRate !== sp) v.playbackRate = sp;
        const fd = pb.clipStart + v.currentTime - m;
        if (Math.abs(fd) > Math.max(1, 0.5 * sp) && !v.seeking) {
          const target = m - pb.clipStart;
          if (target >= 0 && m < pb.clipEnd) v.currentTime = target;
        }
        if (tile._held || v.paused) {
          tile._held = false;
          v.play().catch(() => {});
          if (tile.dataset.state === "gap") setState(tile, "live", "");
        }
        continue;
      }
      const diff = pb.from + v.currentTime * pb.speed - m;
      if (diff > 0.6 * sp) {
        // Ahead: wait for the clock.
        if (!v.paused) { try { v.pause(); } catch (_) {} }
        tile._held = true;
        tile._behind = 0;
      } else if (tile._held && diff <= 0.15 * sp) {
        tile._held = false;
        v.play().catch(() => {});
        if (tile.dataset.state === "gap") setState(tile, "live", "");
      } else if (diff < -2.5 * sp && !tile._held) {
        // Behind (a slow start or a stall): fetch again a little ahead and wait there.
        tile._behind = (tile._behind || 0) + 1;
        if (tile._behind >= 8) {
          tile._behind = 0;
          const lead = Math.min(20, (tile._delay || 6) + 2) * sp;
          mountPlayback(tile, camOf(tile), m + lead);
        }
      } else {
        tile._behind = 0;
      }
    }
  }
}, 250);

// Once a second: move the cursors, and hold or resume each camera by its
// clock against its recording spans.
setInterval(() => {
  if (!isPlayback()) return;
  const top = pbMaster && tilesOn(pbMaster).length ? masterNow() : cellsNow(cellsOf($("cam-grid")));
  if (top !== null) updateSeekBar(top);
  document.querySelectorAll(".cam-group").forEach((box) => drawGroupBar(box));
  refreshPlaybackControls();
  $("cam-grid").querySelectorAll(".cam-cell").forEach((cell) => {
    const tile = cell.querySelector(".cam-tile");
    const clock = tileNow(tile);
    if (clock === null) return;
    const cam = cameraById(cell.dataset.id);
    updatePosition(cell, cam, clock);
    const list = pbClips[cell.dataset.id];
    if (!list || list.date !== $("pb-date").value || tile._paused || tile.dataset.state === "lost") return;
    if (tile._sync && tile._sync.paused) return;
    if (clock < list.day_start || clock >= list.day_start + 86400) return;
    const running = tile._sync && tile._sync.running;
    // A head start in seconds of footage: real seconds times the speed.
    const lead = Math.min(20, (tile._delay || 6) + 2) * (tile._sync ? tile._sync.speed : 1);
    const span = spanAt(cam.device_id, clock);
    if (!span) {
      // A recording already fetched ahead for the end of this gap: keep it, keep the veil.
      const pending = tile._prefetching || (tile._playback && tile._playback.from > clock);
      if (!pending && !tile._gap) enterGap(tile, cam, clock);
      gapText(tile, cam, clock);
      // Fetch the next recording from its exact start a little before the
      // clock gets there, and hold it until then.
      const next = nextSpan(cam.device_id, clock);
      if (running && next && clock >= next.start - lead && !pending) {
        tile._prefetching = true;
        mountPlayback(tile, cam, next.start).finally(() => { tile._prefetching = false; });
      }
    } else if (tile._gap || (tile._ended && clock < span.end - 2)) {
      mountPlayback(tile, cam, running ? Math.min(span.end - 1, clock + lead) : clock);
    }
  });
}, 1000);

// The top row's speed and pause: every camera, together.
$("pb-speed").addEventListener("input", () => { $("pb-speed-label").textContent = speedText(speedValue()); });
$("pb-speed").addEventListener("change", () => speedCells(cellsOf($("cam-grid")), speedValue()));
$("pb-pause").addEventListener("click", () => togglePause(cellsOf($("cam-grid"))));

// Speed sliders run from 0.25x to 8x on a log scale.
function sliderSpeed(v) { return Math.round(Math.pow(2, Number(v)) * 20) / 20; }
function speedSlider(speed) { return String(Math.log2(speed || 1)); }

// Pause buttons and speed sliders say what their cameras are doing.
function refreshPlaybackControls() {
  const gp = $("pb-pause");
  if (gp) gp.innerHTML = cellsPaused(cellsOf($("cam-grid"))) ? KagazIcons.label("play", "Resume all") : KagazIcons.label("pause", "Pause all");
  document.querySelectorAll(".cam-group").forEach((box) => {
    const b = box.querySelector(".grp-pause");
    if (b) { const p = cellsPaused(cellsOf(box)); b.innerHTML = KagazIcons.svg(p ? "play" : "pause"); b.setAttribute("aria-label", p ? "Resume" : "Pause"); }
    const sl = box.querySelector(".grp-speed");
    const first = cellsOf(box).map((c) => c.querySelector(".cam-tile")).find((t) => t._sync);
    if (sl && first && document.activeElement !== sl) {
      sl.value = speedSlider(first._sync.speed);
      box.querySelector(".grp-speed-label").textContent = speedText(first._sync.speed);
    }
  });
  allTiles().forEach((tile) => {
    const cell = tile.closest(".cam-cell");
    const b = cell.querySelector(".tile-pause");
    if (b) { const p = !!(tile._sync && tile._sync.paused); b.innerHTML = KagazIcons.svg(p ? "play" : "pause"); b.setAttribute("aria-label", p ? "Resume" : "Pause"); }
    const sl = cell.querySelector(".tile-speed");
    if (sl && tile._sync && document.activeElement !== sl) {
      sl.value = speedSlider(tile._sync.speed);
      cell.querySelector(".tile-speed-label").textContent = speedText(tile._sync.speed);
    }
  });
}

// The gear menu.
// The ⚙ menu: Back, Escape or a click elsewhere closes it.
function camMenu(open) {
  const was = !$("cam-settings").classList.contains("hidden");
  if (open === was) return;
  $("cam-settings").classList.toggle("hidden", !open);
  $("cam-gear").setAttribute("aria-expanded", String(open));
  if (open) KagazNav.push("cam-menu", () => camMenu(false));
  else KagazNav.pop("cam-menu");
}
$("cam-gear").addEventListener("click", (ev) => { ev.stopPropagation(); camMenu($("cam-settings").classList.contains("hidden")); });
document.addEventListener("click", (ev) => { if (!ev.target.closest(".cam-menu")) camMenu(false); });
document.addEventListener("keydown", (ev) => {
  if (ev.key === "Escape" && !$("cam-settings").classList.contains("hidden")) { camMenu(false); $("cam-gear").focus(); }
});

// The chosen date and time as a unix time on the cameras' clock, or null.
function chosenTime() {
  const d = $("pb-date").value, t = $("pb-time").value || "00:00:00";
  if (!d) return null;
  const [y, m, day] = d.split("-").map(Number);
  const [hh, mm, ss] = t.split(":").map(Number);
  return Date.UTC(y, m - 1, day, hh, mm, ss || 0) / 1000 - pbOffset * 60;
}

// hh:mm:ss on a 12-hour clock with AM/PM.
function clockText(unix) {
  const d = new Date((unix + pbOffset * 60) * 1000);
  const p = (n) => String(n).padStart(2, "0");
  const h = d.getUTCHours();
  return `${p(h % 12 || 12)}:${p(d.getUTCMinutes())}:${p(d.getUTCSeconds())} ${h < 12 ? "AM" : "PM"}`;
}
// hh:mm:ss on the 24-hour clock, for the download form's time field.
function clock24(unix) {
  const d = new Date((unix + pbOffset * 60) * 1000);
  const p = (n) => String(n).padStart(2, "0");
  return `${p(d.getUTCHours())}:${p(d.getUTCMinutes())}:${p(d.getUTCSeconds())}`;
}

// "2026-10-01" → "01/10/2026".
function ddmmyyyy(iso) {
  const [y, m, d] = iso.split("-");
  return `${d}/${m}/${y}`;
}

const pad2 = (n) => String(n).padStart(2, "0");

// The day and time pickers: plain dropdowns, dd/mm/yyyy and hh:mm:ss.
function fillSelect(id, values, labels, current) {
  const sel = $(id);
  const keep = current !== undefined ? current : sel.value;
  sel.innerHTML = "";
  values.forEach((v, i) => {
    const o = document.createElement("option");
    o.value = v; o.textContent = labels ? labels[i] : v;
    sel.appendChild(o);
  });
  if ([...sel.options].some((o) => o.value === keep)) sel.value = keep;
}

let pbDatesWithFootage = [];
function daysInMonth(y, m) { return new Date(Date.UTC(y, m, 0)).getUTCDate(); }

function buildPickers(todayIso) {
  const [ty, tm] = todayIso.split("-").map(Number);
  const years = []; for (let y = ty - 2; y <= ty; y++) years.push(String(y));
  fillSelect("pb-yy", years, null, String(ty));
  const months = []; for (let m = 1; m <= 12; m++) months.push(pad2(m));
  fillSelect("pb-mm", months, null, pad2(tm));
  refreshDays();
  const hours = [], minutes = [];
  for (let h = 0; h < 24; h++) hours.push(pad2(h));
  for (let m = 0; m < 60; m++) minutes.push(pad2(m));
  fillSelect("pb-h", hours.slice(1, 13), null, "10");
  fillSelect("pb-m", minutes, null, "00");
  fillSelect("pb-s", minutes, null, "00");
}

function refreshDays() {
  const y = Number($("pb-yy").value), m = Number($("pb-mm").value);
  const n = daysInMonth(y, m);
  const days = [], labels = [];
  for (let d = 1; d <= n; d++) {
    const iso = `${y}-${pad2(m)}-${pad2(d)}`;
    days.push(pad2(d));
    labels.push(pad2(d) + (pbDatesWithFootage.includes(iso) ? " •" : ""));
  }
  fillSelect("pb-dd", days, labels);
}

function setPickerDate(iso) {
  const [y, m, d] = iso.split("-");
  $("pb-yy").value = y; $("pb-mm").value = m; refreshDays(); $("pb-dd").value = d;
  $("pb-date").value = iso;
}

// Set the time dropdowns from a 24-hour "hh:mm:ss".
function setPickerTime(hms) {
  const [h, m, s] = hms.split(":").map(Number);
  $("pb-h").value = pad2(h % 12 || 12); $("pb-m").value = pad2(m); $("pb-s").value = pad2(s || 0);
  $("pb-ap").value = h < 12 ? "AM" : "PM";
  $("pb-time").value = `${pad2(h)}:${pad2(m)}:${pad2(s || 0)}`;
}

function readPickers() {
  $("pb-date").value = `${$("pb-yy").value}-${$("pb-mm").value}-${$("pb-dd").value}`;
  let h = Number($("pb-h").value) % 12;
  if ($("pb-ap").value === "PM") h += 12;
  $("pb-time").value = `${pad2(h)}:${$("pb-m").value}:${$("pb-s").value}`;
}

["pb-yy", "pb-mm"].forEach((id) => $(id).addEventListener("change", () => { refreshDays(); readPickers(); if (camStatus && camStatus.running) renderCameraGrid(); }));
$("pb-dd").addEventListener("change", () => { readPickers(); if (camStatus && camStatus.running) renderCameraGrid(); });
["pb-h", "pb-m", "pb-s", "pb-ap"].forEach((id) => $(id).addEventListener("change", readPickers));

// Ask every visible camera for the chosen day's clips; fill the timelines.
let pbRound = 0;
async function preparePlayback() {
  const cells = [...$("cam-grid").querySelectorAll(".cam-cell")];
  if (!cells.length) return;
  if (!$("pb-date").value) {
    try {
      const first = await invoke("recording_days", { deviceId: cells[0].dataset.id, days: 60 });
      pbOffset = first.utc_offset_minutes;
      pbDatesWithFootage = first.dates;
      buildPickers(first.today);
      setPickerDate(first.dates.length ? first.dates[first.dates.length - 1] : first.today);
      setPickerTime("10:00:00");
    } catch (e) {
      $("cam-message").textContent = "Could not ask the camera for its recordings: " + e;
      return;
    }
  }
  const date = $("pb-date").value;
  // A newer round (another date picked meanwhile) makes this one stop and
  // never write: a list must always belong to the day on screen.
  const round = ++pbRound;
  pbClips = {};
  pbMaster = null;
  updateSeekBar();
  for (const cell of cells) {
    const tile = cell.querySelector(".cam-tile");
    tile._gap = false;
    tile._clock = null;
    tile._ended = false;
    tile._sync = null;
    tile._held = false;
    tile.querySelector(".tile-clock")?.remove();
    setState(tile, "lost", "pick a time and press Play, or click the timeline");
    tile.querySelector(".cam-reload")?.classList.add("hidden");
  }
  // One camera at a time (TP-Link's cloud drops some of a burst), a second try each.
  for (const cell of cells) {
    const id = cell.dataset.id;
    const cam = cameraById(id);
    const note = cell.querySelector(".pb-note");
    if (note) note.textContent = "asking the camera for its recordings…";
    let lastError = null;
    let list = null;
    for (let attempt = 0; attempt < 2 && !list; attempt++) {
      try {
        list = await invoke("recording_clips", { deviceId: id, date });
      } catch (e) {
        lastError = e;
      }
      if (round !== pbRound) return;
    }
    if (list) {
      list.date = date;
      pbClips[id] = list;
      pbOffset = list.utc_offset_minutes;
    }
    if (!pbClips[id]) {
      const tile = cell.querySelector(".cam-tile");
      setState(tile, "lost", "no recording list: " + lastError);
      tile._retries = 0;
    }
    fillTimeline(cell, cam);
    if (!pbClips[id] && note) note.textContent = "no recording list: " + lastError;
  }
  if (round !== pbRound) return;
  fillSeekBar();
  updateSeekBar();
}

function buildTimeline(cam, tile) {
  const wrap = document.createElement("div");
  const bar = document.createElement("div");
  bar.className = "pb-tl";
  bar.title = "This camera: recordings and detections. Click or drag to move this camera only; scroll to zoom";
  wrap.appendChild(bar);
  bar._tl = makeTimeline(bar, {
    dayStart: () => seekDayStart(),
    spans: () => tlSpans([cam.device_id]),
    detections: () => tlDetections([cam.device_id]),
    dataKey: () => tlKey([cam.device_id]),
    bands: () => tlBands([cam.device_id]),
    marks: () => tlMarks([cam.device_id]),
    cursor: () => tileNow(tile),
    // This camera only: it gets a clock of its own.
    onSeek: (at) => startSynced([tile.closest(".cam-cell")], at, tile._sync ? tile._sync.speed : speedValue()),
    clock: (t) => clockText(t),
  });
  const row = document.createElement("div");
  row.className = "pb-row";
  row.innerHTML = '<span class="pb-at">—</span>'
    + '<button type="button" class="tile-pause" title="Pause or resume this camera" aria-label="Pause">' + KagazIcons.svg("pause") + '</button>'
    + '<input type="range" class="tile-speed" aria-label="Speed for this camera" min="-2" max="3" step="0.05" value="0" title="Speed for this camera">'
    + '<span class="tile-speed-label">1x</span>'
    + '<button type="button" class="pb-download">Download…</button>'
    + '<button type="button" class="pb-clock" title="Correct this camera\'s times for the day, when its clock was wrong">Clock…</button>'
    + '<span class="muted pb-note"></span>';
  const cellOf = () => tile.closest(".cam-cell");
  row.querySelector(".tile-pause").addEventListener("click", () => togglePause([cellOf()]));
  const tsl = row.querySelector(".tile-speed");
  tsl.addEventListener("input", () => { row.querySelector(".tile-speed-label").textContent = speedText(sliderSpeed(tsl.value)); });
  tsl.addEventListener("change", () => speedCells([cellOf()], sliderSpeed(tsl.value)));
  row.querySelector(".pb-download").addEventListener("click", () => downloadForm(wrap, cam, tile));
  row.querySelector(".pb-clock").addEventListener("click", () => clockForm(wrap, cam, tile));
  // A Xiaomi camera plays its card at its own pace; saving and clock
  // corrections are Tapo's for now.
  if (cam.brand === "xiaomi") {
    for (const sel of [".pb-download", ".pb-clock", ".tile-speed", ".tile-speed-label"]) row.querySelector(sel).classList.add("hidden");
  }
  wrap.appendChild(row);
  return wrap;
}

// Redraw a camera's bar.
function drawBar(cell) {
  const bar = cell.querySelector(".pb-tl");
  if (bar && bar._tl) bar._tl.draw();
}

function fillTimeline(cell, cam) {
  const note = cell.querySelector(".pb-note");
  drawBar(cell);
  if (!note) return;
  const clips = pbClips[cam.device_id];
  if (!clips) { note.textContent = "no recording list from this camera"; return; }
  const total = clips.clips.reduce((a, c) => a + (c.end - c.start), 0);
  const card = clips.sd_card;
  const det = clips.detections || [];
  const people = det.filter((d) => d.label === "person").length;
  const motion = det.filter((d) => d.label === "motion").length;
  const from = clips.source === "saved" ? " (saved list)" : clips.source === "footage" ? " (from the downloaded footage; the camera's list could not be read)" : "";
  note.textContent = clips.clips.length
    ? `${clips.clips.length} recordings, ${Math.round(total / 60)} min; ${motion} motion, ${people} person` + (card.state !== "normal" && card.state !== "unknown" ? `; card ${card.state}` : "") + from
    : (card.state === "normal" ? "nothing recorded that day" : `SD card ${card.state}`) + from;
}

function updatePosition(cell, cam, at) {
  drawBar(cell);
  const label = cell.querySelector(".pb-at");
  if (label) label.textContent = clockText(Math.floor(at));
  const tile = cell.querySelector(".cam-tile");
  const note = clockNoteAt(cam.device_id, at);
  let badge = tile.querySelector(".tile-clock");
  if (!note) { if (badge) badge.remove(); return; }
  if (!badge) {
    badge = document.createElement("span");
    badge.className = "tile-clock";
    tile.appendChild(badge);
  }
  badge.textContent = note.text;
  badge.classList.toggle("fixed", note.fixed);
}

function playAll(root) {
  const from = chosenTime();
  if (from === null) { $("cam-message").textContent = "Pick a date first."; return; }
  const c = startSynced(cellsOf(root), from, speedValue());
  if (root === $("cam-grid")) { pbMaster = c; updateSeekBar(from); }
}

function playGroup(box) { playAll(box); }

function downloadForm(wrap, cam, tile) {
  let form = wrap.querySelector(".pb-form");
  if (form) { form.remove(); return; }
  form = document.createElement("div");
  form.className = "pb-form";
  const at = tileNow(tile) ?? chosenTime();
  const start = at !== null ? clock24(at) : ($("pb-time").value || "10:00:00");
  form.innerHTML = `from <input type="time" class="pb-from" value="${start}" step="1"> for <input type="number" class="pb-mins" value="10" min="1" max="720"> min <button type="button" class="pb-save">Save as MP4…</button><span class="muted pb-dl-note"></span>`;
  form.querySelector(".pb-save").addEventListener("click", async () => {
    const clips = pbClips[cam.device_id];
    if (!clips) return;
    const [hh, mm, ss] = form.querySelector(".pb-from").value.split(":").map(Number);
    const from = clips.day_start + hh * 3600 + mm * 60 + (ss || 0);
    const mins = Number(form.querySelector(".pb-mins").value) || 10;
    const to = from + mins * 60;
    const stamp = `${$("pb-date").value}-${String(hh).padStart(2, "0")}${String(mm).padStart(2, "0")}`;
    const safe = cam.name.replace(/[^\p{L}\p{N}]+/gu, "-");
    let path;
    try {
      path = await invoke("choose_save_path", { suggestedName: `${safe}-${stamp}.mp4`, extension: "mp4" });
    } catch (e) { return; }
    if (!path) return;
    const note = form.querySelector(".pb-dl-note");
    note.textContent = "asking the camera…";
    form.querySelector(".pb-save").disabled = true;
    form.dataset.deviceId = cam.device_id;
    try {
      const bytes = await invoke("download_recording", { deviceId: cam.device_id, from, to, path });
      note.textContent = `saved ${human(bytes)}`;
    } catch (e) {
      note.textContent = "failed: " + e;
    }
    form.querySelector(".pb-save").disabled = false;
  });
  wrap.appendChild(form);
}

// Correct a camera's times for the day on screen: "it showed X when the
// real time was Y". What it showed is the time printed on its video.
function clockForm(wrap, cam, tile) {
  let form = wrap.querySelector(".pb-clock-form");
  if (form) { form.remove(); return; }
  form = document.createElement("div");
  form.className = "pb-form pb-clock-form";
  const list = pbClips[cam.device_id];
  const fixes = (list && list.corrections) || [];
  const now = tileNow(tile);
  const shown = now !== null ? clock24(now) : "12:00:00";
  form.innerHTML = `the camera's clock showed <input type="time" class="ck-shown" value="${shown}" step="1">`
    + ` when the real time was <input type="time" class="ck-real" value="${shown}" step="1">`
    + ` <button type="button" class="ck-save">Correct</button><span class="muted ck-note"></span>`
    + `<div class="muted ck-help">Read the time printed on the video, and the real time from another camera or anything you know. It applies from the restart before that moment until the next restart or the day's end.</div>`
    + fixes.map((c) => `<div class="ck-row">${clockText(c.from)} – ${clockText(c.until)}: ${offsetText(c.offset)}${c.note ? " (" + c.note + ")" : ""} <button type="button" class="ck-remove" data-from="${c.camera_from}">Remove</button></div>`).join("");
  const note = form.querySelector(".ck-note");
  const date = $("pb-date").value;
  const apply = (updated) => {
    updated.date = date;
    pbClips[cam.device_id] = updated;
    fillTimeline(wrap.closest(".cam-cell"), cam);
    fillSeekBar();
    document.querySelectorAll(".cam-group").forEach((box) => drawGroupBar(box));
    form.remove();
  };
  form.querySelector(".ck-save").addEventListener("click", async () => {
    const l = pbClips[cam.device_id];
    if (!l) { note.textContent = "no recording list for this camera"; return; }
    const secs = (v) => { const [h, m, s] = v.split(":").map(Number); return h * 3600 + m * 60 + (s || 0); };
    const a = form.querySelector(".ck-shown").value, b = form.querySelector(".ck-real").value;
    if (!a || !b) { note.textContent = "fill in both times"; return; }
    const shownAt = l.day_start + secs(a), realAt = l.day_start + secs(b);
    if (shownAt === realAt) { note.textContent = "the two times are the same: nothing to correct"; return; }
    note.textContent = "saving…";
    try {
      apply(await invoke("clock_correct", { deviceId: cam.device_id, date, shown: shownAt, real: realAt,
        note: `showed ${clockText(shownAt)} when it was ${clockText(realAt)}` }));
    } catch (e) { note.textContent = "failed: " + e; }
  });
  form.querySelectorAll(".ck-remove").forEach((btn) => btn.addEventListener("click", async () => {
    const what = btn.parentElement.firstChild.textContent.split(":")[0].trim();
    if (!(await KagazAsk.confirm(`Remove the clock correction for ${what}?`, "Remove correction", "Its recordings show the camera's own clock again."))) return;
    try {
      apply(await invoke("clock_uncorrect", { deviceId: cam.device_id, date, cameraFrom: Number(btn.dataset.from) }));
    } catch (e) { note.textContent = "failed: " + e; }
  }));
  wrap.appendChild(form);
}

// The first play of a downloaded clip makes its MP4 (about ten seconds).
listen("clip-preparing", (e) => {
  document.querySelectorAll(`.cam-cell[data-id="${CSS.escape(e.payload)}"] .cam-tile`).forEach((tile) => {
    if (tile.dataset.state === "connecting") setState(tile, "connecting", "preparing the downloaded clip (first time only)…");
  });
});

listen("download-progress", (e) => {
  const p = e.payload;
  document.querySelectorAll(`.pb-form[data-device-id="${p.device_id}"] .pb-dl-note`).forEach((n) => {
    n.textContent = p.error ? p.error : `saving… ${human(p.bytes)}`;
  });
});

// ---- controls ----

$("detail-back").addEventListener("click", () => {
  current = null;
  renderList();
  $("detail").classList.add("hidden");
  selectCategory("print");
});
$("cam-layout").addEventListener("change", () => $("cam-grid").style.setProperty("--cols", $("cam-layout").value));
// On a narrow window the three camera tools live in the gear menu.
function placeCameraTools() {
  const narrow = window.matchMedia("(max-width: 839px), (max-height: 500px) and (pointer: coarse)").matches;
  const dest = narrow ? $("cam-tools-menu") : $("cam-tools");
  for (const id of ["cam-reload-all", "cam-sound-all", "cam-rearrange"]) {
    const b = $(id);
    if (b.parentElement !== dest) dest.appendChild(b);
  }
}
window.addEventListener("resize", placeCameraTools);
placeCameraTools();
$("cam-mode").addEventListener("change", () => { if (camStatus && camStatus.running) renderCameraGrid(); });
$("cam-reload-all").addEventListener("click", () => { if (camStatus && camStatus.running) renderCameraGrid(); });
$("cam-when").addEventListener("change", () => { if (camStatus && camStatus.running) renderCameraGrid(); });
$("pb-play").addEventListener("click", () => playAll($("cam-grid")));
// Rearranging is a step of its own: Back (or Done) ends it.
function setRearranging(on) {
  if (rearranging === on) return;
  rearranging = on;
  if (on) { viewGroup = null; KagazNav.push("cam-rearrange", () => setRearranging(false)); }
  else KagazNav.pop("cam-rearrange");
  renderCameraGrid();
}
$("cam-rearrange").addEventListener("click", () => { camMenu(false); setRearranging(true); });
$("cam-rearrange-done").addEventListener("click", () => setRearranging(false));
$("cam-add-group").addEventListener("click", async () => {
  const name = await KagazAsk.name("Name of the new group: a room, a floor, a side of the house", "", "Create group");
  if (!name) return;
  layout.groups.push({ name, cameras: [], collapsed: false });
  saveLayout();
  renderCameraGrid();
});
$("cam-show-all").addEventListener("click", () => { viewGroup = null; renderCameraGrid(); });
$("cam-sound-all").addEventListener("click", () => {
  const tiles = [...$("cam-grid").querySelectorAll(".cam-cell")].map((c) => [c.querySelector(".cam-tile"), cameraById(c.dataset.id)]);
  const anyOff = tiles.some(([t]) => !t.querySelector("audio") && !t._fileSound && !(t._player && t._player.sound));
  for (const [t, cam] of tiles) {
    if (anyOff) startAudio(t, cam); else { stopAudio(t); t._audioWanted = false; }
  }
  refreshSoundAll();
});

// Connect to the cameras (their video engine and the account's relay).
let camStarting = false;
async function startCameras() {
  if (camStarting) return;
  camStarting = true;
  $("cam-state").textContent = "starting…";
  $("cam-message").textContent = "Connecting to your cameras…";
  try {
    camStatus = await invoke("cameras_start");
    $("cam-message").textContent = "";
    await loadLayout();
    if (currentView === "cameras") renderCameraGrid();
  } catch (e) {
    $("cam-message").textContent = "Could not connect to the cameras: " + e;
    $("cam-state").textContent = "";
  }
  camStarting = false;
}
listen("cameras-progress", (e) => {
  $("cam-state").textContent = e.payload;
});

$("rescan").addEventListener("click", rescan);
// After every script (home.js, history.js…) has loaded.
window.addEventListener("DOMContentLoaded", () => invoke("startup_view").then((v) => {
  if (v === "cameras") {
    selectCategory("cameras");
  } else if (v.startsWith("remote:")) {
    selectCategory("remote");
    KagazRemote.connectTo(v.slice(7));
  } else if (!currentView) {
    selectCategory("home");
  }
}).catch(() => { if (!currentView) selectCategory("home"); }));
$("scan-form").addEventListener("change", () => {
  renderResolutions();
  Pictures.update($("scan-form"));
});
Pictures.update($("scan-form"));
rescan();

// ---------- doorbell ----------
// The listener thread in the backend owns the call; this side shows the
// ring, and the buttons send one word each (answer / decline / open / hang up).

let doorStatus = null;           // the backend's last doorbell-state
let doorStations = { listen_port: 5060, stations: [] };
let doorFound = [];              // SIP endpoints seen on the network this time
let doorSelected = null;         // the station being edited: { name, address, port, saved }
let doorClockTimer = null;
let doorChime = null;            // the two-minute cut-off timer while ringing

function doorStationName(address) {
  const s = doorStations.stations.find((x) => x.address === address);
  return s ? s.name : "";
}

async function refreshDoorbell() {
  if (typeof refreshOneTouch === "function") refreshOneTouch();
  try { doorStatus = await invoke("doorbell_status"); } catch (e) { $("door-message").textContent = "" + e; }
  try { doorStations = await invoke("doorbell_stations"); } catch (_) {}
  $("door-port").value = doorStations.listen_port;
  renderDoorbell();
  renderDoorStations();
  if (typeof KagazDoorbellAlerts !== "undefined") KagazDoorbellAlerts.check(doorStations.stations.length > 0);
  if (!doorFound.length && !doorStations.stations.length) lookForStations();
}

function renderDoorbell() {
  const st = doorStatus;
  if (!st) return;
  const pill = $("door-listen");
  pill.textContent = st.listening ? `Listening at ${st.local}` : "Not listening";
  pill.classList.toggle("on", st.listening);
  pill.classList.toggle("off", !st.listening);
  $("door-message").textContent = st.message || "";
  $("door-local").textContent = st.local || "this computer's address";
  document.querySelectorAll(".door-local-copy").forEach((el) => { el.textContent = st.local || "this computer's address"; });

  const ringing = st.phase === "ringing";
  const inCall = st.phase === "in_call";
  $("door-call").classList.toggle("hidden", !(ringing || inCall));
  $("door-call").classList.toggle("ringing", ringing);
  $("door-answer").classList.toggle("hidden", !ringing);
  $("door-decline").classList.toggle("hidden", !ringing);
  $("door-open").classList.toggle("hidden", !inCall);
  $("door-hangup").classList.toggle("hidden", !inCall);
  if (ringing || inCall) {
    const name = doorStationName(st.from) || st.caller || "Someone at the door";
    $("door-caller").textContent = name;
    $("door-call-sub").textContent = ringing
      ? `is ringing · ${st.from}`
      : `in call · ${st.from}`;
    $("door-video-note").textContent = ringing
      ? (st.has_video ? "Answer to see and hear the door camera." : "This station offers no video.")
      : (st.has_video ? "Sound and the door button work; Kagaz does not show this station's picture yet." : "No video from this station.");
    if (st.door_opened_at) {
      $("door-call-note").textContent = `Door opened at ${new Date(st.door_opened_at * 1000).toLocaleTimeString()}.`;
      $("door-open").textContent = "Door opened";
      $("door-open").classList.add("done");
    } else {
      $("door-call-note").textContent = "";
      $("door-open").textContent = "Open door";
      $("door-open").classList.remove("done");
    }
    startDoorClock(st.since);
  } else {
    stopDoorClock();
  }
  // A phone rings with its notification (also with the window closed).
  if (ringing && !st.silent && !/Android/i.test(navigator.userAgent)) startChime(doorStationName(st.from) || st.caller || "", "local"); else stopChime();

  // Ringing while the person is elsewhere in Kagaz: the banner over the page.
  if (typeof KagazShell !== "undefined") {
    const who = doorStationName(st.from) || st.caller || "The door";
    KagazShell.ring("local", ringing ? {
      title: `${who} is ringing`, sub: "Door station on this network",
      answer: () => { selectCategory("doorbell"); $("door-answer").click(); },
      decline: () => $("door-decline").click(),
    } : null);
  }
  // The sidebar entry says when it is ringing, so other views notice too.
  for (const el of document.querySelectorAll('#categories li[data-cat="doorbell"], #bottom-nav button[data-cat="doorbell"]')) {
    el.classList.toggle("ringing", ringing);
    const note = el.querySelector(".cat-note");
    if (note) note.textContent = ringing ? "ringing now" : inCall ? "in a call" : "video intercom";
  }

  const ul = $("door-recent");
  ul.innerHTML = "";
  for (const e of st.recent || []) {
    const li2 = document.createElement("li");
    const when = new Date(e.at * 1000);
    const who = doorStationName(e.from) || e.caller || e.from;
    li2.textContent = `${when.toLocaleDateString()} ${when.toLocaleTimeString()} — ${who}: ${e.outcome}`;
    li2.className = e.outcome === "missed" ? "warn" : e.outcome === "door opened" ? "ok" : "";
    ul.appendChild(li2);
  }
  $("door-recent-box").classList.toggle("hidden", !(st.recent || []).length);
}

function startDoorClock(since) {
  stopDoorClock();
  const tick = () => {
    const s = Math.max(0, Math.floor(Date.now() / 1000 - since));
    $("door-call-clock").textContent = `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
  };
  tick();
  doorClockTimer = setInterval(tick, 1000);
}
function stopDoorClock() {
  if (doorClockTimer) clearInterval(doorClockTimer);
  doorClockTimer = null;
}

// A two-note chime, repeated while the bell rings. Made here, no file needed.
// The ring: the tone chosen in Settings (settings.js), for this caller.
// `kind` is "doorbell", "family" or "local".
// A ring never sounds longer than two minutes, whatever is missed: the
// server gives up on an unanswered call well before.
function startChime(peer = "", kind = "doorbell") {
  if (doorChime) return;
  doorChime = setTimeout(stopChime, 120000);
  if (typeof KagazRing !== "undefined") KagazRing.start(peer, kind);
}
function stopChime() {
  if (!doorChime) return;
  clearTimeout(doorChime);
  doorChime = null;
  if (typeof KagazRing !== "undefined") KagazRing.stop();
}

function renderDoorStations() {
  const ul = $("door-stations");
  ul.innerHTML = "";
  const seen = new Set();
  for (const s of doorStations.stations) {
    seen.add(s.address);
    const found = doorFound.find((f) => f.address === s.address);
    ul.appendChild(stationCard({
      title: s.name,
      where: `${s.address}:${s.port}`,
      line: found ? ["cap-ok", `answers · ${found.agent}`] : ["muted", "saved"],
      onClick: () => openStation({ ...s, saved: true }),
    }));
  }
  for (const f of doorFound) {
    if (seen.has(f.address)) continue;
    ul.appendChild(stationCard({
      title: f.agent,
      where: `${f.address}:${f.port}`,
      line: ["cap-warn", "found on the network · not added yet"],
      onClick: () => openStation({ name: f.agent, address: f.address, port: f.port, saved: false }),
    }));
  }
  const add = stationCard({
    title: "+ Add by address",
    where: "a station that was not found",
    line: null,
    onClick: () => openStation({ name: "", address: "", port: 5060, saved: false }),
  });
  add.classList.add("add");
  ul.appendChild(add);
}

function stationCard({ title, where, line, onClick }) {
  const li = document.createElement("li");
  li.innerHTML = `<div class="name"></div><div class="where"></div><div class="caps"></div>`;
  li.querySelector(".name").textContent = title;
  li.querySelector(".where").textContent = where;
  if (line) {
    const span = document.createElement("span");
    span.className = line[0];
    span.textContent = line[1];
    li.querySelector(".caps").appendChild(span);
  }
  li.tabIndex = 0;
  li.setAttribute("role", "button");
  li.addEventListener("click", onClick);
  return li;
}

async function lookForStations() {
  $("door-rescan").disabled = true;
  $("door-add-rescan").disabled = true;
  $("door-note").textContent = "Looking for door stations on this network…";
  try {
    doorFound = await invoke("doorbell_discover", { port: doorStations.listen_port });
    const n = doorFound.length;
    $("door-note").textContent = n
      ? `${n} SIP device${n === 1 ? "" : "s"} answered.`
      : "Nothing answered on this network. A station that is off or on another network cannot be found; add it by address instead.";
  } catch (e) {
    $("door-note").textContent = "Could not look: " + e;
  }
  $("door-rescan").disabled = false;
  $("door-add-rescan").disabled = false;
  renderDoorStations();
}

// Add a device › Doorbell › Door station on this network: the stations
// found here and Add by address, without OneTouch's sign-in around them.
function addLocalStation() {
  const pane = $("doorbell");
  pane.dataset.title = "Add a door station";
  pane.classList.add("adding-local");
  KagazNav.push("door-add-local", endAddLocal);
  $("main").scrollTop = 0;
  lookForStations();
}
function endAddLocal() {
  const pane = $("doorbell");
  delete pane.dataset.title;
  pane.classList.remove("adding-local");
  KagazNav.pop("door-add-local");
  if (typeof KagazShell !== "undefined") KagazShell.place(currentView);
}

function openStation(s) {
  KagazNav.push("door-station", closeStation);
  doorSelected = s;
  $("door-list").classList.add("hidden");
  $("door-recent-box").classList.add("hidden");
  $("door-station").classList.remove("hidden");
  $("door-station-title").textContent = s.saved ? s.name : "New door station";
  $("door-station-name").value = s.name || "";
  $("door-station-address").value = s.address || "";
  $("door-station-port").value = s.port || 5060;
  $("door-station-remove").classList.toggle("hidden", !s.saved);
  $("door-station-state").textContent = "";
  if (!s.address) $("door-station-address").focus();
}

function closeStation() {
  KagazNav.pop("door-station");
  doorSelected = null;
  $("door-station").classList.add("hidden");
  $("door-list").classList.remove("hidden");
  renderDoorbell();
  renderDoorStations();
}

$("door-station-back").addEventListener("click", closeStation);
$("door-station-save").addEventListener("click", async () => {
  const name = $("door-station-name").value;
  const address = $("door-station-address").value;
  const port = Number($("door-station-port").value) || 5060;
  try {
    doorStations = await invoke("doorbell_station_save", { name, address, port });
    if (typeof KagazDoorbellAlerts !== "undefined") KagazDoorbellAlerts.check(true);
    closeStation();
  } catch (e) {
    $("door-station-state").textContent = "" + e;
  }
});
$("door-station-remove").addEventListener("click", async () => {
  if (!doorSelected || !doorSelected.saved) return;
  if (!(await KagazAsk.confirm(`Forget ${doorSelected.name}?`, "Forget station",
    `Kagaz stops listing ${doorSelected.address}. Its rings still reach this device until you remove it from the station's Direct IP list.`))) return;
  try {
    doorStations = await invoke("doorbell_station_remove", { address: doorSelected.address });
    closeStation();
  } catch (e) {
    $("door-station-state").textContent = "" + e;
  }
});
$("door-station-check").addEventListener("click", async () => {
  const address = $("door-station-address").value.trim();
  const port = Number($("door-station-port").value) || 5060;
  $("door-station-state").textContent = "asking…";
  try {
    const found = await invoke("doorbell_probe", { address, port });
    $("door-station-state").textContent = found
      ? `It answers: ${found.agent}`
      : "No answer. Is it on, on this network, and is Direct IP calling switched on?";
  } catch (e) {
    $("door-station-state").textContent = "" + e;
  }
});

$("door-rescan").addEventListener("click", lookForStations);
$("door-add-rescan").addEventListener("click", lookForStations);
// The gear opens the Doorbell's settings in place of the page (settings.js).
function doorSettings(on) {
  $("doorbell").classList.toggle("show-settings", on);
  $("door-settings-view").classList.toggle("hidden", !on);
  // The bar names them (and the gear hides: they are open).
  if (on) $("doorbell").dataset.title = "Doorbell settings";
  else delete $("doorbell").dataset.title;
  $("door-gear").classList.toggle("hidden", on);
  if (on) {
    if (typeof stopOneTouch === "function") stopOneTouch();
    KagazDoorbellSettings.show();
    $("main").scrollTop = 0;
    KagazNav.push("door-settings", () => doorSettings(false));
  } else {
    KagazNav.pop("door-settings");
  }
}
$("door-gear").addEventListener("click", () => doorSettings(!$("doorbell").classList.contains("show-settings")));
$("door-settings-back").addEventListener("click", () => doorSettings(false));
$("door-port-go").addEventListener("click", async () => {
  const note = $("door-port-note");
  const port = Number($("door-port").value);
  note.className = "small cap-warn";
  if (!(port >= 1 && port <= 65535)) {
    note.textContent = "The port must be a number from 1 to 65535.";
    note.scrollIntoView({ block: "nearest" });
    $("door-port").focus();
    return;
  }
  try {
    await invoke("doorbell_listen", { port });
    doorStations.listen_port = port;
    note.className = "small cap-ok";
    note.textContent = `Listening on ${port}.`;
  } catch (e) {
    note.textContent = "Could not listen there: " + e;
  }
  note.scrollIntoView({ block: "nearest" });
});

for (const [id, cmd] of [["door-answer", "doorbell_answer"], ["door-decline", "doorbell_decline"],
                         ["door-open", "doorbell_open_door"], ["door-hangup", "doorbell_hangup"]]) {
  $(id).addEventListener("click", async () => {
    try { await invoke(cmd); } catch (e) { $("door-message").textContent = "" + e; }
  });
}

// A ring's notification was opened: show the ring.
listen("show-ring", () => selectCategory("doorbell"));

listen("doorbell-state", (e) => {
  doorStatus = e.payload;
  if (doorStatus.phase === "ringing" && !doorStatus.silent) selectCategory("doorbell");
  renderDoorbell();
});

// ---------- picture-in-picture (phone) ----------
// During a call, Home (or Back with nowhere left to go) shrinks Kagaz into
// Android's small floating window, as WhatsApp's calls do (MainActivity).
// There the page shows only the call: its picture, who, and the clock.
listen("picture-in-picture", (e) => {
  const on = !!e.payload;
  document.querySelectorAll(".pip-target").forEach((el) => el.classList.remove("pip-target"));
  if (on) {
    const call = typeof KagazCalls !== "undefined" ? KagazCalls.status() : null;
    const target = call && ["calling", "talking"].includes(call.phase)
      ? $("call-card")
      : doorStatus && doorStatus.phase === "in_call" ? $("door-call") : null;
    if (target) {
      // The call's page, so coming back from the small window lands on it.
      if (currentView !== "doorbell") selectCategory("doorbell");
      target.classList.add("pip-target");
    }
  }
  document.body.classList.toggle("pip", on);
});

// ---------- out of sight ----------
// Live pictures and recordings play only while someone can be watching,
// as video apps do, and come back where they were:
// - on a computer, while their page is the one chosen in Kagaz, whether or
//   not the window is in front or minimised;
// - on a phone, while their page is chosen and Kagaz is the app on screen.
// Downloads, a scan, a call and a ring go on regardless (calls.js).
const ON_PHONE = /Android|iPhone|iPad/i.test(navigator.userAgent);
let camerasHeld = null; // what to bring back: { playback }

function holdCameras() {
  if (camerasHeld || !camStatus || !camStatus.running) return;
  const tiles = allTiles();
  camerasHeld = { playback: isPlayback() };
  // Recordings hold their place; live tiles just stop.
  if (camerasHeld.playback) pauseCells(cellsOf($("cam-grid")));
  tiles.forEach(teardownTile);
}

function resumeCameras() {
  const back = camerasHeld;
  camerasHeld = null;
  if (!back || !camStatus || !camStatus.running) return;
  if (isPlayback() !== back.playback) {
    renderCameraGrid();
    return;
  }
  for (const tile of allTiles()) {
    const cam = camOf(tile);
    if (cam) remount(tile, cam);
  }
  if (back.playback) resumeCells(cellsOf($("cam-grid")));
}

// A phone with Kagaz's notifications off shows no ring (reported
// 2026-11-19: the switch was off and calls came in unseen): the doorbell
// page says so. Checked on showing the page and on coming back to it from
// Android's settings. A computer answers none and shows nothing.
async function checkRings() {
  if (typeof KagazDoorbellAlerts !== "undefined") KagazDoorbellAlerts.check();
  const shown = await invoke("rings_shown").catch(() => null);
  $("door-rings-off").classList.toggle("hidden", shown !== false);
}
$("door-rings-on").addEventListener("click", () => invoke("ring_dnd_settings").catch(() => {}));
document.addEventListener("visibilitychange", () => {
  if (!document.hidden && currentView === "doorbell") checkRings();
});

let pausedOutOfSight = null; // the doorbell's live view and videos to bring back

document.addEventListener("visibilitychange", () => {
  if (!ON_PHONE) return; // a computer keeps playing what its page shows
  if (document.hidden) {
    if (currentView === "cameras") holdCameras();
    pausedOutOfSight = {
      live: typeof otLive !== "undefined" && otLive ? otLive.key : null,
    };
    if (pausedOutOfSight.live && typeof otStopLive === "function") otStopLive();
    for (const id of ["ot-video", "viewer-video"]) {
      const v = $(id);
      if (v && !v.paused) v.pause();
    }
    return;
  }
  if (currentView === "cameras") resumeCameras();
  const back = pausedOutOfSight;
  pausedOutOfSight = null;
  if (!back) return;
  if (back.live && currentView === "doorbell" && typeof otCards === "function") {
    const card = otCards().find((c) => c.key === back.live);
    if (card) otOpenCard(card);
  }
});
