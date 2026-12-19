// Native preferences are authoritative, with a WebView cache for older releases and browser previews.
export const keys = ['zapret_lang','zapret.favorites','zapret.lastStrategy','zapret.closePref','zapret.updateChecks.warp','zapret.updateChecks.wiresock','zapret_notified_updates_v1','zapret.strategyNotes','zapret.warpInstalled','zapret.tunnelProvider','zapret.wiresock.lastConnected'];
const memory = new Map();
let pending = Promise.resolve();
let dirty = {};
let writing = false;
const native = () => globalThis.window?.__TAURI__?.core;
function cache(key,value) { memory.set(key,value); try { localStorage.setItem(key,value); } catch {} }
export const preferences = {
  getItem(key) { if (memory.has(key)) return memory.get(key); try { return globalThis.localStorage?.getItem(key) ?? null; } catch { return null; } },
  setItem(key,value) {
    value = String(value); if (preferences.getItem(key) === value) return;
    cache(key,value); if (!native() || !keys.includes(key)) return;
    dirty[key] = value; schedule();
  },
};
function schedule() {
  if (writing) return;
  writing = true;
  pending = (async () => {
    while (Object.keys(dirty).length) {
      const changes = dirty; dirty = {};
      try { await native().invoke('save_ui_preferences', { changes }); }
      catch (error) { console.error('Could not save UI preferences:', error); }
    }
  })().finally(() => { writing = false; if (Object.keys(dirty).length) schedule(); });
}
export async function flushPreferences() { while (writing) await pending; }
export async function initPreferences({ migrate = true } = {}) {
  if (!native()) return;
  await flushPreferences();
  try {
    const saved = await native().invoke('load_ui_preferences');
    for (const key of keys) {
      if (typeof saved?.[key] === 'string') cache(key,saved[key]);
      else if (migrate) { const value = preferences.getItem(key); if (value !== null) dirty[key] = value; }
    }
    if (Object.keys(dirty).length) { schedule(); await flushPreferences(); }
  } catch (error) { console.error('Could not load UI preferences:', error); }
}
