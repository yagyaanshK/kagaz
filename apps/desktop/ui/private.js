// Private sharing: a copy of this computer's screen without the apps the
// person hides, for a meeting (as a window to share there), a TV, or a
// second monitor; and the sound of the apps they choose, with it or alone.
// Apart from ordinary mirroring (tvs.js). Off until turned
// on here; its place in the sidebar shows only where it works
// (private_share.rs).
// Uses app.js's globals: $, invoke, listen; settings.js's KagazSet;
// icons.js's KagazIcons; tvs.js's KagazTvs for a TV's shown name.

const KagazPrivate = (() => {
  let s = null; // the state, as private_state gives it
  let tvs = [];
  let error = "";
  let busy = "";
  let seen = ""; // the latest picture of the copy
  let timer = null;
  let focus = ""; // the control in use, found again after a redraw

  const { el, section, row } = KagazSet;
  const here = () => !$("private").classList.contains("hidden") && !document.hidden;
  const hidden = () => (s ? s.apps.filter((a) => a.hidden) : []);
  const plural = (n, one) => `${n} ${one}${n === 1 ? "" : "s"}`;

  function icon(name) {
    const i = el("span", "ic");
    i.setAttribute("aria-hidden", "true");
    i.innerHTML = KagazIcons.svg(name);
    return i;
  }

  function button(text, cls, run, key) {
    const b = el("button", cls || "", busy === key && key ? "One moment…" : text);
    b.type = "button";
    b.disabled = !!busy;
    b.addEventListener("click", run);
    return b;
  }

  // One request at a time; what comes back is the new state.
  async function ask(command, args, key) {
    if (busy) return;
    focus = named(document.activeElement);
    busy = key || command;
    error = "";
    render();
    try {
      s = await invoke(command, args || {});
    } catch (e) {
      error = String(e);
      await load();
    }
    busy = "";
    render();
    focus = "";
    picture();
  }

  async function load() {
    try {
      s = await invoke("private_state");
      tvs = await invoke("tvs_saved");
    } catch (e) {
      error = String(e);
    }
  }

  // ---------- the parts ----------

  function setup() {
    const signIn = s.ready === "signIn";
    const box = section(signIn ? "Sign out and back in" : "Set it up once",
      signIn
        ? "GNOME loads Kagaz's part when you sign in. Save your work, sign out and back in, then open this page again."
        : "To share the screen without some apps, Kagaz adds a small extension to GNOME. You then sign out and back in once. It does nothing until you share." + (s.canSound ? " Sound works without it." : ""));
    const b = el("div", "rc-buttons start");
    b.appendChild(signIn ? button("Check again", "", () => ask("private_state", {}, "check"), "check") : button("Set up", "accent", () => ask("private_setup", {}, "setup"), "setup"));
    box.appendChild(b);
    return box;
  }

  // ---------- the apps: each in the picture or not, heard or not ----------

  // A round button that stays pressed while it is on.
  function turn(kind, on, name, run, off) {
    const b = el("button", "private-turn" + (on ? " on" : ""));
    b.type = "button";
    b.innerHTML = KagazIcons.svg(kind === "sound" ? (on ? "speaker" : "mute") : on ? "monitor" : "monitorOff");
    b.setAttribute("aria-label", name);
    b.setAttribute("aria-pressed", String(on));
    b.title = kind === "sound" ? (on ? "Plays on the TV" : "Stays on this computer") : on ? "In the picture" : "Hidden from the picture";
    b.disabled = !!busy || !!off;
    b.addEventListener("click", () => run(!on));
    return b;
  }

  function line(name, note, pic, controls) {
    const r = el("div", "set-row private-app");
    const l = el("span", "set-label");
    l.appendChild(el("span", "", name));
    if (note) l.appendChild(el("span", "muted small", note));
    const c = el("span", "set-control private-turns");
    c.append(...controls);
    r.append(pic, l, c);
    return r;
  }

  function picOf(a) {
    if (!a.picture) {
      const i = icon("device");
      i.classList.add("private-icon");
      return i;
    }
    const i = el("img", "private-icon");
    i.src = a.picture;
    i.alt = "";
    return i;
  }

  function apps() {
    const box = section("Apps", s.canSound
      ? "Choose what others see, and what a TV plays. What is off stays on this computer."
      : "Choose what others see. What is off stays on this computer.");
    const noPicture = s.ready !== "yes";
    const heads = el("div", "private-heads muted small");
    heads.append(el("span", "", "Screen"), ...(s.canSound ? [el("span", "", "Sound")] : []));
    heads.setAttribute("aria-hidden", "true");
    box.appendChild(heads);

    const every = icon("grid");
    every.classList.add("private-icon");
    const all = [turn("screen", s.screen, "Show the screen", (on) => ask("private_screen", { on, monitor: chosen() }, "all-screen"), noPicture)];
    if (s.canSound) all.push(turn("sound", s.allHeard, "Hear all apps on the TV", (on) => ask("private_sound", { id: null, on }, "all-sound")));
    box.appendChild(line("All apps", s.screen ? (s.allHeard ? "Hidden apps stay silent unless you turn them on." : "") : "No picture is shared, only sound.", every, all));

    for (const a of s.apps) {
      const stays = a.heard && a.held ? `Its sound stays here: it cannot be told from ${a.held}'s.` : "";
      const note = stays || (a.playing ? "Playing now" : a.windows ? "" : "Not open now");
      const two = [turn("screen", s.screen && !a.hidden, `Show ${a.name}`, (on) => ask("private_hide", { id: a.id, on: !on }, "app:" + a.id), !s.screen)];
      if (s.canSound) two.push(turn("sound", a.heard, `Hear ${a.name} on the TV`, (on) => ask("private_sound", { id: a.id, on }, "sound:" + a.id)));
      box.appendChild(line(a.name, note, picOf(a), two));
    }
    if (!s.apps.length) box.appendChild(el("p", "muted", "No apps are open. Open one, and it appears here."));
    if (s.unknown) box.appendChild(el("p", "muted small private-tip", `${plural(s.unknown, "other sound")} playing now ${s.unknown === 1 ? "stays" : "stay"} here: Kagaz cannot tell which app ${s.unknown === 1 ? "it is" : "they are"} from.`));
    box.appendChild(el("p", "muted small private-tip", "A browser counts as one app, with all its tabs."));
    return box;
  }

  function choice(id, options, now, run) {
    const c = el("select");
    c.id = id;
    for (const [value, text] of options) {
      const o = el("option", "", text);
      o.value = value;
      c.appendChild(o);
    }
    c.value = now;
    c.disabled = !!busy;
    c.addEventListener("change", () => run(c.value));
    return c;
  }

  let screen = null; // which screen is copied, when there are several
  const main = () => (s.monitors.find((m) => m.primary) || s.monitors[0] || {}).index;
  const copied = () => (s.on && s.monitor != null ? s.monitor : s.monitors.some((m) => m.index === screen) ? screen : main());
  const chosen = () => (copied() === main() ? null : copied());
  const called = (m) => `${m.name || "Screen " + (m.index + 1)} (${m.width} × ${m.height})`;

  // ---------- where it goes ----------

  function place(name, note, on, words, run, key, blocked) {
    const b = button(on ? words[1] : words[0], on ? "" : "accent", run, key);
    b.setAttribute("aria-label", `${on ? words[1] : words[0]}: ${name}`);
    if (blocked) b.disabled = true;
    return row(name, note, b);
  }

  function where() {
    const box = section("Share it on");
    if (s.on) {
      const f = el("figure", "private-seen");
      const img = el("img");
      img.id = "private-picture";
      img.alt = "The copy of your screen, as others see it";
      if (seen) img.src = seen;
      f.append(img, el("figcaption", "muted small", "What others see"));
      box.appendChild(f);
      if (!hidden().length) {
        const w = el("p", "small cap-warn", "No app is hidden now: others see everything.");
        w.setAttribute("role", "alert");
        box.appendChild(w);
      }
    }
    const nothing = !s.on && !hidden().length; // to hide, so far
    const silent = !s.allHeard && !s.apps.some((a) => a.heard);
    const show = ["Show here", "Stop"];
    for (const t of tvs) {
      const on = s.tv && s.tv.name === t.name;
      const plays = s.screen ? (silent ? "Showing your screen" : "Showing your screen, with sound") : "Playing the sound";
      const note = !on ? "TV" : { starting: "Connecting…", playing: plays, ending: "Stopping…" }[s.tv.phase];
      box.appendChild(place(KagazTvs.shown(t), note, on, s.screen ? show : ["Play here", "Stop"],
        () => (on ? ask("private_tv_stop", {}, "tv") : ask("private_tv", { name: t.name, monitor: chosen() }, "tv")), "tv",
        on ? s.tv.phase === "ending" : s.tv || (s.screen ? nothing : silent)));
    }
    if (s.ready === "yes") {
      box.appendChild(place("An online meeting", s.meeting ? `Share the window “${s.title}” there, not your whole screen.` : "As a window to share there. No sound.", s.meeting, ["Turn on", "Turn off"],
        () => (s.meeting ? ask("private_stop", {}, "power") : ask("private_start", { monitor: chosen() }, "power")), "power", !s.meeting && (!s.screen || nothing)));
      for (const m of s.monitors.filter((m) => m.index !== copied())) {
        const on = s.second === m.index;
        box.appendChild(place(called(m), on ? "Showing your screen" : "Connected screen. No sound.", on, show,
          () => ask("private_second", { second: on ? null : m.index, monitor: chosen() }, "second"), "second", !on && (!s.screen || nothing)));
      }
    }
    const tip = (text) => box.appendChild(el("p", "muted small private-tip", text));
    if (s.screen && nothing) tip("Turn off the screen of at least one app first. To show everything, use TVs & displays.");
    else if (!s.screen && silent && !s.tv) tip("Turn on the sound of an app first.");
    if (!tvs.length) tip("To add a TV, open TVs & displays.");
    if (s.screen) {
      if (s.monitors.length > 1) {
        const c = choice("private-screen", s.monitors.map((m) => [String(m.index), called(m)]), String(copied()), (v) => { screen = Number(v); render(); });
        c.disabled = c.disabled || s.on;
        box.appendChild(row("Screen to copy", s.on ? "Stop sharing to change this." : "", c));
      }
      box.appendChild(row("In place of a hidden app", "", choice("private-place", [["gone", "What is behind it"], ["glass", "Frosted glass"]], s.inPlace,
        (what) => ask("private_in_place", { what }, "place"))));
    }
    return box;
  }

  const named = (x) => (x && $("private-page").contains(x) ? x.getAttribute("aria-label") || x.id || x.textContent : "");

  // Drawn whole, keeping the place and the focus.
  function render() {
    const page = $("private-page");
    if (!s) {
      page.replaceChildren(el("p", error ? "cap-warn" : "muted", error || "Looking at what is open…"));
      return;
    }
    const kept = named(document.activeElement) || focus;
    const parts = [];
    const said = error || s.note;
    if (said) {
      const p = el("p", "private-note", said);
      p.setAttribute("role", "alert");
      parts.push(p);
    }
    if (s.ready === "unsupported") parts.push(el("p", "muted", "Private sharing works on GNOME 50 so far."));
    else {
      if (s.ready !== "yes") parts.push(setup());
      if (s.ready === "yes" || s.canSound) parts.push(apps(), where());
    }
    page.replaceChildren(...parts);
    if (kept) {
      const again = [...page.querySelectorAll("button, input, select")].find((x) => named(x) === kept);
      if (again) again.focus({ preventScroll: true });
    }
  }

  // What others see, once a second while the page shows.
  async function picture() {
    clearTimeout(timer);
    if (!s || !s.on || !here()) return;
    try {
      const p = await invoke("private_preview");
      if (p) {
        seen = p;
        const img = $("private-picture");
        if (img) img.src = p;
      }
    } catch (e) {
      // Only the picture on this page: sharing goes on.
    }
    clearTimeout(timer);
    timer = setTimeout(picture, 1000);
  }

  async function show() {
    render();
    await load();
    render();
    picture();
  }

  listen("private-changed", async () => {
    if (busy) return;
    await load();
    if (!s || !s.on) seen = "";
    if (here()) render();
    picture();
  });
  // Apps opened or closed meanwhile.
  document.addEventListener("visibilitychange", () => here() && show());
  window.addEventListener("focus", () => here() && !busy && show());

  // Its place in the sidebar, only where it works.
  invoke("private_state").then((x) => {
    if (x && x.ready && x.ready !== "unsupported") {
      const li = document.querySelector('#categories li[data-cat="private"]');
      li.classList.remove("hidden");
      // The line above the foot of the list is over its first entry only.
      li.nextElementSibling.classList.remove("cat-foot");
    }
  }).catch(() => {});

  return { show };
})();
