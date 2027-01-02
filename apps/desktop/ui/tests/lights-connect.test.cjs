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

function fixture({ accounts = [], lights = [], trouble = [], answers = {}, removed = [], open } = {}) {
  const calls = [], imports = [], dialogs = [], timers = new Map(); let timer = 0;
  const el = (tag, cls, text) => Object.assign(new Element(tag, text), { className: cls });
  const context = {
    el, icon: () => el('span'), OS: 'linux', found: [], lights, accounts, removed, trouble: new Map(trouble), turned: new Map(), connected: new Set(), away: new Map(),
    render() {}, rescan() {}, refresh() {}, accountLater() {}, settle: value => imports.push(value),
    take: value => { context.accounts = value.accounts; context.lights = value.lights || context.lights; context.removed = value.removed || []; },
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
    calls, imports, dlg, timers, text: () => text(dlg),
    find: predicate => all(dlg).find(predicate),
    click: label => all(dlg).find(n => n.tag === 'button' && n.textContent === label).events.click(),
    inputs: () => all(dlg).filter(n => n.tag === 'input'),
    row: label => all(dlg).find(n => n.tag === 'button' && text(n).includes(label)).events.click(),
    labels: () => all(dlg).filter(n => n.className === 'tv-way').map(text),
    last: command => calls.filter(c => c.command === command).at(-1),
    poll: (delay = 2000) => {
      const [id, next] = [...timers].find(([, t]) => t.delay === delay);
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

test('Alexa offers marketplace selection and browser sign-in without a password field', async () => {
  const f = fixture({ answers: { lights_alexa_start: () => ({ attempt: 'synthetic-attempt', url: 'http://127.0.0.1:1/synthetic/amazon' }) } });
  f.row('Connect with Alexa');
  assert.match(f.text(), /without changing your Wipro/);
  assert.equal(f.find(n => n.tag === 'select').value, 'amazon.in');
  assert.equal(f.inputs().some(n => n.type === 'password'), false);
  f.inputs()[0].value = 'test@example.test';
  f.click('Continue in browser'); await tick();
  assert.equal(f.last('lights_alexa_start').args.marketplace, 'amazon.in');
  assert.equal(f.last('open_web').args.url, 'http://127.0.0.1:1/synthetic/amazon');
  f.dlg.events.close();
  assert.equal(f.last('lights_alexa_cancel').args.attempt, 'synthetic-attempt');
});

test('Alexa completion imports cloud lights without claiming to have local keys', async () => {
  const got = { lights_now: 2, accounts: [], lights: [] };
  const f = fixture({ answers: {
    lights_alexa_start: () => ({ attempt: 'synthetic', url: 'http://127.0.0.1:1/synthetic/amazon' }),
    lights_alexa_check: () => got,
  } });
  f.row('Connect with Alexa'); f.inputs()[0].value = 'test@example.test';
  f.click('Continue in browser'); await tick();
  f.poll(1500); await tick();
  assert.equal(f.imports.length, 1);
  assert.match(f.text(), /2 lights available through Alexa/);
  assert.match(f.text(), /secure credential store/);
  assert.doesNotMatch(f.text(), /Keys saved/);
  f.dlg.events.close();
  assert.equal(f.last('lights_alexa_cancel'), undefined);
});

test('closing while Alexa starts cancels the late sign-in instead of opening a browser', async () => {
  let finish;
  const f = fixture({ answers: { lights_alexa_start: () => new Promise(resolve => { finish = resolve; }) } });
  f.row('Connect with Alexa'); f.inputs()[0].value = 'test@example.test';
  f.click('Continue in browser'); f.dlg.events.close();
  finish({ attempt: 'late-attempt', url: 'http://127.0.0.1:1/synthetic/amazon' }); await tick();
  assert.equal(f.last('open_web'), undefined);
  assert.equal(f.last('lights_alexa_cancel').args.attempt, 'late-attempt');
});

test('the Alexa routines that touch the home are shown in words, and only read', async () => {
  const alexa = { id: 'alexa:test@example.test', login: 'test@example.test', label: '', room: '', folded: false, brand: 'alexa' };
  const lamp = { what: 'smart home', home: true, who: ['Study'], does: ['set brightness: 20%'] };
  let answer = [
    { name: 'Night', on: true, says: ['night mode'], starts: [], steps: [lamp, { what: 'speak', home: false, who: [], does: [] }] },
    { name: 'News', on: true, says: ['news'], starts: [], steps: [{ what: 'flash briefing', home: false, who: [], does: [] }] },
  ];
  const f = fixture({ accounts: [alexa], answers: { lights_alexa_routines: () => answer } });
  f.row('Alexa · test@example.test'); f.row('What your routines do'); await tick();
  assert.equal(f.last('lights_alexa_routines').args.id, alexa.id);
  assert.match(f.text(), /Night.*“night mode”.*Study: set brightness: 20%/s);
  assert.doesNotMatch(f.text(), /flash briefing|speak/);
  assert.match(f.text(), /1 more do nothing|1 more does nothing/);
  f.click('Back'); answer = [answer[1]];
  f.row('What your routines do'); await tick();
  assert.match(f.text(), /scene in the Wipro app/);
  // Another account has no such thing.
  const g = fixture({ accounts: [{ ...alexa, id: 'wipro:test@example.test', brand: 'wipro' }] });
  g.row('test@example.test');
  assert.doesNotMatch(g.text(), /routines/);
});

// ---------- several accounts ----------

const home = { id: 'wipro:home@example.test', login: 'home@example.test', label: 'Home', room: 'Hall', folded: false };
const office = { id: 'wipro:office@example.test', login: 'office@example.test', label: '', room: '', folded: false };
const light = (id, account) => ({ id, name: id, room: '', account });
const three = [light('a', home.id), light('b', home.id), light('c', office.id)];

test('every account is listed with its own state, beside a way to add another', () => {
  const f = fixture({ accounts: [home, { ...office, folded: true }], lights: three });
  const [first, second, fresh, another] = f.labels();
  assert.match(first, /Home.*Signed in · 2 lights/);
  assert.match(second, /office@example\.test.*Signed out · 1 light/);
  assert.match(fresh, /Set up a new light/);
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

test('a light removed from Kagaz is added back from its account, and its key is asked for', async () => {
  let synced = 0;
  const gone = [{ id: 'z', name: 'Porch', room: 'Hall', account: home.id }, { id: 'y', name: 'Other', room: '', account: office.id }];
  const f = fixture({ accounts: [home, office], lights: three, removed: gone, open: home.id, answers: {
    light_bring_back: () => ({ accounts: [home, office], lights: [...three, light('z', home.id)], removed: [gone[1]] }),
    sync: async () => { synced++; },
  } });
  assert.match(f.text(), /Removed from Kagaz.*Porch.*Add it back to Hall/s);
  assert.doesNotMatch(f.text(), /Other/);
  f.row('Porch'); await tick(); await tick();
  assert.equal(f.last('light_bring_back').args.id, 'z');
  assert.equal(synced, 1);
  assert.match(f.text(), /Signed in · 3 lights/);
  assert.doesNotMatch(f.text(), /Removed from Kagaz/);
});

test('when the account cannot be asked, the light added back says why', async () => {
  const f = fixture({ accounts: [home], lights: three, removed: [{ id: 'z', name: 'Porch', room: '', account: home.id }], open: home.id, answers: {
    light_bring_back: () => ({ accounts: [home], lights: three }), sync: async () => { throw 'no network'; },
  } });
  f.row('Porch'); await tick(); await tick();
  assert.match(f.text(), /no network/);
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

// ---------- a new light ----------

const sentTo = (f, wifi, password) => { [f.inputs()[0].value, f.inputs()[1].value] = [wifi, password]; f.click('Set up'); };
const soon = async f => { const [id, next] = [...f.timers].find(([, t]) => t.delay === 1000); f.timers.delete(id); next.run(); await tick(); };
const one = [{ id: '42', name: 'Example home' }];

test('a new light can be set up only in an account that is signed in', () => {
  assert.doesNotMatch(fixture().labels().join(), /Set up a new light/);
  assert.doesNotMatch(fixture({ accounts: [{ ...home, folded: true }] }).labels().join(), /Set up a new light/);
});

test('with several accounts it is asked which one, folded ones left out', async () => {
  const third = { ...office, id: 'wipro:gone@example.test', login: 'gone@example.test', folded: true };
  const f = fixture({ accounts: [home, office, third], lights: three, answers: { lights_setup_homes: () => one } });
  f.row('Set up a new light');
  assert.deepEqual(f.labels().length, 2);
  f.row('office@example.test');
  sentTo(f, 'Example Net', ' spaces kept '); await tick(); await tick();
  assert.deepEqual({ ...f.last('lights_setup_start').args }, { account: office.id, home: '42', wifi: 'Example Net', password: ' spaces kept ' });
});

test('a light that joins is named and given a room', async () => {
  let now = { stage: 'asking' };
  const fresh = { id: 'new', name: 'Wipro bulb', room: 'Hall', account: home.id };
  const f = fixture({ accounts: [home], lights: three, answers: {
    lights_setup_homes: () => one, lights_setup_check: () => now,
    lights_saved: () => ({ accounts: [home], lights: [...three, fresh] }),
    light_rename: () => ({ accounts: [home], lights: [...three, fresh] }),
  } });
  f.row('Set up a new light');
  sentTo(f, 'Example Net', 'correct horse'); await tick(); await tick();
  assert.match(f.text(), /Asking Wipro/);
  now = { stage: 'calling' }; await soon(f);
  assert.match(f.text(), /Telling the light your Wi-Fi/);
  now = { stage: 'added', ids: ['new'] }; await soon(f); await tick();
  assert.match(f.text(), /Your new light is ready/);
  const [name, room] = f.inputs();
  assert.deepEqual([name.value, room.value], ['Wipro bulb', 'Hall']);
  name.value = 'Porch';
  f.click('Done'); await tick();
  assert.deepEqual({ ...f.last('light_rename').args }, { id: 'new', name: 'Porch' });
  assert.equal(f.last('light_set_room'), undefined, 'the room was left as it was');
});

test('when no light comes, trying again keeps what was typed', async () => {
  const f = fixture({ accounts: [home], answers: { lights_setup_homes: () => one, lights_setup_check: () => ({ stage: 'failed', why: 'nobody' }) } });
  f.row('Set up a new light');
  sentTo(f, 'Example Net', 'correct horse'); await tick(); await tick(); await tick();
  assert.match(f.text(), /No light joined.*2\.4 GHz/s);
  f.click('Try again');
  assert.deepEqual(f.inputs().map(i => i.value), ['Example Net', 'correct horse']);
});

test('Wipro turning the light away is said in its words', async () => {
  const f = fixture({ accounts: [home], answers: { lights_setup_homes: () => one, lights_setup_check: () => ({ stage: 'failed', why: 'This light is in another account.' }) } });
  f.row('Set up a new light');
  sentTo(f, 'Example Net', 'correct horse'); await tick(); await tick(); await tick();
  assert.match(f.text(), /was not added.*in another account/s);
});

test('several homes are asked about, one is not', async () => {
  const f = fixture({ accounts: [home], answers: { lights_setup_homes: () => [...one, { id: '43', name: 'Second home' }] } });
  f.row('Set up a new light');
  sentTo(f, 'Example Net', 'correct horse'); await tick(); await tick();
  assert.equal(f.last('lights_setup_start'), undefined);
  assert.match(f.text(), /Choose the home/);
  f.find(n => n.tag === 'select').value = '43';
  f.click('Set up'); await tick(); await tick();
  assert.equal(f.last('lights_setup_start').args.home, '43');
  assert.equal(f.calls.filter(c => c.command === 'lights_setup_homes').length, 1);
});

test('stopping, or closing the window, stops calling the light', async () => {
  const f = fixture({ accounts: [home], answers: { lights_setup_homes: () => one, lights_setup_check: () => ({ stage: 'calling' }) } });
  f.row('Set up a new light');
  sentTo(f, 'Example Net', 'correct horse'); await tick(); await tick(); await tick();
  f.click('Stop');
  assert.ok(f.last('lights_setup_stop'));
  assert.equal(f.inputs()[0].value, 'Example Net');
  const g = fixture({ accounts: [home] });
  g.dlg.events.close();
  assert.ok(g.last('lights_setup_stop'));
});

test('the Wi-Fi this device is on is filled in, unless something was typed', async () => {
  const answers = { lights_wifi_now: () => ({ name: 'Example Net', fast: true }) };
  const f = fixture({ accounts: [home], answers });
  f.row('Set up a new light'); await tick();
  assert.equal(f.inputs()[0].value, 'Example Net');
  assert.match(f.text(), /5 GHz band of Example Net/);
  const g = fixture({ accounts: [home], answers });
  g.row('Set up a new light'); g.inputs()[0].value = 'Mine'; await tick();
  assert.equal(g.inputs()[0].value, 'Mine');
});
