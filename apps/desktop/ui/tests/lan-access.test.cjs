const { test } = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const path = require('node:path');
const source = fs.readFileSync(path.join(__dirname, '../lan-access.js'), 'utf8');
const tick = () => new Promise(resolve => setImmediate(resolve));

async function phone({ os = 'android', allowed = false, answers = [] } = {}) {
  const calls = [], events = {}, state = { allowed, reloads: 0 };
  const element = tag => ({ tag, children: [], events: {}, parentElement: null,
    setAttribute() {}, addEventListener(k, f) { this.events[k] = f; },
    append(...c) { this.children.push(...c); },
    prepend(c) { this.children.unshift(c); c.parentElement = this; },
    remove() { if (this.parentElement) this.parentElement.children = this.parentElement.children.filter(c => c !== this); this.parentElement = null; } });
  const main = element('main');
  vm.runInNewContext(source, {
    document: { documentElement: { dataset: { os } }, hidden: false, getElementById: () => main, createElement: element, addEventListener: (k, f) => { events[k] = f; } },
    KagazIcons: { svg: () => '' }, location: { reload: () => state.reloads++ },
    invoke: async command => { calls.push(command); return command === 'lan_allowed' ? state.allowed : command === 'lan_ask' ? answers.shift() : undefined; },
  });
  await tick();
  const card = () => main.children[0];
  const words = () => card() && [card().children[1].children[0], card().children[1].children[1], card().children[2]].map(e => e.textContent).join(' | ');
  return { calls, state, card, words, tap: async () => { card().children[2].events.click(); await tick(); await tick(); }, back: async () => { events.visibilitychange(); await tick(); } };
}

test('nothing shows on a computer, or on a phone that allows it already', async () => {
  const computer = await phone({ os: 'gnome' });
  assert.deepEqual([computer.calls.length, computer.card()], [0, undefined]);
  assert.equal((await phone({ allowed: true })).card(), undefined);
});

test('the reason comes first, and Android asks only after the tap', async () => {
  const p = await phone({ answers: ['ok'] });
  assert.match(p.words(), /cannot reach devices on your Wi-Fi yet.*Allow/);
  assert.deepEqual(p.calls, ['lan_allowed']);
  await p.tap();
  assert.deepEqual([p.calls.at(-1), p.card(), p.state.reloads], ['lan_ask', undefined, 1]);
});

test('after a no it can be asked again; once Android stops asking, its settings open', async () => {
  const p = await phone({ answers: ['no', 'blocked'] });
  await p.tap();
  assert.match(p.words(), /Allow/);
  await p.tap();
  assert.match(p.words(), /Permissions in Android.*Open settings/);
  await p.tap();
  assert.equal(p.calls.at(-1), 'lan_settings');
  await p.back();
  assert.equal(p.state.reloads, 0);
  p.state.allowed = true;
  await p.back();
  assert.deepEqual([p.card(), p.state.reloads], [undefined, 1]);
});
