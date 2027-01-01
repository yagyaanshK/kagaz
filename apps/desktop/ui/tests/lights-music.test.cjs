const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const page = fs.readFileSync(path.join(__dirname, '../lights.js'), 'utf8');
const source = page.slice(page.indexOf('  // ---------- music ----------'), page.indexOf('  function drawShows() {'));

function music(kept, rooms = [], more, OS = 'gnome') {
  const lights = ['a', 'b', 'c', 'd'].map((id) => ({ id, last_state: { colour: { hue: 0, strength: 100 } } }));
  lights[1].last_state = { brightness: 50 }; // no colours
  if (more) more(lights);
  const context = {
    OS, rooms, byName: (a, b) => (a.id < b.id ? -1 : 1), lights, connected: new Set(['a', 'b', 'c']), away: new Map([['c', { why: 'away' }]]), through: new Map([['c', 'Wipro'], ['d', 'Wipro']]),
    localStorage: { getItem: () => kept, setItem() {} },
  };
  return vm.runInNewContext(source + '\n({ musicKept, answerWords, slowWords, musicWords, musical, inMusic, musicRooms, musicPicks, musicOrder, set: (now) => { shows = { music: now }; }, from: (l) => { shows.music_from = l; } });', context);
}
const plain = (v) => JSON.parse(JSON.stringify(v));
const now = (more) => ({ source: 'computer', quiet: false, rooms: [], lights: [['a', 'playing'], ['b', 'playing']], ...more });

test('it starts relaxed, and this computer is listened to, until chosen otherwise', () => {
  for (const kept of [null, 'not json', '{"rooms":7,"source":"other"}', '{"rooms":{"":{"mood":"x","out":3}}}']) {
    const m = music(kept), k = m.musicKept();
    assert.deepEqual([k.source, k.style], ['computer', 'pitch']);
    const p = m.musicPicks(k, m.musicRooms(), null)[''];
    assert.deepEqual([p.mood, p.out.size], ['relaxed', 0]);
  }
  assert.equal(music('{"rooms":{"":{"mood":"party"}}}').musicKept().rooms[''].mood, 'party');
  // Rave is not started by habit: it is chosen each time.
  assert.equal(music('{"rooms":{"":{"mood":"rave"}}}').musicKept().rooms[''].mood, 'relaxed');
});

const homes = (l) => { l[0].room = 'Hall'; l[1].room = 'Hall'; l[2].room = 'Den'; };
test('with several rooms each is off until chosen, and only those on are sent', () => {
  const m = music(null, ['Hall', 'Den', 'Empty'], homes), groups = m.musicRooms();
  assert.deepEqual(plain(groups.map(([r, x]) => [r, x.map((l) => l.id)])), [['Hall', ['a']], ['Den', ['c']]]);
  const picks = m.musicPicks(m.musicKept(), groups, null);
  assert.deepEqual([picks.Hall.mood, picks.Den.mood], ['off', 'off']);
  assert.equal(m.musicOrder(groups, picks, { style: 'pitch', shift: 0 }).length, 0);
  picks.Den.mood = 'party';
  assert.deepEqual(plain(m.musicOrder(groups, picks, { style: 'bands', shift: 0 })), [{ room: 'Den', ids: ['c'], look: { style: 'bands', mood: 'party', colours: 'mood', own: [0, 35, 220], shift: 0, bright: 0 } }]);
});

test('opened while it goes on, it shows what each room does now', () => {
  const m = music('{"rooms":{"Hall":{"mood":"party"}}}', ['Hall', 'Den'], homes), groups = m.musicRooms();
  const going = now({ rooms: [{ room: 'Den', mood: 'rave', style: 'pitch' }], lights: [['c', 'playing']] });
  m.set(going);
  const picks = m.musicPicks(m.musicKept(), groups, going);
  assert.deepEqual([picks.Hall.mood, picks.Den.mood], ['off', 'rave']);
});

test('the fine control and the safety switch are kept, and safe unless switched off', () => {
  const fine = (k) => { const { style, shift, beat, speed, fade, safe } = music(k).musicKept(); return [style, shift, beat, speed, fade, safe]; };
  for (const k of [null, '{"style":"x","beat":"y","safe":0}']) assert.deepEqual(fine(k), ['pitch', 0, 50, 0, 0, true]);
  assert.deepEqual(fine('{"style":"random","beat":400,"speed":-300,"fade":30.4,"safe":false}'), ['random', 0, 100, -100, 30, false]);
  const m = music(null), groups = m.musicRooms(), order = m.musicOrder(groups, m.musicPicks(m.musicKept(), groups, null), m.musicKept());
  const { beat, speed, fade, safe } = order[0].look;
  assert.deepEqual([beat, speed, fade, safe], [50, 0, 0, true]);
  // The tempo, once there is one.
  assert.match(m.musicWords(now({ tempo: 120 })), /sound · 120 beats a minute$/);
  assert.doesNotMatch(m.musicWords(now({ tempo: 120, quiet: true })), /minute/);
});

test('only connected lights with colours are offered', () => {
  assert.deepEqual([...music(null).musical()].map((l) => l.id), ['a', 'c']);
});

