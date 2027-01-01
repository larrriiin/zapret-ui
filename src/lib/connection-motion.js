import { t } from './i18n.js';

const motions = new WeakMap();

// Two mirrored paths meet at the top. Measure only when the card changes size.
function drawFrame(card, frame) {
  const width = card.offsetWidth;
  const height = card.offsetHeight;
  const r = parseFloat(getComputedStyle(card).borderTopLeftRadius);
  const mid = width / 2;
  const arc = `A${r - 1} ${r - 1} 0 0 1`;
  const d = `M${mid} ${height - 1} H${r} ${arc} 1 ${height - r} V${r} ${arc} ${r} 1 H${mid}`;
  for (const path of frame.children) path.setAttribute('d', d);
}

export function updateConnectionMotion(card, button, state) {
  if (!card || !button) return;
  const current = motions.get(card);
  const pending = state === 'connecting' || state === 'disconnecting';
  if (!pending && !current) return;
  const reduced = matchMedia('(prefers-reduced-motion: reduce)');
  if (reduced.matches || state === 'error' || !button.getClientRects().length) {
    current?.clear();
    return;
  }
  if (current && current.button === button) {
    if (current.state === state) return;
    if ((current.state === 'connecting' && state === 'connected') ||
        (current.state === 'disconnecting' && state === 'disconnected')) {
      current.state = state;
      current.complete();
      return;
    }
  }
  current?.clear();
  if (!pending) return;

  const frame = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  frame.setAttribute('aria-hidden', 'true');
  frame.classList.add('ui-connection-frame');
  frame.dataset.direction = state;
  frame.innerHTML = '<path pathLength="100"/><path pathLength="100"/>';
  card.prepend(frame);
  const observer = new ResizeObserver(() => drawFrame(card, frame));
  observer.observe(card);
  const indicator = document.createElement('span');
  indicator.className = 'ui-connection-indicator';
  indicator.setAttribute('aria-hidden', 'true');
  if (!button.disabled && state === 'connecting') {
    indicator.textContent = t('cancel');
  }
  button.append(indicator);
  button.classList.add('ui-connecting');

  function clear() {
    observer.disconnect();
    reduced.removeEventListener('change', clear);
    frame.remove();
    indicator.remove();
    button.classList.remove('ui-connecting', 'ui-connected', 'ui-disconnected');
    motions.delete(card);
  }

  async function complete() {
    // Let even a fast handshake draw the outline without delaying the backend.
    indicator.textContent = '';
    await Promise.allSettled(frame.getAnimations({ subtree: true }).map(a => a.finished));
    if (!frame.isConnected) return;
    frame.classList.add('is-complete');
    button.classList.add(state === 'connecting' ? 'ui-connected' : 'ui-disconnected');
    await Promise.allSettled(frame.getAnimations({ subtree: true }).map(a => a.finished));
    if (frame.isConnected) clear();
  }

  reduced.addEventListener('change', clear);
  motions.set(card, { button, state, clear, complete });
}
