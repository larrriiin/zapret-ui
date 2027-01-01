// Browser regression checks with simulated IPC. No real services or traffic are used.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'vite';
import { chromium } from 'playwright-core';
import { fileURLToPath } from 'node:url';

test('polling preserves edits, pending actions and traffic state', { timeout: 35000 }, async () => {
  const server = await createServer({ server: { port: 0 } });
  let browser;
  try {
    await server.listen();
    browser = await chromium.launch({ channel: process.env.PLAYWRIGHT_CHANNEL || 'msedge' });
    const page = await browser.newPage({ viewport: { width: 900, height: 750 }, reducedMotion: 'reduce' });
    page.setDefaultTimeout(5000);
    const errors = [];
    page.on('pageerror', e => errors.push(e.message));
    const fixture = fileURLToPath(new URL('./fixtures/zapret-restart.js', import.meta.url)).replaceAll('\\', '/');
    await page.route('**/?lang=ru', async route => {
      const response = await route.fetch();
      const body = (await response.text()).replace('src="/main.js"', 'src="/@fs/' + fixture + '"');
      await route.fulfill({ response, body });
    });
    await page.route('**/fixtures/zapret-restart.js*', async route => {
      const response = await route.fetch();
      const body = await response.text() + `
        const native = window.__TAURI__;
        native.window.getCurrentWindow = () => ({
          isVisible: async () => !control.inTray, isMinimized: async () => false,
          isMaximized: async () => false
        });
        const base = native.core.invoke;
        control.requests = [];
        native.core.invoke = async (command, args) => {
          control.requests.push(command);
          if (command === 'load_test_results') await new Promise(resolve => { control.finishCache = resolve; });
          return base(command, args);
        };
      `;
      await route.fulfill({ response, body });
    });
    await page.goto('http://127.0.0.1:' + server.config.server.port + '/?lang=ru');
    await page.waitForFunction(() => window.restartTest && !document.documentElement.classList.contains('app-loading'));
    await page.waitForFunction(() => !!window.restartTest.finishCache);
    const calls = await page.evaluate(() => window.restartTest.requests);
    for (const command of ['load_test_results', 'get_local_version_cmd', 'get_fakes_info']) {
      assert.ok(calls.indexOf(command) > calls.indexOf('show_app_window'), command + ' runs after the window opens');
    }
    await page.evaluate(async () => {
      window.restartTest.finishCache();
      const ipc = window.__TAURI__.core;
      const original = ipc.invoke;
      const test = window.restartTest;
      await test.refresh();
      test.selectStrategy('general', 'general');
      test.snapshots = 0;
      ipc.invoke = async (command, args) => {
        if (command === 'start_zapret') return new Promise(resolve => { test.finishStart = resolve; });
        if (['set_game_filter', 'set_ipset_filter'].includes(command)) throw new Error('test write failure');
        if (command === 'get_traffic_snapshot') {
          test.snapshots++;
          if (test.delay) await new Promise(resolve => { test.release = resolve; });
        }
        const value = await original(command, args);
        if (command === 'get_traffic_snapshot' && test.changeRate) value.connections[0].download_bps *= 2;
        return value;
      };
    });
    await page.click('#game-ports-open');
    await page.fill('#game-tcp-range', '1111-2222');
    await page.fill('#game-udp-range', '3333-4444');
    await page.evaluate(async () => (await import('/features/filters.js')).pollFilters());
    assert.equal(await page.inputValue('#game-tcp-range'), '1111-2222');
    assert.equal(await page.inputValue('#game-udp-range'), '3333-4444');
    await page.click('#game-ports-cancel');
    for (const [id, label] of [['game-toggle', /игровой фильтр/], ['ipset-toggle', /IPSet/]]) {
      await page.click('#' + id);
      await page.waitForSelector('#confirm-modal');
      assert.match(await page.textContent('#confirm-modal-body'), label);
      await page.click('#confirm-modal-ok');
    }
    await page.click('#connect-btn');
    await page.waitForFunction(() => !!window.restartTest.finishStart);
    const starting = await page.textContent('#hero-status');
    await page.evaluate(async () => (await import('/features/status.js')).pollStatus({ periodic: true }));
    assert.equal(await page.textContent('#hero-status'), starting);
    await page.evaluate(() => window.restartTest.finishStart());

    await page.click('#nav-traffic');
    await page.click('#traffic-toggle-btn');
    const rows = page.locator('#traffic-connections-list > div');
    await rows.first().waitFor();
    await page.evaluate(() => {
      const list = document.querySelector('#traffic-connections-list');
      window.restartTest.first = list.firstElementChild;
      window.restartTest.second = list.children[1];
      list.querySelector('button').focus();
    });
    await page.waitForFunction(() => window.restartTest.snapshots > 0);
    assert.ok(await page.evaluate(() => window.restartTest.first.contains(document.activeElement)));
    await page.evaluate(() => { window.restartTest.changeRate = true; });
    await page.waitForFunction(() => !window.restartTest.first.isConnected);
    assert.ok(await page.evaluate(() => window.restartTest.second.isConnected &&
      document.querySelector('#traffic-connections-list').firstElementChild.contains(document.activeElement)));
    await page.evaluate(async () => {
      (await import('/features/navigation.js')).showSection('home');
      const test = window.restartTest;
      test.baseline = test.snapshots;
      test.changes = 0;
      for (const id of ['traffic-connections-list', 'traffic-log-list']) {
        new MutationObserver(() => test.changes++).observe(document.getElementById(id), { childList: true });
      }
    });
    await page.waitForFunction(() => window.restartTest.snapshots > window.restartTest.baseline);
    assert.equal(await page.evaluate(() => window.restartTest.changes), 0);
    await page.click('#nav-traffic');
    await page.evaluate(() => { window.restartTest.delay = true; });
    await page.waitForFunction(() => !!window.restartTest.release);
    await page.click('#traffic-toggle-btn');
    await page.waitForFunction(() => document.getElementById('traffic-toggle-icon').textContent === 'play_arrow');
    await page.evaluate(() => window.restartTest.release());
    await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => resolve())));
    assert.equal(await page.textContent('#traffic-toggle-icon'), 'play_arrow');
    await page.evaluate(() => new Promise(resolve => {
      window.restartTest.inTray = true;
      document.addEventListener('zapret:window-visibility', () => resolve(), { once: true });
      window.dispatchEvent(new Event('blur'));
    }));
    await page.evaluate(() => { window.restartTest.requests.length = 0; });
    await page.waitForTimeout(2200);
    assert.deepEqual(await page.evaluate(() => window.restartTest.requests.filter(cmd => cmd === 'get_zapret_status')), []);
    await page.evaluate(() => {
      window.restartTest.inTray = false;
      window.dispatchEvent(new Event('focus'));
    });
    await page.waitForFunction(() => ['get_zapret_status','get_filters_status','get_fakes_info','get_warp_status',
      'get_wiresock_status','get_telegram_status'].every(cmd => window.restartTest.requests.includes(cmd)));
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close();
    await server.close();
  }
});
