// Mock IPC; no Windows services or temporary processes are touched.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';
import { chromium } from 'playwright-core';

test('Zapret restart keeps the running mode, handles failures, and fits the home card', { timeout: 60000 }, async () => {
  const fixture = fileURLToPath(new URL('./fixtures/zapret-restart.js', import.meta.url)).replaceAll('\\', '/');
  const server = await createServer({ server: { port: 0 }, plugins: [{ name: 'restart-test', configureServer(server) {
    server.middlewares.use(async (req, res, next) => {
      if (!req.url?.startsWith('/restart-test.html')) return next();
      try {
        const html = (await readFile(new URL('../src/index.html', import.meta.url), 'utf8')).replace('src="/main.js"', `src="/@fs/${fixture}"`);
        res.setHeader('Content-Type', 'text/html');
        res.end(await server.transformIndexHtml(req.url, html));
      } catch (error) { next(error); }
    });
  } }] });
  let browser;
  try {
    await server.listen();
    browser = await chromium.launch({ channel: process.env.PLAYWRIGHT_CHANNEL || 'msedge', headless: true });
    for (const [theme, lang] of [['zapret', 'ru'], ['light', 'en'], ['graphite', 'ru']]) {
      const page = await browser.newPage({ viewport: { width: 900, height: 750 }, reducedMotion: 'reduce' });
      await page.goto(`http://127.0.0.1:${server.config.server.port}/restart-test.html?lang=${lang}&theme=${theme}`);
      await page.waitForFunction(() => !document.documentElement.classList.contains('app-loading'));
      await page.locator('#section-home').waitFor({ state: 'visible', timeout: 5000 });
      const restart = page.locator('#restart-zapret-btn');
      const temp = page.locator('#connect-temp-btn');
      const stop = page.locator('#connect-btn');
      const overlay = page.locator('#restart-operation-overlay');
      const setStatus = status => page.evaluate(async status => {
        window.restartTest.status = status;
        await window.restartTest.refresh();
      }, status);
      await setStatus({ running: false, strategy: null, mode: null });
      assert.equal(await restart.isVisible(), false);
      await temp.waitFor({ state: 'visible', timeout: 5000 });
      await setStatus({ running: true, strategy: 'general', mode: null });
      assert.equal(await restart.isDisabled(), true);
      for (const mode of ['service', 'temporary']) {
        const status = { running: true, strategy: 'general (ALT12)', mode };
        await setStatus(status);
        assert.equal(await restart.isVisible(), true);
        assert.equal(await restart.isEnabled(), true);
        assert.equal(await temp.isVisible(), false);
        assert.equal(await stop.getAttribute('data-action'), 'stop');
        assert.equal((await restart.textContent()).includes(lang === 'ru' ? 'Перезапустить' : 'Restart'), true);
        const [stopRect, restartRect, checkRect] = await Promise.all([stop.boundingBox(), restart.boundingBox(), page.locator('#check-status-btn').boundingBox()]);
        assert.ok(stopRect.y + stopRect.height <= restartRect.y && restartRect.y + restartRect.height <= checkRect.y);
        assert.ok(restartRect.x >= 0 && restartRect.x + restartRect.width <= 900);
        const warpStatus = await page.locator('#warp-refresh').boundingBox();
        if (warpStatus) assert.ok(Math.abs(checkRect.y + checkRect.height - warpStatus.y - warpStatus.height) <= 1);
        await page.evaluate(() => {
          window.restartTest.selectStrategy('general', 'general');
          window.restartTest.pending(true);
        });
        // The global pending-restart banner must not block the card action.
        await restart.click();
        await overlay.waitFor({ state: 'visible' });
        assert.equal(await restart.isDisabled(), true);
        assert.equal(await stop.isDisabled(), true);
        await restart.evaluate(el => el.click());
        await setStatus({ running: false, strategy: null, mode: null });
        assert.equal(await restart.isVisible(), true, 'transient stopped status is suppressed');
        await page.evaluate(status => {
          window.restartTest.status = status;
          window.restartTest.finish();
        }, status);
        await overlay.waitFor({ state: 'hidden' });
        await page.waitForSelector('#restart-zapret-btn:enabled');
        assert.equal(await page.evaluate(() => window.restartTest.pendingRestart), false);
        assert.equal(await page.locator('#strategy-label').textContent(), status.strategy);
      }
      const calls = await page.evaluate(() => window.restartTest.calls);
      assert.deepEqual(calls.map(call => call.command), ['restart_zapret', 'restart_zapret']);
      assert.ok(calls.every(call => call.args === undefined));
      await restart.click();
      await overlay.waitFor({ state: 'visible' });
      await page.evaluate(() => {
        window.restartTest.status = { running: false, strategy: null, mode: null };
        window.restartTest.finish('restart test error');
      });
      await page.locator('#confirm-modal').waitFor({ state: 'visible' });
      assert.equal(await page.locator('#confirm-modal-body').textContent(), 'restart test error');
      await page.locator('#confirm-modal-ok').click();
      assert.equal(await overlay.isVisible(), false);
      assert.equal(await restart.isVisible(), false);
      assert.equal(await temp.isVisible(), true);
      await setStatus({ running: true, strategy: 'general', mode: 'service' });
      await restart.click();
      await overlay.waitFor({ state: 'visible' });
      await page.evaluate(() => window.restartTest.finish('admin_required:service'));
      await page.locator('#elevation-dialog').waitFor({ state: 'visible' });
      await overlay.waitFor({ state: 'hidden' });
      assert.equal(await page.locator('#confirm-modal').isVisible(), false);
      await page.locator('#elevation-cancel').click();
      assert.equal(await restart.isEnabled(), true);
      await page.emulateMedia({ reducedMotion: 'no-preference' });
      await page.evaluate(() => { window.restartTest.expectStop = true; });
      const card = page.locator('.zapret-connection');
      const border = () => card.evaluate(el => getComputedStyle(el).borderTopColor);
      const connectedBorder = await border();
      await stop.click();
      const frame = card.locator('.ui-connection-frame');
      await frame.waitFor();
      const offsets = await frame.locator('path').evaluateAll(async paths => {
        await Promise.all(paths.flatMap(path => path.getAnimations().map(a => a.finished)));
        return paths.map(path => parseFloat(getComputedStyle(path).strokeDashoffset));
      });
      assert.deepEqual(offsets, [87, 87]);
      const pendingBorder = await border();
      assert.notEqual(pendingBorder, connectedBorder);
      await page.evaluate(() => {
        window.restartTest.status = { running: false, strategy: null, mode: null };
        window.restartTest.finish();
      });
      await frame.waitFor({ state: 'detached' });
      assert.equal(await border(), pendingBorder);
      await page.close();
    }
  } finally {
    await browser?.close();
    await server.close();
  }
});
