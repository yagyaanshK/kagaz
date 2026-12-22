// Network round trips and input-to-next-frame estimates are different
// measurements. Neither proves when the remote application acted on an input.
const KagazRemoteTiming = (() => {
  const RECENT = 30000;
  function duration(ms) {
    if (typeof ms !== 'number' || !Number.isFinite(ms) || ms < 0) return null;
    const rounded = Math.round(ms);
    return rounded >= 100 ? `${(rounded / 1000).toFixed(3)} s` : `${rounded} ms`;
  }
  function create(now = () => performance.now()) {
    let pending = null, last = null, at = null;
    function reset() { pending = last = at = null; }
    function input() {
      if (pending == null) { pending = now(); last = at = null; }
    }
    function frame() {
      if (pending == null) return null;
      const current = now(), elapsed = current - pending;
      pending = null;
      if (!Number.isFinite(elapsed) || elapsed < 0) return null;
      last = elapsed; at = current;
      return elapsed;
    }
    function read() {
      const current = now();
      if (pending != null) return { state: 'waiting', millis: Math.max(0, current - pending) };
      if (last != null && current - at < RECENT) return { state: 'measured', millis: last };
      return { state: 'unknown', millis: null };
    }
    return { input, frame, read, reset };
  }
  function labels(network, response = { state: 'unknown' }) {
    const net = duration(network), elapsed = duration(response.millis);
    const measured = response.state === 'measured' && elapsed != null;
    const waiting = response.state === 'waiting' && elapsed != null;
    return {
      network: `Network ${net ?? '—'}`,
      response: measured ? `Response ≈ ${elapsed}` : waiting ? `Waiting ≥ ${duration(Math.floor(response.millis))}` : 'Response —',
      explanation: (net ? `Network: recent minimum round-trip estimate ${net}, not the full screen response time.` : 'Network round-trip time has not been measured yet.')
        + (measured ? ` Estimated input-to-next-frame time: ${elapsed}. The update may be unrelated to the input.`
          : waiting ? ` Still waiting for a screen update after input: at least ${elapsed}.`
            : ' No recent input-to-screen estimate. Click, scroll or type to measure the next update.'),
    };
  }
  return { duration, create, labels };
})();
