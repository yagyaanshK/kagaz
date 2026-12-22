// A remote session after this computer slept: it waits until this computer
// is on a network again (after a night's sleep, 2026-12-22, its Wi-Fi did
// not come back, and every try was spent before there was a network), then
// connects, a few tries while the device or a VPN comes back too.
const KagazRemoteWake = (() => {
  const TRIES = 6, FIRST = 2000, BETWEEN = 5000;
  // `connect(last, n, of)`: one try, resolving to "unreachable" where
  // nothing answered; anything else (it is open, or it asks the person
  // something) ends the tries. `show(what)`: paused, network or again.
  function create({ connect, show, later = (fn, ms) => setTimeout(fn, ms) }) {
    // Nothing to do, "paused", "network" (awake, waiting for one) or
    // "trying". `turn` moves on whenever what was planned no longer holds.
    let state = null, turn = 0;
    function plan(ms, n) {
      const mine = turn;
      later(async () => {
        if (turn !== mine) return;
        const last = n >= TRIES;
        const said = await connect(last, n, TRIES);
        if (turn !== mine) return;
        if (said !== "unreachable" || last) return cancel();
        show("again");
        plan(BETWEEN, n + 1);
      }, ms);
    }
    function cancel() { state = null; turn++; }
    return {
      active: () => state !== null,
      cancel,
      sleeping() { turn++; state = "paused"; show("paused"); },
      woke() {
        if (state !== "paused") return;
        state = "network";
        show("network");
      },
      online() {
        if (state !== "network") return;
        state = "trying";
        plan(FIRST, 1);
      },
    };
  }
  return { create };
})();
