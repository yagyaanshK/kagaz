const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const page = fs.readFileSync(path.join(__dirname, '../lights.js'), 'utf8');
const cut = (from, to) => page.slice(page.indexOf(from), page.indexOf(to));
const source = cut('  // ---------- daylight ----------', '  function drawDaylight() {') + cut('  function clockText(minute) {', '  function whenText(when) {');

function daylight(set, now) {
  const lights = ['a', 'b', 'c'].map((id) => ({ id }));
  const context = { lights, connected: new Set(['a', 'b']), byName: () => 0, whiteName: (c) => (c > 50 ? 'Cool white' : 'Warm white') };
  const page = vm.runInNewContext(source + '\n({ follows, pausedUntil, daylightWords, dayable, minuteText, set: (d) => { daylight = d; } });', context);
  page.set({ can: true, now, set: { on: true, lights: ['a', 'b'], paused: {}, ...set } });
  return page;
}

test('the card says what the lights that follow show now', () => {
  assert.equal(daylight({}, { cool: 90, brightness: 85 }).daylightWords(), '2 lights follow the sun \u00b7 now cool white, 85%');
  assert.equal(daylight({ lights: ['a'], paused: { a: 9 } }, { cool: 0, amber: { hue: 30, strength: 80 }, brightness: 3 }).daylightWords(), '1 light follows the sun \u00b7 now amber, 3% \u00b7 1 paused');
  assert.match(daylight({ on: false }).daylightWords(), /^Lights that follow the sun/);
});

test('only chosen lights follow, and only while it is on', () => {
  const on = daylight({ paused: { b: 5, c: 6 } });
  assert.deepEqual(['a', 'b', 'c'].map((id) => [on.follows({ id }), on.pausedUntil({ id })]).flat(), [true, 0, true, 5, false, 0]);
  assert.equal(daylight({ on: false }).follows({ id: 'a' }), false);
  const elsewhere = daylight({});
  elsewhere.set({ can: false, set: { on: true, lights: ['a'], paused: {} } });
  assert.equal(elsewhere.follows({ id: 'a' }), false);
  assert.deepEqual([...on.dayable()].map((l) => l.id), ['a', 'b']);
});

test('times of a neighbouring day stay on the clock', () => {
  const { minuteText } = daylight({});
  assert.deepEqual([minuteText(425), minuteText(1450), minuteText(-10)], ['7:05 AM', '12:10 AM', '11:50 PM']);
});
