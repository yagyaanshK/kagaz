// Android owns every switch. Read them again on return from Settings;
// never infer a grant from opening a page or from an earlier prompt.
const KagazDoorbellAlerts = (() => {
  const rows = [
    ["notifications", "Notifications", "Show incoming calls. In Android Settings, allow Kagaz notifications and the Doorbell calls category."],
    ["overlay", "Display over other apps", "Let Kagaz restart its doorbell listener after a phone restart or app update. Select Kagaz in Settings if a list appears, then allow access. Without this, tap the reminder notification to start listening again."],
    ["battery", "Background battery access", "Help keep the doorbell line connected when Kagaz is in the background. Choose Allow or Unrestricted if offered."],
    ["fullScreen", "Full-screen call alerts", "Allow an incoming doorbell call to open over the lock screen. This is separate from notification and overlay access."],
  ];
  const box = document.getElementById("door-alert-setup");
  const open = document.getElementById("door-alert-open");
  const checklist = document.getElementById("door-alert-checklist");
  const message = document.getElementById("door-alert-message");
  const later = document.getElementById("door-alert-later");
  const controls = new Map();
  let state = null, expanded = false, configured = false, pending = null;
  let acting = false, timer = null, dismissedHere = false;

  for (const [key, title, explanation] of rows) {
    const row = document.createElement("div"); row.className = "set-row";
    const label = document.createElement("span"); label.className = "set-label";
    const name = document.createElement("strong"); name.textContent = title;
    const detail = document.createElement("span"); detail.className = "muted small"; detail.textContent = explanation;
    const status = document.createElement("span"); status.className = "small";
    const button = document.createElement("button"); button.type = "button"; button.textContent = "Open settings";
    button.setAttribute("aria-label", `Set up ${title.toLowerCase()}`);
    button.addEventListener("click", () => action(key));
    label.append(name, detail, status); row.append(label, button);
    document.getElementById("door-alert-rows").append(row);
    controls.set(key, { row, status, button });
  }

  function show(on) {
    expanded = on;
    checklist.classList.toggle("hidden", !on);
    open.setAttribute("aria-expanded", String(on));
    open.textContent = on ? "Hide checklist" : "Set up alerts";
    clearInterval(timer); timer = null;
    // Runtime permission dialogs need not hide the WebView or change focus.
    if (on) timer = setInterval(() => {
      if (!document.hidden && currentView === "doorbell") check();
    }, 2000);
  }

  function render() {
    if (!state) return;
    box.classList.remove("hidden");
    document.getElementById("door-rings-off").classList.toggle("hidden", !!state.notifications);
    let complete = true;
    for (const [key, c] of controls) {
      const applicable = key !== "fullScreen" || state.fullScreenNeeded;
      c.row.classList.toggle("hidden", !applicable);
      c.status.textContent = state[key] ? "Allowed" : "Not allowed";
      c.status.className = `small ${state[key] ? "cap-ok" : "cap-warn"}`;
      c.button.classList.toggle("hidden", !!state[key]);
      c.button.disabled = acting;
      if (applicable && !state[key]) complete = false;
    }
    later.textContent = complete ? "Done" : "Set up later";
    later.disabled = acting;
    if (configured && !state.dismissed && !dismissedHere && !complete && !expanded &&
        currentView === "doorbell" && !document.hidden) {
      show(true);
      box.scrollIntoView({ block: "start" });
    }
  }

  async function check(hasDoorbell = false) {
    if (!ON_PHONE) return;
    configured ||= hasDoorbell;
    if (pending) { await pending; render(); return; }
    pending = (async () => {
      try {
        state = await invoke("doorbell_alerts", { action: "" });
        render();
      } catch (_) { /* The existing notification warning still works. */ }
    })();
    try { await pending; } finally { pending = null; }
  }

  async function action(key) {
    if (acting) return;
    acting = true; message.textContent = ""; render();
    try {
      await invoke("doorbell_alerts", { action: key });
      if (key !== "dismiss") message.textContent = "Return to Kagaz after changing the setting. If it is blocked, open the help above.";
      await check();
    } catch (e) { message.textContent = String(e); }
    finally { acting = false; render(); }
  }

  open.addEventListener("click", () => {
    // Explicitly hiding the checklist must also suppress auto-expansion.
    dismissedHere = true;
    show(!expanded); check();
  });
  later.addEventListener("click", async () => {
    if (acting) return;
    dismissedHere = true;
    await action("dismiss");
    show(false); open.focus();
  });
  document.getElementById("door-alert-app-info").addEventListener("click", () => action("appInfo"));
  const returned = () => {
    if (!document.hidden && currentView === "doorbell") check();
  };
  document.addEventListener("visibilitychange", returned);
  window.addEventListener("focus", returned);
  return { check };
})();
