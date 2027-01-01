const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const page = fs.readFileSync(path.join(__dirname, '../lights.js'), 'utf8');
const cut = (from, to) => page.slice(page.indexOf(from), page.indexOf(to));
const source = cut('  // ---------- modes ----------', '  function drawModes() {') + cut('  // What is being made, from a mode', '  // `start`: it is being set up');

const c = (hue) => ({ hue, strength: 90 });
const all = () => ({
  modes: [
    { id: 'night', name: 'Night', brightness: 10, lights: ['a', 'b', 'gone'], look: { kind: 'colour', colour: c(28) } },
    { id: 'day', name: 'Day', brightness: 100, lights: [], look: { kind: 'white', cool: 80 } },
    { id: 'party', name: 'Party', brightness: 80, lights: ['c'], look: { kind: 'moving', colours: [c(0), c(120)], speed: 30, fade: 70, together: true } },
  ],
  on: {}, moved: [],
});
function fixture(v) {
  const lights = ['a', 'b', 'c'].map((id) => ({ id, name: `Lamp ${id}` }));
  const api = vm.runInNewContext(source + '\n({ modeWords, modeOf, modeMoves, modePicture, missedWords, modePick, modeMade, busy: modeBusy, set: (v) => { modes = v; } });', {
    lights, some: (n) => `${n} light${n === 1 ? '' : 's'}`, white: () => 'white', colour: (x) => `h${x.hue}`, dayable: () => lights,
  });
  api.set(v);
  return api;
}
const plain = (v) => JSON.parse(JSON.stringify(v));

test('a mode says whether it is on, and for how many of its lights', () => {
  const v = all(), f = fixture(v), says = () => v.modes.map((m) => f.modeWords(m));
  assert.deepEqual(says(), ['2 lights', 'Choose lights', '1 light']);
  v.on = { night: ['a'], party: ['c'] };
  assert.deepEqual(says(), ['On \u00b7 1 of 2', 'Choose lights', 'On \u00b7 1 light']);
  assert.deepEqual(['a', 'b', 'c'].map((id) => [f.modeOf({ id })?.name, f.modeMoves({ id })]), [['Night', false], [undefined, false], ['Party', true]]);
  f.busy.set('night', 'Turning off');
  assert.equal(f.modeWords(v.modes[0]), 'Turning off');
});

test('nothing is in a mode before the modes are known', () => {
  const f = fixture(null);
  assert.equal(f.modeOf({ id: 'a' }), null);
  assert.equal(f.modeMoves({ id: 'a' }), false);
});

test('lights out of reach are named, many of them counted', () => {
  const f = fixture(all());
  assert.equal(f.missedWords([]), '');
  assert.equal(f.missedWords(['b']), 'Lamp b could not be reached.');
  assert.equal(f.missedWords(['a', 'b', 'c']), 'Lamp a, Lamp b and Lamp c could not be reached.');
});

test('a mode opened and saved unchanged is the same mode', () => {
  const v = all(), f = fixture(v), sorted = (m) => ({ ...m, lights: [...m.lights].sort() });
  for (const m of [v.modes[0], v.modes[2]]) assert.deepEqual(sorted(plain(f.modeMade(f.modePick(m)))), sorted(m));
  // Without lights yet, and a new one: all of them to begin with.
  assert.deepEqual(plain(f.modeMade(f.modePick(v.modes[1]))).lights, ['a', 'b', 'c']);
  assert.deepEqual(plain(f.modeMade(f.modePick(null))).lights, ['a', 'b', 'c']);
  // One from before the fade could be chosen gets the soft one.
  const old = { ...v.modes[2], look: { ...v.modes[2].look, fade: undefined } };
  assert.deepEqual([f.modeMade(f.modePick(old)).look.fade, f.modeMade(f.modePick(old)).look.speed], [55, 30]);
  // Changing the picks does not change the mode itself.
  const p = f.modePick(v.modes[2]);
  p.colours[0].hue = 300;
  assert.equal(v.modes[2].look.colours[0].hue, 0);
});
