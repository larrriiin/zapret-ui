import '../screenshot-mock.js';
import '/main.js';
import { syncThemeFromStorage } from '/features/theme.js';

document.getElementById('screenshot-window-style').remove();
const params = new URLSearchParams(location.search);
localStorage.setItem('zapret_theme', params.get('theme') || 'zapret');
localStorage.setItem('zapret_lang', params.get('lang') || 'en');
syncThemeFromStorage();
const report = [
  {
    config: 'general (ALT1).bat', status: 'partial', score: 100,
    http_ok: 2, http_error: 1, ping_ok: 1, ping_fail: 0, avg_ping_ms: 12,
    targets: [
      { name: 'Example site', endpoint: 'https://example.com/averylongpath/anotherlongpath', suite: 'standard', tcp_checked: true, latency_ms: 12,
        checks: [{ protocol: 'HTTP/1.1', status_code: 200 }, { protocol: 'TLS 1.2', status_code: null }, { protocol: 'TLS 1.3', status_code: 403 }] },
      { name: 'DNS', endpoint: '1.1.1.1', suite: 'standard', tcp_checked: true, latency_ms: 0, checks: [] },
      { name: 'DPI site', endpoint: 'https://example.net/', suite: 'dpi', tcp_checked: false, latency_ms: null,
        checks: [{ protocol: 'HTTP/1.1', status_code: null }] },
    ],
  },
  { config: 'general (ALT2).bat', status: 'failed', score: -20, http_ok: 0, http_error: 1, ping_ok: 0, ping_fail: 1, avg_ping_ms: 0 },
];
const original = window.__TAURI__.core.invoke;
window.__TAURI__.core.invoke = async (command, args) => {
  switch (command) {
    case 'load_custom_test_targets': return localStorage.getItem('mock.targets') || '';
    case 'save_custom_test_targets':
      if (args.content.includes('http://')) throw 'invalid_target_line:2';
      localStorage.setItem('mock.targets', args.content);
      return;
    case 'precheck_tests': return { is_admin: true, service_installed: false, service_running: false, winws_running: false, strategies_count: 2 };
    case 'run_tests': window.lastTestArgs = args; return structuredClone(args.testMode === 'selected' ? report.slice(0,1) : report);
    case 'export_test_report': window.exportedTestReport = args; return true;
    case 'load_test_results': return JSON.parse(localStorage.getItem('mock.testReport') || 'null');
    case 'load_test_history': return JSON.parse(localStorage.getItem('mock.testHistory') || '[]');
    case 'save_test_results': { const history = JSON.parse(localStorage.getItem('mock.testHistory') || '[]'); localStorage.setItem('mock.testHistory', JSON.stringify([args.payload,...history].slice(0,10))); localStorage.setItem('mock.testReport', JSON.stringify(args.payload)); return; }
    default: return original(command, args);
  }
};
