const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const api = vm.runInNewContext(fs.readFileSync(path.join(__dirname, '../remote-receive.js'), 'utf8') + '\nKagazReceive;');
const tick = () => new Promise(resolve => setImmediate(resolve));

test('the slim centered notch is capped in width and stays inside the visible Windows screen', () => {
  const bar = { left: 0, top: 0, right: 1200, bottom: 50, width: 1200 };
  const area = { left: 0, top: 50, right: 1200, bottom: 800 };
  for (const screen of [
    { left: 0, top: 50, right: 1200, bottom: 800 },
    { left: 0, top: 170, right: 1200, bottom: 680 }, // letterboxed
    { left: 400, top: 50, right: 800, bottom: 800 }, // portrait monitor
    { left: -400, top: -200, right: 1400, bottom: 1000 }, // panned
  ]) {
    const n = api.notchBounds(bar, area, screen);
    assert(n);
    assert.equal(n.left + n.width / 2, 600);
    assert(n.width <= 180);
    assert(n.height - (Math.max(area.top, screen.top) - area.top) <= 32);
    const target = { left: area.left + n.left + 8, right: area.left + n.left + n.width - 8,
      top: area.top + n.height - 4 - n.targetHeight, bottom: area.top + n.height - 4 };
    assert(target.left >= Math.max(area.left, screen.left));
    assert(target.right <= Math.min(area.right, screen.right));
    assert(target.top >= Math.max(area.top, screen.top));
    assert(target.bottom <= Math.min(area.bottom, screen.bottom));
  }
  assert.equal(api.notchBounds(bar, area, { left: 0, top: 50, right: 1200, bottom: 800 }).width, 180);
  assert.equal(api.notchBounds(bar, area, { left: 0, top: 790, right: 1200, bottom: 800 }), null);
});

async function setup() {
  let clock = 0, current = 7, resolveBegin;
  const calls = [], releases = [], shown = [], notices = [], pointers = [], timers = new Set();
  const c = api.create({
    now: () => clock,
    session: () => current,
    hit: ev => ev.clientY >= 54 && ev.clientY < 78 && ev.clientX >= 118 && ev.clientX < 282,
    outside: ev => ev.clientY < 50,
    show: (on, over, ready) => shown.push({ on, over, ready: !!ready }),
    notice: text => notices.push(text),
    unavailable: () => notices.push('start helper'),
    release: p => releases.push(p),
    pointer: (p, buttons) => pointers.push({ ...p, buttons }),
    repeat: fn => { timers.add(fn); return fn; },
    stop: fn => timers.delete(fn),
    invoke: (name, args) => {
      calls.push({ name, ...args });
      if (name === 'remote_receive_enable') return Promise.resolve(true);
      if (name === 'remote_receive_begin') return new Promise(resolve => resolveBegin = resolve);
      return Promise.resolve();
    },
  });
  await c.enable();
  const move = (type, y, buttons, x = 200) => c.move({ type, clientX: x, clientY: y }, { x, y: Math.max(0, y - 50) }, buttons);
  function drag() {
    move('pointerdown', 180, 1, 10);
    clock = 200;
    move('pointermove', 180, 1, 50);
  }
  return { c, calls, releases, shown, notices, pointers, timers, move, drag,
    begin: async id => { resolveBegin(id); await tick(); },
    ready: count => c.ready({ session: current, id: 'p1', count }),
    session: value => current = value,
  };
}

test('ordinary Windows drags are not probed or copied; the target only appears during a drag', async () => {
  const h = await setup();
  h.move('pointermove', 180, 0);
  assert(!h.shown.some(x => x.on));
  h.drag();
  assert(h.shown.at(-1).on);
  assert(!h.calls.some(x => x.name === 'remote_receive_begin'));
  assert.equal(h.move('pointerup', 190, 0), false);
  assert.equal(h.shown.at(-1).on, false);
  assert.equal(h.releases.length, 0);
});

