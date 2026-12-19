import '/styles.css';
import { mountComponents } from '/components/index.js';
import { initTheme, syncThemeFromStorage } from '/features/theme.js';
import { initI18n } from '/lib/i18n.js';

window.systemPalette = {
  background: '#000000', foreground: '#ffffff', accent: '#0067c0',
  light1: '#4394e5', light2: '#77b9fd', light3: '#c4e0ff',
  dark1: '#004a89', dark2: '#00355d', dark3: '#001c38',
};
window.__TAURI__ = { core: { invoke: async (command, args) => {
  if (command === 'get_windows_palette') return window.systemPalette;
  if (command === 'load_appearance_preferences') return (await fetch('/theme-preferences-test')).json();
  if (command === 'save_appearance_preferences') {
    await fetch('/theme-preferences-test', { method:'POST', body:JSON.stringify(args.preferences) });
    return null;
  }
  if (command === 'export_theme_file') { window.exportedTheme = args.content; return true; }
  if (command === 'import_theme_file') return window.importedTheme;
  return null;
} } };
const params = new URLSearchParams(location.search);
if (!localStorage.getItem('zapret_theme')) localStorage.setItem('zapret_theme', 'graphite');
localStorage.setItem('zapret_lang', params.get('lang') || 'ru');
mountComponents();
initI18n();
initTheme();
await syncThemeFromStorage();
document.getElementById('section-settings').classList.remove('hidden');
document.documentElement.classList.remove('app-loading');
