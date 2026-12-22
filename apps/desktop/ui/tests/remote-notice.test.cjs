const { test } = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const path = require('node:path');
const source = fs.readFileSync(path.join(__dirname, '../remote-notice.js'), 'utf8');

function fixture() {
  const document = { activeElement: null }, timers = new Map();
  let id = 0, remoteEvents = 0;
  class Element {
    constructor() {
      this.children = []; this.events = {}; this.attributes = {}; this.hidden = true; this.className = '';
      this.classList = { add: () => this.hidden = true, remove: () => this.hidden = false,
        contains: c => this.className.split(' ').includes(c) };
    }
    setAttribute(k, v) { this.attributes[k] = v; }
    addEventListener(k, fn) { (this.events[k] ||= []).push(fn); }
    replaceChildren(...children) { this.children = children; for (const c of children) c.parentElement = this; }
    contains(el) { return this === el || this.children.some(c => c.contains(el)); }
    focus() { document.activeElement = this; }
    emit(type, extra = {}, event) {
      event ||= { type, target: this, stopped: false, prevented: false, ...extra,
        stopPropagation() { this.stopped = true; }, preventDefault() { this.prevented = true; } };
      this['on' + type]?.(event);
      for (const fn of this.events[type] || []) fn(event);
      if (!event.stopped) this.parentElement?.emit(type, {}, event);
      return event;
    }
  }
  document.createElement = () => new Element();
  const stage = new Element(), root = new Element(); stage.replaceChildren(root);
  for (const kind of ['keydown', 'keyup', 'click', 'pointerdown', 'pointerup']) stage.addEventListener(kind, () => remoteEvents++);
  const api = vm.runInNewContext(source + '\nKagazNotice;', { document, setTimeout, clearTimeout });
  const notice = api.create(root, { later: fn => { timers.set(++id, fn); return id; }, cancel: token => timers.delete(token) });
  return { root, stage, timers, notice, document, remoteEvents: () => remoteEvents };
}

test('every notice has a labelled close button, which never invokes the action', () => {
  for (const actionable of [false, true]) {
    const f = fixture(); let actions = 0;
    f.notice.show('Start the helper', 0, actionable ? () => actions++ : undefined);
    const [message, close] = f.root.children;
    assert.equal(close.attributes['aria-label'], 'Dismiss notification');
    close.emit('click');
    assert.equal(f.root.hidden, true); assert.equal(actions, 0); assert.equal(f.remoteEvents(), 0);
    f.notice.show('Start the helper', 0, () => actions++);
    f.root.children[0].emit('click'); assert.equal(actions, 1); assert.equal(f.remoteEvents(), 0);
  }
});

test('keyboard dismissal consumes both key events before returning focus to the remote screen', () => {
  for (const key of ['Enter', ' ', 'Escape']) {
    const f = fixture(); f.notice.show('Files received', 0);
    const close = f.root.children[1]; close.focus();
    const down = close.emit('keydown', { key });
    assert(down.prevented); assert.equal(f.root.hidden, false);
    const up = close.emit('keyup', { key });
    assert(up.prevented); assert.equal(f.root.hidden, true);
    assert.equal(f.document.activeElement, f.stage); assert.equal(f.remoteEvents(), 0);
  }
});

test('persistent notices stay dismissible, and replacement cancels the old expiry', () => {
  const f = fixture(); f.notice.show('Temporary', 2000);
  assert.equal(f.timers.size, 1);
  f.notice.show('Receiving files', 0);
  assert.equal(f.timers.size, 0); assert.equal(f.root.hidden, false);
  assert.equal(f.root.children.length, 2);
  f.root.children[1].emit('click'); assert.equal(f.root.hidden, true);
});

test('automatic expiry returns focus only if the notice had it', () => {
  const f = fixture(); f.notice.show('Saved'); f.root.children[1].focus();
  [...f.timers.values()][0]();
  assert.equal(f.root.hidden, true); assert.equal(f.document.activeElement, f.stage);
  const elsewhere = {}; f.document.activeElement = elsewhere; f.notice.show('Saved again');
  [...f.timers.values()][0](); assert.equal(f.document.activeElement, elsewhere);
});
