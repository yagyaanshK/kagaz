const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const page = fs.readFileSync(path.join(__dirname, '../lights.js'), 'utf8');
const part = (from, to) => page.slice(page.indexOf(from), page.indexOf(to));
const source = part('  // ---------- music ----------', '  function drawShows() {') + part('  // ---------- theatre ----------', '  function theatreSheet() {');

function theatre(kept, rooms = ['Hall', 'Den']) {
  const lights = [['a', 'Hall'], ['b', 'Hall'], ['c', 'Den']].map(([id, room]) => ({ id, room, last_state: { colour: { hue: 0, strength: 100 } } }));
  const context = { OS: 'gnome',
    rooms, byName: (a, b) => (a.id < b.id ? -1 : 1), lights, connected: new Set(['a', 'b', 'c']), away: new Map(), through: new Map(),
    localStorage: { getItem: () => kept, setItem() {} },
  };
  return vm.runInNewContext(source + '\n({ theatreKept, theatreWords, theatrePicks, theatreOrder, musicRooms, inTheatre, inMusic, inShow, set: (now) => { shows = { theatre: now }; } });', context);
}
const plain = (v) => JSON.parse(JSON.stringify(v));
const now = (more) => ({ now: 'playing', rooms: [], sides: [], lights: [['a', 'playing'], ['b', 'playing']], ...more });

test('each room is off until chosen, and its lights then show the whole picture', () => {
  for (const kept of [null, 'not json', '{"rooms":7}', '{"rooms":{"Hall":null}}']) {
    const t = theatre(kept), groups = t.musicRooms(), picks = t.theatrePicks(t.theatreKept(), groups, null);
    assert.equal(t.theatreOrder(groups, picks).length, 0);
    picks.Hall.feel = 'vivid';
    picks.Hall.sides.b = 'off';
    assert.deepEqual(plain(t.theatreOrder(groups, picks)), [{ room: 'Hall', look: { feel: 'vivid', bright: 0 }, lights: [['a', 'whole']] }]);
  }
  // The only room there is needs no choosing, and is the gentle one.
  const t = theatre('{"rooms":{"":{"feel":"off"}}}', []), groups = t.musicRooms();
  assert.deepEqual(plain(t.theatreOrder(groups, t.theatrePicks(t.theatreKept(), groups, null))).map((r) => [r.look.feel, r.lights.length]), [['subtle', 3]]);
});

test('what was chosen is offered again, and what cannot be is put right', () => {
  const t = theatre('{"rooms":{"Hall":{"feel":"vivid","bright":900,"sides":{"a":"left","b":"upside","gone":"right"}},"Den":{"feel":"loud","sides":3}}}');
  const picks = plain(t.theatrePicks(t.theatreKept(), t.musicRooms(), null));
  assert.deepEqual(picks, { Hall: { feel: 'vivid', bright: 100, sides: { a: 'left', b: 'whole' } }, Den: { feel: 'subtle', bright: 0, sides: { c: 'whole' } } });
});

test('opened while it goes on, it shows what each light does now', () => {
  const t = theatre('{"rooms":{"Den":{"feel":"vivid"},"Hall":{"feel":"subtle","sides":{"b":"right"}}}}');
  const going = now({ rooms: [{ room: 'Hall', feel: 'vivid', bright: 20 }], sides: [['a', 'left']], lights: [['a', 'playing'], ['b', 'left']] });
  t.set(going);
  const picks = plain(t.theatrePicks(t.theatreKept(), t.musicRooms(), going));
  assert.deepEqual(picks.Hall, { feel: 'vivid', bright: 20, sides: { a: 'left', b: 'off' } });
  assert.equal(picks.Den.feel, 'off');
  assert.deepEqual(['a', 'b', 'c'].map((id) => [t.inTheatre({ id }), t.inMusic({ id }), t.inShow({ id })]), [[true, false, true], [false, false, false], [false, false, false]]);
});

test('the card says what is happening, a picture it may not see included', () => {
  const { theatreWords } = theatre(null);
  assert.equal(theatreWords(now()), '2 lights following the screen');
  assert.match(theatreWords(now({ now: 'waiting' })), /waiting for the first picture$/);
  assert.match(theatreWords(now({ now: 'paused' })), /picture stands still$/);
  assert.match(theatreWords(now({ now: 'black', lights: [['a', 'playing'], ['b', 'away']] })), /^1 light glowing.*do not let others see their films\. · 1 not reachable$/);
  assert.equal(theatreWords(now({ lights: [['a', 'away']] })), 'The lights cannot be reached');
  assert.equal(theatreWords(now({ lights: [['a', 'starting']] })), 'Starting\u2026');
});
