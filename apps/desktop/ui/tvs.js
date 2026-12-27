// TVs & displays: the TVs the person added and the ones found nearby, and
// every way this device can show its screen on one: Kagaz's own sender
// (Miracast, over the network, or Wi-Fi Direct from Linux), a second
// screen (Linux), and the system's own (Windows' Cast, the phone's Cast
// screen, Samsung DeX, AirPlay on a Mac). Nothing reaches a TV until the
// person presses a button here, and the system's own prompt (the
// desktop's sharing dialog, Android's) comes first.
//
// Layout: the TVs first, each a card with its state and one main button
// (mirror, or stop while mirroring); the other ways in a sheet; news in a
// snackbar at the bottom, a failure inside the card it belongs to. A
// card's state is a word or two on one line and changes only when the
// state does: the session's running numbers (pictures a second, the
// stream's speed) are in the TV's sheet, so nothing on the page moves
// while mirroring.
//
// A phone's session has switches, for privacy: the screen hidden (the TV
// gets a blur) and the sound's place (the TV or the phone). Every session
// starts hidden. Under the mirroring TV's card: Show everything (or Hide
// everything), and a chip each for the screen and the sound. The same
// switches are in the phone's notification, quick panel and floating
// button; a change made there shows here.
// Uses app.js's globals: $, invoke, listen; ask.js's KagazAsk; icons.js's
// KagazIcons.

