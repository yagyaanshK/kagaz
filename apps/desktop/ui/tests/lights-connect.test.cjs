const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const page = fs.readFileSync(path.join(__dirname, '../lights.js'), 'utf8');
const part = (from, to) => { const a = page.indexOf(from), b = page.indexOf(to, a); assert(a >= 0 && b > a, from); return page.slice(a, b); };
const source = part('  const accountName =', '  const homeWords =') + part('  function connect(open) {', '  // ---------- looking around ----------');
const grouped = vm.runInNewContext(part('  function grouped(', '  function roomBoxes(') + '\ngrouped');
const syncing = part('  let syncing = null;', '  function accountLater()');
const tick = () => new Promise(resolve => setImmediate(resolve));

class Element {
  constructor(tag, text = '') {
    this.tag = tag; this.textContent = text; this.value = ''; this.children = []; this.events = {}; this.attributes = {};
    this.classList = { add() {}, toggle() {} };
  }
  append(...nodes) { this.children.push(...nodes); }
  appendChild(node) { this.append(node); return node; }
  replaceChildren(...nodes) { this.children = nodes; }
  setAttribute(k, v) { this.attributes[k] = v; }
  addEventListener(k, f) { this.events[k] = f; }
  focus() {}
}

function fixture({ accounts = [], lights = [], trouble = [], answers = {}, open } = {}) {
  const calls = [], imports = [], dialogs = [], timers = new Map(); let timer = 0;
  const el = (tag, cls, text) => Object.assign(new Element(tag, text), { className: cls });
  const context = {
    el, icon: () => el('span'), OS: 'linux', found: [], lights, accounts, trouble: new Map(trouble), turned: new Map(), connected: new Set(), away: new Map(),
    render() {}, rescan() {}, accountLater() {}, settle: value => imports.push(value),
    take: value => { context.accounts = value.accounts; context.lights = value.lights || context.lights; },
    syncAccounts: () => answers.sync(context),
    setTimeout: (run, delay) => { const id = ++timer; timers.set(id, { run, delay }); return id; },
    clearTimeout: id => timers.delete(id),
    invoke: (command, args) => {
      const call = { command, args }; calls.push(call);
      if (command === 'lights_qr_start') return Promise.resolve('data:image/svg+xml;base64,synthetic');
      if (command === 'lights_qr_check') return new Promise(resolve => call.resolve = resolve);
      if (answers[command]) return Promise.resolve(answers[command](args));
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
  api.connect(open); const dlg = dialogs[0];
  return {
    calls, imports, dlg, text: () => text(dlg),
    find: predicate => all(dlg).find(predicate),
    click: label => all(dlg).find(n => n.tag === 'button' && n.textContent === label).events.click(),
    inputs: () => all(dlg).filter(n => n.tag === 'input'),
    row: label => all(dlg).find(n => n.tag === 'button' && text(n).includes(label)).events.click(),
    labels: () => all(dlg).filter(n => n.className === 'tv-way').map(text),
    last: command => calls.filter(c => c.command === command).at(-1),
    poll: () => {
      const [id, next] = [...timers].find(([, t]) => t.delay === 2000);
      timers.delete(id); next.run();
    },
  };
}

const started = f => f.calls.filter(c => c.command === 'lights_qr_start').length;
const scanFor = async f => {
  f.row('Smart Life or Tuya Smart app');
  f.find(n => n.tag === 'input').value = 'ExampleUser';
  f.click('Continue'); await tick();
};

test('the QR route requires the Smart Life or Tuya Smart account that already lists the lights', () => {
  const f = fixture();
  f.row('Smart Life or Tuya Smart app');
  assert.match(f.text(), /Smart Life.*Tuya Smart.*already list these lights/s);
  f.click('Continue');
  assert.equal(started(f), 0);
});

test('the Wipro route signs in to Wipro itself, and says where the password is kept', async () => {
  const f = fixture({ answers: { lights_wipro_signin: () => ({ lights_now: 2, others: 0, accounts: [] }) } });
  f.row('Your Wipro account');
  assert.match(f.text(), /secure store, not in Kagaz's files/);
  f.click('Sign in');
  assert.match(f.text(), /Enter your Wipro email and password/);
  assert.equal(f.last('lights_wipro_signin'), undefined);
  const [email, password] = f.inputs();
  email.value = ' home@example.test '; password.value = 'synthetic';
  f.click('Sign in'); await tick(); await tick();
  assert.equal(f.last('lights_wipro_signin').args.email, 'home@example.test');
  assert.match(f.text(), /2 lights in this account/);
  assert.equal(started(f), 0);
});

test('leaving a QR scan for the Wipro sign-in cancels the scan and ignores its late result', async () => {
  const f = fixture(); await scanFor(f);
  assert.equal(f.last('lights_qr_start').args.userCode, 'ExampleUser');
  f.poll(); const pending = f.last('lights_qr_check');
  const stops = f.calls.filter(c => c.command === 'lights_qr_stop').length;
  f.click('Sign in to your Wipro account');
  assert.equal(f.calls.filter(c => c.command === 'lights_qr_stop').length, stops + 1);
  pending.resolve({ lights_now: 1, others: 0 }); await tick();
  assert.equal(f.imports.length, 0);
  assert.match(f.text(), /Sign in to your Wipro account/);
});

test('import success reports missing key access and does not claim the bulbs answered', async () => {
  const f = fixture(); await scanFor(f); f.poll();
  f.last('lights_qr_check').resolve({ lights_now: 1, others: 0, keys_missing: 2 }); await tick();
  assert.match(f.text(), /1 light added/);
  assert.match(f.text(), /will now try these lights/);
  assert.match(f.text(), /2 other lights were listed without usable local-control keys/);
});

// ---------- several accounts ----------

const home = { id: 'wipro:home@example.test', login: 'home@example.test', label: 'Home', room: 'Hall', folded: false };
const office = { id: 'wipro:office@example.test', login: 'office@example.test', label: '', room: '', folded: false };
const light = (id, account) => ({ id, name: id, room: '', account });
const three = [light('a', home.id), light('b', home.id), light('c', office.id)];

test('every account is listed with its own state, beside a way to add another', () => {
  const f = fixture({ accounts: [home, { ...office, folded: true }], lights: three });
  const [first, second, another] = f.labels();
  assert.match(first, /Home.*Signed in · 2 lights/);
  assert.match(second, /office@example\.test.*Signed out · 1 light/);
  assert.match(another, /Another Wipro account/);
});

test('signing out of one account folds that one only', async () => {
  const f = fixture({ accounts: [home, office], lights: three, answers: {
    lights_account_fold: ({ id }) => ({ accounts: [home, office].map(a => ({ ...a, folded: a.id === id })) }),
  } });
  f.row('office@example.test');
  f.row('Sign out'); await tick(); await tick();
  assert.equal(f.last('lights_account_fold').args.id, office.id);
  assert.match(f.text(), /Signed out · 1 light.*still work/s);
  f.click('Back');
  assert.match(f.labels()[0], /Home.*Signed in/);
});

test('a folded account signs in again as itself, with the room it had', () => {
  const f = fixture({ accounts: [{ ...home, folded: true }], lights: three, open: home.id });
  f.row('Sign in again');
  const [email, , room] = f.inputs();
  assert.deepEqual([email.value, email.readOnly, room.value], [home.login, true, 'Hall']);
});

test('a refresh that one account fails names it and why', async () => {
  const f = fixture({ accounts: [home, office], lights: three, answers: { sync: async c => { c.trouble = new Map([[office.id, 'offline']]); } } });
  f.click('Refresh now'); await tick(); await tick();
  assert.doesNotMatch(f.text(), /Everything is up to date/);
  assert.match(f.labels()[0], /Signed in · 2 lights/);
  assert.match(f.labels()[1], /Could not be brought up to date/);
  f.row('office@example.test');
  assert.match(f.text(), /offline/);
});

test('lights are grouped by account, with the folded ones last', () => {
  const all = [...three, light('d', ''), light('e', 'wipro:gone@example.test')];
  const shape = from => Array.from(grouped(all, from), g => [g.account && g.account.login, g.inside.map(l => l.id).join('')]);
  assert.deepEqual(shape([{ ...home, folded: true }, office]), [[office.login, 'c'], [null, 'de'], [home.login, 'ab']]);
  // Every light is on the page exactly once, whatever the accounts.
  assert.equal(grouped(all, []).flatMap(g => g.inside).length, all.length);
});

test('two calls to sync share one, and being signed out is no failure', async () => {
  let asked = 0, answer;
  const context = { lights: [], trouble: new Map(), render() {}, settle() {}, invoke: () => { asked++; return new Promise((_, no) => answer = no); } };
  const sync = vm.runInNewContext(syncing + '\nsyncAccounts', context);
  const both = [sync(), sync()];
  assert.equal(asked, 1);
  answer('not-signed-in'); await Promise.all(both);
  const next = sync(); answer('no signer');
  await assert.rejects(next, e => e === 'no signer');
});
