// Receiving Windows files on the notch below Kagaz's toolbar, over the
// remote screen. The helper probes only there; ordinary drags within
// the remote desktop stay with Windows. Nothing is copied until release.
const KagazReceive = (() => {
  // All rectangles are in viewport coordinates. The notch's dotted area
  // must fit within the visible picture, even with letterboxing or pan.
  function notchBounds(bar, area, screen) {
    const left = Math.max(area.left, screen.left), right = Math.min(area.right, screen.right);
    const top = Math.max(area.top, screen.top), bottom = Math.min(area.bottom, screen.bottom);
    const width = Math.min(180, Math.max(132, bar.width / 6), right - left - 24);
    const depth = Math.min(32, bottom - top);
    if (width < 100 || depth < 28) return null;
    const center = Math.max(left + width / 2, Math.min(right - width / 2, bar.left + bar.width / 2));
    return { left: center - width / 2 - area.left, width, height: top - area.top + depth, targetHeight: depth - 8 };
  }
  function create(o) {
    let enabled = false, gesture = null, capture = null;
    const now = o.now || (() => performance.now());
    const repeat = o.repeat || setInterval, stop = o.stop || clearInterval;
    const session = () => o.session();
    const end = (r, keep) => {
      if (r.id) o.invoke('remote_receive_end', { session: r.session, id: r.id, keep }).catch(e => {
        if (keep) o.notice(String(e));
      });
    };
    function clear(r) {
      if (r.timer != null) stop(r.timer);
      r.timer = null;
    }
    function cancel(release = false) {
      const r = capture;
      const dragging = !!gesture;
      capture = null;
      if (r) {
        clear(r); r.cancelled = true;
        end(r, false);
        if ((release || r.released) && session() === r.session) o.release(r.point);
      } else if (release && gesture) o.release();
      gesture = release && dragging ? { failed: true } : null;
      o.show(false, false);
    }
    function fail(r, why, unavailable = false) {
      if (capture !== r) return;
      capture = null; clear(r); r.cancelled = true;
      end(r, false);
      if (session() !== r.session) { gesture = null; o.show(false, false); return; }
      o.release(r.point);
      // Do not start another Windows press while the physical button is
      // still down after cancelling this gesture.
      if (gesture) gesture.failed = true;
      o.show(false, false);
      if (unavailable) o.unavailable();
      else o.notice(why || 'Windows did not offer any files. Try dragging them again.');
    }
    function commit(r) {
      if (capture !== r || session() !== r.session || !r.ready || !r.id || !r.released) return;
      capture = null; clear(r);
      // The local drop is the intent to copy. Cancel Explorer's original
      // drag before releasing its mouse, so it cannot drop somewhere else.
      o.release(r.point);
      o.show(false, false);
      end(r, true);
    }
    function ready(p) {
      const r = capture;
      if (!r || session() !== r.session || p.session !== r.session) return;
      if (!r.id) { r.early = p; return; }
      if (r.id !== p.id) return;
      if (!p.count) { fail(r, p.why); return; }
      r.ready = true; clear(r);
      if (!r.released) o.show(true, true, true);
      if (r.released) commit(r);
    }
    function begin(p) {
      const r = { session: session(), point: { ...p }, id: null, ready: false, released: false, cancelled: false, nudge: 0 };
      capture = r;
      r.timer = repeat(() => {
        if (capture !== r || session() !== r.session) return;
        r.nudge ^= 1;
        o.pointer({ x: r.point.x > 0 ? r.point.x - r.nudge : r.nudge, y: r.point.y }, 1);
      }, 120);
      o.pointer(r.point, 1);
      o.invoke('remote_receive_begin', { session: r.session }).then(id => {
        r.id = id;
        if (capture !== r || r.cancelled || session() !== r.session) {
          clear(r); end(r, false);
          if (capture === r) { capture = null; gesture = null; o.show(false, false); }
          return;
        }
        if (!id) { fail(r, '', true); return; }
        if (r.early) ready(r.early);
      }).catch(e => fail(r, String(e)));
      return r;
    }
    function move(ev, p, buttons) {
      if (!enabled || session() == null) return false;
      if (capture && session() !== capture.session) cancel(false);
      const up = ev.type === 'pointerup' || ev.type === 'pointercancel';
      if (capture?.released && !up) return true;
      if (!(buttons & 1) && !up) {
        if (gesture || capture) cancel(true);
        return false;
      }
      if (gesture?.failed) {
        if (up) gesture = null;
        return true;
      }
      if (ev.type === 'pointercancel') { cancel(true); gesture = null; return false; }
      if ((buttons & 1) && !gesture) gesture = { at: now(), x: p.x, y: p.y, dragging: false };
      if (!gesture) return false;
      if (!gesture.dragging && now() - gesture.at >= 120 && Math.abs(p.x - gesture.x) + Math.abs(p.y - gesture.y) > 12) gesture.dragging = true;
      if (!gesture.dragging) { if (up) gesture = null; return false; }
      const over = o.hit(ev);
      o.show(!up, over, over && !!capture?.ready);
      if (over) {
        const r = capture || begin(p);
        if (up) {
          r.released = true;
          gesture = null;
          o.show(false, false);
          o.notice('Getting the files from Windows…');
          commit(r);
        }
        // Keep the Windows drag held until the helper can supply its
        // files. A fast release over the notch is remembered, not lost.
        return true;
      }
      if (up && o.outside?.(ev)) {
        cancel(true); gesture = null;
        return true;
      }
      if (capture) {
        const saved = gesture;
        cancel(false);
        gesture = saved;
        if (!up) o.show(true, false);
      }
      if (up) { gesture = null; o.show(false, false); }
      return false;
    }
    async function enable() {
      enabled = false;
      const s = session();
      if (s == null) return;
      try {
        const can = await o.invoke('remote_receive_enable', { session: s });
        if (session() === s) enabled = !!can;
      } catch (_) {}
    }
    return {
      enable, move, ready, cancel,
      active: () => !!gesture || !!capture,
      blur: () => { if (gesture && !capture?.released) cancel(true); },
      disable: () => { cancel(true); gesture = null; enabled = false; },
    };
  }
  return { create, notchBounds };
})();
