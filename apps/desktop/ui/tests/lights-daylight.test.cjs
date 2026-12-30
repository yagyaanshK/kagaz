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
  page.set({ can: true, now, curve: [], set: { on: true, lights: ['a', 'b'], paused: {}, ...set } });
  return page;
}

test('the card says what the lights that follow show now', () => {
  assert.equal(daylight({}, { cool: 90, brightness: 85 }).daylightWords(), '2 lights follow the sun \u00b7 now cool white, 85%');
  assert.equal(daylight({ lights: ['a'], paused: { a: 9 } }, { cool: 0, amber: { hue: 30, strength: 80 }, brightness: 3 }).daylightWords(), '1 light follows the sun \u00b7 now amber, 3% \u00b7 1 paused');
  const off = daylight({ on: false });
  assert.match(off.daylightWords(), /Set where you are to see your day/);
  off.set({ can: true, curve: [{ cool: 0, brightness: 3 }], set: { on: false, lights: [], paused: {} } });
  assert.equal(off.daylightWords(), 'Lights that follow the sun, from sunrise to bedtime');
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

// The place form and the day's picture, on a page with just enough to hold them.
function place(answer, saved = null) {
  const node = (tag) => ({ tag, hidden: false, kids: [], style: {}, on: {}, attrs: {}, append(...n) { this.kids.push(...n); }, appendChild(n) { this.kids.push(n); return n; }, replaceChildren(...n) { this.kids = n; }, setAttribute(k, v) { this.attrs[k] = v; }, addEventListener(k, f) { this.on[k] = f; }, focus() {}, scrollIntoView() {} });
  const told = [];
  const context = {
    told, Date, parseFloat, Math,
    el: (tag, cls, text) => Object.assign(node(tag), { textContent: text || '' }),
    document: { createElementNS: (_, tag) => node(tag) },
    colour: () => 'amber', white: () => 'white',
    invoke: async (name, args) => { told.push([name, args]); if (answer) throw answer; },
  };
  const source = 'let place = ' + JSON.stringify(saved) + ';' + cut('  function clockText(minute) {', '  function whenText(when) {')
    + '  const minuteText = (t) => clockText(((Math.round(t) % 1440) + 1440) % 1440);' + cut('  function dayPicture(curve) {', '  function daylightSheet() {')
    + cut('  const PLACE_WORDS', '  // Asks for the place in a window');
  const page = vm.runInNewContext(source + '\n({ placeForm, showDay, node: el, place: () => place });', context);
  return { ...page, told };
}
const fields = (it) => it.form.kids.slice(0, 2).map((l) => l.kids[0]);

test('a place is saved from the form, and a wrong one says why', async () => {
  const page = place();
  const it = page.placeForm('Save');
  let saved = 0;
  it.saved = () => { saved++; };
  assert.equal(await it.save(), false); // no latitude typed yet
  assert.equal(it.form.kids[2].hidden, false);
  assert.deepEqual([page.told.length, saved, page.place()], [0, 0, null]);
  [it.form.kids[0].kids[0].value, it.form.kids[1].kids[0].value] = ['0', '-12.5'];
  assert.equal(await it.save(), true); // the equator is a place too
  assert.equal(JSON.stringify([page.told, saved, page.place()]), JSON.stringify([[['lights_location_set', { lat: 0, lon: -12.5 }]], 1, { lat: 0, lon: -12.5 }]));
  assert.equal(it.form.kids[2].hidden, true);

  const far = place('that is not a place on Earth', { lat: 1, lon: 2 });
  const no = far.placeForm('Save');
  assert.deepEqual(fields(no).map((i) => i.value), [1, 2]);
  assert.equal(await no.save(), false);
  assert.equal(no.form.kids[2].textContent, 'that is not a place on Earth');
  assert.equal(far.place().lat, 1); // the place kept before stays
});

test('the day is drawn when the sun is known, and hidden when not', () => {
  const page = place();
  const box = page.node('div');
  assert.equal(page.showDay(box, { curve: [], set: { bedtime: 1350 } }).length, 0);
  assert.equal(box.hidden, true);
  const words = page.showDay(box, { curve: Array(96).fill({ cool: 50, brightness: 40 }), sunrise: 425, sunset: 1050, set: { bedtime: 1350 } });
  assert.deepEqual([...words], ['Sunrise 7:05 AM', 'Sunset 5:30 PM', 'Bedtime 10:30 PM']);
  assert.equal(box.hidden, false);
  assert.equal(box.kids[0].kids.length, 96);
  assert.match(box.attrs['aria-label'], /Sunrise 7:05 AM/);
});
