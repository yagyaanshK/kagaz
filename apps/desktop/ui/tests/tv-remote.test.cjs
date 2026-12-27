const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const page = fs.readFileSync(path.join(__dirname, '../tvs.js'), 'utf8');
// Exercise the actual dialog code with deferred backend responses. No TV
// or network is involved; these tests concern its lifetime and routing.
const source = page.slice(page.indexOf('  function remote(t) {'), page.indexOf('  async function rename(t)'));
const tick = () => new Promise(resolve => setImmediate(resolve));
class Element {
  constructor(tag) { this.tag = tag; this.children = []; this.events = {}; this.attributes = {}; this.classList = { add() {}, remove() {}, toggle() {} }; }
  append(...nodes) { this.children.push(...nodes); }
  appendChild(node) { this.append(node); return node; }
  replaceChildren(...nodes) { this.children = nodes; }
  setAttribute(k, v) { this.attributes[k] = v; }
  addEventListener(k, f) { this.events[k] = f; }
  querySelectorAll() { return []; }
  focus() {}
  select() {}
}
function fixture() {
  const calls = [], dialogs = []; let event, id = 0;
  const el = (tag, cls, text) => Object.assign(new Element(tag), { className: cls, textContent: text });
  const invoke = (command, args) => {
    const call = { command, args }; calls.push(call);
    if (['tv_remote_open', 'tv_remote_pair', 'tv_remote_code'].includes(command)) return new Promise(resolve => call.resolve = resolve);
    return Promise.resolve();
  };
  const context = { PHONE: true, DEVICE: 'phone', crypto: { randomUUID: () => `dialog-${++id}` }, el, invoke,
    icon: () => el('span'), shown: t => t.name, hearVolumes() {},
    listen: (_, f) => event = f,
    button: (cls, label, click) => { const b = el('button', cls, label); b.events.click = click; return b; },
    APPS: [], KagazAsk: { ask: build => new Promise(finish => {
      const element = el('dialog'); const dialog = { element, close: () => finish(null) }; dialogs.push(dialog); build(element, finish);
    }) },
  };
  const api = vm.runInNewContext('let remoteNews = null;\n' + source + '\n({ remote });', context);
  const all = node => [node, ...node.children.filter(x => x instanceof Element).flatMap(all)];
  return { calls, dialogs, open: name => api.remote({ name }), emit: (owner, news) => event({ payload: { owner, news } }),
    find: (dialog, match) => all(dialog.element).find(match), last: command => calls.filter(c => c.command === command).at(-1) };
}

test('a closed dialog cannot close or replace the events of the next TV remote', async () => {
  const f = fixture(); f.open('Display A'); const first = f.last('tv_remote_open');
  f.dialogs[0].close(); await tick();
  f.open('Display B'); const next = f.last('tv_remote_open'); next.resolve(true); await tick();
  assert.notEqual(first.args.owner, next.args.owner);
  const status = f.find(f.dialogs[1], e => e.attributes.role === 'status');
  f.emit(first.args.owner, { kind: 'closed', why: 'Old connection ended' });
  assert.notEqual(status.textContent, 'Old connection ended');
  first.resolve(true); await tick();
  assert.equal(f.last('tv_remote_close').args.owner, first.args.owner);
  f.emit(next.args.owner, { kind: 'on', on: true }); assert.equal(status.textContent, 'On');
  f.dialogs[1].close(); await tick(); assert.equal(f.last('tv_remote_close').args.owner, next.args.owner);
});

test('closing while a pairing code is being checked does not reopen the remote afterward', async () => {
  const f = fixture(); f.open('Display'); f.last('tv_remote_open').resolve(false); await tick();
  const d = f.dialogs[0]; f.find(d, e => e.textContent === 'Show the code on the TV').events.click();
  f.last('tv_remote_pair').resolve(); await tick();
  const form = f.find(d, e => e.tag === 'form'); f.find(d, e => e.tag === 'input').value = '123456';
  form.events.submit({ preventDefault() {} }); const check = f.last('tv_remote_code');
  d.close(); await tick(); check.resolve(); await tick();
  assert.equal(f.calls.filter(c => c.command === 'tv_remote_open').length, 1);
  assert(f.calls.every(c => c.args.owner === check.args.owner));
});

test('an early connection rejection offers a retry before pairing again', async () => {
  const f = fixture(); f.open('Display'); const first = f.last('tv_remote_open'); first.resolve(false); await tick();
  f.find(f.dialogs[0], e => e.textContent === 'Try connecting again').events.click();
  const next = f.last('tv_remote_open'); assert.equal(next.args.owner, first.args.owner);
  assert.equal(f.calls.filter(c => c.command === 'tv_remote_pair').length, 0);
  next.resolve(true); await tick(); f.emit(next.args.owner, { kind: 'on', on: true });
  assert.equal(f.find(f.dialogs[0], e => e.attributes.role === 'status').textContent, 'On');
  f.dialogs[0].close(); await tick();
});
