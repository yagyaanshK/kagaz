// Experimental Android-only inventory. Explicit refresh, ephemeral rows,
// no second account login and no automatic accessibility settings changes.
const KagazTailscaleReader = (() => {
  function create({ root, android, invoke, confirm, add, saved, later = setTimeout, cancelTimer = clearTimeout }) {
    let status = null, timer = null, disposed = false, busy = false, epoch = 0;
    let accessChecks = 0, accessBeforeSettings = null;
    let showResult = false;
    const el = (tag, text = '') => { const n = document.createElement(tag); n.textContent = text; return n; };
    const heading = el('h3', 'Tailscale on this phone');
    const help = el('p', 'Experimental: reads names and addresses from the signed-in Tailscale app. A refresh briefly opens Tailscale and scrolls its device list, then returns here. No second Tailscale login is needed.');
    help.className = 'muted small';
    const controls = el('div'); controls.className = 'rc-buttons start';
    const setup = el('button', 'Set up reader'), refresh = el('button', 'Read Tailscale devices');
    const stop = el('button', 'Cancel refresh'), forget = el('button', 'Clear list'), settings = el('button', 'Reader settings');
    for (const n of [setup, refresh, stop, forget, settings]) { n.type = 'button'; controls.append(n); }
    const message = el('p'); message.className = 'muted small'; message.setAttribute('role', 'status');
    const rows = el('ul'); rows.className = 'rc-rows';
    root.append(heading, help, controls, message, rows);
    root.classList.toggle('hidden', !android);
    function schedule() {
      if (timer != null) cancelTimer(timer);
      timer = null;
      if (!disposed && (status?.state === 'reading' || accessChecks > 0)) timer = later(() => {
        timer = null;
        if (accessChecks > 0) --accessChecks;
        poll();
      }, 700);
    }
    function draw() {
      const reading = status?.state === 'reading';
      setup.hidden = !!status?.enabled; refresh.hidden = !status?.enabled;
      stop.hidden = !reading; forget.hidden = !(status?.peers?.length); settings.hidden = !status?.enabled;
      setup.disabled = refresh.disabled = busy || reading || !status?.installed;
      message.textContent = !status ? '' : !status.installed ? 'Install and connect Tailscale on this phone first.'
        : status.message || (status.enabled ? 'Ready for a requested refresh. Nothing is read while idle.' : 'One-time Android Accessibility access is required. You can disable it in Reader settings. If Android blocks it, App info → ⋮ → Allow restricted settings may be available for a sideloaded app.');
      rows.replaceChildren();
      // Never claim a colour dot proves online state, or retain stale rows
      // after a new pass, error, cancellation or permission revocation.
      const known = new Set((saved?.() || []).flatMap(d => (d.paths || []).map(p => p.host?.toLowerCase())));
      for (const peer of status?.state === 'complete' ? status.peers || [] : []) {
        const li = el('li'), text = el('span'); li.className = 'rc-row'; text.className = 'tile-text';
        const name = el('span', peer.name), detail = el('span', `${peer.address} · Status unknown`);
        name.className = 'tile-name'; detail.className = 'tile-sub'; text.append(name, detail);
        const button = el('button', known.has(peer.address.toLowerCase()) ? 'Added' : 'Add'); button.type = 'button';
        button.disabled = known.has(peer.address.toLowerCase());
        button.addEventListener('click', async () => {
          button.disabled = true;
          try {
            if (await add(peer) === false) throw new Error('Device was not added');
            draw();
          }
          catch (_) { message.textContent = 'Could not add the device. Try again.'; button.disabled = false; }
        });
        li.append(text, button); rows.append(li);
      }
    }
    async function action(which) {
      if (disposed) return;
      const mine = ++epoch;
      if (which === 'refresh') showResult = true;
      else if (which !== 'status') showResult = false;
      if (which === 'settings') {
        accessBeforeSettings = !!status?.enabled;
        accessChecks = 120; // Permission metadata only; never reads a window.
      }
      if (which === 'refresh' || which === 'cancel' || which === 'forget') {
        accessChecks = 0;
        status = { ...status, peers: [], state: which === 'refresh' ? 'reading' : 'idle', message: '' };
      }
      busy = true; draw();
      try {
        const value = await invoke('remote_tailscale_reader', { action: which });
        if (!disposed && mine === epoch) {
          status = value;
          if (!!value.enabled !== accessBeforeSettings) accessChecks = 0;
        }
      } catch (e) {
        if (!disposed && mine === epoch) {
          accessChecks = 0;
          showResult = false;
          status = { ...status, peers: [], state: 'error', message: String(e) };
        }
      } finally {
        if (mine === epoch && !disposed) {
          busy = false; draw(); schedule();
          if (showResult && status?.state === 'complete') {
            showResult = false;
            message.scrollIntoView?.({ block: 'start' });
          }
        }
      }
    }
    const poll = () => action('status');
    setup.addEventListener('click', async () => {
      if (await confirm('Enable experimental Tailscale reader?', 'Open Android Settings',
        'Kagaz will use Accessibility only during a requested refresh to read Tailscale’s device names and addresses and scroll its list. It briefly switches to Tailscale. No passwords, screenshots or other apps are read. You can revoke access at any time.')) action('settings');
    });
    refresh.addEventListener('click', () => action('refresh'));
    stop.addEventListener('click', () => action('cancel'));
    forget.addEventListener('click', () => action('forget'));
    settings.addEventListener('click', () => action('settings'));
    return {
      check: () => android ? poll() : Promise.resolve(),
      redraw: draw,
      dispose: () => {
        disposed = true; ++epoch;
        accessChecks = 0;
        if (timer != null) cancelTimer(timer); timer = null;
        if (android) invoke('remote_tailscale_reader', { action: 'cancel' }).catch(() => {});
        status = null; rows.replaceChildren();
      },
    };
  }
  return { create };
})();
