const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const HOME = { id: 'home', name: 'Home', known: true, rooms: [{ id: 'r1', name: 'Den', floor: '' }, { id: 'r2', name: 'Bedroom', floor: 'Upstairs' }] };
const OFFICE = { id: 'off', name: 'Office', known: true, rooms: [{ id: 'o1', name: 'Bedroom', floor: '' }] };

function load({ kept, here = {}, places = [HOME, OFFICE], devices = {}, fail } = {}) {
  const store = new Map(kept ? [['kz-places', JSON.stringify(kept)]] : []);
  const state = { here, clock: 1e12 };
  class Clock extends Date { static now() { return state.clock; } }
  const source = fs.readFileSync(path.join(__dirname, '../places.js'), 'utf8');
  const api = vm.runInNewContext(source + '\nKagazPlaces;', {
    Date: Clock,
    localStorage: { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, v) },
    invoke: async (c) => {
      if (fail) throw 'cannot be read';
      if (c === 'places_here') return state.here;
      return { places, devices };
    },
  });
  return { api, state, store };
}
const at = (place, sure = true) => ({ place, sure, unknown: false });

test('arriving at a place shows it, and looking at another one meanwhile is left alone', async () => {
  const { api, state } = load({ kept: { at: 'home', last: 'home' }, here: at('off') });
  await api.settle([]);
  assert.equal(await api.look(true), true);
  assert.equal(api.place().id, 'off');
  // The person looks at home from the office: still there, nothing jumps.
  api.setView('all');
  const again = load({ kept: { at: 'home', last: 'off' }, here: at('off') });
  await again.api.settle([]);
  await again.api.look(true);
  assert.equal(again.api.place().id, 'home');
  assert.equal(again.api.line().action, 'Show Office');
  // The Wi-Fi drops for a moment: not an arrival. Gone for long: it is.
  again.state.here = {};
  await again.api.look(true);
  again.state.clock += 60 * 1000;
  again.state.here = at('off');
  await again.api.look(true);
  assert.equal(again.api.place().id, 'home');
  again.state.here = {};
  await again.api.look(true);
  again.state.clock += 11 * 60 * 1000;
  again.state.here = at('off');
  await again.api.look(true);
  assert.equal(again.api.place().id, 'off');
});

test('a network known only by its address is asked about, never acted on', async () => {
  const { api } = load({ kept: { at: 'home', last: 'home' }, here: at('off', false), devices: { 'tvs:T': { place: 'home', room: '' } } });
  await api.settle([]);
  await api.look(true);
  assert.equal(api.place().id, 'home');
  assert.match(api.line().text, /looks like Office/);
  assert.equal(api.apart('tvs:T'), false);
});

test('a device of another place works only there, one that goes along works anywhere', async () => {
  const devices = { 'tvs:T': { place: 'home', room: 'r1' }, 'remote:r': { place: '*', room: '' } };
  const { api } = load({ here: at('off'), devices });
  await api.settle([]);
  await api.look(true);
  assert.deepEqual([api.apart('tvs:T'), api.apart('remote:r')], [true, false]);
  assert.deepEqual([api.at('tvs:T'), api.at('remote:r')], [false, true]);
  assert.equal(api.room('tvs:T').name, 'Den');
});

test('my rooms are kept by place, and rooms that are gone leave no empty Home', async () => {
  const { api, store } = load({ here: at('home') });
  await api.settle([]);
  assert.equal(api.view().mine, false);
  api.setView('mine', ['r2']);
  assert.deepEqual([api.view().mine, api.view().rooms.join()], [true, 'r2']);
  const kept = JSON.parse(store.get('kz-places'));
  assert.deepEqual(kept.views.home, { mode: 'mine', rooms: ['r2'] });
  const later = load({ kept, places: [{ ...HOME, rooms: [HOME.rooms[0]] }] });
  await later.api.settle([]);
  assert.equal(later.api.view().mine, false);
});

test('with the list unreadable every device still has a place', async () => {
  const { api } = load({ fail: true });
  await api.settle(['tvs:T']);
  assert.equal(api.trouble(), 'cannot be read');
  assert.equal(api.at('tvs:T'), true);
  assert.equal(api.place().name, 'Home');
  assert.equal(api.line(), null);
});
