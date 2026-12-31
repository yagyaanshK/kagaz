const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

function load() {
  const element = () => ({
    children: [], textContent: '',
    classList: { add() {}, toggle() {} },
    addEventListener() {}, setAttribute() {},
    append(...nodes) { this.children.push(...nodes); },
    appendChild(node) { this.children.push(node); return node; },
  });
  const source = fs.readFileSync(path.join(__dirname, '../nearby.js'), 'utf8')
    .replace('return { homeShown, search, render };', 'return { hostLine, computerSuggestions, openHost, pairUp, maybe, netKey, btKey };');
  return vm.runInNewContext(source + '\nKagazNearby;', {
    document: { documentElement: { dataset: {} }, createElement: element },
    window: { addEventListener() {} },
    $: element,
    localStorage: { getItem() { return null; } },
    KagazIcons: { svg() { return ''; } },
    KagazAsk: { ask(build) { const dialog = element(); build(dialog, () => {}); return dialog; } },
  });
}

test('device rows and computer suggestions mark guesses, reported systems remain plain', () => {
  const api = load();
  const host = { ip: '192.0.2.10', name: 'Study', kind: 'computer', os: 'macOS', os_guessed: true };
  assert.match(api.hostLine(host), /Likely macOS/);
  assert.match(api.computerSuggestions([host], [])[0].sub, /Likely macOS/);
  host.os_guessed = false;
  assert.match(api.hostLine(host), /Computer · macOS ·/);
  assert.doesNotMatch(api.hostLine(host), /Likely/);
  host.os = null;
  assert.match(api.hostLine(host), /Unknown system/);
});

test('the device sheet shows the guess, its evidence and a differing DNS name', () => {
  const api = load();
  const host = {
    ip: '192.0.2.10', name: 'SHARED-COMPUTER', dns_name: 'Mac.example', kind: 'computer',
    os: 'macOS', os_guessed: true,
    os_evidence: 'The network name suggests a Mac; the operating system was not reported',
  };
  const dialog = api.openHost(host, null, 'closer');
  const text = dialog.children.map(node => node.textContent).join('\n');
  assert.match(text, /Likely macOS/);
  assert.match(text, /operating system was not reported/);
  assert.match(text, /Network name: Mac\.example/);
});

test('mobile forms are distinct and an anonymous private address is not called a phone', () => {
  const api = load();
  for (const [kind, os, expected] of [['phone', 'iOS', 'iPhone · Likely iOS'],
    ['tablet', 'iPadOS', 'iPad · Likely iPadOS'], ['mobile', 'Android', 'Phone or tablet · Likely Android']]) {
    assert.ok(api.hostLine({ ip: '192.0.2.10', name: 'Guest', kind, os, os_guessed: true }).includes(expected));
  }
  const host = { ip: '192.0.2.10', kind: 'unknown', private_mac: true };
  assert.doesNotMatch(api.hostLine(host), /phone|tablet/i);
  const dialog = api.openHost(host, null, 'closer');
  assert.match(dialog.children.map(node => node.textContent).join('\n'), /has not shared an identifiable model/);
});

// ---------- one device, found over Wi-Fi and over Bluetooth ----------

const net = (o) => ({ ip: '192.0.2.40', kind: 'unknown', mac: null, private_mac: false, name: null, ...o });
const bt = (o) => ({ address: '', private_address: false, name: null, kind: 'unknown', maker: null, ...o });

test('a phone that gives its own name on both is one device', () => {
  const api = load();
  const h = net({ name: "Asha's phone", kind: 'phone', private_mac: true }), d = bt({ name: "asha's phone", kind: 'phone', private_address: true });
  assert.equal(api.pairUp([h], [d], []).get(d), h);
});

test("a model's name is not enough, two such phones would become one", () => {
  const api = load();
  const h = net({ name: 'Galaxy S10', kind: 'phone', maker: 'Samsung' }), d = bt({ name: 'Galaxy S10', kind: 'phone', maker: 'Samsung' });
  assert.equal(api.pairUp([h], [d], []).size, 0);
  assert.equal(api.maybe(d, h), true);
  // The person says so: remembered by what the two are known by.
  const told = [{ net: api.netKey(h), bt: api.btKey(d) }];
  assert.equal(api.pairUp([h], [d], told).get(d), h);
  // A second one of the kind here: no longer told apart, so not joined.
  assert.equal(api.pairUp([h], [d, bt({ ...d, address: 'x' })], told).size, 0);
});

test('a name two devices share joins none of them', () => {
  const api = load();
  const d = bt({ name: 'Hall speaker', kind: 'speaker' });
  const two = [net({ name: 'Hall speaker', kind: 'speaker' }), net({ ip: '192.0.2.41', name: 'Hall speaker', kind: 'speaker' })];
  assert.equal(api.pairUp(two, [d], []).size, 0);
  assert.equal(api.pairUp(two.slice(0, 1), [bt({ ...d, kind: 'watch' })], []).size, 0);
});

test("one chip's two addresses are one device, made-up addresses never are", () => {
  const api = load();
  const h = net({ mac: 'ac:de:48:00:10:04' });
  const at = (address, o) => bt({ address, ...o });
  const joined = (d, x = h) => api.pairUp([x], [d], []).size === 1;
  assert.ok(joined(at('AC:DE:48:00:10:06')));
  assert.ok(!joined(at('AC:DE:48:00:10:08')));
  assert.ok(!joined(at('AC:DE:48:00:10:06', { private_address: true })));
  assert.ok(!joined(at('AC:DE:48:00:10:06'), net({ ...h, private_mac: true })));
  assert.ok(!joined(at('AE:DE:48:00:10:06'), net({ mac: 'ae:de:48:00:10:04' })));
  // Two things that say they are different kinds stay two.
  assert.ok(!joined(at('AC:DE:48:00:10:06', { kind: 'fan' }), net({ ...h, kind: 'camera' })));
});

test('this device and one already joined are left out', () => {
  const api = load();
  const d = bt({ name: 'Study desk', kind: 'computer' });
  assert.equal(api.pairUp([net({ name: 'Study desk', kind: 'computer', this_device: true })], [d], []).size, 0);
});
