// A hidden Tauri window can still have a visible WebView document.
let nativeHidden = false;

export function windowHidden() {
  return nativeHidden || document.hidden;
}

export function trackWindowVisibility(win) {
  if (!win?.isVisible || !win?.isMinimized) return;
  let revision = 0;
  let timer;
  function setHidden(hidden) {
    if (nativeHidden === hidden) return;
    nativeHidden = hidden;
    document.dispatchEvent(new Event('zapret:window-visibility'));
  }
  async function check() {
    const current = ++revision;
    try {
      const [visible, minimized] = await Promise.all([win.isVisible(), win.isMinimized()]);
      if (current === revision) setHidden(!visible || minimized);
    } catch { /* The document visibility API remains available. */ }
  }
  function queueCheck() {
    clearTimeout(timer);
    timer = setTimeout(check, 120);
  }
  window.addEventListener('blur', queueCheck);
  window.addEventListener('resize', queueCheck);
  window.addEventListener('focus', () => {
    revision++;
    clearTimeout(timer);
    setHidden(false);
  });
  void check();
}

// All tasks belong to the main WebView and live for its lifetime.
export function schedulePoll(task, interval, { immediate = true, background = 0 } = {}) {
  let timer;
  let running = false;
  function schedule() {
    clearTimeout(timer);
    const delay = windowHidden() ? background : typeof interval === 'function' ? interval() : interval;
    if (delay) timer = setTimeout(run, delay);
  }
  async function run() {
    if (running) return;
    clearTimeout(timer);
    running = true;
    try {
      if (!windowHidden() || background) await task();
    } catch (error) {
      console.error('Background refresh failed:', error);
    } finally {
      running = false;
      schedule();
    }
  }
  let hidden = windowHidden();
  function visibilityChanged() {
    if (hidden === windowHidden()) return;
    hidden = windowHidden();
    if (hidden) schedule();
    else void run();
  }
  document.addEventListener('visibilitychange', visibilityChanged);
  document.addEventListener('zapret:window-visibility', visibilityChanged);
  if (immediate) void run();
  else schedule();
  return schedule;
}

// Periodic reads share an in-flight request. Explicit refreshes after edits
// require a fresh read and supersede any older result.
export function snapshotReader(read, apply, enabled = () => true) {
  let active;
  let queued = false;
  let signature;
  return function refresh({ periodic = false } = {}) {
    if (!enabled()) return Promise.resolve();
    if (active) {
      if (!periodic) queued = true;
      return active;
    }
    active = (async () => {
      do {
        if (queued) periodic = false;
        queued = false;
        try {
          const value = await read();
          if (!enabled() || queued) continue;
          const next = JSON.stringify(value);
          if (!periodic || next !== signature) apply(value);
          signature = next;
        } catch (error) {
          console.error('Could not refresh application state:', error);
        }
      } while (queued && enabled());
    })().finally(() => { active = null; });
    return active;
  };
}