const KagazTvs = (() => {
  const OS = window.__KAGAZ_OS__ || "gnome";
  const PHONE = OS === "android" || OS === "ios";
  const SAMSUNG = /SM-|Samsung/i.test(navigator.userAgent);
  const DEVICE = PHONE ? "phone" : "computer";
  let saved = [];
  let found = [];
  let scanning = false;
  let lastScan = 0;
  let showing = null; // the TV this screen is on now
  let playing = false; // its picture is on the TV (before that: connecting)
  let line = ""; // the session's latest news, in full, for the TV's sheet
  let sheetLine = null; // where an open sheet shows it
  let sw = null; // a phone session's switches: { live, screenHidden, soundOnTv, sound }
  let failed = {}; // TV name -> why its last try failed
  let syncSheet = null; // sets an open sheet's switches as they stand

  // What the person calls it; t.name stays the TV's own, which it is
  // found and reached by.
  const shown = (t) => t.nickname || t.name;

  function el(tag, cls, text) {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text != null) e.textContent = text;
    return e;
  }

  function button(cls, text, onClick, label) {
    // Text, or nodes (an icon and its word).
    const b = el("button", cls, typeof text === "string" ? text : null);
    if (text && typeof text !== "string") b.append(text);
    b.type = "button";
    if (label) b.setAttribute("aria-label", label);
    b.addEventListener("click", onClick);
    return b;
  }

  const icon = (name) => {
    const i = el("span", "ic");
    i.innerHTML = KagazIcons.svg(name);
    return i;
  };
  const withIcon = (name, word) => {
    const b = document.createDocumentFragment();
    b.append(icon(name), el("span", "", word));
    return b;
  };

  // The snackbar: a short line at the bottom that goes by itself.
  let toastTimer = null;
  function toast(text, long) {
    const t = $("tvs-toast");
    t.textContent = text;
    t.classList.remove("hidden");
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => t.classList.add("hidden"), long ? 8000 : 4000);
  }

  // For the Home tile.
  function homeWords(t) {
    if (showing === t.name) return `Showing this ${DEVICE}`;
    const here = found.find((f) => f.name === t.name);
    return here ? (here.mirror ? "Ready to mirror" : "On the network") : t.model || "TV";
  }

  // The TV's state in a few words, and how it should look.
  function state(t) {
    if (showing === t.name) {
      if (!playing) return { text: "Connecting…", tone: "on" };
      return { text: sw && sw.screenHidden ? "Hidden" : "Mirroring", tone: "on" };
    }
    if (failed[t.name]) return { text: "Did not connect", tone: "bad" };
    const here = found.find((f) => f.name === t.name);
    if (here && here.mirror) return { text: "Ready", tone: "ok" };
    if (here) return { text: "On the network, not taking mirroring now", tone: "" };
    return { text: lastScan ? "Not found on this network" : "Looking…", tone: "" };
  }

  // Kagaz's own: this device's screen on the TV.
  async function show(t, what) {
    if (showing) return;
    delete failed[t.name];
    try {
      if (OS === "android") {
        await invoke("tv_phone", { what: "consent" });
      } else if (OS === "gnome" && what !== "extend") {
        toast("Choose what to share in the desktop's dialog.");
      }
      await invoke("tv_show", { name: t.name, what });
      showing = t.name;
      playing = false;
      line = "";
    } catch (e) {
      failed[t.name] = String(e);
    }
    render();
  }

  // The system's own way.
  async function system(what) {
    try {
      const said = PHONE ? await invoke("tv_phone", { what }) : await invoke("tv_system_sender");
      toast(said, true);
    } catch (e) {
      toast(String(e), true);
    }
  }

  // A TV's sheet (a bottom sheet on a phone, a dialog on a computer, as
  // for every simple device): Material's list rows, each an icon, a name,
  // one short line and what tapping does (an arrow opens something, a
  // switch turns something on); the TV itself last. On a phone it closes
  // with a drag down, a tap above it or Back (ask.js), so it has no Close.
  function sheet(t) {
    const ways = [];
    if (PHONE) {
      if (OS === "ios") ways.push({ icon: "cast", name: "Screen Mirroring", what: "The iPhone's own, for TVs with AirPlay", go: () => system("systemCast") });
      else ways.push({ icon: "cast", name: "Android's Cast", what: "The phone's own, with every app's sound", go: () => system("systemCast") });
      if (SAMSUNG) ways.push({ icon: "computer", name: "Samsung DeX", what: "A separate desktop on the TV", go: () => system("dex") });
    } else {
      if (OS === "gnome") {
        ways.push({ icon: "picture", name: "Mirror one window", what: "Only the window you choose", go: () => show(t, "window"), disabled: !!showing });
        ways.push({ icon: "screens", name: "Second screen", what: "The TV as a new monitor", go: () => show(t, "extend"), disabled: !!showing });
      }
      const own = {
        windows: ["Windows' Cast", "Win+K; also reaches TVs on no network"],
        macos: ["AirPlay", "The Mac's own, for TVs with AirPlay"],
        gnome: ["GNOME Network Displays", "The system's own sender, if installed"],
      }[OS] || ["The system's own sender", ""];
      ways.push({ icon: "cast", name: own[0], what: own[1], go: () => system("system") });
    }
    KagazAsk.ask((dlg, finish) => {
      dlg.classList.add("sheet", "tv-sheet");
      dlg.appendChild(el("h3", "ask-title", shown(t)));
      const st = state(t);
      const model = t.model && !t.name.includes(t.model) ? t.model : "";
      const about = (words) => [t.nickname ? t.name : "", model, words].filter(Boolean).join(" · ");
      const now = el("p", "tv-sheet-state muted small", about(st.text));
      dlg.appendChild(now);
      // The session's news as it comes: here there is room for it.
      sheetLine = el("p", "tv-sheet-line small", showing === t.name ? line : "");
      sheetLine.setAttribute("aria-live", "polite");
      sheetLine.classList.toggle("hidden", showing !== t.name || !line);
      dlg.appendChild(sheetLine);
      if (failed[t.name]) dlg.appendChild(el("p", "cap-warn small", failed[t.name]));
      const at = found.find((f) => f.name === t.name);
      if (at && at.volume) dlg.appendChild(volumeRow(t, "sheet").row);
      const list = el("div", "tv-ways");
      const section = (text) => list.appendChild(el("div", "tv-way-section", text));
      // One row: icon, name and line, then the row's end (an arrow, a
      // switch, a chevron).
      const row = (tag, cls, c, end) => {
        const r = el(tag, "tv-way" + (cls ? " " + cls : ""));
        const words = el("span", "tv-way-words");
        words.appendChild(el("span", "tv-way-name", c.name));
        if (c.what) words.appendChild(el("span", "tv-way-what", c.what));
        r.append(icon(c.icon), words);
        if (end) r.appendChild(end);
        list.appendChild(r);
        return r;
      };
      const opens = (c) => {
        const b = row("button", c.danger ? "danger-text" : "", c, c.danger ? null : icon("forward"));
        b.type = "button";
        b.disabled = !!c.disabled;
        b.addEventListener("click", () => {
          finish(null);
          c.go();
        });
        return b;
      };
      const controls = () => {
        // What the TV gets, each with its switch and, beside it, the
        // shortcut that turns the same (tvs.rs: the desktop's shortcuts
        // portal on Linux, which asks once; Windows and macOS directly).
        // Off and still while this TV is not mirroring.
        section("While mirroring");
        const mac = OS === "macos";
        const keys = (k) => (mac ? "⌃⌥" + k : "Ctrl+Alt+" + k);
        const turns = (what, c, key, isOn) => {
          const box = el("input", "tv-switch");
          box.type = "checkbox";
          box.setAttribute("role", "switch");
          box.setAttribute("aria-label", c.name);
          const end = el("span", "tv-way-end");
          if (key) {
            end.appendChild(el("kbd", "tv-key", keys(key)));
            box.setAttribute("aria-keyshortcuts", `Control+Alt+${key}`);
          }
          end.appendChild(box);
          const r = row("label", "tv-way-turn", c, end);
          box.addEventListener("change", () => turn(what, box.checked));
          return () => {
            const live = showing === t.name && !!(sw && sw.live);
            box.disabled = !live || (what === "sound" && !sw.sound);
            box.checked = live && isOn();
            r.classList.toggle("off", box.disabled);
          };
        };
        const sync = [
          turns("screen", { icon: "tv", name: "Screen on TV", what: "Off, the TV shows a blur" }, "", () => !sw.screenHidden),
          turns("sound", { icon: "speaker", name: "Sound on TV", what: "Off, it plays here" }, "S", () => sw.sound && sw.soundOnTv),
          turns("all", { icon: "eye", name: "Everything", what: "Screen and sound" }, "H", () => !sw.screenHidden && (!sw.sound || sw.soundOnTv)),
        ];
        syncSheet = () => {
          sync.forEach((f) => f());
          now.textContent = about(state(t).text);
        };
        syncSheet();
      };
      // Its remote control: for TVs with Google's system so far, and said
      // where there is none, so that nobody looks for it.
      const can = at && at.remote;
      opens({
        icon: "remote",
        name: "Remote control",
        what: can ? "Arrows, volume, power, typing and apps" : at ? "Kagaz has one for Google TV and Android TV so far" : "When the TV is on this network",
        go: () => remote(t),
        disabled: !can,
      });
      // A TV that is mirroring: what it gets comes first.
      const first = !PHONE && showing === t.name;
      if (first) controls();
      section("Other ways");
      ways.forEach(opens);
      if (!PHONE && !first) controls();
      if (OS === "android" && sw) {
        // Where a mirroring session's switches can also be reached.
        section("While mirroring");
        const box = el("input", "tv-switch");
        box.type = "checkbox";
        box.setAttribute("role", "switch");
        box.checked = !!sw.floating;
        box.addEventListener("change", async () => {
          const wanted = box.checked;
          try {
            sw = Object.assign({}, sw, await invoke("tv_control", { what: "float", on: wanted }));
          } catch (e) {
            toast(String(e));
          }
          // Android's own screen may be asking first; the switch shows
          // on once that is allowed.
          box.checked = !!sw.floating;
          if (wanted && !sw.floating) toast("Allow Kagaz to appear on top in Android's screen, then turn this on again.", true);
        });
        row("label", "", { icon: "floating", name: "Floating button", what: "Controls over every app" }, box);
        // The quick panel's tiles: Android's own offer where it has one
        // (13 and later), else the steps, in this phone's words, folded
        // away until asked for.
        const tiles = { icon: "grid", name: "Quick panel buttons", what: "Show, Screen and Sound on TV" };
        if (sw.tiles) {
          const b = row("button", "", tiles, icon("plus"));
          b.type = "button";
          b.addEventListener("click", () => invoke("tv_control", { what: "tiles", on: true }).catch((e) => toast(String(e))));
        } else {
          const fold = icon("down");
          fold.classList.add("tv-fold");
          const b = row("button", "", Object.assign(tiles, { what: "How to add them" }), fold);
          b.type = "button";
          b.setAttribute("aria-expanded", "false");
          const steps = SAMSUNG
            ? ["Swipe down twice from the top.", "Tap ⋮, then Edit buttons.", "Find Show on TV, Screen on TV and Sound on TV at the top.", "Drag each one down, then tap Done."]
            : ["Swipe down twice from the top.", "Tap the pencil.", "Find Show on TV, Screen on TV and Sound on TV.", "Drag each one up among your tiles."];
          const ol = el("ol", "tv-steps small hidden");
          steps.forEach((x) => ol.appendChild(el("li", "", x)));
          list.appendChild(ol);
          b.addEventListener("click", () => {
            const open = ol.classList.toggle("hidden") === false;
            b.setAttribute("aria-expanded", String(open));
          });
        }
      }
      list.appendChild(el("div", "tv-way-rule"));
      opens({ icon: "tag", name: "Nickname", what: t.nickname ? `The TV's own name is ${t.name}` : "Your own name for this TV", go: () => rename(t) });
      opens({ icon: "bin", name: "Remove this TV", danger: true, go: () => remove(t) });
      dlg.appendChild(list);
      if (!PHONE) {
        const actions = el("div", "actions");
        actions.appendChild(button("", "Close", () => finish(null)));
        dlg.appendChild(actions);
      }
    });
  }

  // The apps a TV most likely has, by the package Android TV knows them by.
  const APPS = [
    ["YouTube", "com.google.android.youtube.tv"],
    ["Netflix", "com.netflix.ninja"],
    ["Prime Video", "com.amazon.amazonvideo.livingroom"],
    ["JioHotstar", "in.startv.hotstar"],
    ["Spotify", "com.spotify.tv.android"],
  ];
  let remoteNews = null; // the open remote's ear for the TV's news

  // The TV's remote control: paired once with a code the TV shows, then
  // connected for as long as this is open. On a computer the arrow keys,
  // Enter and Backspace work it too.
  function remote(t) {
    let away = false;
    const owner = globalThis.crypto?.randomUUID?.() || `remote-${Date.now()}-${Math.random()}`;
    const request = (command, args = {}) => invoke(command, { ...args, owner });
    const ask = KagazAsk.ask((dlg, finish) => {
      dlg.classList.add("sheet", "tv-sheet", "tv-remote");
      const head = el("div", "tv-remote-head");
      const words = el("div", "tv-remote-words");
      const state = el("p", "tv-sheet-state muted small", "Connecting…");
      state.setAttribute("role", "status");
      words.append(el("h3", "ask-title", shown(t)), state);
      head.append(words);
      const body = el("div", "tv-remote-body");
      dlg.append(head, body);
      if (!PHONE) {
        const actions = el("div", "actions");
        actions.append(button("", "Close", () => finish(null)));
        dlg.append(actions);
      }
      const bad = (e) => {
        state.textContent = String(e);
        state.className = "tv-sheet-state small cap-warn";
      };
      const calm = (text) => {
        state.textContent = text;
        state.className = "tv-sheet-state muted small";
      };
      let live = false;
      const send = (what, args) => {
        if (live) request(what, args).catch(bad);
      };
      const press = (key) => send("tv_remote_press", { key });

      // A button of the remote. Held down, an arrow or the volume goes on.
      const key = (name, face, label, cls, repeats) => {
        const b = el("button", "tv-key-btn" + (cls ? " " + cls : ""));
        b.type = "button";
        b.append(typeof face === "string" ? icon(face) : face);
        b.setAttribute("aria-label", label);
        b.title = label;
        let timer = null;
        const stop = () => {
          clearTimeout(timer);
          timer = null;
        };
        b.addEventListener("pointerdown", (e) => {
          if (e.button) return;
          press(name);
          if (!repeats) return;
          const again = () => {
            if (!live || !b.isConnected) return stop();
            press(name);
            timer = setTimeout(again, 130);
          };
          stop();
          timer = setTimeout(again, 450);
        });
        ["pointerup", "pointerleave", "pointercancel"].forEach((n) => b.addEventListener(n, stop));
        // The focus stays where it was, so that Enter keeps meaning OK.
        b.addEventListener("mousedown", (e) => e.preventDefault());
        // A press by the keyboard or a screen reader has no pointer.
        b.addEventListener("click", (e) => e.detail === 0 && press(name));
        return b;
      };

      const controls = () => {
        live = true;
        calm("Connected");
        const pad = el("div", "tv-pad");
        const ok = key("ok", el("span", "", "OK"), "OK", "tv-pad-ok");
        pad.append(
          key("up", "up", "Up", "tv-pad-up", true),
          key("left", "back", "Left", "tv-pad-left", true),
          ok,
          key("right", "forward", "Right", "tv-pad-right", true),
          key("down", "down", "Down", "tv-pad-down", true)
        );
        const row = (...b) => {
          const r = el("div", "tv-keys");
          r.append(...b);
          return r;
        };
        const nav = row(key("back", "goBack", "Back"), key("home", "home", "Home"), key("input", "enter", "Input"));
        const sound = row(key("volume-down", "minus", "Quieter", "", true), key("mute", "mute", "Mute"), key("volume-up", "plus", "Louder", "", true));
        const play = row(key("rewind", "rewind", "Rewind", "", true), key("play-pause", "playPause", "Play or pause"), key("forward", "fastForward", "Fast forward", "", true));
        const form = el("form", "tv-type");
        const input = el("input");
        input.type = "text";
        input.placeholder = "Type on the TV";
        input.autocomplete = "off";
        input.spellcheck = false;
        input.setAttribute("aria-label", "Text for the TV");
        input.setAttribute("enterkeyhint", "send");
        const go = el("button", "", "Send");
        go.type = "submit";
        form.append(input, go);
        const hint = el("p", "muted small", "Open a search or a text box on the TV first; what you send takes the place of what is in it.");
        form.addEventListener("submit", (e) => {
          e.preventDefault();
          send("tv_remote_text", { text: input.value });
        });
        const apps = el("div", "tv-apps");
        for (const [name, app] of APPS) {
          const b = button("tv-chip", name, () => send("tv_remote_app", { app }), `Open ${name} on the TV`);
          b.dataset.app = app;
          apps.append(b);
        }
        // On a phone a finger that slips on the pad is not a drag of the sheet.
        pad.addEventListener("touchstart", (e) => e.stopPropagation(), { passive: true });
        head.append(key("power", "power", "Turn the TV on or off", "tv-power"));
        body.replaceChildren(pad, nav, sound, play, form, hint, apps);
        if (!PHONE) body.append(el("p", "muted small", "The arrow keys, Enter and Backspace work too."));
        dlg.scrollTop = 0;
        ok.focus({ preventScroll: true });
      };

      dlg.addEventListener("keydown", (e) => {
        if (!live || e.ctrlKey || e.altKey || e.metaKey || e.target.tagName === "INPUT") return;
        const to = { ArrowUp: "up", ArrowDown: "down", ArrowLeft: "left", ArrowRight: "right", Backspace: "back" }[e.key];
        if (!to) return;
        e.preventDefault();
        press(to);
      });

      // Asked for by a button: only then does the TV show anything.
      const pairing = () => {
        live = false;
        calm("Pair or reconnect");
        const why = el("p", "", "Pair once, and this " + DEVICE + " is a remote for the TV. The TV will show a code to type here. If it worked before, try connecting again first.");
        const show = button("accent", "Show the code on the TV", async () => {
          show.disabled = true;
          calm("Asking the TV…");
          try {
            await request("tv_remote_pair", { name: t.name });
            if (away) return request("tv_remote_close").catch(() => {});
            typing();
          } catch (e) {
            bad(e);
            show.disabled = false;
          }
        });
        body.replaceChildren(why, show, button("", "Try connecting again", connect));
        show.focus();
      };
      const typing = () => {
        calm("The TV shows a code");
        const form = el("form", "tv-code");
        const label = el("label", "", "The code on the TV");
        const input = el("input");
        input.type = "text";
        input.maxLength = 6;
        input.autocomplete = "off";
        input.spellcheck = false;
        input.setAttribute("autocapitalize", "characters");
        input.setAttribute("enterkeyhint", "done");
        label.append(input);
        const go = el("button", "accent", "Pair");
        go.type = "submit";
        form.append(label, go);
        form.addEventListener("submit", async (e) => {
          e.preventDefault();
          if (go.disabled) return;
          go.disabled = true;
          calm("Pairing…");
          try {
            await request("tv_remote_code", { code: input.value.trim() });
            if (!away) await connect();
          } catch (err) {
            bad(err);
            go.disabled = false;
            input.select();
          }
        });
        body.replaceChildren(form, button("link", "Show a new code", pairing));
        input.focus();
      };
      const connect = async () => {
        if (away) return;
        live = false;
        calm("Connecting…");
        try {
          const paired = await request("tv_remote_open", { name: t.name });
          // Put away while it was connecting.
          if (away) return request("tv_remote_close").catch(() => {});
          paired ? controls() : pairing();
        } catch (e) {
          bad(e);
          body.replaceChildren(button("accent", "Try again", connect));
        }
      };
      remoteNews = { owner, receive: (n) => {
        if (n.kind === "on" && live) calm(n.on ? "On" : "Asleep: press the power button to turn it on");
        if (n.kind === "app") body.querySelectorAll(".tv-apps button").forEach((b) => b.classList.toggle("now", b.dataset.app === n.app));
        if (n.kind === "volume") hearVolumes();
        if (n.kind === "closed") {
          live = false;
          head.querySelectorAll(".tv-power").forEach((b) => b.remove());
          bad(n.why);
          body.replaceChildren(button("accent", "Connect again", connect));
        }
      }};
      connect();
    });
    ask.then(() => {
      away = true;
      if (remoteNews?.owner === owner) remoteNews = null;
      request("tv_remote_close").catch(() => {});
    });
    return ask;
  }
  listen("tv-remote", (e) => {
    if (remoteNews && remoteNews.owner === e.payload.owner) remoteNews.receive(e.payload.news);
  });

  async function rename(t) {
    const nickname = await KagazAsk.name("Nickname for this TV", shown(t), "Save", `Leave it empty to use the TV's own name, ${t.name}.`);
    if (nickname === null) return;
    try {
      saved = await invoke("tv_nickname", { name: t.name, nickname });
    } catch (e) {
      toast(String(e), true);
    }
    render();
    if (typeof KagazHome !== "undefined") KagazHome.devicesChanged();
  }

  async function remove(t) {
    if (!(await KagazAsk.confirm(`Remove ${shown(t)} from your TVs?`, "Remove TV", "The TV stays as it is; a search finds it again."))) return;
    try {
      saved = await invoke("tv_forget", { name: t.name });
    } catch (e) {
      toast("Could not remove it: " + e);
    }
    render();
    if (typeof KagazHome !== "undefined") KagazHome.devicesChanged();
  }

  // A TV as Home's device tile: tap it for its sheet; the tile's own
  // button mirrors (Stop while mirroring), as Connect does on Computers &
  // phones.
  function tile(t) {
    const st = state(t);
    const live = showing === t.name;
    const tile = el("div", "home-tile has-actions" + (live ? " on live" : st.tone === "bad" ? " bad" : ""));
    const main = button("tile-main", null, () => sheet(t), `${shown(t)}: ${st.text}`);
    const ic = el("span", "tile-icon");
    ic.innerHTML = KagazIcons.svg("tv");
    const text = el("span", "tile-text");
    const sub = el("span", "tile-sub");
    sub.append(el("span", "rc-dot" + (st.tone === "ok" || live ? " ok" : "")), st.text);
    if (live) sub.setAttribute("aria-live", "polite");
    text.append(el("span", "tile-name", shown(t)), sub);
    const chev = el("span", "home-chevron rc-chev");
    chev.innerHTML = KagazIcons.svg("forward");
    main.append(ic, text, chev);
    const acts = el("span", "tile-actions");
    const go = live
      ? button("tile-act", withIcon("pause", "Stop"), () => invoke("tv_stop").catch(() => {}), `Stop mirroring to ${shown(t)}`)
      : button("tile-act" + (st.tone === "ok" ? "" : " away"), withIcon("tv", "Mirror"), () => show(t, "screen"), `Mirror this ${DEVICE} to ${shown(t)}`);
    if (!live) go.disabled = !!showing;
    acts.append(go);
    tile.append(main, acts);
    return tile;
  }

  // Turns a switch, and draws how they stand after (as before, when it
  // could not be turned).
  async function turn(what, on) {
    try {
      sw = (await invoke("tv_control", { what, on })) || sw;
    } catch (e) {
      toast(String(e));
    }
    if (syncSheet) syncSheet();
    render();
  }

  // The mirroring TV's switches, under its card: the one button that
  // shows (or hides) everything, then a chip each for the screen and the
  // sound, checked while that goes to the TV.
  function switches() {
    const row = el("div", "tv-switches");
    // Sound counts only where it can go to the TV at all.
    const hiddenSome = sw.screenHidden || (sw.sound && !sw.soundOnTv);
    row.append(
      hiddenSome
        ? button("tv-all show", withIcon("eye", "Show everything"), () => turn("all", true), "Show the screen and play the sound on the TV")
        : button("tv-all", withIcon("lock", "Hide everything"), () => turn("all", false), `Hide the screen and keep the sound on this ${DEVICE}`)
    );
    const chip = (word, on, what, label) => {
      const c = button("tv-chip" + (on ? " on" : ""), on ? withIcon("check", word) : word, () => turn(what, !on), label);
      c.setAttribute("role", "switch");
      c.setAttribute("aria-checked", String(on));
      return c;
    };
    row.append(chip("Screen on TV", !sw.screenHidden, "screen", "The screen shows on the TV"));
    if (sw.sound) row.append(chip("Sound on TV", sw.soundOnTv, "sound", "The sound plays on the TV"));
    // An app that forbids taking its sound: said, not left a puzzle.
    if (sw.soundOnTv && sw.soundKept) row.append(el("p", "muted small tv-kept", "The app playing now keeps its sound on the phone (it does not let other apps send it)."));
    return row;
  }

  // The TV's own volume, under its card while it is on the network, and in
  // its sheet: mute, quieter, a slider, louder, the number. Each row is made
  // once and kept, so that drawing the page again does not take it from the
  // hand.
  const loud = new Map(); // place and TV name -> { row, stands(volume) }
  const places = ["card", "sheet"];
  const heardLoud = (name, is) => places.forEach((p) => loud.has(p + name) && loud.get(p + name).stands(is));
  function volumeRow(t, place) {
    let v = loud.get(place + t.name);
    if (!v) {
      let now = { level: 0, muted: false };
      let sure = now; // as the TV itself last said
      let wanted = null; // the newest choice, sent once the last is done
      let sending = false;
      const row = el("div", "tv-volume");
      row.setAttribute("role", "group");
      const say = (order) => {
        // Shown at once; the TV's answer settles it.
        const level = order.level ?? now.level;
        draw({ level, muted: order.muted ?? (now.muted && level <= now.level) });
        wanted = order;
        if (!sending) send();
      };
      const send = async () => {
        sending = true;
        while (wanted) {
          const order = wanted;
          wanted = null;
          try {
            const is = await invoke("tv_volume", { name: t.name, level: null, muted: null, ...order });
            sure = is || sure;
            if (!wanted) {
              draw(sure);
              places.forEach((p) => p !== place && loud.has(p + t.name) && loud.get(p + t.name).stands(sure));
            }
          } catch (e) {
            if (!wanted) {
              toast(`Could not change the volume: ${e}`, true);
              draw(sure);
            }
          }
        }
        sending = false;
      };
      const step = (by) => say({ level: Math.max(0, Math.min(100, now.level + by)) });
      const mute = button("icon", null, () => say({ muted: !now.muted }));
      const less = button("icon", icon("minus"), () => step(-2));
      const more = button("icon", icon("plus"), () => step(2));
      const slide = el("input");
      slide.type = "range";
      slide.min = 0;
      slide.max = 100;
      slide.step = 1;
      slide.addEventListener("input", () => say({ level: Number(slide.value) }));
      const number = el("output", "tv-volume-number");
      const draw = (is) => {
        now = is;
        slide.value = is.level;
        number.textContent = is.muted ? "Muted" : String(is.level);
        mute.replaceChildren(icon(is.muted ? "mute" : "speaker"));
        mute.setAttribute("aria-pressed", String(is.muted));
        slide.setAttribute("aria-valuetext", is.muted ? `${is.level}, muted` : String(is.level));
      };
      row.append(mute, less, slide, more, number);
      v = {
        row,
        named(name) {
          row.setAttribute("aria-label", `Volume of ${name}`);
          mute.setAttribute("aria-label", `Mute ${name}`);
          mute.title = "Mute the TV";
          less.setAttribute("aria-label", `${name} quieter`);
          more.setAttribute("aria-label", `${name} louder`);
          slide.setAttribute("aria-label", `Volume of ${name}`);
        },
        now: () => sure,
        // What the TV says, unless a change is on its way there.
        stands(is) {
          if (sending) return;
          sure = is;
          draw(is);
        },
      };
      const other = places.map((p) => loud.get(p + t.name)).find(Boolean);
      if (other) v.stands(other.now());
      loud.set(place + t.name, v);
    }
    v.named(shown(t));
    return v;
  }

  // How loud the TVs are now: their own remotes change it too.
  function hearVolumes() {
    for (const f of found) {
      if (!f.volume || !saved.some((s) => s.name === f.name)) continue;
      invoke("tv_volume", { name: f.name, level: null, muted: null })
        .then((is) => is && heardLoud(f.name, is))
        .catch(() => {});
    }
  }

  // A TV's card and what belongs to it, in one place of the grid.
  function card(t) {
    const c = el("div", "tv-card");
    c.append(tile(t));
    const here = found.find((f) => f.name === t.name);
    if (here && (here.volume || here.remote)) {
      const quick = el("div", "tv-quick");
      if (here.volume) quick.append(volumeRow(t, "card").row);
      if (here.remote) quick.append(button("tv-remote-open", withIcon("remote", "Remote"), () => remote(t), `Remote control of ${shown(t)}`));
      c.append(quick);
    }
    if (showing === t.name && playing && sw && sw.live) c.append(switches());
    return c;
  }

  // A TV found nearby, as Computers & phones lists them.
  function foundRow(f) {
    const li = el("li", "rc-row");
    const ic = el("span", "tile-icon");
    ic.innerHTML = KagazIcons.svg("tv");
    const text = el("span", "tile-text");
    text.append(el("span", "tile-name", f.name), el("span", "tile-sub", [f.model !== f.name && f.model, f.mirror ? "takes screen mirroring" : f.ways.join(", ")].filter(Boolean).join(" · ")));
    const add = button("", "Add", async () => {
      add.disabled = true;
      try {
        saved = await invoke("tv_add", { name: f.name, model: f.model, address: f.address });
        toast(`${f.name} is in your TVs.`);
      } catch (e) {
        toast("Could not add it: " + e);
      }
      render();
      if (typeof KagazHome !== "undefined") KagazHome.devicesChanged();
    }, `Add ${f.name}`);
    li.append(ic, text, add);
    return li;
  }

  // A TV no search finds, added by its address: looked for there first,
  // and what was wrong said beside the field, which keeps what was typed.
  function addAt() {
    return KagazAsk.ask((dlg, finish) => {
      const form = el("form");
      form.method = "dialog";
      const label = el("label", "ask-title", "The TV's address");
      const input = el("input");
      input.type = "text";
      input.placeholder = "192.0.2.20";
      input.autocomplete = "off";
      input.spellcheck = false;
      input.setAttribute("autocapitalize", "none");
      input.setAttribute("enterkeyhint", "done");
      input.setAttribute("aria-describedby", "tvs-at-note");
      label.appendChild(input);
      const hint = "It is in the TV's network settings. The TV must be on.";
      const note = el("p", "small muted", hint);
      note.id = "tvs-at-note";
      note.setAttribute("role", "status");
      const actions = el("div", "actions");
      const go = el("button", "accent", "Add TV");
      go.type = "submit";
      actions.append(button("", "Cancel", () => finish(null)), go);
      form.append(label, note, actions);
      dlg.appendChild(form);
      form.addEventListener("submit", async (e) => {
        e.preventDefault();
        const address = input.value.trim();
        if (go.disabled) return;
        if (!address) {
          input.focus();
          return;
        }
        go.disabled = true;
        note.className = "small muted";
        note.textContent = "Looking for it…";
        try {
          const [name, list] = await invoke("tv_add_at", { address });
          saved = list;
          delete failed[name];
          finish(true);
          toast(`${name} is in your TVs.`);
          render();
          if (typeof KagazHome !== "undefined") KagazHome.devicesChanged();
          rescan();
        } catch (err) {
          note.className = "small cap-warn";
          note.textContent = String(err);
          input.focus();
        }
        go.disabled = false;
      });
      setTimeout(() => input.focus(), 0);
    });
  }

  function render() {
    $("tvs-tiles").replaceChildren(...saved.map(card));
    $("tvs-tiles").classList.toggle("hidden", saved.length === 0);
    $("tvs-empty").classList.toggle("hidden", saved.length > 0);
    // This computer itself, listed as a screen, is not one to show on.
    const self = (f) => here && here.on && f.model === "Kagaz" && f.name === here.name;
    const others = found.filter((f) => !f.added && !saved.some((s) => s.name === f.name) && !self(f));
    $("tvs-found").replaceChildren(...others.map(foundRow));
    $("tvs-found-head").classList.toggle("hidden", others.length === 0);
  }

  async function rescan() {
    if (scanning) return;
    scanning = true;
    // The bar's refresh turns while looking: the one sign of it.
    const b = $("bar-refresh");
    b.disabled = true;
    b.classList.add("working");
    try {
      found = await invoke("tvs_search");
      saved = await invoke("tvs_saved");
      lastScan = Date.now();
      for (const f of found) {
        const t = f.volume && saved.find((s) => s.name === f.name);
        if (t) {
          volumeRow(t, "card");
          heardLoud(t.name, f.volume);
        }
      }
      if (!found.length) toast("No TV answered on this network. Is it on, and on this Wi-Fi? It can also be added by its address.", true);
    } catch (e) {
      toast("Could not search: " + e, true);
    }
    b.classList.remove("working");
    b.disabled = false;
    scanning = false;
    render();
    if (typeof KagazHome !== "undefined") KagazHome.devicesChanged();
  }

  async function showPage() {
    try {
      saved = (await invoke("tvs_saved")) || saved;
      showing = (await invoke("tv_showing")) || showing;
      sw = await invoke("tv_controls").catch(() => null);
    } catch (e) {
      toast("Could not read your TVs: " + e);
    }
    render();
    if (Date.now() - lastScan > 2 * 60 * 1000) rescan();
    else hearVolumes();
  }

  // A session's news: the card says connecting, then mirroring; the
  // running numbers go to the TV's sheet; the end in a snackbar, a
  // failure in the card. The page is drawn again only when what a card
  // says changes, not with every second's numbers.
  listen("tv-session", (e) => {
    const n = e.payload || {};
    const before = [showing, playing, failed[n.tv]].join("|");
    if (n.phase === "ended") {
      showing = null;
      playing = false;
      line = "";
      toast(n.line);
    } else if (n.phase === "failed") {
      showing = null;
      playing = false;
      line = "";
      failed[n.tv] = n.line;
    } else {
      showing = n.tv;
      playing = playing || n.phase === "playing";
      const m = /(\d+) s, (\d+) pictures, (\d+) kbit\/s; the screen gave (\d+)\/s/.exec(n.line);
      line = m ? `${m[4]} pictures a second · ${(m[3] / 1000).toFixed(1)} Mbit/s` : String(n.line || "").trim();
    }
    if (sheetLine && sheetLine.isConnected) {
      sheetLine.textContent = line;
      sheetLine.classList.toggle("hidden", !line);
    }
    if ([showing, playing, failed[n.tv]].join("|") !== before) {
      if (syncSheet) syncSheet();
      render();
    }
  });

  // The switches changed, here or outside the app.
  listen("tv-controls", (e) => {
    sw = Object.assign({}, sw, e.payload);
    if (syncSheet) syncSheet();
    render();
  });

  // This computer as a screen (here.rs): a row as "This computer's
  // screens" has, below the TVs; off until turned on. Computers only.
  let here = null;
  function hereSection() {
    if (PHONE) return;
    let sec = document.getElementById("tvs-here");
    if (!sec) {
      sec = el("section", "set-section here-section");
      sec.id = "tvs-here";
      document.querySelector("#tvs .tv-about").before(sec);
    }
    const st = here || { on: false, name: "" };
    const r = el("div", "set-row");
    const l = el("label", "set-label");
    l.htmlFor = "here-on";
    l.append(
      el("span", "", "Let phones and computers show their screen here"),
      el("span", "muted small", st.on ? `Listed as “${st.name}” on this network until you turn this off or close Kagaz. Each one is asked about first.` : "This computer is listed as a screen on this network while this is on, until Kagaz closes (Settings can turn it on at each start). Each one is asked about first.")
    );
    const c = el("span", "set-control");
    const box = el("input", "tv-switch");
    box.type = "checkbox";
    box.setAttribute("role", "switch");
    box.id = "here-on";
    box.checked = !!st.on;
    box.addEventListener("change", async () => {
      try {
        here = await invoke("here_set", { on: box.checked });
      } catch (e) {
        toast(String(e), true);
      }
      hereSection();
    });
    c.append(box);
    r.append(l, c);
    const parts = [el("h3", "", "This computer as a screen"), r];
    if (st.problem) parts.push(el("p", "cap-warn small", st.problem));
    if (st.showing) parts.push(el("p", "muted small", `${st.showing}'s screen is showing in its own window.`));
    sec.replaceChildren(...parts);
  }
  if (!PHONE) {
    invoke("here_status")
      .then((st) => {
        here = st;
        hereSection();
      })
      .catch(() => {});
    listen("here", (e) => {
      here = e.payload;
      hereSection();
      render();
    });
  }

  $("tvs").addEventListener("refresh", rescan);
  // Back in this window, on this page: the volume may be another by now.
  window.addEventListener("focus", () => $("tvs").classList.contains("hidden") || hearVolumes());
  $("tvs-add-at").addEventListener("click", addAt);

  return { show: showPage, rescan, homeWords, shown, saved: () => invoke("tvs_saved").catch(() => []) };
})();