test('the card says what is happening, silence included', () => {
  const { musicWords } = music(null);
  assert.equal(musicWords(now()), '2 lights moving with this computer\u2019s sound');
  assert.match(musicWords(now({ rooms: [{ room: 'Hall', mood: 'rave' }] })), /sound · Rave$/);
  assert.match(musicWords(now({ rooms: [{ room: 'Hall', mood: 'party' }, { room: '', mood: 'relaxed' }] })), /sound · Hall: Party, No room: Relaxed$/);
  assert.match(musicWords(now({ rooms: [{ room: 'Hall', mood: 'party' }, { room: 'Den', mood: 'party' }] })), /sound · Party$/);
  assert.match(musicWords(now({ quiet: true })), /waiting: nothing is playing on this computer/);
  assert.match(musicWords(now({ quiet: true, source: 'microphone' })), /the microphone hears nothing/);
  assert.match(musicWords(now({ lights: [['a', 'playing'], ['b', 'away']] })), /^1 light moving.*1 not reachable$/);
  assert.equal(musicWords(now({ lights: [['a', 'away']] })), 'The lights cannot be reached');
  assert.equal(musicWords(now({ lights: [['a', 'starting']] })), 'Starting\u2026');
});

test('a light that left the music is not in it', () => {
  const m = music(null);
  m.set(now({ lights: [['a', 'left'], ['b', 'plain'], ['c', 'away']] }));
  assert.deepEqual(['a', 'b', 'c', 'd'].map((id) => m.inMusic({ id })), [false, false, true, false]);
  m.set(now({ lights: [['a', 'leaving']] }));
  assert.equal(m.inMusic({ id: 'a' }), false);
});

test('each room has colours of its own, kept and shown as they are', () => {
  const kept = '{"shift":-240.4,"rooms":{"Hall":{"mood":"party","colours":"own","own":[10,20,300],"bright":140},"Den":{"mood":"party","colours":"plaid","own":[1,2]}}}';
  const m = music(kept, ['Hall', 'Den'], homes), k = m.musicKept();
  assert.equal(k.shift, -100);
  assert.deepEqual([k.rooms.Hall.bright, k.rooms.Den.bright], [100, 0]);
  assert.equal(m.musicOrder(m.musicRooms(), m.musicPicks(k, m.musicRooms(), null), { style: 'pitch', shift: 0 })[0].look.bright, 100);
  assert.deepEqual(plain([k.rooms.Hall.colours, k.rooms.Hall.own, k.rooms.Den.colours, k.rooms.Den.own]), ['own', [10, 20, 300], 'mood', [0, 35, 220]]);
  const groups = m.musicRooms(), look = (picks) => plain(m.musicOrder(groups, picks, { style: 'pitch', shift: 30 }).map((r) => [r.room, r.look.colours, r.look.own, r.look.shift]));
  assert.deepEqual(look(m.musicPicks(k, groups, null)), [['Hall', 'own', [10, 20, 300], 30], ['Den', 'mood', [0, 35, 220], 30]]);
  // What goes on now counts; one's own colours are not lost by choosing others.
  const going = now({ rooms: [{ room: 'Hall', mood: 'rave', style: 'pitch', colours: 'rainbow', own: [0, 0, 0], shift: 0 }], lights: [['a', 'playing']] });
  m.set(going);
  assert.deepEqual(look(m.musicPicks(k, groups, going)), [['Hall', 'rainbow', [10, 20, 300], 30]]);
});

test('a phone starts with its microphone, and speaks of itself', () => {
  const m = music(null, [], undefined, 'android');
  m.from(['microphone', 'computer']);
  assert.equal(m.musicKept().source, 'microphone');
  assert.equal(m.musicWords(now()), '2 lights moving with this phone\u2019s sound');
  assert.match(m.musicWords(now({ quiet: true })), /nothing is playing on this phone/);
  assert.match(m.musicWords(now({ quiet: true, kept: true })), /keeps its sound to itself\. Try the microphone/);
  assert.match(m.musicWords(now({ quiet: true, kept: true, source: 'microphone' })), /the microphone gives nothing/);
  // What was chosen stays, where the phone can still do it.
  const own = music('{"source":"computer"}', [], undefined, 'android');
  own.from(['microphone', 'computer']);
  assert.equal(own.musicKept().source, 'computer');
  own.from(['microphone']);
  assert.equal(own.musicKept().source, 'microphone');
});

test('lights told through Wipro say so, and that they are slower', () => {
  const { answerWords, slowWords } = music(null);
  const on = now({ answers: [{ id: 'a', ms: 300, late: false, far: true }, { id: 'c', ms: 40, late: false, far: false }] });
  assert.equal(answerWords(on, { id: 'a' }), 'Through Wipro, in 300 ms');
  assert.equal(slowWords(['a', 'b'], null), '');
  assert.match(slowWords(['a', 'c'], null), /^1 of these lights is not on this network\. Through Wipro it follows/);
  assert.match(slowWords(['c', 'd'], null), /^These lights are .* they follow/);
  assert.match(slowWords(['c'], null), /^This light is/);
  // Once it goes on, how each is really told counts.
  assert.match(slowWords(['a', 'c'], on), /^1 of/);
  assert.equal(slowWords(['c'], on), '');
});

test('each light says how soon it answers, once that is known', () => {
  const { answerWords } = music(null), on = now({ answers: [{ id: 'a', ms: 42, late: false }, { id: 'b', ms: 420, late: true }, { id: 'd', ms: null, late: false }] });
  assert.equal(answerWords(on, { id: 'a' }), 'Answers in 42 ms');
  assert.match(answerWords(on, { id: 'b' }), /^Answers in 420 ms, too slow/);
  assert.equal(answerWords(on, { id: 'd' }), 'Not answering just now');
  assert.match(answerWords(now({ lights: [['a', 'away']] }), { id: 'a' }), /^Not reachable/);
  assert.deepEqual([answerWords(on, { id: 'c' }), answerWords(now(), { id: 'a' }), answerWords(null, { id: 'a' })], ['', '', '']);
});
