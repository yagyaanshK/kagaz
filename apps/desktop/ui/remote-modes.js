// A mode is an explicit choice. Port 3389 alone does not identify Ubuntu
// Remote Login; Windows and Ubuntu Desktop Sharing can also use it.
const KagazRdpModes = (() => {
  const labels = { standard: 'Standard RDP', 'desktop-sharing': 'Ubuntu — Desktop Sharing', 'remote-login': 'Ubuntu — Remote Login' };
  const help = {
    standard: 'The selected RDP service. For Ubuntu, choose Desktop Sharing or Remote Login to keep their sign-ins separate.',
    'desktop-sharing': 'Controls the desktop already open in Ubuntu. Enable Desktop Sharing there and use that tab’s Login Details. When Remote Login is also on, sharing usually uses port 3390.',
    'remote-login': 'Ubuntu’s separate remote login service, usually on port 3389. Use that tab’s Login Details first, then your Ubuntu account on its login screen. Kagaz follows the session handoff. Ubuntu may ask to end an existing local session; choose Desktop Sharing to control the desktop already open there.',
  };
  let serial = 0;
  function windowsHelpers(d) {
    return !d.paired && (!d.rdp_mode || d.rdp_mode === 'standard') && (!d.system || d.system === 'windows');
  }
  function clipboardFiles(d) {
    return !!d.paired || !windowsHelpers(d);
  }
  function unixHelper(d) {
    return !d.paired && (d.system === 'linux' || ['desktop-sharing','remote-login'].includes(d.rdp_mode));
  }
  function describe(d, speaks = 'rdp') {
    const way = d.ways?.find(w => w.speaks === speaks);
    if (!way) return '';
    const mode = speaks === 'rdp' && !d.paired ? d.rdp_mode || 'standard' : 'standard';
    const label = speaks === 'rdp' && mode !== 'standard' ? labels[mode] + ' · RDP' : speaks.toUpperCase();
    return `${label} · TCP port ${way.port}`;
  }
  function create(device, changed) {
    const el = (tag, text, cls) => {
      const n = document.createElement(tag);
      if (text) n.textContent = text;
      if (cls) n.className = cls;
      return n;
    };
    const section = el('section', '', 'set-section rc-connection');
    section.append(el('h3', 'Connection'));
    const summary = el('p', '', 'small');
    const row = el('div', '', 'set-row');
    const select = el('select'); select.id = `rdp-mode-${++serial}`;
    const label = el('label', 'Connection mode'); label.htmlFor = select.id;
    for (const [value, text] of Object.entries(labels)) { const o = el('option', text); o.value = value; select.append(o); }
    row.append(label, select);
    const portRow = el('div', '', 'set-row');
    const port = el('input'); port.type = 'number'; port.min = '1'; port.max = '65535'; port.id = `rdp-port-${serial}`;
    const portLabel = el('label', 'RDP port'); portLabel.htmlFor = port.id;
    const apply = el('button', 'Apply port'); apply.type = 'button';
    portRow.append(portLabel, port, apply);
    const explanation = el('p', '', 'muted small');
    const message = el('p', '', 'small'); message.setAttribute('role', 'status');
    section.append(summary, row, portRow, explanation, el('p', 'Use the port shown in Ubuntu Settings. Saved sign-ins are separate for each mode and port.', 'muted small'), message);
    const draw = () => {
      select.value = device.rdp_mode || 'standard';
      port.value = String(device.ways?.find(w => w.speaks === 'rdp')?.port || 3389);
      summary.textContent = describe(device);
      explanation.textContent = help[select.value];
    };
    async function save(mode, number) {
      select.disabled = port.disabled = apply.disabled = true;
      message.textContent = 'Changing connection…';
      try { device = await changed(mode, number) || device; message.textContent = ''; }
      catch (e) { message.textContent = String(e); }
      finally { draw(); select.disabled = port.disabled = apply.disabled = false; }
    }
    select.addEventListener('change', () => save(select.value, null));
    apply.addEventListener('click', () => {
      const number = Number(port.value);
      if (!Number.isInteger(number) || number < 1 || number > 65535) {
        message.textContent = 'Enter a port between 1 and 65535.'; port.focus(); return;
      }
      save(device.rdp_mode || 'standard', number);
    });
    draw();
    return section;
  }
  return { create, describe, windowsHelpers, clipboardFiles, unixHelper };
})();
