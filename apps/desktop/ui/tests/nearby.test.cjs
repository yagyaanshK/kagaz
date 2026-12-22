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
    .replace('return { homeShown, search, render };', 'return { hostLine, computerSuggestions, openHost };');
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
