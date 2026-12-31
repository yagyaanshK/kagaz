const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

function load() {
  const element = () => ({
    children: [], textContent: '', dataset: {},
    classList: { add() {}, remove() {}, toggle() {} },
    addEventListener() {}, setAttribute() {},
    append(...nodes) { this.children.push(...nodes); },
    appendChild(node) { this.children.push(node); return node; },
  });
  const source = fs.readFileSync(path.join(__dirname, '../bluetooth.js'), 'utf8')
    .replace(/return \{\s*homeShown, search, render, allow[\s\S]*?\n  \};/, 'return { deviceName, deviceLine, bars, kindWord, openDetails };');
  return vm.runInNewContext(source + '\nKagazBluetooth;', {
    document: { documentElement: { dataset: {} }, createElement: element },
    window: { addEventListener() {} },
    $: element,
    localStorage: { getItem() { return null; }, setItem() {} },
    KagazIcons: { svg() { return ''; } },
    KagazAsk: { ask(build) { const dialog = element(); build(dialog, () => {}); return dialog; } },
  });
}

test('names: a recognised Tuya light, a maker-and-kind fallback, and a plain name', () => {
  const api = load();
  assert.equal(api.deviceName({ known_to_kagaz: true, maker: 'Tuya', name: null, kind: 'smart-home' }), 'Smart light');
  assert.equal(api.deviceName({ maker: 'Samsung', name: null, kind: 'watch' }), 'Samsung watch');
  assert.equal(api.deviceName({ maker: null, name: null, kind: 'unknown' }), 'Device');
  assert.equal(api.deviceName({ maker: 'Bose', name: 'Wireless Earbuds', kind: 'headphones' }), 'Wireless Earbuds');
});

test('the line notes pairing mode and a private address', () => {
  const api = load();
  const tuya = api.deviceLine({ known_to_kagaz: true, maker: 'Tuya', kind: 'smart-home', private_address: false });
  assert.match(tuya, /in pairing mode/);
  const priv = api.deviceLine({ maker: 'Samsung', name: 'Watch', kind: 'watch', private_address: true });
  assert.match(priv, /private address/);
  assert.match(priv, /Samsung/);
});

test('signal bars fall with the strength and are zero when unknown', () => {
  const api = load();
  assert.equal(api.bars(-46), 4);
  assert.equal(api.bars(-60), 3);
  assert.equal(api.bars(-80), 2);
  assert.equal(api.bars(-95), 1);
  assert.equal(api.bars(null), 0);
});

test('the details sheet says what it is and that Kagaz does not control it, with the private-address note', () => {
  const api = load();
  const dialog = api.openDetails({ name: 'Smart Watch', kind: 'watch', maker: 'Samsung', rssi: -52, address: 'C0:FF:EE:00:11:03', private_address: true, company_ids: [0x0075] });
  const text = dialog.children.map((n) => n.textContent || (n.children || []).map((c) => (c.children || []).map((g) => g.textContent).join(' ')).join(' ')).join('\n');
  assert.match(text, /Watch/);
  assert.match(text, /Samsung/);
  assert.match(text, /-52 dBm/);
  assert.match(text, /private address/i);
});
