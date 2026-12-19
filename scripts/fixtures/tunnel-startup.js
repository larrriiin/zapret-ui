import '/styles.css';
import { mountComponents } from '/components/index.js';
import { initI18n } from '/lib/i18n.js';
import { initWarp } from '/features/warp.js';

mountComponents();
initI18n();
// Simulate native persistence independently of the WebView's localStorage.
window.__TAURI__ = { core: { invoke: async (command, args) => {
  const preferences = JSON.parse(sessionStorage.getItem('native') || '{}');
  if (command === 'get_tunnel_installations') return { warp: true, wiresock: true, settings: { preferences } };
  if (command === 'save_tunnel_preferences') return sessionStorage.setItem('native', JSON.stringify(args.preferences));
  if (command === 'get_wiresock_status') return { installed: true, state: 'disconnected' };
  if (command === 'list_wiresock_profiles') return [{ name: 'Office', imported: true }];
  if (command === 'get_warp_status') {
    if (preferences.selected === 'wiresock') await new Promise(resolve => setTimeout(resolve, 200));
    return { installed: true, state: 'disconnected', modes: ['warp'], mode: 'warp' };
  }
} } };
await initWarp();
document.documentElement.classList.remove('app-loading');
