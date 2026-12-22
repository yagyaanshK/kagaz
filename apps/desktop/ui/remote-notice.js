// Session messages share one compact, dismissible bubble. Actions and
// dismissal have separate buttons; neither sends input to the remote PC.
const KagazNotice = (() => {
  function create(root, options = {}) {
    const later = options.later || setTimeout;
    const cancel = options.cancel || clearTimeout;
    let timer = null;
    function hide() {
      cancel(timer); timer = null;
      const focused = root.contains(document.activeElement);
      root.classList.add('hidden');
      if (focused) root.parentElement?.focus({ preventScroll: true });
    }
    root.setAttribute('role', 'status');
    root.setAttribute('aria-live', 'polite');
    root.onkeydown = ev => {
      ev.stopPropagation();
      const closing = ev.target?.classList.contains('rc-toast-close');
      if (ev.key === 'Escape' || (closing && (ev.key === 'Enter' || ev.key === ' '))) ev.preventDefault();
    };
    root.onkeyup = ev => {
      ev.stopPropagation();
      const closing = ev.target?.classList.contains('rc-toast-close');
      if (ev.key === 'Escape' || (closing && (ev.key === 'Enter' || ev.key === ' '))) {
        ev.preventDefault(); hide();
      }
    };
    for (const kind of ['pointerdown', 'pointerup', 'click']) root.addEventListener(kind, ev => ev.stopPropagation());
    function show(text, stays, clicked) {
      cancel(timer); timer = null;
      const message = document.createElement(clicked ? 'button' : 'span');
      message.className = 'rc-toast-message' + (clicked ? ' rc-toast-action' : '');
      message.textContent = text;
      if (clicked) {
        message.type = 'button';
        message.addEventListener('click', ev => { ev.stopPropagation(); clicked(); });
      }
      const close = document.createElement('button');
      close.type = 'button'; close.className = 'rc-toast-close'; close.textContent = '×';
      close.setAttribute('aria-label', 'Dismiss notification');
      close.title = 'Dismiss notification';
      close.addEventListener('click', ev => { ev.stopPropagation(); hide(); });
      root.replaceChildren(message, close);
      root.classList.remove('hidden');
      if (stays !== 0) timer = later(hide, stays || 3500);
    }
    return { show, hide };
  }
  return { create };
})();
