const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const api = vm.runInNewContext(fs.readFileSync(path.join(__dirname, '../remote-timing.js'), 'utf8') + '\nKagazRemoteTiming;');

test('three-digit millisecond values and longer durations use seconds with millisecond precision', () => {
  for (const [input, output] of [[0, '0 ms'], [64, '64 ms'], [99, '99 ms'], [99.6, '0.100 s'],
    [100, '0.100 s'], [574, '0.574 s'], [999, '0.999 s'], [1000, '1.000 s'], [10574, '10.574 s']]) {
    assert.equal(api.duration(input), output);
  }
  for (const unknown of [null, undefined, NaN, Infinity, -1, '574']) assert.equal(api.duration(unknown), null);
});

test('network and response have distinct labels and explicitly disclose the estimate', () => {
  const labels = api.labels(64, { state: 'measured', millis: 574 });
  assert.equal(labels.network, 'Network 64 ms');
  assert.equal(labels.response, 'Response ≈ 0.574 s');
  assert.match(labels.explanation, /minimum round-trip/);
  assert.match(labels.explanation, /may be unrelated/);
  assert.equal(api.labels(null).response, 'Response —');
  assert.equal(api.labels(null).network, 'Network —');
});

test('first input starts the timer even at time zero; later inputs cannot shorten the waiting time', () => {
  let clock = 0;
  const timing = api.create(() => clock);
  timing.input(); clock = 300; timing.input(); clock = 574;
  assert.equal(timing.frame(), 574);
  assert.equal(api.labels(64, timing.read()).response, 'Response ≈ 0.574 s');
  assert.equal(timing.frame(), null, 'unsolicited frames are not response samples');
});

test('a new input replaces an old fast estimate with an honest waiting state, including slow frames', () => {
  let clock = 0;
  const timing = api.create(() => clock);
  timing.input(); clock = 20; timing.frame();
  timing.input(); clock += 4200;
  assert.equal(api.labels(64, timing.read()).response, 'Waiting ≥ 4.200 s');
  assert.equal(timing.frame(), 4200, 'slow responses must not be silently discarded');
  assert.equal(api.labels(64, timing.read()).response, 'Response ≈ 4.200 s');
});

test('old estimates expire; resetting for a hidden view or another connection clears pending input', () => {
  let clock = 10;
  const timing = api.create(() => clock);
  timing.input(); clock = 584; timing.frame();
  clock += 30000;
  assert.equal(timing.read().state, 'unknown');
  timing.input(); timing.reset(); clock += 800;
  assert.equal(timing.frame(), null);
  assert.equal(timing.read().state, 'unknown');
});
