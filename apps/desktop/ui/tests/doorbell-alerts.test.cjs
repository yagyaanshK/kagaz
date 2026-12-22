const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const path = require('node:path');
const source = fs.readFileSync(path.join(__dirname, '../doorbell-alerts.js'), 'utf8');

class Element {
  constructor() {
    this.children = []; this.events = {}; this.attributes = {}; this.textContent = '';
    this.classes = new Set(['hidden']);
    this.classList = {
      add: c => this.classes.add(c), remove: c => this.classes.delete(c),
      contains: c => this.classes.has(c),
      toggle: (c, on) => on ? this.classes.add(c) : this.classes.delete(c),
    };
  }
  append(...els) { this.children.push(...els); }
  setAttribute(key, value) { this.attributes[key] = value; }
  addEventListener(key, fn) { this.events[key] = fn; }
  async click() { await this.events.click?.(); }
  focus() {}
  scrollIntoView() {}
}

function fixture({ phone = true, ...initial } = {}) {
  const els = new Map(), events = {}, windowEvents = {}, intervals = new Map(), calls = [];
  let state = { notifications: false, overlay: false, battery: false, fullScreenNeeded: true, fullScreen: false, dismissed: false, ...initial };
  let failure = null, hold = null;
  const el = id => { if (!els.has(id)) els.set(id, new Element()); return els.get(id); };
  const ctx = vm.createContext({
    ON_PHONE: phone, currentView: 'doorbell',
    document: { hidden: false, getElementById: el, createElement: () => new Element(), addEventListener: (key, fn) => { events[key] = fn; } },
    window: { addEventListener: (key, fn) => { windowEvents[key] = fn; } },
    setInterval: fn => { const id = intervals.size + 1; intervals.set(id, fn); return id; },
    clearInterval: id => intervals.delete(id),
    invoke: async (command, { action }) => {
      assert.equal(command, 'doorbell_alerts'); calls.push(action);
      if (failure && action) throw Error(failure);
      if (action === 'dismiss') state.dismissed = true;
      return action ? null : hold ? await hold : { ...state };
    },
  });
  vm.runInContext(source + '\nthis.api = KagazDoorbellAlerts;', ctx);
  const tick = () => new Promise(resolve => setImmediate(resolve));
  return { el, ctx, calls, events, windowEvents, intervals, tick, api: ctx.api,
    update: patch => Object.assign(state, patch), fail: error => { failure = error; },
    hold: promise => { hold = promise; },
    row: i => el('door-alert-rows').children[i],
    expanded: () => !el('door-alert-checklist').classList.contains('hidden'),
  };
}

test('first doorbell opens the checklist without launching any permission prompt', async () => {
  const f = fixture();
  await f.api.check(); assert.equal(f.expanded(), false);
  await f.api.check(true); assert.equal(f.expanded(), true);
  assert.ok(f.calls.every(action => action === ''));
  assert.equal(f.el('door-alert-open').attributes['aria-expanded'], 'true');
});

test('Set up later persists, collapses and leaves settings available', async () => {
  const f = fixture(); await f.api.check(true);
  await f.el('door-alert-later').click();
  assert.equal(f.expanded(), false); assert.ok(f.calls.includes('dismiss'));
  await f.api.check(true); assert.equal(f.expanded(), false);
  await f.el('door-alert-open').click(); await f.tick(); assert.equal(f.expanded(), true);
  const restored = fixture({ dismissed: true });
  await restored.api.check(true); assert.equal(restored.expanded(), false);
  assert.equal(restored.el('door-alert-setup').classList.contains('hidden'), false);
});

test('opening Settings is not a grant; returned system status controls each row', async () => {
  const f = fixture(); await f.api.check(true);
  await f.row(1).children[1].click(); await f.tick();
  assert.ok(f.calls.includes('overlay'));
  assert.equal(f.row(1).children[0].children[2].textContent, 'Not allowed');
  f.update({ overlay: true }); f.windowEvents.focus(); await f.tick();
  assert.equal(f.row(1).children[0].children[2].textContent, 'Allowed');
  assert.equal(f.row(1).children[1].classList.contains('hidden'), true);
  assert.equal(f.row(0).children[0].children[2].textContent, 'Not allowed');
});

test('older Android omits full-screen access; completed setup does not auto-open', async () => {
  const f = fixture({ notifications: true, overlay: true, battery: true, fullScreenNeeded: false });
  await f.api.check(true);
  assert.equal(f.row(3).classList.contains('hidden'), true);
  assert.equal(f.expanded(), false);
  assert.equal(f.el('door-alert-later').textContent, 'Done');
});

test('setting errors remain visible and app info is explicitly user initiated', async () => {
  const f = fixture(); await f.api.check(true);
  f.fail('Settings is unavailable');
  await f.row(2).children[1].click(); await f.tick();
  assert.match(f.el('door-alert-message').textContent, /Settings is unavailable/);
  assert.equal(f.row(2).children[1].disabled, false);
  f.fail(null); await f.el('door-alert-app-info').click(); await f.tick();
  assert.ok(f.calls.includes('appInfo'));
});

test('permission dialog status is polled only while the doorbell page is visible', async () => {
  const f = fixture(); await f.api.check(true);
  const poll = [...f.intervals.values()][0];
  f.ctx.document.hidden = true; const before = f.calls.length;
  poll(); await f.tick(); assert.equal(f.calls.length, before);
  f.ctx.document.hidden = false; f.update({ notifications: true });
  poll(); await f.tick();
  assert.equal(f.row(0).children[0].children[2].textContent, 'Allowed');
  await f.el('door-alert-later').click(); assert.equal(f.intervals.size, 0);
});

test('desktop does not request Android status or show the setup', async () => {
  const f = fixture({ phone: false }); await f.api.check(true);
  assert.equal(f.calls.length, 0);
  assert.equal(f.el('door-alert-setup').classList.contains('hidden'), true);
});

test('doorbell added during an in-flight check still opens setup', async () => {
  const f = fixture();
  let resolve; f.hold(new Promise(r => { resolve = r; }));
  const first = f.api.check(); const added = f.api.check(true);
  resolve({ notifications: false, overlay: false, battery: false, fullScreenNeeded: false, dismissed: false });
  await Promise.all([first, added]);
  assert.equal(f.expanded(), true); assert.equal(f.calls.length, 1);
});
