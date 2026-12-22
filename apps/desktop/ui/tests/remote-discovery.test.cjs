const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), path = require('node:path'), vm = require('node:vm');

function fixture() {
  class Element {
    constructor() {
      this.children = []; this.events = {}; this.attributes = {}; this.value = ''; this.textContent = '';
      const classes = new Set();
      this.classList = { add: (...s) => s.forEach(v => classes.add(v)), remove: s => classes.delete(s),
        contains: s => classes.has(s), toggle: (s, on) => on ? classes.add(s) : classes.delete(s) };
    }
    append(...nodes) { this.children.push(...nodes); }
    replaceChildren(...nodes) { this.children = nodes; }
    setAttribute(k, v) { this.attributes[k] = v; }
    addEventListener(k, fn) { this.events[k] = fn; }
    focus() {}
    click() { return this.events.click?.(); }
  }
  const nodes = new Map(), requests = [];
  const $ = id => { if (!nodes.has(id)) nodes.set(id, new Element()); return nodes.get(id); };
  for (const v of ['list', 'device', 'viewer', 'settings', 'share']) $('remote-' + v + '-view').classList.add('hidden');
  const api = vm.runInNewContext(fs.readFileSync(path.join(__dirname, '../remote.js'), 'utf8') + '\nKagazRemote;', {
    $, window: { __TAURI__: {}, addEventListener() {} }, document: { addEventListener() {}, createElement: () => new Element() },
    KagazIcons: { svg: () => '' }, KagazTailscaleReader: { create: () => ({}) },
    KagazShare: { status: () => new Promise(() => {}) },
    invoke: command => { if (command === 'remote_windows') return Promise.resolve([]); assert.equal(command, 'remote_nearby'); return new Promise((resolve, reject) => requests.push({ resolve, reject })); },
  });
  return { api, $, requests };
}

const inventory = () => ({
  network: [{ name: 'Study', address: '192.0.2.10', words: 'Remote Desktop', way: { speaks: 'rdp' } }],
  tailscale: 'on', peers: [{ name: 'Lab', address: '100.64.0.9', os: 'linux', online: true }],
});

test('Reload updates both discovery lists, prevents overlapping scans and preserves the draft', async () => {
  const { api, $, requests } = fixture();
  api.openAdd('study.example', 'Draft name');
  $('remote-add-speaks').value = 'rdp'; $('remote-add-note').textContent = 'Draft feedback';
  const pending = $('remote-add-reload').click();
  assert.equal(requests.length, 1);
  assert($('remote-add-reload').disabled);
  assert.equal($('remote-add-reload-label').textContent, 'Reloading…');
  assert.match($('remote-add-network-note').textContent, /Looking/);
  assert.match($('remote-add-peers-note').textContent, /Refreshing/);
  await $('remote-add-reload').click();
  assert.equal(requests.length, 1);
  requests[0].resolve(inventory()); await pending;
  assert.equal($('remote-add-network').children.length, 1);
  assert.equal($('remote-add-peers').children.length, 1);
  assert.equal($('remote-add-host').value, 'study.example');
  assert.equal($('remote-add-name').value, 'Draft name');
  assert.equal($('remote-add-speaks').value, 'rdp');
  assert.equal($('remote-add-note').textContent, 'Draft feedback');
  assert.equal($('remote-add-reload').disabled, false);
  assert.equal($('remote-add-network').attributes['aria-busy'], 'false');
});

test('failed reloads keep previous results, show the failure on this page and allow retry', async () => {
  const { $, requests } = fixture();
  let pending = $('remote-add-reload').click(); requests[0].resolve(inventory()); await pending;
  pending = $('remote-add-reload').click(); requests[1].reject(Error('Network unavailable')); await pending;
  assert.match($('remote-add-network-note').textContent, /Network unavailable.*Previous results/);
  assert.equal($('remote-add-network').children.length, 1);
  assert.equal($('remote-add-peers').children.length, 1);
  assert.equal($('remote-add-reload').disabled, false);
  pending = $('remote-add-reload').click();
  requests[2].resolve({ network: [], tailscale: 'on', peers: [] }); await pending;
  assert.doesNotMatch($('remote-add-network-note').textContent, /unavailable|Previous results/);
  assert.equal($('remote-add-network').children.length, 0);
  assert.equal($('remote-add-peers').children.length, 0);
});
