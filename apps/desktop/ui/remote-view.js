// The viewer of Computers & phones: the window becomes the device's
// screen. The picture arrives from remote_view.rs as binary packets over
// a channel (updates of changed areas, moves, the pointer's shape, news)
// and is painted on a canvas; each painted update is confirmed, so that
// Kagaz never sends more than the page can show. The mouse, the wheel and
// the keys typed while the screen has the focus go to the device.
// Uses app.js's globals: $, invoke; icons.js; nav.js.
//
// On a computer each session has a window of its own (session.html, with
// session.js in app.js's place): there `hooks.window` is set, leaving the
// viewer closes the window, and the questions speak of the session, not
// of Kagaz. On a phone, and wherever a window cannot be opened, the
// viewer takes over the main window as before.

const KagazRemoteView = (() => {
  // Where a password or PIN is kept: the system's own store (the phone's
  // on a phone).
  const PHONE = /^(android|ios)$/.test(window.__KAGAZ_OS__ || "");
  const STORE = PHONE ? "this phone's password store" : "this computer's password store";
  const LEFT = 1, MIDDLE = 2, RIGHT = 4;
  let cur = null; // the session shown, or being opened
  let attempt = 0; // which opening is the latest
  let hooks = {};
  const stage = $("rv-stage");
  const canvas = $("rv-canvas");
  let typeField = null; // the hidden field the phone's keyboard types into (below)
  const ctx = canvas.getContext("2d", { alpha: false });
  const card = $("rv-card");
  const pop = $("rv-pop");

  function el(tag, cls, text) {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text != null) e.textContent = text;
    return e;
  }
  function button(cls, text, onClick) {
    const b = el("button", cls, text);
    b.type = "button";
    b.addEventListener("click", onClick);
    return b;
  }
  const receiveBar = $('bar');
  const receiveNotch = el('div', 'rc-receive-notch hidden');
  const receiveTarget = el('div', 'rc-receive-target hidden', 'Drop files here');
  receiveTarget.setAttribute('role', 'status');
  receiveNotch.append(receiveTarget);
  stage.append(receiveNotch);
  const receiver = KagazReceive.create({
    session: () => cur && !cur.away && cur.info?.speaks === 'rdp' && (KagazRdpModes.windowsHelpers(cur.device) || KagazRdpModes.unixHelper(cur.device)) ? cur.session : null,
    invoke: (command, args) => {
      if (command === 'remote_receive_begin' && cur && KagazRdpModes.unixHelper(cur.device)) {
        const r = receiveTarget.getBoundingClientRect(), screen = canvas.getBoundingClientRect();
        const x = (r.left - screen.left) * cur.width / screen.width;
        const y = (r.top - screen.top) * cur.height / screen.height;
        args = {...args, area:[Math.max(0,Math.round(x)),Math.max(0,Math.round(y)),Math.max(1,Math.round(r.width*cur.width/screen.width)),Math.max(1,Math.round(r.height*cur.height/screen.height))]};
      }
      return invoke(command,args);
    },
    hit: ev => {
      const r = receiveTarget.getBoundingClientRect();
      const screen = canvas.getBoundingClientRect();
      return ev.clientX >= r.left && ev.clientX < r.right && ev.clientY >= r.top && ev.clientY < r.bottom &&
        ev.clientX >= screen.left && ev.clientX < screen.right && ev.clientY >= screen.top && ev.clientY < screen.bottom;
    },
    outside: ev => {
      const r = canvas.getBoundingClientRect();
      return ev.clientX < r.left || ev.clientX >= r.right || ev.clientY < r.top || ev.clientY >= r.bottom;
    },
    show: (visible, over, ready) => {
      if (visible) {
        const bar = receiveBar.getBoundingClientRect();
        const area = stage.getBoundingClientRect();
        const screen = canvas.getBoundingClientRect();
        const work = cur?.helperWorkarea;
        const picture = work && cur.width && cur.height ? {
          left: Math.max(screen.left, screen.left + work[0] * screen.width / cur.width),
          right: Math.min(screen.right, screen.left + (work[0] + work[2]) * screen.width / cur.width),
          top: Math.max(screen.top, screen.top + work[1] * screen.height / cur.height),
          bottom: Math.min(screen.bottom, screen.top + (work[1] + work[3]) * screen.height / cur.height)
        } : screen;
        const bounds = KagazReceive.notchBounds(bar, area, picture);
        if (!bounds) visible = false;
        else {
          receiveNotch.style.left = `${bounds.left + stage.scrollLeft}px`;
          receiveNotch.style.top = `${stage.scrollTop}px`;
          receiveNotch.style.width = `${bounds.width}px`;
          // Letterboxing or scroll never leaves the actual drop target
          // outside Windows' picture. The notch still joins the top bar.
          receiveNotch.style.height = `${bounds.height}px`;
          receiveTarget.style.height = `${bounds.targetHeight}px`;
        }
      }
      stage.classList.toggle('rc-receive-active', visible);
      receiveNotch.classList.toggle('hidden', !visible);
      receiveTarget.classList.toggle('hidden', !visible);
      receiveNotch.classList.toggle('over', !!over);
      receiveNotch.classList.toggle('ready', !!ready);
      receiveTarget.textContent = over && !ready ? 'Checking files…' : 'Drop files here';
    },
    pointer: (p, buttons) => did({ t: 'pointer', x: p.x, y: p.y, buttons }, true),
    release: p => {
      if (!cur || cur.session == null) return;
      p = p || cur.point || { x: 0, y: 0 };
      did({ t: 'key', key: 'Escape', code: 'Escape', down: true }, true);
      did({ t: 'key', key: 'Escape', code: 'Escape', down: false }, true);
      cur.buttons = 0;
      did({ t: 'pointer', x: p.x, y: p.y, buttons: 0 }, true);
    },
    notice: text => toast(text, 0),
    unavailable: () => helperNotice(),
  });
  const setIcon = (holder, name) => (holder.innerHTML = KagazIcons.svg(name));
  const low = (label) => (label === "Tailscale" ? label : label.charAt(0).toLowerCase() + label.slice(1));
  const log = (line) => invoke("page_log", { line: "remote: " + line }).catch(() => {});

  // ---------- cards over the stage ----------
  function showCard(...children) {
    card.replaceChildren(...children);
    card.classList.remove("hidden");
    closePop();
  }
  const hideCard = () => card.classList.add("hidden");
  function buttons(...list) {
    const row = el("div", "rc-buttons");
    row.append(...list);
    return row;
  }

  // `asking`: a computer running Kagaz is asking the person there.
  function connectingCard(d, asking) {
    const list = el("ul", "rc-paths");
    for (const p of d.paths) {
      const li = el("li");
      const state = el("span", "muted");
      state.append(el("span", "rc-spin"), p.kind === "far" ? " if none of these answers" : " trying");
      li.append(el("span", "", `${PATH[p.kind] || p.kind}${p.host ? " · " + p.host : ""}`), state);
      list.append(li);
    }
    const status = el("p", "muted", asking ? `Waiting for someone at ${d.name} to allow it. No answer in 30 seconds means no.`
      : d.paths.some((p) => p.kind === "far") ? "Every way nearby is tried at once, then from afar." : "Every way is tried at once; the first to answer is used.");
    status.setAttribute("role", "status");
    showCard(el("h3", "", asking ? `Asking ${d.name}` : `Connecting to ${d.name}`), connectionDetail(d), list, status, buttons(button("", "Cancel", () => close())));
  }
  const PATH = { address: "Local network", name: "Name", tailscale: "Tailscale", gateway: "Its hotspot", far: "From afar" };
  // Leaving the viewer goes back to the page it came from, or closes the
  // session's own window.
  const leave = () => (hooks.window ? "Close window" : "Back");

  function lostCard(d, failed) {
    const list = el("ul", "rc-paths");
    for (const p of failed.paths || []) {
      const li = el("li");
      li.append(el("span", "", `${p.label}${p.host ? " · " + p.host : ""}`), el("span", "muted", p.trouble || "no answer"));
      list.append(li);
    }
    showCard(
      el("h3", "", `${d.name} is out of reach`),
      connectionDetail(d),
      el("p", "", failed.why),
      list,
      connectionMode(d),
      buttons(
        button("", "Edit its addresses", () => (hooks.edit ? hooks.edit() : close())),
        button("accent", "Try again", () => connect()),
      ),
    );
  }

  function failedCard(d, why) {
    showCard(
      el("h3", "", `Could not connect to ${d.name}`),
      connectionDetail(d),
      el("p", "", why),
      connectionMode(d),
      buttons(button("", leave(), () => close()), button("accent", "Try again", () => connect())),
    );
  }

  function endedCard(d, why) {
    showCard(
      el("h3", "", `The session with ${d.name} ended`),
      connectionDetail(d),
      el("p", "", why.charAt(0).toUpperCase() + why.slice(1) + "."),
      buttons(button("", leave(), () => close()), button("accent", "Connect again", () => connect())),
    );
  }

  // A session with this device goes over Remote Desktop where it speaks
  // that and this build has it, else over VNC (as the core chooses).
  const overRdp = (d) => !!hooks.canRdp && d.ways.some((w) => w.speaks === "rdp");
  const connectionDetail = d => el('p', 'muted small', KagazRdpModes.describe(d, overRdp(d) ? 'rdp' : 'vnc'));
  function connectionMode(d) {
    if (!overRdp(d) || d.paired) return el('div', 'hidden');
    return KagazRdpModes.create(d, async (mode, port) => {
      const state = cur;
      const saved = await invoke('remote_rdp_mode', { id: d.id, mode, port });
      const next = saved.devices.find(x => x.id === d.id);
      if (cur === state && next) { state.device = next; state.last = {}; await connect(); }
      return next;
    });
  }

  // `wrong`: false the first time, "typed" or "remembered" after a
  // password that the device did not accept.
  function passwordCard(d, wrong) {
    const vnc = !overRdp(d);
    const form = el("form", "rc-form");
    // Remote Desktop signs in to an account: who, and the password.
    const userLabel = el("label", "", "User name");
    const user = el("input");
    user.type = "text";
    user.autocomplete = "username";
    user.autocapitalize = "none";
    user.spellcheck = false;
    user.value = (cur && cur.last && cur.last.user) || d.user || "";
    userLabel.append(user);
    if (!vnc) form.append(userLabel);
    const label = el("label", "", "Password");
    // The app's own Show button joins every password field (reveal.js).
    const input = el("input");
    input.type = "password";
    input.autocomplete = "current-password";
    input.setAttribute("aria-describedby", "rv-pass-hint");
    label.append(input);
    const hint = el("small", "muted", vnc ? "A VNC password: only its first eight letters count."
      : "The sign-in for this remote-desktop service, which may differ from the computer’s usual login. On Ubuntu, use Login Details from the matching Remote Desktop tab.");
    hint.id = "rv-pass-hint";
    // Kept in the system's password store, never in Kagaz's own files.
    const keepLabel = el("label", "switch wrap");
    const keep = el("input");
    keep.type = "checkbox";
    keep.checked = !!d.remember;
    keepLabel.append(keep, ` Remember the password in ${STORE}`);
    const go = el("button", "accent", "Connect");
    go.type = "submit";
    form.append(label, hint);
    if (hooks.canRemember) form.append(keepLabel);
    form.append(buttons(button("", "Cancel", () => close()), go));
    form.addEventListener("submit", (ev) => {
      ev.preventDefault();
      if (!vnc && !user.value.trim()) return user.focus();
      if (!input.value) return input.focus();
      d.remember = keep.checked;
      connect({ user: vnc ? null : user.value.trim(), password: input.value, remember: hooks.canRemember ? keep.checked : null });
    });
    const say = el("p", wrong ? "rc-wrong" : "muted", wrong === "remembered" ? "The device did not accept the remembered password."
      : wrong ? (vnc ? "The device did not accept that password." : "The computer did not accept that user name and password.")
        : vnc ? `${d.name} asks for a password.` : `${d.name} asks who signs in.`);
    say.setAttribute("role", "status");
    showCard(el("h3", "", `Sign in to ${d.name}`), connectionDetail(d), say, connectionMode(d), form);
    (!vnc && !user.value ? user : input).focus();
  }

  // A computer running Kagaz, paired with this one: its PIN lets this
  // device in at once where the computer allows that; without it, the
  // person there is asked.
  function pinCard(d) {
    const form = el("form", "rc-form");
    const label = el("label", "", "PIN");
    const input = el("input");
    input.type = "password";
    input.inputMode = "numeric";
    input.autocomplete = "off";
    label.append(input);
    const keepLabel = el("label", "switch wrap");
    const keep = el("input");
    keep.type = "checkbox";
    keep.checked = !!d.remember;
    keepLabel.append(keep, ` Remember the PIN in ${STORE}`);
    const go = el("button", "accent", "Connect");
    go.type = "submit";
    const ask = button("", "Ask someone there", () => connect({ password: "", remember: null }));
    form.append(label);
    if (hooks.canRemember) form.append(keepLabel);
    form.append(buttons(button("", "Cancel", () => close()), ask, go));
    form.addEventListener("submit", (ev) => {
      ev.preventDefault();
      if (!input.value.trim()) return input.focus();
      d.remember = keep.checked;
      connect({ password: input.value.trim(), remember: hooks.canRemember ? keep.checked : null });
    });
    showCard(el("h3", "", `Connect to ${d.name}`),
      el("p", "muted", `Its PIN, or ask someone at ${d.name} to allow it.`), form);
    input.focus();
  }

  // The computer shows another certificate than the one remembered: the
  // person decides, before anything of the sign-in is sent.
  function certificateCard(d) {
    showCard(
      el("h3", "", `${d.name} shows another certificate`),
      el("p", "", "It differs from the one Kagaz remembered. Windows renews its certificate about twice a year, and a reinstalled computer gets a new one. Another device answering in its place also causes this."),
      el("p", "muted", "If you did not expect this, cancel and check the computer and its address."),
      buttons(
        button("", "Cancel", () => close()),
        button("accent", "Connect and remember the new one", () => connect({ ...(cur.last || {}), accept_certificate: true })),
      ),
    );
  }

  // ---------- opening and closing ----------
  function open(device, h) {
    hooks = h || {};
    pointerWay = keptWay(device.id);
    cur = { device, session: null, owed: 0, width: 0, height: 0, held: new Map(), buttons: 0, frames: 0, paintMs: 0, bytes: 0, told: null, ownSize: false, askedView: null, responses: [], timing: KagazRemoteTiming.create(), networkDelay: null, size: keptSize(device.id), ptr: null, shape: null };
    document.documentElement.dataset.viewer = "on";
    $("bar-remote").classList.remove("hidden");
    canvas.classList.add("hidden");
    canvas.style.cursor = "";
    unzoom();
    $("rv-banner").classList.add("hidden");
    stage.classList.remove("own-size");
    setTools(null);
    setChip(null);
    if (hooks.show) hooks.show();
    connect();
  }

  // The viewer as the device should draw for it: the stage in the
  // screen's own pixels, and how many of them make a point, in percent.
  // With + and − in the bar the device draws its screen for a window this
  // many times smaller (everything bigger) or larger, as resizing the
  // window does; the picture still fills the window. Remembered for each
  // device on this computer or phone. Up to 2: fit() grows a picture that
  // far and no further.
  function view() {
    const dpr = window.devicePixelRatio || 1, k = sizeOf();
    const side = (n) => Math.min(8192, Math.round((n * dpr) / k));
    return [side(stage.clientWidth), side(stage.clientHeight), Math.round(dpr * 100)];
  }
  const SIZES = [0.5, 0.67, 0.8, 1, 1.25, 1.5, 2];
  const SIZE_KEY = (id) => `kagaz.remote.size.${id}`;
  function sizeOf() {
    return cur && SIZES.includes(cur.size) ? cur.size : 1;
  }
  function keptSize(id) {
    try {
      const k = Number(localStorage.getItem(SIZE_KEY(id)));
      return SIZES.includes(k) ? k : 1;
    } catch (e) {
      return 1;
    }
  }
  function sizeButtons() {
    const on = !!(cur && cur.session != null && cur.info && cur.info.resizes);
    const k = sizeOf(), pct = `${Math.round(k * 100)}%`;
    const why = cur && cur.info && !cur.info.resizes
      ? "This device keeps its own screen size; pinch the picture or use Picture to zoom" : "";
    $("rv-bigger").disabled = !on || k === SIZES[SIZES.length - 1];
    $("rv-smaller").disabled = !on || k === SIZES[0];
    $("rv-bigger").title = why || `Bigger (now ${pct}): the device draws its screen larger, as for a smaller window`;
    $("rv-smaller").title = why || `Smaller (now ${pct}): more of the device's screen fits, as in a larger window`;
  }
  function sizeBy(step) {
    if (!cur || cur.session == null || !cur.info || !cur.info.resizes) return;
    const i = SIZES.indexOf(sizeOf());
    const k = SIZES[Math.min(SIZES.length - 1, Math.max(0, i + step))];
    if (k === sizeOf()) return;
    cur.size = k;
    try {
      if (k === 1) localStorage.removeItem(SIZE_KEY(cur.device.id));
      else localStorage.setItem(SIZE_KEY(cur.device.id), String(k));
    } catch (e) {}
    sizeButtons();
    toast(k === 1 ? "Size 100%: as the window asks" : `Size ${Math.round(k * 100)}%`, 1500);
    log(`size ${Math.round(k * 100)}%`);
    // With the phone's keyboard open the device keeps its size; closing
    // the keyboard asks for the new one.
    if (typing()) typeField.blur();
    else stageResized();
  }
  $("rv-bigger").addEventListener("click", () => sizeBy(1));
  $("rv-smaller").addEventListener("click", () => sizeBy(-1));

  // `asking`: what the person typed, if the device asked: `user`,
  // `password`, `remember` (keep the password once accepted), and
  // `accept_certificate` after they took a changed certificate.
  // `again`: a try after waking, not the person's; `last` of them or not.
  // Resolves to "unreachable" where nothing answered.
  async function connect(asking, again) {
    if (!again) wake.cancel();
    if (!cur) return;
    receiver.disable();
    asking = asking || {};
    cur.last = asking;
    const mine = ++attempt;
    const state = cur;
    state.timing.reset();
    state.responses = [];
    state.networkDelay = null;
    lastReading = null;
    if (state.session != null) {
      invoke("remote_disconnect", { session: state.session }).catch(() => {});
      state.session = null;
    }
    state.owed = 0;
    closePipe(state);
    if (state.video) videoClose(state.video);
    state.video = null;
    connectingCard(state.device, state.device.paired && asking.password === "");
    const channel = new window.__TAURI__.core.Channel();
    channel.onmessage = (m) => {
      if (cur === state && attempt === mine) feed(m);
    };
    let connected;
    try {
      connected = await invoke("remote_connect", {
        id: state.device.id,
        asking: {
          rdp_mode: overRdp(state.device) && !state.device.paired ? state.device.rdp_mode || 'standard' : null,
          rdp_port: overRdp(state.device) && !state.device.paired ? state.device.ways.find(w => w.speaks === 'rdp').port : null,
          user: asking.user || null,
          // An empty PIN is an answer too: the person there is asked.
          password: asking.password == null ? null : asking.password,
          remember: asking.remember == null ? null : asking.remember,
          accept_certificate: !!asking.accept_certificate,
          view: view(),
          // The device's H.264 decoded here, by the graphics chip, rather
          // than sent as pixels: lag comes first.
          video: videoHere(),
        },
        channel,
      });
    } catch (failed) {
      if (cur !== state || attempt !== mine) return;
      const f = typeof failed === "object" && failed ? failed : { kind: "other", why: String(failed) };
      log(`not connected (${f.kind})${(f.paths || []).map((p) => `; ${p.label}: ${p.trouble || "no answer"}`).join("")}`);
      if ((f.kind === "password" || f.kind === "user") && state.device.paired) pinCard(state.device);
      else if (f.kind === "password" || f.kind === "user") passwordCard(state.device, false);
      else if (f.kind === "certificate") certificateCard(state.device);
      else if (f.kind === "wrong-password") passwordCard(state.device, f.remembered ? "remembered" : "typed");
      else if (f.kind === "unreachable") {
        if (!again || again.last) lostCard(state.device, f);
        return f.kind;
      } else failedCard(state.device, f.why || String(failed));
      return;
    }
    // Closed, or opened again, while this one was on its way.
    if (cur !== state || attempt !== mine) {
      invoke("remote_disconnect", { session: connected.session }).catch(() => {});
      return;
    }
    state.session = connected.session;
    state.info = connected.info;
    receiver.enable();
    // Linux: the pictures come down a WebSocket on this computer (much
    // quicker there than the channel for a large picture); Kagaz waits a
    // moment for it, then uses the channel.
    if (connected.pipe && typeof WebSocket === "function") {
      try {
        const ws = new WebSocket(connected.pipe);
        ws.binaryType = "arraybuffer";
        let opened = false;
        ws.onopen = () => { opened = true; };
        ws.onmessage = (m) => {
          if (cur === state && attempt === mine) feed(m.data);
        };
        ws.onclose = () => {
          // A pipe that never opened can use the native channel fallback.
          // Once opened, losing it must not leave a frozen, apparently
          // connected desktop. Let queued updates (including Ended) finish
          // before deciding whether this session still needs an explanation.
          if (!opened) return;
          applying = applying.then(() => {
            if (cur !== state || attempt !== mine || state.ws !== ws || state.session == null) return;
            const session = state.session;
            closePipe(state);
            invoke("remote_disconnect", { session }).catch(() => {});
            ended("the picture connection was interrupted; connect again to restore the screen");
          }).catch(() => log("the picture connection closed"));
        };
        state.ws = ws;
      } catch (e) {
        log(`the pictures' pipe could not be opened (${e.message || e}); the channel carries them`);
      }
    }
    state.path = connected.path;
    state.protected = connected.protected;
    state.settings = connected.settings || {};
    state.since = performance.now();
    state.last = null; // nothing typed is kept once it has been used
    state.askedView = view();
    for (; state.owed > 0; state.owed--) invoke("remote_painted", { session: state.session }).catch(() => {});
    if (state.videoOffOwed) {
      state.videoOffOwed = false;
      invoke("remote_video_off", { session: state.session }).catch(() => {});
    }
    // A computer running Kagaz that is asking its person lets the session
    // open before the answer: "Asking…" stays until its first picture.
    if (state.device.paired && asking.password === "" && !state.frames) state.waitingAnswer = true;
    else hideCard();
    $("rv-banner").classList.toggle("hidden", connected.protected);
    setTools(connected.info);
    // Opening includes TLS and authentication; it is not network latency.
    setChip(null);
    stage.focus();
    wantKeys();
    askLocks();
    pushClipboard(true);
    // Files the window was started to send (`kagaz remote send`).
    invoke("remote_startup_files").then((paths) => {
      if (paths && paths.length) sendFiles(paths);
    }).catch(() => {});
    log(`open ${connected.info.speaks} ${connected.width}x${connected.height} over ${low(connected.path)} in ${connected.millis} ms`);
    if (hooks.connected) hooks.connected(state.device.id);
  }

  // Leave the viewer: the session ends, the page it came from returns.
  function closePipe(state) {
    if (!state.ws) return;
    try {
      state.ws.close();
    } catch (e) {}
    state.ws = null;
  }

  function close() {
    if (!cur) return;
    wake.cancel();
    receiver.disable();
    const state = cur;
    cur = null;
    attempt++;
    closePipe(state);
    releaseKeys(state);
    if (state.session != null) {
      log(`close after ${Math.round((performance.now() - state.since) / 1000)} s, ${state.frames} updates painted`);
      invoke("remote_disconnect", { session: state.session }).catch(() => {});
    }
    closePop();
    hideCard();
    fullScreen(false);
    wantKeys();
    delete document.documentElement.dataset.viewer;
    $("bar-remote").classList.add("hidden");
    canvas.classList.add("hidden");
    if (typeField) typeField.blur();
    unzoom();
    if (hooks.closed) hooks.closed();
  }

  // Another page of Kagaz came on screen (a call at the door, the person
  // went to look at something) or this one is back. The session goes on
  // meanwhile; its bar, its keys and its hold on the whole window step
  // aside, and return with the person.
  function shown(on) {
    if (!cur || on === !cur.away) return;
    cur.away = !on;
    if (on) {
      receiver.enable();
      document.documentElement.dataset.viewer = "on";
      $("bar-remote").classList.remove("hidden");
      stageResized();
      stage.focus();
      // Its sound again, unless the person had turned it off.
      if (cur.info && cur.info.sound && !cur.soundOff) did({ t: "sound", on: true }, true);
      log("back on screen");
      wantKeys();
    } else {
      cur.timing.reset();
      receiver.disable();
      releaseKeys(cur);
      closePop();
      // Its sound waits too: a call at the door is not talked over.
      if (cur.info && cur.info.sound && !cur.soundOff) did({ t: "sound", on: false }, true);
      fullScreen(false);
      delete document.documentElement.dataset.viewer;
      $("bar-remote").classList.add("hidden");
      log("another page on screen; the session goes on");
      wantKeys();
    }
  }

  // ---------- the bar's chip and tools ----------
  function setChip(millis = cur?.networkDelay ?? null) {
    const chip = $("rv-chip");
    chip.classList.toggle("hidden", !cur || cur.session == null);
    if (!cur || cur.session == null) return;
    cur.networkDelay = millis;
    setIcon($("rv-chip-icon"), cur.protected ? "lock" : "unlock");
    chip.classList.toggle("open", !cur.protected);
    // The path's name gives way first where the bar is short.
    $("rv-chip-path").textContent = `${cur.path} ·`;
    const protocol = (cur.info?.speaks || '').toUpperCase();
    const timing = KagazRemoteTiming.labels(millis, cur.timing.read());
    const readings = el('span', 'rc-chip-times');
    readings.append(el('span', 'rc-chip-network', timing.network), el('span', 'rc-chip-response', timing.response));
    $("rv-chip-text").replaceChildren(el('span', 'rc-chip-protocol', `${protocol} ·`), readings);
    chip.title = (cur.protected ? "How this session travels. Nobody in between can read it."
      : "How this session travels. It is not encrypted on this network.")
      + ` ${KagazRdpModes.describe(cur.device, cur.info?.speaks)}.`
      + ` ${timing.explanation}`;
  }

  function setTools(info) {
    const on = !!info;
    for (const id of ["rv-keys", "rv-clip", "rv-picture", "rv-full", "rv-type"]) $(id).disabled = !on;
    document.querySelectorAll("#rv-touchbar button").forEach((b) => (b.disabled = !on));
    const not = (what) => (info && info.speaks === "rdp" ? `${what} over Remote Desktop is not built yet`
      : `${what}: not over VNC; the device needs Remote Desktop for it`);
    const set = (id, has, title, without) => {
      $(id).disabled = !(on && has);
      $(id).title = on && !has ? without : title;
    };
    set("rv-refresh", info && info.refresh, "Refresh remote screen without disconnecting", "This device does not support refreshing its screen in this session");
    const fileSupport = info && info.files;
    set("rv-file", fileSupport, "Send files to the device", not("Sending files"));
    // The device's sound plays here unless its page says not to; the
    // button turns it off and on for the moment.
    const noSound = info && info.speaks === "rdp" ? "Its sound is turned off for this computer on its page"
      : "VNC has no sound; the device needs Remote Desktop for it";
    set("rv-sound", info && info.sound, "", noSound);
    if (cur) cur.soundOff = false;
    soundButton();
    // No kind of session has monitors to choose from yet: Remote Desktop
    // makes one screen for this window, VNC shows the device's as it is.
    $("rv-screens").classList.toggle("hidden", !(info && info.monitors));
    set("rv-screens", info && info.monitors, "Choose a monitor", "");
    // A computer running Kagaz, which its person goes on using: watch it
    // without touching, or control it.
    const paired = !!(cur && cur.device.paired);
    $("rv-mode").classList.toggle("hidden", !paired);
    if (cur) cur.watching = false;
    modeButtons();
    sizeButtons();
    touchButton();
  }

  function modeButtons() {
    const watching = !!(cur && cur.watching);
    $("rv-mode-control").classList.toggle("on", !watching);
    $("rv-mode-control").setAttribute("aria-pressed", watching ? "false" : "true");
    $("rv-mode-watch").classList.toggle("on", watching);
    $("rv-mode-watch").setAttribute("aria-pressed", watching ? "true" : "false");
  }

  // The sound button says what a press does now.
  function soundButton() {
    const b = $("rv-sound");
    const off = !!(cur && cur.soundOff);
    setIcon(b.querySelector(".ic"), off ? "mute" : "speaker");
    if (!b.disabled) b.title = off ? "Play the device's sound here again" : "Turn the device's sound off here for now";
    b.setAttribute("aria-label", b.title || "The device's sound");
    b.setAttribute("aria-pressed", off ? "true" : "false");
  }

  const notices = KagazNotice.create($("rv-toast"));
  const toast = (text, stays, clicked) => notices.show(text, stays, clicked);
  const sentence = (e) => String(e).replace(/^./, (c) => c.toUpperCase()).replace(/\.?$/, ".");

  // ---------- the device's H.264, decoded here ----------
  // Each picture is decoded in order (each builds on the ones before) and
  // painted over its areas, the picture's top left at its origin. A
  // decoder that fails, or holds a picture back, hands the session back
  // to pixels: the device's whole screen comes once more, as it is.
  const H = typeof KagazPlayer !== "undefined" ? KagazPlayer.h264 : null;
  // Only where the decoder hands each picture over as soon as it is
  // decoded: Chromium's (Windows, Android). WebKitGTK's keeps one back
  // until the next arrives (measured 2026-11-19), so the last change on
  // screen would wait for another: there, and on WebKit elsewhere, the
  // pixels stay. A decoder found keeping pictures back is remembered.
  const HELD = "kagaz.remote.videoHeld";
  function videoHere() {
    let held = false;
    try {
      held = localStorage.getItem(HELD) === "1";
    } catch (e) {}
    return !!H && !held && typeof VideoDecoder === "function" && typeof EncodedVideoChunk === "function" && /Chrome\//.test(navigator.userAgent);
  }
  function videoOf(state) {
    if (!state.video) state.video = { dec: null, sps: null, pps: null, waiting: [], broken: false, t: 0, first: true };
    return state.video;
  }
  function videoClose(v) {
    if (v.dec && v.dec.state !== "closed") {
      try {
        v.dec.close();
      } catch (e) {}
    }
    v.dec = null;
    for (const w of v.waiting.splice(0)) w(null);
  }
  function videoFail(state, why) {
    const v = videoOf(state);
    if (v.broken) return;
    v.broken = true;
    videoClose(v);
    log(`H.264 is not decoded here (${why}); pixels from now on`);
    if (state.session != null) invoke("remote_video_off", { session: state.session }).catch(() => {});
    else state.videoOffOwed = true;
  }
  // The picture decoded, or null when there is none to paint.
  function videoPicture(state, stream, restart) {
    const v = videoOf(state);
    if (v.broken) return Promise.resolve(null);
    if (restart) videoClose(v);
    const units = H.nals(stream);
    let key = false, fresh = false;
    const slices = [];
    for (const u of units) {
      const t = u[0] & 31;
      if (t === 7) {
        fresh = fresh || !v.sps || v.sps.length !== u.length || v.sps.some((b, i) => b !== u[i]);
        v.sps = u.slice();
      } else if (t === 8) {
        fresh = fresh || !v.pps || v.pps.length !== u.length || v.pps.some((b, i) => b !== u[i]);
        v.pps = u.slice();
      } else if (t >= 1 && t <= 5) {
        slices.push(u);
        if (t === 5) key = true;
      }
    }
    if (!slices.length) return Promise.resolve(null);
    if (key && (fresh || !v.dec)) {
      if (!v.sps || !v.pps) {
        videoFail(state, "a whole picture came without its stream settings");
        return Promise.resolve(null);
      }
      videoClose(v);
      try {
        v.dec = new VideoDecoder({
          output: (frame) => {
            const done = v.waiting.shift();
            if (done) done(frame);
            else frame.close();
          },
          error: (e) => videoFail(state, `the decoder failed: ${(e && e.message) || e}`),
        });
        // Remote Desktop's H.264 is BT.709 at full range (MS-RDPEGFX), not
        // the TV range a decoder takes by default: its whites would glare
        // and its darks sink.
        v.dec.configure({
          codec: H.codec(v.sps),
          description: H.avcC(v.sps, v.pps),
          optimizeForLatency: true,
          colorSpace: { primaries: "bt709", transfer: "bt709", matrix: "bt709", fullRange: true },
        });
      } catch (e) {
        videoFail(state, `the decoder refused it: ${e.message || e}`);
        return Promise.resolve(null);
      }
    }
    // Nothing to build on yet: wait for a whole picture (pixels cover it).
    if (!v.dec) return Promise.resolve(null);
    return new Promise((resolve) => {
      // A decoder that keeps a picture back until the next arrives would
      // put a picture's worth of lag on every one: not here.
      const most = v.first ? 2000 : 300;
      const timer = setTimeout(() => {
        try {
          localStorage.setItem(HELD, "1");
        } catch (e) {}
        videoFail(state, `a picture took over ${most} ms`);
      }, most);
      v.waiting.push((frame) => {
        clearTimeout(timer);
        v.first = false;
        resolve(frame);
      });
      try {
        v.dec.decode(new EncodedVideoChunk({ type: key ? "key" : "delta", timestamp: v.t++ * 1000, data: H.avcc(slices) }));
      } catch (e) {
        videoFail(state, `decoding failed: ${e.message || e}`);
      }
    });
  }

  // ---------- the picture ----------
  // Updates are applied one after another, each whole, even while a
  // picture of the device's H.264 is being decoded.
  let applying = Promise.resolve();
  function feed(m) {
    applying = applying.then(() => apply(m)).catch((e) => log(`an update could not be shown (${e && e.message ? e.message : e})`));
  }
  async function apply(m) {
    const u8 = m instanceof Uint8Array ? m : new Uint8Array(m);
    if (!u8.length || !cur) return;
    const state = cur;
    const dv = new DataView(u8.buffer, u8.byteOffset, u8.byteLength);
    if (u8[0] === 1) {
      const began = performance.now();
      cur.bytes += u8.length;
      const count = dv.getUint32(8, true);
      let painted = false;
      let at = 12;
      for (let i = 0; i < count; i++) {
        const kind = u8[at];
        const x = dv.getUint16(at + 4, true), y = dv.getUint16(at + 6, true);
        const w = dv.getUint16(at + 8, true), h = dv.getUint16(at + 10, true);
        const fx = dv.getUint16(at + 12, true), fy = dv.getUint16(at + 14, true);
        at += 16;
        if (kind === 1) resize(w, h);
        else if (kind === 2) {
          const len = w * h * 4;
          ctx.putImageData(new ImageData(new Uint8ClampedArray(u8.buffer, u8.byteOffset + at, len), w, h), x, y);
          painted ||= w > 0 && h > 0;
          at += len;
        } else if (kind === 3) {
          ctx.drawImage(canvas, fx, fy, w, h, x, y, w, h);
          painted ||= w > 0 && h > 0;
        }
        else if (kind === 4) {
          const flags = u8[at - 15];
          const len = dv.getUint32(at, true);
          at += 4;
          const areas = [];
          for (let r = 0; r < w; r++, at += 8) areas.push([dv.getUint16(at, true), dv.getUint16(at + 2, true), dv.getUint16(at + 4, true), dv.getUint16(at + 6, true)]);
          const stream = u8.subarray(at, at + len);
          at += len;
          const frame = await videoPicture(state, stream, (flags & 2) !== 0);
          if (cur !== state) {
            if (frame) frame.close();
            return;
          }
          if (frame) {
            if (flags & 1) {
              ctx.save();
              ctx.beginPath();
              for (const [ax, ay, aw, ah] of areas) ctx.rect(ax, ay, aw, ah);
              ctx.clip();
              ctx.drawImage(frame, x, y);
              painted ||= areas.some(([, , width, height]) => width > 0 && height > 0);
              ctx.restore();
            }
            frame.close();
          }
        }
      }
      cur.frames++;
      if (cur.waitingAnswer) {
        cur.waitingAnswer = false;
        hideCard();
      }
      cur.paintMs += performance.now() - began;
      // Input to the next painted update is an estimate, not proof that
      // the remote app responded. Preserve slow observations too.
      if (painted && !cur.away) {
        const took = cur.timing.frame();
        if (took != null) {
          cur.responses.push(took);
          setChip();
        }
      }
      if (cur.session != null) invoke("remote_painted", { session: cur.session }).catch(() => {});
      else cur.owed++;
    } else if (u8[0] === 2) {
      let news;
      try {
        news = JSON.parse(new TextDecoder().decode(u8.subarray(1)));
      } catch (e) {
        return;
      }
      if (news.type === "ended") ended(news.why);
      else if (news.type === "pointer-default") {
        canvas.style.cursor = "default";
        cur.shape = null;
        showCursor();
      }
      else if (news.type === "clipboard") {
        const what = news.picture ? "a picture is" : `${news.characters} characters are`;
        // Its size only, never what it says: whether copies arrive.
        log(`copied on the device: ${news.picture ? "a picture" : `${news.characters} characters`}${news.kept ? "" : ", not kept here"}`);
        toast(news.kept ? `Copied on ${cur.device.name}: ${what} on this computer's clipboard now.`
          : `Something was copied on ${cur.device.name}; the clipboard is not carried on this system yet.`);
      } else if (news.type === "sending") sending(news);
    } else if (u8[0] === 3) {
      const w = dv.getUint16(4, true), h = dv.getUint16(6, true);
      const hx = dv.getUint16(8, true), hy = dv.getUint16(10, true);
      pointerShape(w, h, hx, hy, new Uint8ClampedArray(u8.buffer, u8.byteOffset + 12, w * h * 4));
    }
  }

  function resize(w, h) {
    log(`its screen is ${w}x${h}; the viewer has room for ${view().slice(0, 2).join("x")}`);
    cur.width = w;
    cur.height = h;
    canvas.width = w;
    canvas.height = h;
    canvas.classList.remove("hidden");
    fit();
    // The Pointer way's pointer: in the middle to begin with.
    if (cur.ptr || pointing()) ptrHome();
    showCursor();
  }

  // The canvas on the stage: as large as fits, or the device's own size.
  function fit() {
    if (!cur || !cur.width) return;
    // The phone's keyboard open: the picture keeps its size under it.
    if (typing()) return;
    const { width: w, height: h } = cur;
    const dpr = window.devicePixelRatio || 1;
    let scale = 1 / dpr; // one device pixel for one of the screen's
    if (!cur.ownSize) {
      const room = Math.min(stage.clientWidth / w, stage.clientHeight / h);
      // Shrink to fit; grow a small screen, but not into a blur.
      scale = room < 1 / dpr ? room : Math.min(room, 2 / dpr);
    }
    canvas.style.width = `${Math.max(1, Math.round(w * scale))}px`;
    canvas.style.height = `${Math.max(1, Math.round(h * scale))}px`;
    showCursor();
  }
  // The window changed size: fit the picture now, and a moment after the
  // last change ask a device that can to draw its screen at the new size.
  let resizing = 0;
  function stageResized() {
    fit();
    clearTimeout(resizing);
    resizing = setTimeout(() => {
      if (!cur || cur.session == null || !cur.info || !cur.info.resizes || typing()) return;
      const now = view();
      if (cur.askedView && now[0] === cur.askedView[0] && now[1] === cur.askedView[1]) return;
      if (now[0] < 200 || now[1] < 200) return;
      fullScreenNow();
      cur.askedView = now;
      log(`asked for ${now[0]}x${now[1]}`);
      did({ t: "resize", width: now[0], height: now[1] }, true);
    }, 350);
  }
  new ResizeObserver(stageResized).observe(stage);
  window.addEventListener("resize", stageResized);

  // The device's pointer, drawn here so that it moves at once.
  function pointerShape(w, h, hx, hy, rgba) {
    if (!w || !h) {
      canvas.style.cursor = "none";
      if (cur) cur.shape = null;
      showCursor();
      return;
    }
    const c = document.createElement("canvas");
    c.width = w;
    c.height = h;
    c.getContext("2d").putImageData(new ImageData(new Uint8ClampedArray(rgba), w, h), 0, 0);
    const url = c.toDataURL();
    canvas.style.cursor = `url(${url}) ${Math.min(hx, w - 1)} ${Math.min(hy, h - 1)}, default`;
    if (cur) cur.shape = { url, w, h, hx: Math.min(hx, w - 1), hy: Math.min(hy, h - 1) };
    showCursor();
  }

  function ended(why) {
    if (!cur) return;
    receiver.disable();
    const state = cur;
    log(`ended: ${why}`);
    releaseKeys(state, true);
    state.session = null;
    wantKeys();
    setTools(null);
    setChip(null);
    canvas.style.cursor = "";
    if (tapWait) clearTimeout(tapWait.timer);
    tapWait = null;
    showCursor();
    if (why !== "closed") endedCard(state.device, why);
  }

  // ---------- what the person does ----------
  let outbox = [];
  let flushing = 0;
  function flush() {
    flushing = 0;
    // Watching a computer running Kagaz: this computer's mouse and keys
    // stay here.
    if (!outbox.length || !cur || cur.session == null || cur.watching) {
      outbox = [];
      return;
    }
    const did = outbox;
    outbox = [];
    invoke("remote_input", { session: cur.session, did }).catch(() => {});
  }
  // Moves wait a moment (8 ms), so a fast hand sends some hundred a
  // second at most, each the latest; presses and keys go at once.
  function did(d, now) {
    if (!cur || cur.session == null) return;
    // Estimate input to the next displayed update. An unrelated update
    // can arrive first, so this is never labelled an exact response.
    const acting = (d.t === "key" && d.down) || d.t === "wheel" || (d.t === "pointer" && d.buttons & ~cur.buttonsSaid);
    if (d.t === "pointer") cur.buttonsSaid = d.buttons;
    if (acting && !cur.watching && !cur.away) {
      cur.timing.input();
      setChip();
    }
    outbox.push(d);
    if (now) {
      clearTimeout(flushing);
      flush();
    } else if (!flushing) flushing = setTimeout(flush, 8);
  }

  function at(ev) {
    const r = canvas.getBoundingClientRect();
    const x = Math.round(((ev.clientX - r.left) * cur.width) / Math.max(1, r.width));
    const y = Math.round(((ev.clientY - r.top) * cur.height) / Math.max(1, r.height));
    return { x: Math.min(Math.max(x, 0), cur.width - 1), y: Math.min(Math.max(y, 0), cur.height - 1) };
  }
  // The page counts left, right, middle; a session left, middle, right.
  // The side buttons (back, forward) go to the device too, where its
  // kind of session carries them.
  const held = (ev) => (ev.buttons & 1 ? LEFT : 0) | (ev.buttons & 4 ? MIDDLE : 0) | (ev.buttons & 2 ? RIGHT : 0)
    | (ev.buttons & 8 ? 8 : 0) | (ev.buttons & 16 ? 16 : 0);

  // Caps Lock, Num Lock and Scroll Lock as they are on this keyboard:
  // told to the device when they differ from what it was last told (they
  // can change while the person is elsewhere), so that capitals here are
  // capitals there. Not in the middle of a held key, nor from a lock
  // key's own press, whose state is in between.
  //
  // The system is asked how they are (remote_locks), at the moments they
  // can have changed: when the session opens, when the person comes back
  // to the screen, and after a lock key is let go. The page's own word is
  // not enough: this webview says "off" for Num Lock and Scroll Lock
  // whatever they are, which turned a computer's number pad the other way
  // round from this keyboard's. Where the system cannot be asked, the
  // page's word is taken, key by key, as before.
  const LOCKS = ["CapsLock", "NumLock", "ScrollLock"];
  let locksAsked = true; // the system answers
  function tellLocks(now) {
    if (!cur || cur.session == null || cur.held.size) return;
    if (cur.locks && now.every((on, i) => on === cur.locks[i])) return;
    cur.locks = now;
    did({ t: "locks", caps: now[0], num: now[1], scroll: now[2] }, true);
    const on = (yes) => (yes ? "on" : "off");
    log(`lock keys told to the device: Caps ${on(now[0])}, Num ${on(now[1])}, Scroll ${on(now[2])}`);
  }
  async function askLocks() {
    if (!locksAsked || !cur || cur.session == null || !cur.info || cur.info.speaks !== "rdp") return;
    const state = cur;
    try {
      const l = await invoke("remote_locks");
      if (cur === state) tellLocks([l.caps, l.num, l.scroll]);
    } catch (e) {
      locksAsked = false;
    }
  }
  function locks(ev) {
    if (locksAsked || !cur || cur.session == null || !cur.info || cur.info.speaks !== "rdp" || !ev.getModifierState) return;
    if (LOCKS.includes(ev.code)) return;
    tellLocks(LOCKS.map((k) => ev.getModifierState(k)));
  }

  // Something dragged on a Windows computer's screen (the left button
  // held a moment and moved): files can come here by its drop zone, which
  // Kagaz's helper there shows. Where it is not running, the person is
  // told once a session, and can start it.
  function draggedThere(p) {
    if (!cur || cur.helperTold || !cur.info || cur.info.speaks !== "rdp" || !(KagazRdpModes.windowsHelpers(cur.device) || KagazRdpModes.unixHelper(cur.device))) return;
    if (!(cur.buttons & LEFT)) {
      cur.pressedAt = null;
      return;
    }
    if (!cur.pressedAt) {
      cur.pressedAt = { t: performance.now(), x: p.x, y: p.y };
      return;
    }
    const far = Math.abs(p.x - cur.pressedAt.x) + Math.abs(p.y - cur.pressedAt.y);
    if (performance.now() - cur.pressedAt.t < 700 || far < 40) return;
    cur.helperTold = true;
    const state = cur;
    invoke("remote_helper_running", { session: cur.session }).then((running) => {
      if (running || cur !== state) return;
      helperNotice();
    }).catch(() => {});
  }
  function helperNotice() {
    if (!cur || cur.session == null || !(KagazRdpModes.windowsHelpers(cur.device) || KagazRdpModes.unixHelper(cur.device))) return;
    const state = cur;
    toast(`Start Kagaz's helper on ${state.device.name} to receive files. Click here to start it.`, 12000, () => {
      if (cur === state) invoke('remote_helper_start', { session: state.session }).catch(e => toast(sentence(e), 6000));
    });
  }

  // A drag made on a Windows computer's screen, leaving this window with
  // the button still held: Kagaz's helper there catches it at the edge
  // (remote_drag_out). With files in it, a drag of them goes on here and
  // the button is let go there, so its drop lands on the helper; dropped
  // here in a folder or on the desktop, they arrive there. Meanwhile the
  // pointer there is nudged a pixel at a time, for Windows' drag to see
  // the helper's window come under it.
  function draggedOut(ev) {
    if (!cur || cur.dragOut || !(cur.buttons & LEFT) || !cur.info || cur.info.speaks !== "rdp" || !KagazRdpModes.windowsHelpers(cur.device)) return false;
    // The notch stays over the remote screen. An operating-system drag
    // begins only after leaving the window, not on entering the notch.
    const outside = ev.clientX < 0 || ev.clientX >= window.innerWidth || ev.clientY < 0 || ev.clientY >= window.innerHeight;
    if (!outside) return false;
    receiver.cancel(false);
    const state = cur;
    const d = { nudged: 0 };
    cur.dragOut = d;
    d.nudge = setInterval(() => {
      if (cur !== state || !cur.point) return;
      const p = cur.point;
      d.nudged ^= 1;
      did({ t: "pointer", x: Math.max(0, p.x - d.nudged), y: p.y, buttons: LEFT }, true);
    }, 120);
    invoke("remote_drag_out", { session: cur.session }).then((count) => {
      clearInterval(d.nudge);
      if (cur !== state) return;
      if (count) {
        // Let go there: the computer's drop lands on the helper. The drag
        // here goes on with this computer's own.
        const p = cur.point;
        cur.buttons = 0;
        did({ t: "pointer", x: p.x, y: p.y, buttons: 0 }, true);
        toast(`Drop ${count === 1 ? "it" : `the ${count}`} in a folder here, or on the desktop.`, 5000);
        log(`files dragged out of the computer, ${count}`);
      }
      setTimeout(() => {
        if (cur === state) cur.dragOut = null;
      }, 1500);
    }).catch(() => {
      clearInterval(d.nudge);
      if (cur === state) cur.dragOut = null;
    });
    return true;
  }

  function pointer(ev, now) {
    if (!cur || cur.session == null) return;
    locks(ev);
    const p = at(ev);
    cur.point = p;
    cur.buttons = held(ev);
    draggedThere(p);
    if (receiver.move(ev, p, cur.buttons)) return;
    // Out of the window with a drag there: the drag is handed over (the
    // pointer there stays at the edge meanwhile). A letting go always
    // goes there, whatever became of it.
    const lettingGo = ev.type === "pointerup" || ev.type === "pointercancel";
    if (!lettingGo && (cur.dragOut || draggedOut(ev))) return;
    // Of moves waiting to go, only the last matters.
    const last = outbox[outbox.length - 1];
    if (!now && last && last.t === "pointer" && last.buttons === cur.buttons) outbox.pop();
    did({ t: "pointer", x: p.x, y: p.y, buttons: cur.buttons }, now);
  }
  canvas.addEventListener("pointerdown", (ev) => {
    ev.preventDefault();
    stage.focus({ preventScroll: true });
    try {
      canvas.setPointerCapture(ev.pointerId);
    } catch (e) {}
    closePop();
    pointer(ev, true);
  });
  canvas.addEventListener("pointermove", (ev) => pointer(ev, false));
  canvas.addEventListener("pointerup", (ev) => pointer(ev, true));
  canvas.addEventListener("pointercancel", (ev) => pointer(ev, true));
  canvas.addEventListener("pointerenter", () => pushClipboard(true));
  canvas.addEventListener("contextmenu", (ev) => ev.preventDefault());
  // Over the device's screen the mouse's back button is the device's:
  // it does not step back in Kagaz (nav.js), which would end the session.
  for (const kind of ["mousedown", "mouseup", "auxclick"]) {
    canvas.addEventListener(kind, (ev) => {
      if (ev.button < 3) return;
      ev.preventDefault();
      ev.stopPropagation();
    });
  }

  // The wheel: a notch for every hundred pixels a touchpad or wheel says.
  let wheelY = 0, wheelX = 0;
  canvas.addEventListener("wheel", (ev) => {
    if (!cur || cur.session == null) return;
    ev.preventDefault();
    const unit = ev.deltaMode === 1 ? 33 : ev.deltaMode === 2 ? 400 : 1;
    wheelY += ev.deltaY * unit;
    wheelX += ev.deltaX * unit;
    const up = -Math.trunc(wheelY / 100), right = Math.trunc(wheelX / 100);
    if (!up && !right) return;
    wheelY -= -up * 100;
    wheelX -= right * 100;
    const p = at(ev);
    did({ t: "wheel", x: p.x, y: p.y, up, right }, true);
  }, { passive: false });


  // ---------- touch: a phone's or a touch screen's fingers ----------
  // Two ways, as in Microsoft's Windows App, switched with the button under
  // the screen (Pointer / Touch, remembered for each device):
  //
  // Pointer, the first way: the finger moves a pointer drawn here, as on a
  // laptop's touchpad, further the faster it goes. A tap clicks where the
  // pointer is (a moment later, in case a second touch follows); a tap and
  // then a touch moved drags; two taps click twice; a long press or a tap
  // with two fingers right-clicks; two fingers moving together scroll.
  //
  // Touch, as docs/remote-connection.md (step 3) has it: a tap clicks where
  // it lands, a long press right-clicks there, one finger moving drags
  // (from where it went down), two fingers moving together scroll.
  //
  // Both: two fingers spreading or closing zoom the picture here (moving it
  // about too; pinched back in it fills the screen again). A computer's
  // touch screen, without the button, is always Touch. Mice and pens go on
  // as before.
  const LONG_PRESS = 500, SLOP = 10, NOTCH = 40, DOUBLE = 250, TWO_TAP = 300;
  const TOUCH_KEY = (id) => `kagaz.remote.touch.${id}`;
  let pointerWay = true;
  function keptWay(id) {
    try {
      return localStorage.getItem(TOUCH_KEY(id)) !== "touch";
    } catch (e) {
      return true;
    }
  }
  // On a phone (its full screen too, which hides the button), and where
  // the touch bar with the button shows (a narrow window).
  function pointing() {
    if (!pointerWay) return false;
    if (PHONE) return true;
    const bar = $("rv-touchbar");
    return !!bar && getComputedStyle(bar).display !== "none";
  }
  const fingers = new Map(); // pointerId -> { x, y }
  let one = null; // { id, x0, y0, x, y, t, ptr, timer, state: "wait" | "second" | "move" | "drag" | "done" }
  let two = null; // { d0, cx0, cy0, t0, ptr, mode, acc, zoom0, panX0, panY0, lastCy }
  let tapWait = null; // Pointer: a tap's click, held back a moment { x, y, timer }
  let zoom = 1, panX = 0, panY = 0;
  const spread = () => {
    const [a, b] = [...fingers.values()];
    return { d: Math.hypot(a.x - b.x, a.y - b.y), cx: (a.x + b.x) / 2, cy: (a.y + b.y) / 2 };
  };
  function showZoom() {
    canvas.style.transformOrigin = "0 0";
    canvas.style.transform = zoom === 1 ? "" : `translate(${panX}px, ${panY}px) scale(${zoom})`;
    showCursor();
  }
  function unzoom() {
    zoom = 1;
    panX = panY = 0;
    showZoom();
  }
  function touchAt(x, y) {
    return at({ clientX: x, clientY: y });
  }
  function touchSend(x, y, buttons) {
    const p = touchAt(x, y);
    cur.point = p;
    cur.buttons = buttons;
    did({ t: "pointer", x: p.x, y: p.y, buttons }, true);
  }

  // The pointer of the Pointer way: where it is on the device (its pixels,
  // kept with fractions so that slow moves add up), drawn over the picture
  // in the device's own shape for it, at least big enough to see.
  const cursorEl = document.createElement("img");
  cursorEl.className = "rc-cursor";
  cursorEl.alt = "";
  cursorEl.hidden = true;
  stage.appendChild(cursorEl);
  const ARROW = {
    url: "data:image/svg+xml," + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 32 32"><path d="M1.5 1.5v19l4.7-4.5 3.1 7 3-1.4-3-6.8h6.5z" fill="#fff" stroke="#000" stroke-width="1.3" stroke-linejoin="round"/></svg>'),
    w: 32, h: 32, hx: 1, hy: 1,
  };
  function showCursor() {
    const p = cur && cur.ptr;
    if (!p || cur.session == null || !cur.width || canvas.classList.contains("hidden") || !pointing()) {
      cursorEl.hidden = true;
      return;
    }
    const shape = cur.shape || ARROW;
    const r = canvas.getBoundingClientRect(), s = stage.getBoundingClientRect();
    const k = r.width / cur.width;
    const scale = Math.max(k, 32 / Math.max(1, shape.h));
    if (cursorEl.getAttribute("src") !== shape.url) cursorEl.src = shape.url;
    cursorEl.style.width = `${shape.w * scale}px`;
    cursorEl.style.height = `${shape.h * scale}px`;
    const x = r.left - s.left + stage.scrollLeft + p.x * k - shape.hx * scale;
    const y = r.top - s.top + stage.scrollTop + p.y * k - shape.hy * scale;
    cursorEl.style.transform = `translate(${x}px, ${y}px)`;
    cursorEl.hidden = false;
  }
  function ptrHome() {
    if (!cur.ptr) cur.ptr = cur.point ? { x: cur.point.x, y: cur.point.y } : { x: cur.width / 2, y: cur.height / 2 };
    cur.ptr.x = Math.min(cur.width - 1, Math.max(0, cur.ptr.x));
    cur.ptr.y = Math.min(cur.height - 1, Math.max(0, cur.ptr.y));
    return cur.ptr;
  }
  function ptrSend(buttons, now) {
    const p = ptrHome();
    const x = Math.round(p.x), y = Math.round(p.y);
    cur.point = { x, y };
    cur.buttons = buttons;
    // Of moves waiting to go, only the last matters.
    const last = outbox[outbox.length - 1];
    if (!now && last && last.t === "pointer" && last.buttons === buttons) outbox.pop();
    did({ t: "pointer", x, y, buttons }, now);
  }
  function ptrClick(button, times) {
    ptrSend(0, true);
    for (let i = 0; i < times; i++) {
      ptrSend(button, true);
      ptrSend(0, true);
    }
  }
  // A tap held back: clicked now (its time is up, or something else began).
  function tapNow() {
    if (!tapWait) return;
    clearTimeout(tapWait.timer);
    tapWait = null;
    if (cur && cur.session != null) ptrClick(LEFT, 1);
  }
  // Zoomed in, the picture moves along so that the pointer stays in sight.
  function follow() {
    if (zoom === 1) return;
    const r = canvas.getBoundingClientRect(), s = stage.getBoundingClientRect();
    const k = r.width / cur.width, M = 40;
    const w = r.width / zoom, h = r.height / zoom;
    const boxL = r.left - panX, boxT = r.top - panY;
    const L = Math.max(s.left, boxL) + M, R = Math.min(s.right, boxL + w) - M;
    const T = Math.max(s.top, boxT) + M, B = Math.min(s.bottom, boxT + h) - M;
    const x = r.left + cur.ptr.x * k, y = r.top + cur.ptr.y * k;
    let nx = panX, ny = panY;
    if (x < L) nx += L - x;
    else if (x > R) nx -= x - R;
    if (y < T) ny += T - y;
    else if (y > B) ny -= y - B;
    if (nx === panX && ny === panY) return;
    panX = Math.min(0, Math.max(w * (1 - zoom), nx));
    panY = Math.min(0, Math.max(h * (1 - zoom), ny));
    showZoom();
  }
  // The finger moved dx, dy on the screen in dt ms: the pointer moves as
  // far over the picture, up to two and a half times that when quick.
  function ptrMove(dx, dy, dt, buttons) {
    const k = canvas.getBoundingClientRect().width / cur.width;
    const speed = Math.hypot(dx, dy) / Math.max(1, dt);
    const gain = Math.min(2.5, 1 + speed * 0.8) / k;
    const p = ptrHome();
    p.x = Math.min(cur.width - 1, Math.max(0, p.x + dx * gain));
    p.y = Math.min(cur.height - 1, Math.max(0, p.y + dy * gain));
    follow();
    ptrSend(buttons, false);
    if (typing()) keepInSight();
    else showCursor();
  }

  function oneEnds(lettingGo) {
    if (!one) return;
    clearTimeout(one.timer);
    if (one.ptr) {
      if (one.state === "wait" && lettingGo) {
        // A tap: its click waits a moment for a second touch (a drag).
        tapWait = { x: one.x0, y: one.y0, timer: setTimeout(tapNow, DOUBLE) };
      } else if (one.state === "second" && lettingGo) {
        ptrClick(LEFT, 2);
      } else if (one.state === "drag") {
        ptrSend(0, true);
      }
    } else if (one.state === "wait" && lettingGo) {
      touchSend(one.x0, one.y0, 0);
      touchSend(one.x0, one.y0, LEFT);
      touchSend(one.x0, one.y0, 0);
    } else if (one.state === "drag") {
      touchSend(one.x, one.y, 0);
    }
    one = null;
  }
  function touchDown(ev) {
    if (!cur || cur.session == null || !cur.width) return;
    // The keyboard stays open while the screen is tapped.
    if (!typing()) stage.focus({ preventScroll: true });
    closePop();
    try {
      canvas.setPointerCapture(ev.pointerId);
    } catch (e) {}
    fingers.set(ev.pointerId, { x: ev.clientX, y: ev.clientY });
    if (fingers.size === 1) {
      const ptr = pointing();
      one = { id: ev.pointerId, x0: ev.clientX, y0: ev.clientY, x: ev.clientX, y: ev.clientY, t: ev.timeStamp, ptr, state: "wait", timer: 0 };
      if (ptr) {
        ptrHome();
        showCursor();
        // Soon after a tap and near it: a drag if this one moves, two
        // clicks if not.
        if (tapWait && Math.hypot(ev.clientX - tapWait.x, ev.clientY - tapWait.y) < 48) {
          clearTimeout(tapWait.timer);
          tapWait = null;
          one.state = "second";
          return;
        }
        tapNow();
      }
      one.timer = setTimeout(() => {
        if (!one || one.state !== "wait") return;
        if (one.ptr) ptrClick(RIGHT, 1);
        else {
          touchSend(one.x0, one.y0, 0);
          touchSend(one.x0, one.y0, RIGHT);
          touchSend(one.x0, one.y0, 0);
        }
        one.state = "done";
        if (navigator.vibrate) navigator.vibrate(15);
      }, LONG_PRESS);
    } else if (fingers.size === 2) {
      // A second finger: no click or drag from the first after all (a tap
      // held back still clicks).
      if (one) {
        clearTimeout(one.timer);
        if (one.state === "drag") {
          if (one.ptr) ptrSend(0, true);
          else touchSend(one.x, one.y, 0);
        } else if (one.state === "second") {
          ptrClick(LEFT, 1);
        }
        one = null;
      }
      tapNow();
      const s = spread();
      two = { d0: s.d, cx0: s.cx, cy0: s.cy, t0: ev.timeStamp, ptr: pointing(), mode: null, acc: 0, zoom0: zoom, panX0: panX, panY0: panY, lastCy: s.cy };
    }
  }
  function touchMove(ev) {
    const f = fingers.get(ev.pointerId);
    if (!f || !cur || cur.session == null) return;
    f.x = ev.clientX;
    f.y = ev.clientY;
    if (one && one.id === ev.pointerId) {
      if ((one.state === "wait" || one.state === "second") && Math.hypot(f.x - one.x0, f.y - one.y0) > SLOP) {
        clearTimeout(one.timer);
        if (!one.ptr) {
          one.state = "drag";
          touchSend(one.x0, one.y0, 0);
          touchSend(one.x0, one.y0, LEFT);
        } else if (one.state === "second") {
          one.state = "drag";
          ptrSend(0, true);
          ptrSend(LEFT, true);
        } else {
          one.state = "move";
        }
      }
      if (one.ptr) {
        // Still: its first steps count once it has moved past the slop.
        if (one.state === "wait" || one.state === "second") return;
        ptrMove(f.x - one.x, f.y - one.y, ev.timeStamp - one.t, one.state === "drag" ? LEFT : 0);
        one.x = f.x;
        one.y = f.y;
        one.t = ev.timeStamp;
        return;
      }
      one.x = f.x;
      one.y = f.y;
      if (one.state === "drag") {
        const p = touchAt(f.x, f.y);
        cur.point = p;
        cur.buttons = LEFT;
        const last = outbox[outbox.length - 1];
        if (last && last.t === "pointer" && last.buttons === LEFT) outbox.pop();
        did({ t: "pointer", x: p.x, y: p.y, buttons: LEFT }, false);
      }
      return;
    }
    if (!two || fingers.size !== 2) return;
    const s = spread();
    if (!two.mode) {
      if (Math.abs(s.d - two.d0) > 12) two.mode = "zoom";
      else if (Math.hypot(s.cx - two.cx0, s.cy - two.cy0) > 12) two.mode = "scroll";
      else return;
    }
    if (two.mode === "scroll") {
      two.acc += s.cy - two.lastCy;
      two.lastCy = s.cy;
      const up = Math.trunc(two.acc / NOTCH);
      if (!up) return;
      two.acc -= up * NOTCH;
      // At the pointer in the Pointer way, under the fingers in Touch.
      const p = two.ptr ? ptrHome() : touchAt(s.cx, s.cy);
      did({ t: "wheel", x: Math.round(p.x), y: Math.round(p.y), up, right: 0 }, true);
      return;
    }
    // Zoom about the fingers: the point first under them stays under them.
    const r = canvas.getBoundingClientRect();
    const baseX = r.left - panX, baseY = r.top - panY;
    const w = r.width / zoom, h = r.height / zoom;
    const next = Math.min(4, Math.max(1, two.zoom0 * (s.d / Math.max(1, two.d0))));
    const lx = (two.cx0 - baseX - two.panX0) / two.zoom0, ly = (two.cy0 - baseY - two.panY0) / two.zoom0;
    zoom = next;
    panX = Math.min(0, Math.max(w * (1 - zoom), s.cx - baseX - lx * zoom));
    panY = Math.min(0, Math.max(h * (1 - zoom), s.cy - baseY - ly * zoom));
    if (zoom < 1.02) unzoom();
    else showZoom();
  }
  function touchUp(ev) {
    if (!fingers.has(ev.pointerId)) return;
    fingers.delete(ev.pointerId);
    if (one && one.id === ev.pointerId) oneEnds(ev.type === "pointerup");
    if (two && fingers.size < 2) {
      // Two fingers down and up again without moving: a right click where
      // the pointer is.
      if (two.ptr && !two.mode && ev.type === "pointerup" && ev.timeStamp - two.t0 < TWO_TAP) ptrClick(RIGHT, 1);
      two = null;
    }
  }
  for (const [kind, fn] of [["pointerdown", touchDown], ["pointermove", touchMove], ["pointerup", touchUp], ["pointercancel", touchUp]]) {
    canvas.addEventListener(kind, (ev) => {
      if (ev.pointerType !== "touch") return;
      ev.preventDefault();
      ev.stopImmediatePropagation();
      fn(ev);
    }, { capture: true });
  }
  // The button under the screen: says the way the fingers work now.
  function touchButton() {
    const b = $("rv-touch");
    if (!b) return;
    setIcon(b.querySelector(".ic"), pointerWay ? "pointer" : "touch");
    b.lastElementChild.textContent = pointerWay ? "Pointer" : "Touch";
    b.title = pointerWay ? "Your finger moves a pointer, as on a touchpad. Tap to click where you touch instead"
      : "Your finger clicks where it touches. Tap to move a pointer instead, as on a touchpad";
    showCursor();
    floatSync();
  }
  $("rv-touch").addEventListener("click", () => {
    if (!cur) return;
    pointerWay = !pointerWay;
    try {
      if (pointerWay) localStorage.removeItem(TOUCH_KEY(cur.device.id));
      else localStorage.setItem(TOUCH_KEY(cur.device.id), "touch");
    } catch (e) {}
    tapNow();
    if (cur && cur.width && pointerWay) ptrHome();
    touchButton();
    toast(pointerWay
      ? "Pointer: your finger moves it. Tap to click, tap and then drag to drag, two fingers to scroll; a long press or a two-finger tap right-clicks."
      : "Touch: a tap clicks where you touch, a long press right-clicks, a drag drags, two fingers scroll.", 5000);
  });

  // ---------- typing with the phone's own keyboard ----------
  // The Keyboard button opens it over a hidden field. What it types is
  // read as the change to that field (so composing, corrections and
  // suggestions arrive as the letters they end with): letters taken back
  // go as Backspace, new ones as the characters themselves, a new line as
  // Enter. The field keeps one space before the cursor so that Backspace
  // always has something to take. A keyboard plugged in or paired sends
  // its keys as on a computer. While it is open the picture keeps its size
  // and the device is not asked to change its own.
  const BASE = " ";
  typeField = document.createElement("textarea");
  typeField.className = "rv-type-field";
  for (const [k, v] of [["autocapitalize", "off"], ["autocomplete", "off"], ["autocorrect", "off"], ["spellcheck", "false"], ["aria-label", "Type on the device"], ["enterkeyhint", "enter"]]) typeField.setAttribute(k, v);
  typeField.value = BASE;
  let typed = BASE;
  document.body.appendChild(typeField);
  function typing() {
    return !!typeField && document.activeElement === typeField;
  }
  const tap = (code, key) => {
    did({ t: "key", key, code, down: true }, true);
    did({ t: "key", key, code, down: false }, true);
  };
  function typedNow() {
    if (!cur || cur.session == null) return;
    const now = typeField.value;
    let same = 0;
    while (same < typed.length && same < now.length && typed[same] === now[same]) same++;
    const gone = [...typed.slice(same)].length;
    for (let i = 0; i < gone; i++) tap("Backspace", "Backspace");
    for (const c of now.slice(same)) {
      if (c === "\n") tap("Enter", "Enter");
      else tap("", c);
    }
    typed = now;
    // Back to the one space, between words, so the field never grows.
    if (!now.startsWith(BASE) || now.length > 64 || now.endsWith("\n")) {
      typeField.value = BASE;
      typed = BASE;
    }
  }
  typeField.addEventListener("input", (ev) => {
    if (ev.isComposing) return;
    typedNow();
  });
  typeField.addEventListener("compositionend", typedNow);
  typeField.addEventListener("keydown", (ev) => {
    ev.stopPropagation();
    if (!cur || cur.session == null) return;
    // A real key (a keyboard plugged in): as on a computer.
    if (ev.keyCode !== 229 && ev.key !== "Unidentified" && !ev.isComposing && ev.code) {
      key(ev, true);
      return;
    }
  });
  typeField.addEventListener("keyup", (ev) => {
    ev.stopPropagation();
    if (!cur || cur.session == null) return;
    if (ev.keyCode !== 229 && ev.key !== "Unidentified" && !ev.isComposing && ev.code) key(ev, false);
  });
  typeField.addEventListener("blur", () => {
    $("rv-type").setAttribute("aria-pressed", "false");
    keyboardUp = false;
    keepInSight();
    stageResized();
    floatSync();
  });
  $("rv-type").addEventListener("click", () => {
    if (typing()) {
      typeField.blur();
      return;
    }
    typeField.value = BASE;
    typed = BASE;
    roomBefore = window.innerHeight;
    keyboardUp = false;
    typeField.focus({ preventScroll: true });
    $("rv-type").setAttribute("aria-pressed", "true");
    floatSync();
  });
  // The phone's keyboard put away by the phone itself (its own key, Back)
  // leaves the field focused: seen as the window getting its height back.
  let roomBefore = 0, keyboardUp = false;
  window.addEventListener("resize", () => {
    if (!typing()) return;
    if (window.innerHeight < roomBefore - 100) keyboardUp = true;
    else if (keyboardUp && window.innerHeight >= roomBefore - 24) typeField.blur();
    keepInSight();
  });
  // While the keyboard is up the picture keeps its size, its top where it
  // was, and moves up only as far as keeps the pointer (where the typing
  // goes) in sight above the keyboard.
  function keepInSight() {
    if (!typing() || !cur || !cur.width) {
      stage.classList.remove("typing");
      if (canvas.style.top) {
        canvas.style.top = "";
        showCursor();
      }
      return;
    }
    stage.classList.add("typing");
    const p = cur.ptr || cur.point;
    const k = (parseFloat(canvas.style.width) || canvas.offsetWidth) / cur.width;
    const tall = canvas.offsetHeight * zoom, room = stage.clientHeight;
    const y = p ? p.y * k * zoom + panY : 0;
    const shift = Math.max(0, Math.min(tall - room, y - room * 0.6));
    canvas.style.top = shift > 0 ? `${-Math.round(shift)}px` : "";
    showCursor();
  }

  // Keys, while the screen has the focus. Each is remembered until it is
  // let go, so that none stays held on the device when the focus leaves.
  function key(ev, down) {
    if (!cur || cur.session == null || ev.isComposing) return;
    ev.preventDefault();
    ev.stopPropagation();
    if (ev.code === 'Escape' && !ev.ctrlKey && !ev.altKey && !ev.metaKey && (cur.keptReceiveEsc || receiver.active())) {
      cur.keptReceiveEsc = down;
      if (down) receiver.cancel(true);
      return;
    }
    // Ctrl + Esc leaves full screen: the one press Kagaz keeps for
    // itself there, where every other key is the device's. (In a window
    // it is the device's too.)
    if (ev.code === "Escape" && (cur.keptEsc || (down && full && ev.ctrlKey && !ev.altKey && !ev.shiftKey && !ev.metaKey))) {
      cur.keptEsc = down;
      if (down && !ev.repeat) fullScreen(false);
      return;
    }
    if (down && !ev.repeat) locks(ev);
    const id = ev.code || ev.key;
    if (down) cur.held.set(id, { key: ev.key, code: ev.code });
    else cur.held.delete(id);
    // A lock key let go: the device toggled with it; it is told how the
    // key stands here now, in case the two were apart.
    if (!down && LOCKS.includes(ev.code)) setTimeout(askLocks, 80);
    const send = () => did({ t: "key", key: ev.key, code: ev.code, down }, true);
    // Paste: what was copied here goes ahead of the key.
    const paste = down && !ev.repeat && ((ev.ctrlKey && ev.code === "KeyV") || (ev.shiftKey && ev.code === "Insert"));
    if (paste) pushClipboard(true).finally(send);
    else send();
  }
  stage.addEventListener("keydown", (ev) => key(ev, true));
  stage.addEventListener("keyup", (ev) => key(ev, false));
  function releaseKeys(state, quietly) {
    if (!state) return;
    if (!quietly && state.session != null && state === cur) {
      for (const k of state.held.values()) did({ t: "key", key: k.key, code: k.code, down: false }, true);
    }
    state.held.clear();
  }
  stage.addEventListener("blur", () => {
    releaseKeys(cur);
    wantKeys();
  });
  stage.addEventListener("focus", () => {
    pushClipboard(true);
    wantKeys();
    askLocks();
  });
  window.addEventListener("focus", () => {
    if (cur && cur.session != null) pushClipboard(true);
    wantKeys();
    askLocks();
  });
  window.addEventListener("blur", () => {
    if (PHONE) return; // Downloads require the phone user's Get copied files action.
    receiver.blur();
    // Keys held when the window lost the focus are let go there by
    // whatever took it; the device is told the same.
    releaseKeys(cur);
    wantKeys();
  });

  // ---------- this computer's own keys ----------
  // Print Screen, the Windows key, Alt + Tab and the system's other
  // shortcuts never reach a page: this computer acts on them itself. The
  // window can ask for them (remote_keys), and then they go to the
  // device, and only there: a press is never acted on by both. When it
  // asks is the person's choice for the device (settings.system_keys):
  // in full screen only (nothing of this computer shows then), whenever
  // Kagaz is in front with the pointer on it, or never. Never while a
  // card or question of Kagaz's own has the keys.
  const KEY_MODES = [
    ["full-screen", "Full screen only"],
    ["window", "Window active, pointer inside"],
    ["never", "Never: they stay here"],
  ];
  const keyMode = () => (cur && cur.settings && cur.settings.system_keys) || "full-screen";
  let pointerIn = document.documentElement.matches(":hover");
  let keysSaid = "", keysTurn = Promise.resolve(), keysLater = null, keysLogged = 0;
  // This computer asleep or locked: the keys stay here; and after either,
  // they go to the device again only once the picture is clicked.
  let resting = null, keysAfterClick = false;
  function wantKeys() {
    wantPinch();
    const mode = keyMode();
    const here = !resting && !keysAfterClick && !!cur && cur.session != null && !cur.away && document.activeElement === stage && card.classList.contains("hidden");
    const on = here && (mode === "window" ? pointerIn : mode === "full-screen" && full);
    const focused = document.hasFocus();
    const say = `${on}:${focused}`;
    clearTimeout(keysLater);
    if (say === keysSaid) return;
    const tell = () => {
      keysSaid = say;
      keysTurn = keysTurn.then(() => invoke("remote_keys", { on, focused })).then((held) => {
        if (keysLogged++ < 8) log(`this computer's own keys: ${held ? "to the device" : "here"}`);
      }).catch(() => {});
    };
    // Taken at once; given back a moment later, when it is known what
    // else changed with it (the pointer leaves and the focus goes in the
    // same instant when the system puts a question of its own on top).
    if (on) tell();
    else keysLater = setTimeout(tell, 150);
  }
  // ---------- a pinch ----------
  // Two fingers spread or closed on the touchpad zoom what is under the
  // pointer on the device, not Kagaz's own page: while a device's screen
  // shows, the window keeps the webview from enlarging the page
  // (remote_pinch) and tells how far the fingers have spread. That goes
  // on as Ctrl + wheel, a notch for every eighth wider or narrower: what
  // Windows itself makes of a pinch on its own touchpad, and what
  // programs everywhere take for zoom.
  //
  // Ctrl is pressed once as the pinch starts and held until the fingers
  // lift, the notches following a moment after the press: Windows takes
  // a session's keys and its mouse in by separate ways, so a press, a
  // notch and a release sent in the same instant can reach a program
  // out of order, and the notch then scrolls.
  let pinchSaid = false, pinchDone = 0;
  const PINCH_CTRL = { key: "Control", code: "ControlLeft", pinch: true };
  let pinchReady = 0, pinchUp = 0, pinchWheel = 0, pinchLetGo = 0;
  function wantPinch() {
    const on = !!cur && cur.session != null && !cur.away;
    if (on === pinchSaid) return;
    pinchSaid = on;
    invoke("remote_pinch", { on }).then((found) => {
      if (on) log(found ? "a pinch here zooms on the device" : "this webview's own pinch could not be turned off");
    }).catch(() => {});
  }
  function pinchWheelNow() {
    pinchWheel = 0;
    if (!pinchUp || !cur || cur.session == null) {
      pinchUp = 0;
      return;
    }
    const p = cur.point || { x: Math.round(cur.width / 2), y: Math.round(cur.height / 2) };
    did({ t: "wheel", x: p.x, y: p.y, up: pinchUp, right: 0 }, true);
    pinchUp = 0;
  }
  // The pinch's own Ctrl let go, once its last notch has gone.
  function pinchLift(after) {
    clearTimeout(pinchLetGo);
    pinchLetGo = setTimeout(() => {
      pinchLetGo = 0;
      if (pinchWheel) return pinchLift(after);
      if (cur && cur.held.get("ControlLeft") === PINCH_CTRL) {
        cur.held.delete("ControlLeft");
        did({ t: "key", key: "Control", code: "ControlLeft", down: false }, true);
      }
    }, after);
  }
  function pinch(scale, begin, end) {
    if (begin) pinchDone = 0;
    if (end) return pinchLift(120);
    if (begin || !cur || cur.session == null || cur.away || !(scale > 0)) return;
    const steps = Math.trunc(Math.log(scale) / Math.log(1.125));
    const up = steps - pinchDone;
    if (!up) return;
    if (!pinchDone) log("a pinch, passed on as zoom");
    pinchDone = steps;
    // With Ctrl already held here, the device has it held too.
    if (!cur.held.has("ControlLeft") && !cur.held.has("ControlRight")) {
      cur.held.set("ControlLeft", PINCH_CTRL);
      did({ t: "key", key: "Control", code: "ControlLeft", down: true }, true);
      pinchReady = performance.now() + 60;
    }
    pinchUp += up;
    if (!pinchWheel) pinchWheel = setTimeout(pinchWheelNow, Math.max(0, pinchReady - performance.now()));
    // Should the fingers' lifting never be told.
    pinchLift(1500);
  }

  document.documentElement.addEventListener("mouseenter", () => {
    pointerIn = true;
    wantKeys();
  });
  document.documentElement.addEventListener("mouseleave", () => {
    pointerIn = false;
    wantKeys();
  });

  // A row of keys pressed in order and let go in reverse.
  function press(keys) {
    for (const [k, code] of keys) did({ t: "key", key: k, code, down: true }, true);
    for (const [k, code] of [...keys].reverse()) did({ t: "key", key: k, code, down: false }, true);
  }
  const KEYS = [
    ["Ctrl + Alt + Del", [["Control", "ControlLeft"], ["Alt", "AltLeft"], ["Delete", "Delete"]]],
    ["Windows key", [["Meta", "MetaLeft"]]],
    ["Alt + Tab", [["Alt", "AltLeft"], ["Tab", "Tab"]]],
    ["Esc", [["Escape", "Escape"]]],
    ["Print Screen", [["PrintScreen", "PrintScreen"]]],
    ["Alt + F4", [["Alt", "AltLeft"], ["F4", "F4"]]],
  ];

  // ---------- the clipboard ----------
  // What is copied on the device arrives by itself (remote_view.rs sets
  // this computer's clipboard). What is copied here is offered to the
  // device whenever the person comes back to the viewer.
  async function pushClipboard(quietly) {
    if (!cur || cur.session == null) return false;
    const state = cur;
    try {
      const sent = await invoke("remote_clipboard_push", { session: state.session, asked: !quietly });
      if (cur !== state) return false;
      const offered = sent.picture || sent.characters != null;
      if (quietly) return offered;
      toast(sent.picture ? `Offered this computer's clipboard picture to ${cur.device.name}. Paste there to use it.`
        : sent.characters == null ? "There is no text or picture on this computer's clipboard."
        : `Offered ${sent.characters} characters to ${cur.device.name}. Paste there to use them.`);
      return offered;
    } catch (e) {
      if (!quietly && cur === state) toast(sentence(e));
      return false;
    }
  }

  // ---------- files ----------
  // Files go the way chosen for the device (remote_view.rs): through
  // Kagaz's drive there, with Windows asking where to save them (or
  // their folder opening); by its clipboard, to be pasted there; or over
  // SSH. A computer running Kagaz takes them by itself. Without `paths`
  // the person is asked which files. Dropped on its screen, they come
  // with the point they were let go at (`point`).
  async function sendFiles(paths, point) {
    if (!cur || cur.session == null) return;
    if (!cur.info?.files) {
      toast('This session does not support file transfer.', 8000);
      return;
    }
    closePop();
    const there = cur.device.name;
    try {
      const at = point ? [point.x, point.y] : null;
      const sent = await invoke("remote_send_files", { session: cur.session, paths: paths || null, at });
      if (!sent.count) return;
      const what = sent.count === 1 ? "the file" : `${sent.count} files`;
      if (sent.how === "drop") {
        toast(`Saving ${what} where you let go on ${there}.`, 8000);
        log(`files dropped by the drive, ${sent.count}`);
      } else if (sent.how === "ask") {
        toast(`On ${there}, Windows asks where to save ${what}.`, 8000);
        log(`files sent by the drive, ${sent.count}, asked where`);
      } else if (sent.how === "open") {
        toast(`${what[0].toUpperCase() + what.slice(1)} opened in a folder on ${there} (the Kagaz drive).`, 8000);
        log(`files sent by the drive, ${sent.count}, folder opened`);
      } else if (sent.how === "ssh") {
        toast(`Sent ${what} to ${sent.folder} on ${there} over SSH.`, 8000);
        log(`files sent over SSH, ${sent.count}`);
      }
    } catch (e) {
      toast(sentence(e), 8000);
    }
    stage.focus();
  }
  // Files copied on the computer come here when this window loses the
  // focus: the person may be off to paste them in a folder here.
  window.addEventListener("blur", () => {
    if (!cur || cur.session == null || cur.away || !cur.info || cur.info.speaks !== "rdp" || cur.device.paired) return;
    invoke("remote_fetch_their_files", { session: cur.session, big: false }).catch(() => {});
  });

  // Files dragged here from this computer. To a Windows computer they
  // are put on the Kagaz drive at once, and Kagaz's helper there holds a
  // real Windows drag of them at its pointer (remote_drag_begin); when it
  // does, the button is pressed there, the drag moves with this one, and
  // letting go drops them there as any drop: into a folder, onto the
  // desktop, into a program or a page's upload box. Let go before the
  // helper holds it (it starts once a session), they are saved where
  // that was. Elsewhere (a computer running Kagaz, one whose files are to
  // be pasted) they go the way chosen for the device. Tauri says where in
  // the page's own pixels here (Linux, macOS), in the screen's on Windows.
  function dragAt(position) {
    if (!position || !cur || cur.session == null || cur.away || canvas.classList.contains("hidden")) return null;
    const k = /Windows/.test(navigator.userAgent) ? window.devicePixelRatio || 1 : 1;
    const ev = { clientX: position.x / k, clientY: position.y / k };
    const r = canvas.getBoundingClientRect();
    if (ev.clientX < r.left || ev.clientX >= r.right || ev.clientY < r.top || ev.clientY >= r.bottom) return null;
    return at(ev);
  }
  // The pointer there, with the button held once the drag is.
  function dragMove(p, now) {
    const buttons = cur.drag && cur.drag.pressed ? LEFT : 0;
    cur.point = p;
    cur.buttons = buttons;
    const last = outbox[outbox.length - 1];
    if (!now && last && last.t === "pointer" && last.buttons === buttons) outbox.pop();
    did({ t: "pointer", x: p.x, y: p.y, buttons }, now);
  }
  function dragPress() {
    const d = cur && cur.drag;
    if (!d || !d.ready || d.pressed || !d.over) return;
    d.pressed = true;
    dragMove(d.over, true);
    log("files dragged: held there");
  }
  // The held drag let go of without a drop there: Escape ends it.
  function dragLetGo(d) {
    if (!d.pressed) return;
    did({ t: "key", key: "Escape", code: "Escape", down: true }, true);
    did({ t: "key", key: "Escape", code: "Escape", down: false }, true);
    d.pressed = false;
    if (d.over) dragMove(d.over, true);
  }
  async function dragEnter(payload) {
    if (!cur || cur.session == null || cur.away) return;
    if (!cur.device.paired && !KagazRdpModes.windowsHelpers(cur.device) && !KagazRdpModes.unixHelper(cur.device)) return;
    const paths = (payload && payload.paths) || [];
    if (!paths.length || cur.drag) return;
    const d = { paths, id: null, ready: false, pressed: false, over: dragAt(payload.position), state: cur };
    cur.drag = d;
    toast(`Let go where they should go on ${cur.device.name}.`, 4000);
    if (d.over) dragMove(d.over, false);
    try {
      d.id = await invoke("remote_drag_begin", { session: d.state.session, paths });
    } catch (e) {
      log(`files dragged: ${sentence(e)}`);
    }
    // Over before the drive had them (they went the device's way): the
    // helper there is not to hold them.
    if (d.id && (!cur || cur.drag !== d)) {
      invoke("remote_drag_end", { session: d.state.session, id: d.id, pressed: false, at: null }).catch(() => {});
    }
  }
  function dragReady(p) {
    const d = cur && cur.drag;
    if (!d || d.id !== p.id) return;
    if (p.failed) {
      log(`files dragged: the helper there did not start (${p.failed})`);
      if (KagazRdpModes.unixHelper(cur.device)) helperNotice();
      return;
    }
    d.ready = true;
    dragPress();
  }
  function dragOver(position) {
    const d = cur && cur.drag;
    if (!d) return;
    d.over = dragAt(position);
    if (!d.over) return;
    if (d.ready && !d.pressed) dragPress();
    else dragMove(d.over, false);
  }
  function dragLeave() {
    const d = cur && cur.drag;
    if (!d) return;
    cur.drag = null;
    dragLetGo(d);
    if (d.id) invoke("remote_drag_end", { session: cur.session, id: d.id, pressed: false, at: null }).catch(() => {});
    log("files dragged away again");
  }
  async function dropped(payload) {
    const d = cur && cur.drag;
    if (!cur || cur.session == null || cur.away) return;
    // Files dragged out of the computer, let go back on its window: not
    // sent back to it.
    if (cur.dragOut) return;
    cur.drag = null;
    const paths = (payload && payload.paths) || (d && d.paths) || [];
    if (!paths.length) return;
    const p = dragAt(payload && payload.position);
    if (!d || !d.id) {
      // Not to be dragged there: the way chosen for the device.
      sendFiles(paths, p);
      return;
    }
    const there = cur.device.name;
    if (d.pressed && p) {
      dragMove(p, true);
      d.pressed = false;
      dragMove(p, true);
      try {
        const end = await invoke("remote_drag_end", { session: cur.session, id: d.id, pressed: true, at: null });
        if (end.effect === 0) toast(`Nothing there took the files on ${there}.`, 6000);
        log(`files dropped there, effect ${end.effect}`);
      } catch (e) {
        toast(sentence(e), 8000);
      }
      return;
    }
    // Let go off its screen, or before the drag was held there.
    dragLetGo(d);
    try {
      const end = await invoke("remote_drag_end", { session: cur.session, id: d.id, pressed: false, at: p ? [p.x, p.y] : null });
      if (end.how === "saving") {
        const what = paths.length === 1 ? "the file" : `${paths.length} files`;
        toast(`Saving ${what} where you let go on ${there}.`, 8000);
        log(`files dropped before the drag was held there, ${paths.length}`);
      } else {
        sendFiles(paths);
      }
    } catch (e) {
      toast(sentence(e), 8000);
    }
  }

  // Large files take a moment to be got ready for the drive.
  function sendReady(p) {
    if (!cur || !(p.total > 20e6)) return;
    toast(p.done >= p.total ? "Ready; opening it there…" : `Getting the files ready: ${Math.floor((p.done / p.total) * 100)}%`, 4000);
  }

  const size = (bytes) => (bytes < 1000 ? `${bytes} bytes` : bytes < 1e6 ? `${Math.round(bytes / 1000)} KB` : megabytes(bytes));
  // How the files offered are getting on (see `Sending` in the core).
  function sending(news) {
    const there = cur.device.name;
    if (news.state === "offered") {
      const one = news.names.length === 1;
      cur.offer = { waiting: true };
      // Said until they go or are withdrawn: nothing happens until then.
      toast(`Waiting for a paste on ${there}: ${one ? news.names[0] : `${news.names.length} files`} (${size(news.bytes)}). `
        + `Open a folder there and press Ctrl + V.`, 10 * 60 * 1000);
      log(`files offered ${news.names.length}, ${news.bytes} bytes`);
    } else if (news.state === "going") {
      if (cur.offer) cur.offer.waiting = false;
      toast(`Sending ${news.name}: ${Math.floor((news.sent / Math.max(news.size, 1)) * 100)}%`, 10000);
    } else if (news.state === "taken") {
      if (cur.offer) cur.offer.waiting = false;
      toast(`${news.name} is on ${there}.`);
      log(`file taken, ${news.size} bytes`);
    } else if (news.state === "step") {
      // The clipboard's own steps, for the log only.
      log(`files: ${news.step}`);
    } else if (news.state === "withdrawn") {
      log(`files withdrawn${cur.offer && cur.offer.waiting ? " before they were pasted" : ""}`);
      // Worth saying only while they were still waiting to be pasted.
      if (cur.offer && cur.offer.waiting) toast("The files are no longer on offer: something else was copied since.", 8000);
      cur.offer = null;
    } else if (news.state === "failed") {
      toast(sentence(news.why), 6000);
      log("files not sent");
    } else if (news.state === "theirsbig") {
      // Copied there, more than is fetched without asking.
      const what = news.count === 1 ? "a file" : `${news.count} files`;
      toast(`${what[0].toUpperCase() + what.slice(1)} copied on ${there} (${size(news.bytes)}). Click to bring them here to paste.`, 12000, () => {
        invoke("remote_fetch_their_files", { session: cur.session, big: true }).catch(() => {});
      });
      log(`files copied there, ${news.count}, ${news.bytes} bytes: asked first`);
    } else if (news.state === "fetching") {
      if (news.total > 20e6 && news.done < news.total) {
        toast(`Bringing the files copied on ${there} here: ${Math.floor((news.done / Math.max(news.total, 1)) * 100)}%`, 4000);
      }
    } else if (news.state === "fetched") {
      if (PHONE) {
        toast('Saving received files on this phone…', 10000);
        return;
      }
      const what = news.count === 1 ? "The file" : `The ${news.count} files`;
      toast(`${what} copied on ${there} can be pasted here now (Ctrl + V in a folder).`, 8000);
      log(`files copied there fetched, ${news.count}`);
    }
  }

  // ---------- the tools ----------
  let popFor = null;
  function closePop() {
    pop.classList.add("hidden");
    pop.replaceChildren();
    if (popFor) $(popFor).setAttribute("aria-expanded", "false");
    popFor = null;
  }
  function openPop(tool, cls, children) {
    const again = popFor === tool;
    closePop();
    if (again) return false;
    pop.className = "rc-pop " + cls;
    pop.replaceChildren(...children);
    popFor = tool;
    $(tool).setAttribute("aria-expanded", "true");
    return true;
  }

  $("rv-keys").addEventListener("click", () => {
    const list = KEYS.map(([word, keys]) => {
      const b = button("", word, () => {
        press(keys);
        closePop();
        stage.focus();
      });
      b.setAttribute("role", "menuitem");
      return b;
    });
    // A phone keeps its own keys (Home, the app switcher, and Alt + Tab
    // even from a keyboard plugged in): only the keys to send are listed.
    // A keyboard plugged in types on the device as on a computer.
    if (PHONE) {
      if (openPop("rv-keys", "keys", [el("strong", "", "Send keys"), ...list])) pop.setAttribute("role", "menu");
      return;
    }
    // And where this computer's own keys go, for this device.
    const where = el("label", "rc-keys-where");
    const choose = el("select");
    for (const [v, words] of KEY_MODES) {
      const o = el("option", "", words);
      o.value = v;
      o.selected = keyMode() === v;
      choose.append(o);
    }
    choose.addEventListener("change", () => {
      cur.settings = { ...cur.settings, system_keys: choose.value };
      if (choose.value === "full-screen") delete cur.settings.system_keys;
      if (hooks.settings) hooks.settings(cur.device.id, cur.settings);
      wantKeys();
    });
    where.append(el("span", "", `Print Screen, the Windows key, Alt + Tab and this computer's other keys go to ${cur.device.name}`), choose);
    if (openPop("rv-keys", "keys", [el("strong", "", "Send keys"), ...list, where])) pop.setAttribute("role", "menu");
  });

  for (const [id, watching] of [["rv-mode-control", false], ["rv-mode-watch", true]]) {
    $(id).addEventListener("click", () => {
      if (!cur) return;
      cur.watching = watching;
      outbox = [];
      modeButtons();
      invoke("page_log", { line: `remote: ${watching ? "watching" : "in control"}` }).catch(() => {});
      stage.focus();
    });
  }

  $("rv-clip").addEventListener("click", () => {
    if (PHONE && cur?.session != null) {
      const state = cur;
      const paste = button('', 'Paste clipboard', async () => {
        closePop();
        if (await pushClipboard(true) && cur === state) {
          press([["Control", "ControlLeft"], ["v", "KeyV"]]);
          toast('Clipboard sent to the computer.');
        }
      });
      const send = button('', 'Send files…', () => sendFiles());
      send.disabled = !state.info?.files;
      const receive = button('', 'Get copied files', async () => {
        closePop();
        try {
          await invoke('remote_fetch_their_files', { session: state.session, big: false });
          if (cur === state) toast('Fetching files copied on the computer. Copy files there first if nothing arrives.', 8000);
        } catch (_) { if (cur === state) toast('Could not fetch copied files. Try again.', 6000); }
      });
      receive.disabled = !state.info?.files;
      const tools = [el('strong', '', 'Clipboard & files'), paste, send, receive];
      if (KagazRdpModes.unixHelper(state.device)) tools.push(button('', 'Start session helper…', () => {
        closePop();invoke('remote_helper_start',{session:state.session}).catch(e=>toast(sentence(e),8000));
      }));
      openPop('rv-clip', 'clipboard', tools);
      return;
    }
    closePop();
    pushClipboard(false);
    stage.focus();
  });

  $("rv-file").addEventListener("click", () => sendFiles());

  async function refreshScreen() {
    if (!cur || cur.session == null || !cur.info?.refresh || cur.refreshing) return;
    const state = cur, session = state.session;
    closePop();
    state.refreshing = true;
    $("rv-refresh").disabled = true;
    try {
      await invoke("remote_refresh", { session });
      if (cur === state && state.session === session) {
        log("fresh screen requested");
        toast("Fresh screen requested. If it stays frozen, reconnect to the computer.", 5000);
      }
    } catch (_) {
      if (cur === state && state.session === session) toast("Could not request a fresh screen. Reconnect to the computer.", 5000);
    } finally {
      state.refreshing = false;
      if (cur === state && state.session === session) {
        $("rv-refresh").disabled = !state.info?.refresh;
        stage.focus();
      }
    }
  }
  $("rv-refresh").addEventListener("click", refreshScreen);

  $("rv-sound").addEventListener("click", () => {
    if (!cur || cur.session == null) return;
    closePop();
    cur.soundOff = !cur.soundOff;
    did({ t: "sound", on: !cur.soundOff }, true);
    soundButton();
    toast(cur.soundOff ? `${cur.device.name}'s sound is off here for now.` : `${cur.device.name}'s sound plays here again.`);
    stage.focus();
  });

  const megabytes = (bytes) => (bytes >= 1e9 ? `${(bytes / 1e9).toFixed(2)} GB` : `${(bytes / 1e6).toFixed(bytes >= 1e7 ? 0 : 1)} MB`);
  let lastReading = null;
  // The responses measured lately: the middle one and the slowest (and
  // with `take`, they are let go, for the next five seconds' line).
  function response(take) {
    if (!cur || !cur.responses.length) return null;
    const sorted = [...cur.responses].sort((a, b) => a - b);
    const out = { middle: Math.round(sorted[Math.floor(sorted.length / 2)]), worst: Math.round(sorted[sorted.length - 1]), count: sorted.length };
    if (take) cur.responses = [];
    else if (cur.responses.length > 40) cur.responses = cur.responses.slice(-40);
    return out;
  }
  function numbersLine(r) {
    const timing = KagazRemoteTiming.labels(r.delay, cur.timing.read());
    const parts = [timing.network, timing.response];
    if (lastReading && r.seconds > lastReading.seconds) {
      const rate = ((r.received - lastReading.received) * 8) / (r.seconds - lastReading.seconds) / 1e6;
      parts.push(`${rate.toFixed(rate >= 10 ? 0 : 1)} Mbit/s now`);
    }
    parts.push(`${megabytes(r.received + r.sent)} this session`);
    return parts.join(" · ");
  }

  $("rv-picture").addEventListener("click", () => {
    if (!cur) return;
    const s = cur.settings || {};
    const slider = el("span", "rc-slider");
    const range = el("input");
    range.type = "range";
    range.min = 0;
    range.max = 10;
    range.setAttribute("aria-label", "Sharper to smoother");
    slider.append(el("span", "", "Sharper"), range, el("span", "", "Smoother"));
    const autoLabel = el("label", "switch");
    const auto = el("input");
    auto.type = "checkbox";
    auto.checked = s.picture == null;
    autoLabel.append(auto, " Adjust by itself to the connection");
    const sizeLabel = el("label", "switch");
    const own = el("input");
    own.type = "checkbox";
    own.checked = !!cur.ownSize;
    sizeLabel.append(own, " Show at the device's own size, not fitted to the window");
    const line = el("p", "muted");
    line.id = "rv-numbers";
    const show = (r) => {
      if (r && auto.checked) range.value = r.picture;
      range.disabled = auto.checked;
      if (r) line.textContent = numbersLine(r);
    };
    range.value = s.picture == null ? 0 : s.picture;
    show(lastReading);
    const keep = () => {
      const value = auto.checked ? null : Number(range.value);
      cur.settings = { ...cur.settings, picture: value };
      if (value == null) delete cur.settings.picture;
      did({ t: "picture", value }, true);
      if (hooks.settings) hooks.settings(cur.device.id, cur.settings);
      range.disabled = auto.checked;
    };
    range.addEventListener("change", keep);
    auto.addEventListener("change", keep);
    own.addEventListener("change", () => {
      cur.ownSize = own.checked;
      stage.classList.toggle("own-size", own.checked);
      fit();
    });
    const chooses = !cur.info || cur.info.picture_setting;
    const note = el("p", "muted", chooses
      ? "Smoother lets the device send areas of many colours as JPEG, when its VNC server can."
      : "Over Remote Desktop the computer suits its picture to the connection and draws its screen at this window's size.");
    // What cannot be chosen here is not offered.
    const parts = chooses ? [slider, autoLabel, sizeLabel] : [sizeLabel];
    // A Windows computer reached over Remote Desktop can draw and encode
    // its screen with its graphics chip (H.264): Windows' own settings,
    // which Kagaz can turn on there (Windows asks for an administrator).
    const windows = cur.info && cur.info.speaks === "rdp" && KagazRdpModes.windowsHelpers(cur.device);
    if (windows) {
      const chip = el("div", "rv-chip-gpu");
      const drawChip = () => {
        const via = (lastReading && lastReading.via) || "";
        const h264 = /H\.264 \d/.test(via);
        const on = !!(cur.settings && cur.settings.graphics_chip);
        chip.replaceChildren(
          el("strong", "", "Its graphics chip"),
          el("p", "muted small", h264 ? "Its pictures come as H.264, encoded by Windows there."
            : on ? "Turned on there; it takes effect once Windows there is signed out and in again."
              : "Its pictures come without H.264: its processor draws and encodes them, which lags more."),
        );
        const b = el("button", "", on ? "Put back as it was" : "Use it there…");
        b.type = "button";
        b.addEventListener("click", async () => {
          b.disabled = true;
          toast(`On ${cur.device.name}, Windows asks for an administrator: answer it there. Press nothing there until it shows.`, 120000);
          try {
            const said = await invoke("remote_graphics", { session: cur.session, on: !on });
            cur.settings = { ...cur.settings, graphics_chip: !on };
            if (on) delete cur.settings.graphics_chip;
            if (hooks.settings) hooks.settings(cur.device.id, cur.settings);
            toast(said, 15000);
            log(`its graphics chip ${on ? "put back" : "turned on"} there`);
          } catch (e) {
            toast(sentence(e), 10000);
          }
          b.disabled = false;
          drawChip();
        });
        const row = el("div", "rc-buttons start");
        row.append(b);
        chip.append(row);
      };
      drawChip();
      parts.push(chip);
    }
    const refresh = button("", "Refresh screen", refreshScreen);
    refresh.disabled = !cur.info?.refresh || !!cur.refreshing;
    refresh.title = $("rv-refresh").title;
    if (openPop("rv-picture", "picture", [el("strong", "", "Picture"), refresh, ...parts, line, note])) {
      pop.removeAttribute("role");
      pop._show = show;
    }
  });

  // The delay in the chip and the numbers in the picture panel, each second.
  async function readNumbers() {
    if (!cur || cur.session == null) return;
    const state = cur, session = state.session;
    try {
      const r = await invoke("remote_numbers", { session });
      if (cur !== state || state.session !== session) return;
      setChip(r.delay);
      if (popFor === "rv-picture" && pop._show) pop._show(r);
      lastReading = r;
    } catch (e) {}
  }
  setInterval(readNumbers, 1000);

  // How the viewer does, in numbers, in Kagaz's log every five seconds
  // while something moves: pictures a second, how long one takes to
  // paint, how much reached the page.
  setInterval(() => {
    if (!cur || cur.session == null) return;
    const now = { at: performance.now(), frames: cur.frames, paintMs: cur.paintMs, bytes: cur.bytes, work: lastReading ? lastReading.work : null, sound: lastReading ? lastReading.sound : null };
    const was = cur.told;
    cur.told = now;
    if (!was || now.frames === was.frames) return;
    const seconds = (now.at - was.at) / 1000;
    const frames = now.frames - was.frames;
    // And from the session itself: how much of each second went into
    // what the device sent (decoding its picture), and how that came.
    const r = lastReading;
    const work = r && was.work != null && r.work >= was.work ? `, ${Math.round((r.work - was.work) / seconds)} ms of work a second` : "";
    const answer = response(true);
    const answered = answer ? `, estimated input-to-next-frame ${KagazRemoteTiming.duration(answer.middle)} (slowest ${KagazRemoteTiming.duration(answer.worst)}, of ${answer.count})` : "";
    log(`${(frames / seconds).toFixed(1)} updates/s, ${((now.paintMs - was.paintMs) / frames).toFixed(2)} ms to paint one, `
      + `${((now.bytes - was.bytes) / seconds / 1e6).toFixed(1)} MB/s to the page, network minimum ${r ? KagazRemoteTiming.duration(r.delay) ?? "unknown" : "unknown"}${work}${answered}`
      + (r && was.sound != null && r.sound > was.sound ? `, sound ${Math.round((r.sound - was.sound) / seconds / 1000)} kB/s` : "")
      + (r && r.via ? `; ${r.via}` : "")
      + (r && r.sound_via ? `; sound by the ${r.sound_via}` : ""));
  }, 5000);

  // Full screen is the window's own, not the page's: a page's full
  // screen ends with Esc, and Esc in a session belongs to the device.
  // Where the window cannot (a browser in the tests), the page's serves.
  let full = false;
  function fullIcon() {
    setIcon($("rv-full").querySelector(".ic"), full ? "unfull" : "full");
    $("rv-full").title = full ? "Leave full screen (Ctrl + Esc)" : "Full screen";
    $("rv-full").setAttribute("aria-label", $("rv-full").title);
  }
  async function fullScreen(on) {
    if (on === full) return;
    // A phone: Kagaz's bars step aside and Android's hide (a swipe in from
    // the edge shows them for a moment); a handle at the top keeps the
    // tools, and Back leaves. An iPhone does the page's part only.
    if (PHONE) {
      try {
        await invoke("remote_fullscreen", { on });
      } catch (e) {}
      full = on;
      phoneFull();
      return;
    }
    try {
      full = await invoke("remote_fullscreen", { on });
    } catch (e) {
      const root = document.documentElement;
      try {
        if (on && root.requestFullscreen) await root.requestFullscreen();
        else if (!on && document.fullscreenElement) await document.exitFullscreen();
        full = on;
      } catch (e2) {
        if (on) toast("Full screen is not available here.");
      }
    }
    fullIcon();
    wantKeys();
    if (on && full && cur && cur.session != null) {
      toast(`Ctrl + Esc leaves full screen.${keyMode() === "never" ? "" : ` Print Screen, the Windows key and Alt + Tab go to ${cur.device.name} meanwhile.`}`, 5000);
    }
  }
  // ---------- a phone's full screen ----------
  // Nothing of Kagaz over the device's screen but a small handle at its
  // top, as in Microsoft's Windows App: a tap opens the tools (the
  // keyboard, Pointer or Touch, keys to send, smaller and bigger, and
  // leaving full screen), a drag moves it along the top out of the way.
  // Left alone it closes and fades; it stays while the keyboard is up or
  // the keys to send are open, so that either can be put away.
  const float = el("div", "rc-float hidden");
  float.setAttribute("role", "toolbar");
  float.setAttribute("aria-label", "Session tools");
  const grip = document.createElement("button");
  grip.type = "button";
  grip.className = "rc-float-grip";
  setIcon(grip, "down");
  const tools = el("span", "rc-float-tools hidden");
  const FLOAT_TOOLS = [
    ["keyboard", "Keyboard", "rv-type"],
    ["pointer", "Pointer", "rv-touch"],
    ["grid", "Send keys", "rv-keys"],
    ["minus", "Smaller", "rv-smaller"],
    ["plus", "Bigger", "rv-bigger"],
    ["unfull", "Leave full screen", null],
  ];
  const floatButtons = FLOAT_TOOLS.map(([icon, label, id]) => {
    const b = document.createElement("button");
    b.type = "button";
    b.title = label;
    b.setAttribute("aria-label", label);
    setIcon(b, icon);
    // The phone's keyboard stays up while the tools are used.
    b.addEventListener("pointerdown", (ev) => ev.preventDefault());
    b.addEventListener("click", (ev) => {
      ev.stopPropagation();
      if (!id) {
        fullScreen(false);
        return;
      }
      $(id).click();
      floatSync();
      floatLater();
    });
    tools.appendChild(b);
    return b;
  });
  float.append(grip, tools);
  stage.appendChild(float);
  let floatOpen = false, floatTimer = 0, floatX = null, gripDrag = null, gripMoved = false;
  // The tools as they are now: the keyboard up, the fingers' way, the
  // size's ends.
  function floatSync() {
    if (float.classList.contains("hidden")) return;
    const [kb, way, , smaller, bigger] = floatButtons;
    kb.setAttribute("aria-pressed", String(typing()));
    setIcon(way, pointerWay ? "pointer" : "touch");
    way.title = pointerWay ? "Pointer: your finger moves it. Tap for Touch" : "Touch: a tap clicks there. Tap for Pointer";
    way.setAttribute("aria-label", way.title);
    smaller.disabled = $("rv-smaller").disabled;
    bigger.disabled = $("rv-bigger").disabled;
  }
  // Along the top, wholly on the screen.
  function floatPlace() {
    if (float.classList.contains("hidden")) return;
    const half = float.offsetWidth / 2, room = stage.clientWidth;
    const x = floatX == null ? room / 2 : floatX;
    float.style.left = `${Math.round(Math.min(room - half - 4, Math.max(half + 4, x)))}px`;
  }
  function floatSet(open) {
    floatOpen = open;
    tools.classList.toggle("hidden", !open);
    float.setAttribute("aria-expanded", String(open));
    grip.setAttribute("aria-label", open ? "Hide the tools" : "Show the tools");
    grip.title = grip.getAttribute("aria-label");
    floatSync();
    floatPlace();
    floatLater();
  }
  function floatLater() {
    float.classList.remove("idle");
    clearTimeout(floatTimer);
    floatTimer = setTimeout(() => {
      if (popFor || typing()) {
        floatLater();
        return;
      }
      if (floatOpen) floatSet(false);
      else float.classList.add("idle");
    }, floatOpen ? 5000 : 2500);
  }
  grip.addEventListener("pointerdown", (ev) => {
    ev.preventDefault();
    gripDrag = { x0: ev.clientX, at: float.offsetLeft };
    gripMoved = false;
    try {
      grip.setPointerCapture(ev.pointerId);
    } catch (e) {}
    float.classList.remove("idle");
    clearTimeout(floatTimer);
  });
  grip.addEventListener("pointermove", (ev) => {
    if (!gripDrag) return;
    const dx = ev.clientX - gripDrag.x0;
    if (!gripMoved && Math.abs(dx) < 8) return;
    gripMoved = true;
    floatX = gripDrag.at + dx;
    floatPlace();
  });
  for (const kind of ["pointerup", "pointercancel"]) {
    grip.addEventListener(kind, () => {
      gripDrag = null;
      floatLater();
    });
  }
  grip.addEventListener("click", (ev) => {
    ev.stopPropagation();
    if (gripMoved) {
      gripMoved = false;
      return;
    }
    floatSet(!floatOpen);
  });
  window.addEventListener("resize", floatPlace);
  // Into or out of a phone's full screen.
  function phoneFull() {
    const root = document.documentElement;
    if (full) root.dataset.rvFull = "on";
    else delete root.dataset.rvFull;
    float.classList.toggle("hidden", !full);
    clearTimeout(floatTimer);
    if (full) {
      floatX = null;
      floatSet(false);
      KagazNav.push("full", () => fullScreen(false));
      toast("Full screen. Back, or the handle at the top, brings the bars back.", 3500);
    } else {
      floatOpen = false;
      KagazNav.pop("full");
    }
    fullIcon();
    wantKeys();
    stageResized();
  }

  // The system may take the window out of full screen by itself.
  async function fullScreenNow() {
    if (PHONE) return; // the page holds it there
    try {
      full = await invoke("remote_fullscreen", { on: null });
    } catch (e) {
      full = !!document.fullscreenElement;
    }
    fullIcon();
    wantKeys();
  }
  $("rv-full").addEventListener("click", () => {
    closePop();
    fullScreen(!full);
    stage.focus();
  });
  document.addEventListener("fullscreenchange", fullScreenNow);

  // The window is being closed with a session open (main.rs holds it
  // back): that ends the session, so the person is asked.
  // Both are said to this window alone (each session has its own): heard
  // through the window's own ear, which hears what is said to all too.
  const events = window.__TAURI__ && window.__TAURI__.event;
  const mine = window.__TAURI__ && window.__TAURI__.webviewWindow && window.__TAURI__.webviewWindow.getCurrentWebviewWindow
    ? window.__TAURI__.webviewWindow.getCurrentWebviewWindow() : null;
  const hear = (name, fn) => (mine ? mine.listen(name, fn) : events.listen(name, fn));
  if (events && events.listen) {
    hear("remote-pinch", (ev) => pinch(ev.payload.scale, ev.payload.begin, ev.payload.end));
    hear("remote-rest", (ev) => rest(ev.payload));
    hear("remote-send-ready", (ev) => sendReady(ev.payload));
    hear("tauri://drag-enter", (ev) => dragEnter(ev.payload));
    hear("tauri://drag-over", (ev) => dragOver(ev.payload && ev.payload.position));
    hear("tauri://drag-leave", () => dragLeave());
    hear("tauri://drag-drop", (ev) => dropped(ev.payload));
    hear("remote-drag-ready", (ev) => dragReady(ev.payload));
    hear('remote-receive-ready', ev => receiver.ready(ev.payload));
    hear("remote-receiving", () => {
      if (cur) toast(`Receiving files from ${cur.device.name}… Choose their folder here when asked.`, 0);
    });
    // Files from the computer arrived here (remote_view.rs's `arrived`).
    hear("remote-received", (ev) => {
      const r = ev.payload || {};
      if (!cur) return;
      const what = r.count === 1 ? (PHONE ? "An item" : "A file") : `${r.count} ${PHONE ? "items" : "files"}`;
      if (!r.kept) {
        toast(r.why ? `Files from ${cur.device.name} could not be saved: ${r.why}` : `${what} from ${cur.device.name}: not saved.`, 0);
        log(`files from the device not kept, ${r.count}`);
        return;
      }
      const folder = String(r.folder || "the folder");
      toast(`${what} from ${cur.device.name} saved in ${folder}. Click to open the folder.`, 0, () => {
        invoke("show_in_folder", { path: String(r.first || r.folder) }).catch(() => {});
      });
      log(`files from the device kept, ${r.count}`);
    });
    // Kagaz put a line in Windows' Run box there: run by the person, who
    // sees where it is (Kagaz cannot see what has the focus there).
    hear("remote-run-box", () => {
      if (!cur || cur.session == null) return;
      toast(`On ${cur.device.name}, press Enter in the Run box to start the helper.`, 20000);
      log("run box: line pasted, waiting for Enter there");
    });
    hear('remote-helper-terminal', () => {
      if (cur) toast('In the Ubuntu terminal, check the Kagaz helper command and press Enter. Then choose Enable for this session in its small window. Install this Kagaz build on Ubuntu first if the command is unavailable.',0);
    });
    hear('remote-helper-status', ev => {
      if (!cur || ev.payload?.session !== cur.session) return;
      cur.helperWorkarea = ev.payload?.ready ? ev.payload.workarea : null;
      toast(ev.payload?.ready ? 'Ubuntu session helper is ready for file dragging.' : 'Could not reach the Ubuntu session helper. Check that the session port is reachable, then start it again.',0);
    });
    hear("remote-close-asked", async () => {
      receiver.cancel(true);
      if (cur && cur.session != null) {
        const yes = await KagazAsk.confirm(
          hooks.window ? `End the session with ${cur.device.name}?` : `Close Kagaz and end the session with ${cur.device.name}?`,
          hooks.window ? "End session" : "Close Kagaz", "Everything open on it stays open there.", "Stay");
        if (!yes) {
          if (!cur.away) stage.focus();
          return;
        }
      }
      invoke("remote_close_window").catch(() => {});
    });
  }

  // A narrow window's tools under the picture do what the bar's do.
  document.querySelectorAll("#rv-touchbar button[data-tool]").forEach((b) => b.addEventListener("click", () => $(b.dataset.tool).click()));
  // A click on the screen closes an open panel.
  stage.addEventListener("pointerdown", (ev) => {
    if (ev.target === stage) closePop();
    if (keysAfterClick && !resting) {
      keysAfterClick = false;
      wantKeys();
    }
  });

  // ---------- this computer sleeping, waking, locking ----------
  // (remote_view.rs's watch_rest.) Before a sleep the session ends here,
  // cleanly, rather than lie open across it; after waking it is opened
  // again once this computer is on a network (remote-wake.js). Locking
  // only gives the keys back.
  function wakeCard(title, text) {
    showCard(el("h3", "", title), el("p", "muted", text),
      buttons(button("", leave(), () => close()), button("accent", "Connect again", () => connect())));
  }
  const wake = KagazRemoteWake.create({
    connect: (last, n, of) => {
      log(`connecting again after waking, try ${n} of ${of}`);
      return connect(null, { last });
    },
    show: (what) => {
      if (!cur) return;
      const name = cur.device.name;
      if (what === "paused") wakeCard("Paused while this computer sleeps", `The session with ${name} connects again when this computer wakes.`);
      else if (what === "network") wakeCard("Waiting for this computer's network", `This computer is awake but not on a network yet. The session with ${name} connects again as soon as it is.`);
      else wakeCard(`${name} has not answered yet`, "Trying again in a few seconds.");
    },
  });
  function rest(what) {
    // Kagaz's main window hears this too; the one with the session says it.
    if (cur) log(`this computer ${what === "woke" ? "woke" : what === "online" ? "is on a network" : "is " + what}`);
    if (what === "sleeping" || what === "locked") {
      resting = what;
      keysAfterClick = true;
      releaseKeys(cur);
      wantKeys();
    }
    if (what === "sleeping" && cur && (cur.session != null || wake.active())) {
      const state = cur;
      attempt++;
      closePipe(state);
      receiver.disable();
      if (state.session != null) invoke("remote_disconnect", { session: state.session }).catch(() => {});
      state.session = null;
      wake.sleeping();
    }
    if (what === "woke" || what === "unlocked") {
      if (resting === "sleeping" || what === "unlocked") resting = null;
      if (what === "woke") wake.woke();
      wantKeys();
    }
    if (what === "online") wake.online();
  }

  // The device's settings changed (behind the session window's gear, or
  // on its page): where this computer's keys go follows at once; the
  // rest at the next connection.
  function settings(next) {
    if (!cur) return;
    cur.settings = { ...next };
    wantKeys();
  }

  return { open, close, shown, settings, isOpen: () => !!cur };
})();
