import '../screenshot-mock.js';
import '/main.js';
import { pollStatus } from '/features/status.js';
import { setStrategyValue } from '/features/strategies.js';
import { syncThemeFromStorage } from '/features/theme.js';
import { state } from '/lib/state.js';
import { updateRestartBanner } from '/lib/restart.js';

document.getElementById('screenshot-window-style').remove();
const params = new URLSearchParams(location.search);
localStorage.setItem('zapret_theme', params.get('theme') || 'zapret');
localStorage.setItem('zapret_lang', params.get('lang') || 'ru');
syncThemeFromStorage();

window.restartTest = {
  status: { running: false, strategy: null, mode: null },
  calls: [],
  refresh: pollStatus,
  selectStrategy: setStrategyValue,
  pending(value) {
    state.pendingRestart = value;
    updateRestartBanner();
  },
  get pendingRestart() { return state.pendingRestart; },
};
const control = window.restartTest;
const originalInvoke = window.__TAURI__.core.invoke;
window.__TAURI__.core.invoke = async (command, args) => {
  if (command === 'get_zapret_status') return { ...control.status };
  if (['start_zapret', 'stop_zapret', 'restart_zapret'].includes(command)) {
    control.calls.push({ command, args });
    if (command !== 'restart_zapret' && !(command === 'stop_zapret' && control.expectStop)) throw new Error('Unexpected start/stop IPC');
    return new Promise((resolve, reject) => {
      control.finish = (error) => error ? reject(error) : resolve();
    });
  }
  return originalInvoke(command, args);
};
