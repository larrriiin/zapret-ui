import test from 'node:test';
import assert from 'node:assert/strict';

const moduleUrl = new URL('../src/lib/preferences.js', import.meta.url);
test('UI preferences migrate, save and restore in a fresh WebView without cache', async () => {
  const original = { window: globalThis.window, localStorage: globalThis.localStorage };
  let disk = null;
  let cache = new Map([['zapret_lang','ru'],['zapret.favorites','["general"]']]);
  globalThis.localStorage = { getItem: key => cache.get(key) ?? null, setItem: (key,value) => cache.set(key,value) };
  globalThis.window = { __TAURI__: { core: { invoke: async (name,args) => {
    if (name === 'load_ui_preferences') return disk ? {...disk} : null;
    if (name === 'save_ui_preferences') { disk = {...disk,...args.changes}; return; }
    throw Error(name);
  } } } };
  try {
    const first = await import(`${moduleUrl.href}?first`);
    await first.initPreferences();
    first.preferences.setItem('zapret.closePref','tray');
    first.preferences.setItem('zapret.updateChecks.warp','false');
    await first.flushPreferences();
    cache = new Map();
    const second = await import(`${moduleUrl.href}?second`);
    await second.initPreferences();
    assert.equal(second.preferences.getItem('zapret_lang'),'ru');
    assert.equal(second.preferences.getItem('zapret.favorites'),'["general"]');
    assert.equal(second.preferences.getItem('zapret.closePref'),'tray');
    assert.equal(second.preferences.getItem('zapret.updateChecks.warp'),'false');
  } finally { globalThis.window = original.window; globalThis.localStorage = original.localStorage; }
});
