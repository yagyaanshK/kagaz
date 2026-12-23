// Private sharing: a copy of this computer's screen without the apps the
// person hides, for a meeting (as a window to share there), a TV, or a
// second monitor. Apart from ordinary mirroring (tvs.js). Off until turned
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
        : "To leave an app out of the copy, Kagaz adds a small extension to GNOME. You then sign out and back in once. It does nothing until you turn private sharing on.");
    const b = el("div", "rc-buttons start");
    b.appendChild(signIn ? button("Check again", "", () => ask("private_state", {}, "check"), "check") : button("Set up", "accent", () => ask("private_setup", {}, "setup"), "setup"));
    box.appendChild(b);
    return box;
  }

  function status() {
    const n = hidden().length;
    const box = section(s.on ? "Private sharing is on" : "Private sharing is off",
      s.on
        ? `${plural(n, "app")} hidden. In your meeting, share the window “${s.title}”, not your whole screen.`
        : n ? "Turn it on, then choose what to show it on." : "Choose an app to hide first, below.");
    box.classList.add("private-status");
    if (s.on) {
      const f = el("figure", "private-seen");
      const img = el("img");
      img.id = "private-picture";
      img.alt = "The copy of your screen, as others see it";
      if (seen) img.src = seen;
      f.append(img, el("figcaption", "muted small", "What others see"));
      box.appendChild(f);
      if (!n) {
        const w = el("p", "small cap-warn", "No app is hidden now: others see everything.");
        w.setAttribute("role", "alert");
        box.appendChild(w);
      }
    }
    const b = el("div", "rc-buttons start");
    const go = s.on
      ? button("Turn off", "", () => ask("private_stop", {}, "power"), "power")
      : button("Turn on", "accent", () => ask("private_start", { monitor: chosen() }, "power"), "power");
    if (!s.on && !n) go.disabled = true;
    b.appendChild(go);
    box.appendChild(b);
    return box;
  }

  function toggle(on, name, run) {
    const box = el("input", "tv-switch");
    box.type = "checkbox";
    box.setAttribute("role", "switch");
    box.checked = on;
    box.disabled = !!busy;
    box.setAttribute("aria-label", name);
    box.addEventListener("change", () => run(box.checked));
    return box;
  }

  function apps() {
    const box = section("Apps to hide", "Their windows, menus and notifications stay out of the copy. Your own screen does not change.");
    for (const a of s.apps) {
      const r = row(a.name, a.windows ? plural(a.windows, "window") + " open" : "Not open now",
        toggle(a.hidden, `Hide ${a.name}`, (on) => ask("private_hide", { id: a.id, on }, "app:" + a.id)));
      r.classList.add("private-app");
      let pic;
      if (a.picture) {
        pic = el("img", "private-icon");
        pic.src = a.picture;
        pic.alt = "";
      } else {
        pic = icon("device");
        pic.classList.add("private-icon");
      }
      r.prepend(pic);
      box.appendChild(r);
    }
    if (!s.apps.length) box.appendChild(el("p", "muted", "No apps are open. Open the one you want to hide, and it appears here."));
    box.appendChild(el("p", "muted small private-tip", "A site in a browser tab cannot be hidden by itself. Open it in a window of its own (your browser's “Install” or “Create shortcut”), or hide the whole browser."));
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

  function how() {
    const box = section("How it looks");
    box.appendChild(row("In place of a hidden app", "", choice("private-place", [["gone", "What is behind it"], ["glass", "Frosted glass"]], s.inPlace,
      (what) => ask("private_in_place", { what }, "place"))));
    if (s.monitors.length > 1) {
      const c = choice("private-screen", s.monitors.map((m) => [String(m.index), called(m)]), String(copied()), (v) => { screen = Number(v); render(); });
      c.disabled = c.disabled || s.on;
      box.appendChild(row("Screen to copy", s.on ? "Turn private sharing off to change this." : "", c));
    }
    return box;
  }

  function place(name, note, on, run, key, blocked) {
    const b = button(on ? "Stop" : "Show here", on ? "" : "accent", run, key);
    b.setAttribute("aria-label", on ? `Stop showing it on ${name}` : `Show it on ${name}`);
    if (blocked) b.disabled = true;
    return row(name, note, b);
  }

  function where() {
    const none = !s.on && !hidden().length;
    const box = section("Show it on", "In a conference room: a TV on this network, or the room's screen on a cable. The picture only; sound stays on this computer.");
    for (const m of s.monitors.filter((m) => m.index !== copied())) {
      const on = s.second === m.index;
      box.appendChild(place(called(m), on ? "Showing the copy" : "Connected screen", on,
        () => ask("private_second", { second: on ? null : m.index, monitor: chosen() }, "second"), "second", none));
    }
    for (const t of tvs) {
      const on = s.tv && s.tv.name === t.name;
      const note = !on ? "TV" : { starting: "Connecting…", playing: "Showing the copy", ending: "Stopping…" }[s.tv.phase];
      box.appendChild(place(KagazTvs.shown(t), note, on,
        () => (on ? ask("private_tv_stop", {}, "tv") : ask("private_tv", { name: t.name, monitor: chosen() }, "tv")), "tv", none || (s.tv && !on) || (on && s.tv.phase === "ending")));
    }
    if (!tvs.length && s.monitors.length < 2) {
      box.appendChild(el("p", "muted", "No TV or second screen yet. Add a TV under TVs & displays, or connect a screen and set it to extend the desktop, not mirror it."));
    } else {
      box.appendChild(el("p", "muted small private-tip", "A screen on a cable must extend the desktop (Settings, Displays, Join). Mirrored by GNOME, it shows everything."));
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
    else if (s.ready !== "yes") parts.push(setup());
    else parts.push(status(), apps(), where(), how());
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
