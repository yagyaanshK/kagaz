const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const page = fs.readFileSync(path.join(__dirname, '../lights.js'), 'utf8');
const source = page.slice(page.indexOf('  function connect() {'), page.indexOf('  // ---------- looking around ----------'));
const tick = () => new Promise(resolve => setImmediate(resolve));

class Element {
  constructor(tag, text = '') {
    this.tag = tag; this.textContent = text; this.children = []; this.events = {}; this.attributes = {};
    this.classList = { add() {}, toggle() {} };
  }
  append(...nodes) { this.children.push(...nodes); }
  appendChild(node) { this.append(node); return node; }
  replaceChildren(...nodes) { this.children = nodes; }
  setAttribute(k, v) { this.attributes[k] = v; }
  addEventListener(k, f) { this.events[k] = f; }
  focus() {}
}

function fixture() {
  const calls = [], imports = [], dialogs = [], timers = new Map(); let timer = 0;
  const el = (tag, cls, text) => Object.assign(new Element(tag, text), { className: cls });
  const context = {
    el, icon: () => el('span'), OS: 'linux', found: [], lights: [], connected: new Set(), away: new Map(),
    render() {}, rescan() {}, take: value => imports.push(value),
    setTimeout: (run, delay) => { const id = ++timer; timers.set(id, { run, delay }); return id; },
    clearTimeout: id => timers.delete(id),
    invoke: (command, args) => {
      const call = { command, args }; calls.push(call);
      if (command === 'lights_qr_start') return Promise.resolve('data:image/svg+xml;base64,synthetic');
      if (command === 'lights_qr_check') return new Promise(resolve => call.resolve = resolve);
      return Promise.resolve();
    },
    KagazAsk: { ask: build => {
      const dlg = el('dialog'); dialogs.push(dlg);
      build(dlg, () => dlg.events.close?.());
    } },
  };
  const api = vm.runInNewContext(source + '\n({ connect });', context);
  const all = node => [node, ...node.children.filter(n => n instanceof Element).flatMap(all)];
  const text = node => [node.textContent || '', ...node.children.map(n => n instanceof Element ? text(n) : n)].join(' ');
  api.connect(); const dlg = dialogs[0];
  return {
    calls, imports, dlg, text: () => text(dlg),
    find: predicate => all(dlg).find(predicate),
    click: label => all(dlg).find(n => n.tag === 'button' && n.textContent === label).events.click(),
    last: command => calls.filter(c => c.command === command).at(-1),
    poll: () => {
      const [id, next] = [...timers].find(([, t]) => t.delay === 2000);
      timers.delete(id); next.run();
    },
  };
}

test('the QR route requires the Smart Life or Tuya Smart account that already lists the lights', () => {
  const f = fixture();
  assert.match(f.text(), /Smart Life.*Tuya Smart.*already list these lights/s);
  assert.equal(f.calls.length, 0);
  f.click('Continue');
  assert.equal(f.calls.filter(c => c.command === 'lights_qr_start').length, 0);
});

test('the Wipro route explains separate accounts and requires a deliberate one-bulb migration', () => {
  const f = fixture();
  f.click('My lights are in Wipro or another brand app');
  assert.match(f.text(), /separate accounts/);
  assert.match(f.text(), /same email does not bring your lights across/);
  assert.match(f.text(), /Choose just one bulb/);
  assert.match(f.text(), /changes its Wipro binding/);
  assert.equal(f.calls.filter(c => c.command === 'lights_qr_start').length, 0);
  f.click('Other ways');
  assert.match(f.text(), /Your Tuya developer project/);
  assert.equal(f.calls.filter(c => c.command === 'lights_qr_start').length, 0);
});

test('leaving a QR scan for Wipro help cancels the scan and ignores its late result', async () => {
  const f = fixture(); f.find(n => n.tag === 'input').value = 'ExampleUser';
  f.click('Continue'); await tick();
  assert.equal(f.last('lights_qr_start').args.userCode, 'ExampleUser');
  f.poll(); const pending = f.last('lights_qr_check');
  f.click('See options for Wipro and other brand apps');
  assert(f.last('lights_qr_stop'));
  pending.resolve({ lights_now: 1, others: 0 }); await tick();
  assert.equal(f.imports.length, 0);
  assert.match(f.text(), /Lights in Wipro or another brand app/);
});

test('import success reports missing key access and does not claim the bulbs answered', async () => {
  const f = fixture(); f.find(n => n.tag === 'input').value = 'ExampleUser';
  f.click('Continue'); await tick(); f.poll();
  f.last('lights_qr_check').resolve({ lights_now: 1, others: 0, keys_missing: 2 }); await tick();
  assert.match(f.text(), /1 light added/);
  assert.match(f.text(), /will now try these lights/);
  assert.match(f.text(), /2 other lights were listed without usable local-control keys/);
});