test('hovering the notch prepares files but never commits them; leaving resumes the Windows drag', async () => {
  const h = await setup(); h.drag();
  assert.equal(h.move('pointermove', 65, 1), true);
  assert.equal(h.shown.at(-1).ready, false);
  await h.begin('p1');
  assert.equal(h.shown.at(-1).ready, false);
  h.ready(2);
  // No extra mouse move is needed to acknowledge the helper's readiness.
  assert.deepEqual(h.shown.at(-1), { on: true, over: true, ready: true });
  assert(h.pointers.every(p => p.y >= 0));
  assert(!h.calls.some(x => x.keep === true));
  assert.equal(h.move('pointermove', 180, 1), false);
  assert(h.calls.some(x => x.name === 'remote_receive_end' && x.id === 'p1' && x.keep === false));
  assert.equal(h.releases.length, 0);
  assert.equal(h.shown.at(-1).ready, false);
  h.c.cancel();
});

test('a notch release cancels the original Windows drop before committing one copy', async () => {
  const h = await setup(); h.drag(); h.move('pointermove', 65, 1);
  await h.begin('p1'); h.ready(2);
  assert.equal(h.move('pointerup', 65, 0), true);
  assert.equal(h.releases.length, 1);
  assert.equal(h.calls.filter(x => x.keep === true).length, 1);
  assert.equal(h.shown.at(-1).on, false);
  h.ready(2);
  assert.equal(h.calls.filter(x => x.keep === true).length, 1);
});

test('a quick release is held until Windows supplies the files; subsequent moves cannot drop them elsewhere', async () => {
  const h = await setup(); h.drag(); h.move('pointermove', 65, 1);
  assert.equal(h.move('pointerup', 65, 0), true);
  assert.equal(h.move('pointermove', 180, 0), true);
  assert.equal(h.releases.length, 0);
  // The ready event can beat the command's return too.
  h.ready(1); await h.begin('p1');
  assert.equal(h.releases.length, 1);
  assert.equal(h.calls.filter(x => x.keep === true).length, 1);
});

test('Escape or closing cancels a pending drop, including a late command return', async () => {
  const h = await setup(); h.drag(); h.move('pointermove', 65, 1);
  h.move('pointerup', 65, 0);
  h.c.disable(); await h.begin('p1'); h.ready(1);
  assert(!h.calls.some(x => x.keep === true));
  assert(h.calls.some(x => x.keep === false && x.id === 'p1'));
  assert.equal(h.timers.size, 0);
  assert.equal(h.move('pointermove', 65, 1), false);
});

test('a timeout or missing helper releases the held mouse without committing files', async () => {
  for (const missing of [true, false]) {
    const h = await setup(); h.drag(); h.move('pointermove', 65, 1); h.move('pointerup', 65, 0);
    await h.begin(missing ? null : 'p1');
    if (!missing) h.ready(0);
    assert.equal(h.releases.length, 1);
    assert(!h.calls.some(x => x.keep === true));
    assert.equal(h.timers.size, 0);
    assert(h.notices.length);
  }
});

test('a different session cannot complete the old drag', async () => {
  const h = await setup(); h.drag(); h.move('pointermove', 65, 1);
  h.session(8); await h.begin('p1'); h.ready(1);
  h.c.ready({ session: 7, id: 'p1', count: 1 });
  assert(!h.calls.some(x => x.keep === true));
  assert(h.calls.some(x => x.keep === false));
  h.c.disable();
  assert.equal(h.releases.length, 0);
});

test('release on another toolbar control cannot drop at a clamped point in Windows', async () => {
  const h = await setup(); h.drag();
  assert.equal(h.move('pointerup', 20, 0, 500), true);
  assert.equal(h.releases.length, 1);
  assert(!h.calls.some(x => x.keep === true));
  assert.equal(h.c.active(), false);
});

test('losing focus cancels a held drag but permits a drop already released on the notch', async () => {
  const h = await setup(); h.drag(); h.move('pointermove', 65, 1);
  await h.begin('p1'); h.ready(1); h.c.blur();
  assert(!h.calls.some(x => x.keep === true));
  assert.equal(h.releases.length, 1);
  h.move('pointerup', 65, 0);
  assert.equal(h.c.active(), false);
  const k = await setup(); k.drag(); k.move('pointermove', 65, 1); k.move('pointerup', 65, 0);
  k.c.blur(); await k.begin('p1'); k.ready(1);
  assert.equal(k.calls.filter(x => x.keep === true).length, 1);
});
