const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const page = fs.readFileSync(path.join(__dirname, '../lights.js'), 'utf8');
const part = (from, to) => { const a = page.indexOf(from), b = page.indexOf(to, a); assert(a >= 0 && b > a, from); return page.slice(a, b); };

// A light that is not on this network, told through its account.
function fixture(answer) {
  const sent = [];
  const no = () => false;
  const context = {
    lines: new Map(), away: new Map(), through: new Map(), connected: new Set(['lamp']), held: false,
    inMusic: no, inTheatre: no, returning: no, follows: no, modeOf: () => null, modeMoves: no, askModes() {}, paint() {}, later() {}, askDaylight() {}, words: (s) => (s.on ? `On ${s.brightness}%` : 'Off'),
    invoke: async (_, args) => { sent.push(args.command); return answer(args.command); },
  };
  const api = vm.runInNewContext(part('  function standing(l) {', '  const usable =') + part('  function expect(s, c) {', '  // ---------- parts') + '\n({ tell, standing, hold: (v) => { held = v; } });', context);
  return { ...api, sent, context, lamp: { id: 'lamp', last_state: { on: true, brightness: 80, mode: 'white' } } };
}
const read = { kind: 'read' }, state = { on: true, brightness: 80, mode: 'white' };

test('a light reached through its account says so, until it answers on this network again', async () => {
  let whose = 'Wipro';
  const f = fixture(() => (whose ? { ...state, through: whose } : { ...state }));
  await f.tell(f.lamp, read);
  assert.equal(f.standing(f.lamp), 'On 80% \u00b7 via\u00a0Wipro');
  assert.equal(f.lamp.last_state.through, undefined);
  whose = null;
  await f.tell(f.lamp, read);
  assert.equal(f.standing(f.lamp), 'On 80%');
});

test('through the account, a dragged slider sends only where it was let go', async () => {
  const f = fixture((c) => ({ ...state, brightness: c.value || 80, through: 'Wipro' }));
  await f.tell(f.lamp, read);
  f.hold(true);
  for (const value of [70, 60, 50]) await f.tell(f.lamp, { kind: 'brightness', value });
  assert.equal(f.sent.length, 1);
  assert.equal(f.lamp.last_state.brightness, 50, 'the page follows the finger');
  f.hold(false);
  await f.tell(f.lamp, { kind: 'brightness', value: 40 });
  assert.deepEqual(f.sent.slice(1), [{ kind: 'brightness', value: 40 }]);
  assert.equal(f.lamp.last_state.brightness, 40);
});

test('not on this network, and offline everywhere, are told apart', async () => {
  let why = 'away';
  const f = fixture(() => { throw { why, text: 'words' }; });
  await f.tell(f.lamp, read);
  assert.equal(f.standing(f.lamp), 'Not on this network');
  why = 'offline';
  await f.tell(f.lamp, read);
  assert.equal(f.standing(f.lamp), 'Offline');
});

test('music and theatre offer lights reached through Wipro too, not through Alexa', () => {
  const lights = ['here', 'afar', 'alexa:1'].map((id) => ({ id, last_state: { colour: { hue: 1, strength: 1 } } }));
  const musical = vm.runInNewContext(part('  const musical =', '\n') + '\nmusical', { lights, connected: new Set(['here', 'afar', 'alexa:1']), away: new Map(), through: new Map([['afar', 'Wipro'], ['alexa:1', 'Alexa']]) });
  assert.deepEqual(musical().map((l) => l.id), ['here', 'afar']);
});
