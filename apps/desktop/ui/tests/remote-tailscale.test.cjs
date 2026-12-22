const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), vm = require('node:vm'), path = require('node:path');
const source = fs.readFileSync(path.join(__dirname, '../remote-tailscale.js'), 'utf8');
class Element {
  constructor(tag) { this.tag = tag; this.children = []; this.events = {}; this.attributes = {}; this.hidden = false; this.classList = { toggle() {} }; }
  append(...n) { this.children.push(...n); }
  replaceChildren(...n) { this.children = n; }
  setAttribute(k, v) { this.attributes[k] = v; }
  scrollIntoView() { this.scrolls = (this.scrolls || 0) + 1; }
  addEventListener(k, f) { this.events[k] = f; }
  async click() { return this.events.click?.(); }
}
function fixture({ android = true, consent = true, addFails = false } = {}) {
  const api = vm.runInNewContext(source + '\nKagazTailscaleReader;', { document: { createElement: tag => new Element(tag) }, setTimeout, clearTimeout });
  const root = new Element('section'), calls = [], timers = new Map();
  let n = 0, hold = null, failure = null, saved = [], state = { installed: true, enabled: false, state: 'idle', peers: [] };
  const reader = api.create({ root, android, confirm: async () => consent, saved: () => saved,
    invoke: async (_, { action }) => { calls.push(action); if (failure) throw Error(failure); return hold ? await hold : structuredClone(state); },
    add: async p => { if (addFails) return false; saved = [{ paths: [{ host: p.address }] }]; },
    later: f => { timers.set(++n, f); return n; }, cancelTimer: id => timers.delete(id),
  });
  return { root, reader, calls, timers, update: patch => Object.assign(state, patch), fail: f => failure = f, hold: p => hold = p,
    setup: root.children[2].children[0], refresh: root.children[2].children[1], stop: root.children[2].children[2],
    message: root.children[3], rows: root.children[4] };
}
const tick = () => new Promise(resolve => setImmediate(resolve));
test('a failed device description keeps Add available and shows the failure', async () => {
  const f = fixture({ addFails: true });
  f.update({ enabled: true, state: 'complete', peers: [{ name: 'study-pc', address: '100.64.0.9' }] });
  await f.reader.check();
  const button = f.rows.children[0].children[1];
  await button.click();
  assert.equal(button.disabled, false);
  assert.match(f.message.textContent, /Could not add/);
});
test('desktop never queries Android; opening on Android does not start a refresh or Settings', async () => {
  const desktop = fixture({ android: false }); await desktop.reader.check(); assert.deepEqual(desktop.calls, []);
  const f = fixture(); await f.reader.check(); assert.deepEqual(f.calls, ['status']); assert.equal(f.setup.hidden, false);
});
test('Settings requires disclosure confirmation and opening Settings never implies a grant', async () => {
  const no = fixture({ consent: false }); await no.reader.check(); await no.setup.click(); assert.deepEqual(no.calls, ['status']);
  const f = fixture(); await f.reader.check(); await f.setup.click(); await tick();
  assert.deepEqual(f.calls, ['status', 'settings']); assert.equal(f.refresh.hidden, true);
});
test('returning from Android Settings discovers the grant without a focus event or starting a refresh', async () => {
  const f = fixture();
  await f.reader.check(); await f.setup.click(); await tick();
  assert.equal(f.setup.hidden, false);
  assert.equal(f.timers.size, 1);
  f.update({ enabled: true });
  const [id, check] = [...f.timers][0]; f.timers.delete(id); check(); await tick();
  assert.equal(f.setup.hidden, true);
  assert.equal(f.refresh.hidden, false);
  assert.equal(f.timers.size, 0);
  assert(!f.calls.includes('refresh'));
});
test('a requested inventory brings completed results into view once, without scrolling ordinary status checks', async () => {
  const f = fixture(); f.update({ enabled: true }); await f.reader.check();
  f.update({ state: 'reading' }); await f.refresh.click(); await tick();
  f.update({ state: 'complete', peers: [{ name: 'study-pc', address: '100.64.0.9' }] });
  await f.reader.check(); assert.equal(f.message.scrolls, 1);
  await f.reader.check(); assert.equal(f.message.scrolls, 1);
});
test('a new refresh immediately discards old rows and polls only while reading', async () => {
  const f = fixture(); f.update({ enabled: true, state: 'complete', peers: [{ name: 'study-pc', address: '100.64.0.9' }] });
  await f.reader.check(); assert.equal(f.rows.children.length, 1); assert.equal(f.timers.size, 0);
  let resolve; f.hold(new Promise(r => resolve = r)); f.refresh.click(); await tick();
  assert.equal(f.rows.children.length, 0);
  resolve({ installed: true, enabled: true, state: 'reading', peers: [] }); await tick();
  assert.equal(f.timers.size, 1);
});
test('completed rows show unknown status and Add becomes Added after successful save', async () => {
  const f = fixture(); f.update({ enabled: true, state: 'complete', peers: [{ name: '<script>example</script>', address: '100.64.0.9', online: null }] });
  await f.reader.check();
  assert.equal(f.rows.children[0].children[0].children[0].textContent, '<script>example</script>');
  assert.match(f.rows.children[0].children[0].children[1].textContent, /Status unknown/);
  await f.rows.children[0].children[1].click();
  assert.equal(f.rows.children[0].children[1].textContent, 'Added'); assert.equal(f.rows.children[0].children[1].disabled, true);
});
test('cancellation wins over a late refresh response; errors and revoked access keep no stale rows', async () => {
  const f = fixture(); f.update({ enabled: true, state: 'reading' }); await f.reader.check();
  let resolve; f.hold(new Promise(r => resolve = r)); f.refresh.click(); await tick();
  f.hold(null); f.update({ state: 'idle', peers: [] }); await f.stop.click();
  resolve({ installed: true, enabled: true, state: 'complete', peers: [{ name: 'stale', address: '100.64.0.9' }] }); await tick();
  assert.equal(f.rows.children.length, 0); assert.equal(f.timers.size, 0);
  f.fail('Reader unavailable'); await f.reader.check(); assert.match(f.message.textContent, /Reader unavailable/);
  assert.equal(f.rows.children.length, 0);
});
test('disposing cancels timers and native reading, ignoring replies after the page is gone', async () => {
  const f = fixture(); f.update({ enabled: true, state: 'reading' }); await f.reader.check(); assert.equal(f.timers.size, 1);
  f.reader.dispose(); await tick(); assert.equal(f.timers.size, 0); assert.equal(f.calls.at(-1), 'cancel');
  await f.reader.check(); assert.equal(f.calls.at(-1), 'cancel');
});
