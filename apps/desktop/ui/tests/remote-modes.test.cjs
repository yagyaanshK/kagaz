const { test } = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const path = require('node:path');
const source = fs.readFileSync(path.join(__dirname, '../remote-modes.js'), 'utf8');

function fixture(changed = async () => {}) {
  class Element {
    constructor(tag) { this.tag = tag; this.children = []; this.events = {}; this.attributes = {}; this.disabled = false; }
    append(...nodes) { this.children.push(...nodes); }
    setAttribute(k, v) { this.attributes[k] = v; }
    addEventListener(k, fn) { this.events[k] = fn; }
    focus() { this.focused = true; }
    emit(k) { return this.events[k]?.({ preventDefault() {} }); }
  }
  const api = vm.runInNewContext(source + '\nKagazRdpModes;', { document: { createElement: tag => new Element(tag) } });
  const device = { ways: [{ speaks: 'rdp', port: 3389 }] };
  const root = api.create(device, changed);
  const all = n => [n, ...n.children.flatMap(all)];
  const find = tag => all(root).find(n => n.tag === tag);
  return { api, root, device, select: find('select'), port: find('input'), apply: find('button'),
    message: all(root).find(n => n.attributes.role === 'status') };
}
const settled = () => new Promise(resolve => setImmediate(resolve));

test('protocol and port are explicit; a port never implies an Ubuntu mode', () => {
  const { api } = fixture();
  for (const port of [3389, 3390, 4444]) {
    const d = { ways: [{ speaks: 'rdp', port }] };
    assert.equal(api.describe(d), `RDP · TCP port ${port}`);
  }
  const d = { rdp_mode: 'desktop-sharing', ways: [{ speaks: 'rdp', port: 3389 }] };
  assert.equal(api.describe(d), 'Ubuntu — Desktop Sharing · RDP · TCP port 3389');
  assert.equal(api.describe({ ...d, paired: true }), 'RDP · TCP port 3389');
  assert.equal(api.describe({ ways: [{ speaks: 'vnc', port: 5901 }] }, 'vnc'), 'VNC · TCP port 5901');
});

test('Ubuntu profiles never offer Windows Run-box helpers, even with stale discovery metadata', () => {
  const { api } = fixture();
  assert(api.windowsHelpers({})); assert(api.windowsHelpers({ system: 'windows' }));
  for (const d of [{ paired: true }, { system: 'linux' },
    { rdp_mode: 'desktop-sharing', system: 'windows' }, { rdp_mode: 'remote-login' }]) {
    assert.equal(api.windowsHelpers(d), false);
  }
});

test('mode selection asks the backend to restore that profile, without reusing the old port', async () => {
  let finish, call;
  const f = fixture((mode, port) => { call = { mode, port }; return new Promise(resolve => finish = resolve); });
  f.select.value = 'desktop-sharing'; const pending = f.select.emit('change');
  assert.deepEqual(call, { mode: 'desktop-sharing', port: null });
  assert(f.select.disabled && f.port.disabled && f.apply.disabled);
  finish({ rdp_mode: 'desktop-sharing', ways: [{ speaks: 'rdp', port: 3391 }] });
  await pending;
  assert.equal(f.port.value, '3391'); assert.equal(f.select.value, 'desktop-sharing');
  assert(!f.select.disabled && !f.port.disabled && !f.apply.disabled);
});

test('failed changes restore the saved selection and show an actionable error', async () => {
  const f = fixture(async () => { throw new Error('Could not save connection'); });
  f.select.value = 'remote-login'; await f.select.emit('change');
  assert.equal(f.select.value, 'standard'); assert.equal(f.port.value, '3389');
  assert.match(f.message.textContent, /Could not save connection/); assert(!f.select.disabled);
});

test('invalid ports are rejected before any backend call', async () => {
  let calls = 0; const f = fixture(async () => { calls++; });
  for (const value of ['', '0', '-1', '65536', '1.5', 'text']) {
    f.port.value = value; f.apply.emit('click'); await settled();
    assert.equal(calls, 0); assert(f.port.focused);
    assert.equal(f.message.textContent, 'Enter a port between 1 and 65535.');
  }
});

test('a custom port is applied to the selected mode', async () => {
  let call; const f = fixture(async (mode, port) => {
    call = { mode, port }; return { rdp_mode: mode, ways: [{ speaks: 'rdp', port }] };
  });
  f.port.value = '4444'; f.apply.emit('click'); await settled();
  assert.deepEqual(call, { mode: 'standard', port: 4444 }); assert.equal(f.port.value, '4444');
});

test('Remote Login explains its credentials, handoff and the separate existing desktop', async () => {
  const f = fixture(async mode => ({ rdp_mode: mode, ways: [{ speaks: 'rdp', port: 3389 }] }));
  f.select.value = 'remote-login'; await f.select.emit('change');
  const text = f.root.children.map(n => n.textContent || '').join(' ');
  assert.match(text, /Login Details first/); assert.match(text, /follows the session handoff/);
  assert.match(text, /choose Desktop Sharing/);
});

test('Ubuntu file transfers use the RDP clipboard without offering a Windows helper', () => {
  const { api } = fixture();
  for (const d of [{ rdp_mode: 'desktop-sharing' }, { rdp_mode: 'remote-login', system: 'windows' }, { system: 'linux' }, { paired: true }]) {
    assert(api.clipboardFiles(d)); assert(!api.windowsHelpers(d));
  }
  assert(!api.clipboardFiles({ system: 'windows' }));
});
