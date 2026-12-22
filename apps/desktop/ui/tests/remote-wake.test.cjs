const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const api = vm.runInNewContext(fs.readFileSync(path.join(__dirname, '../remote-wake.js'), 'utf8') + '\nKagazRemoteWake;');

// A viewer whose tries end as `answers` say; time passes with `pass()`.
function viewer(answers) {
  const tries = [], cards = [], due = [];
  const wake = api.create({
    connect: async (last, n) => { tries.push([n, last]); return answers.shift(); },
    show: (what) => cards.push(what),
    later: (fn, ms) => due.push({ fn, ms }),
  });
  return { wake, tries, cards, due, pass: async () => { for (const d of due.splice(0)) await d.fn(); } };
}

test('nothing is tried until the network is back', async () => {
  const v = viewer([undefined]);
  v.wake.sleeping(); v.wake.woke();
  await v.pass();
  assert.deepEqual(v.tries, []);
  assert.deepEqual(v.cards, ['paused', 'network']);
  v.wake.online();
  await v.pass();
  assert.deepEqual(v.tries, [[1, false]]);
  assert.equal(v.wake.active(), false);
});

test('a device that does not answer is tried six times, the last one saying so', async () => {
  const v = viewer(Array(9).fill('unreachable'));
  v.wake.sleeping(); v.wake.woke(); v.wake.online();
  for (let i = 0; i < 9; i++) await v.pass();
  assert.deepEqual(v.tries.map(([n]) => n), [1, 2, 3, 4, 5, 6]);
  assert.deepEqual(v.tries.map(([, last]) => last), [false, false, false, false, false, true]);
  assert.equal(v.cards.filter((c) => c === 'again').length, 5);
  assert.equal(v.wake.active(), false);
});

test('a question to the person (a password, a certificate) is not tried over', async () => {
  const v = viewer(['unreachable', undefined, 'unreachable']);
  v.wake.sleeping(); v.wake.woke(); v.wake.online();
  for (let i = 0; i < 4; i++) await v.pass();
  assert.equal(v.tries.length, 2);
});

test('signals heard twice start one connection', async () => {
  const v = viewer([undefined, undefined]);
  v.wake.sleeping(); v.wake.sleeping();
  v.wake.woke(); v.wake.woke();
  v.wake.online(); v.wake.online();
  await v.pass(); await v.pass();
  assert.equal(v.tries.length, 1);
});

test('the person connecting or closing ends it; sleeping again starts it over', async () => {
  const v = viewer([undefined, undefined]);
  v.wake.sleeping(); v.wake.woke(); v.wake.online();
  v.wake.cancel();
  await v.pass();
  assert.equal(v.tries.length, 0);
  v.wake.sleeping(); v.wake.woke(); v.wake.online();
  v.wake.sleeping();
  await v.pass();
  assert.equal(v.tries.length, 0);
  v.wake.woke(); v.wake.online();
  await v.pass();
  assert.equal(v.tries.length, 1);
});

test('without a session paused, waking does nothing', async () => {
  const v = viewer([]);
  v.wake.woke(); v.wake.online();
  await v.pass();
  assert.deepEqual([v.tries, v.cards], [[], []]);
});
