import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile, mkdir } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';
import { chromium } from 'playwright-core';
import { targetReport, buildTestReport } from '../src/features/strategy-test-report.js';

test('report distinguishes transport responses, failures and TCP-only checks', () => {
  const details = targetReport({ suite: 'standard', tcp_checked: true, latency_ms: 0,
    checks: [{ protocol: 'HTTP/1.1', status_code: 403 }, { protocol: 'TLS 1.2', status_code: null }] });
  assert.equal(details.status, 'partial');
  assert.equal(details.checks[0].value, '403');
  assert.equal(details.checks[0].status, 'http_error');
  assert.equal(details.checks[1].status, 'failed');
  assert.match(details.checks[2].value, /^0 /);
  assert.equal(targetReport({ suite: 'dpi', checks: [], tcp_checked: false }).status, 'unknown');
  assert.match(buildTestReport({ timestamp: '2026-01-01', results: [
    { config: 'old', http_ok: 0, http_error: 1, ping_ok: 0, ping_fail: 0 },
  ] }), /old/);
});

test('custom target editor and persisted detailed report at minimum window size in all themes', { timeout: 90000 }, async () => {
  const fixture = fileURLToPath(new URL('./fixtures/strategy-test-ui.js', import.meta.url)).replaceAll('\\', '/');
  const server = await createServer({ server: { port: 0 }, plugins: [{ name: 'strategy-test-ui', configureServer(server) {
    server.middlewares.use(async (req, res, next) => {
      if (!req.url?.startsWith('/strategy-test-ui.html')) return next();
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
    await mkdir('src-tauri/target/strategy-test-qa', { recursive: true });
    for (const [theme, lang] of [['zapret', 'ru'], ['light', 'en'], ['graphite', 'ru']]) {
      const page = await browser.newPage({ viewport: { width: 900, height: 750 }, reducedMotion: 'reduce' });
      const errors = [];
      page.on('pageerror', error => errors.push(String(error)));
      const navigate = async () => {
        await page.waitForFunction(() => !document.documentElement.classList.contains('app-loading'));
        await page.locator('#nav-zapret-settings').click();
        await page.locator('[data-zapret-pane="diagnostics"]').click();
        await page.locator('#test-targets-btn').waitFor({ state: 'visible' });
      };
      await page.goto(`http://127.0.0.1:${server.config.server.port}/strategy-test-ui.html?theme=${theme}&lang=${lang}`);
      await navigate();
      const { heading, targets, report, run } = await page.evaluate(() => {
        const rect = element => element.getBoundingClientRect().toJSON();
        const targets = document.getElementById('test-targets-btn');
        return { heading:rect(targets.parentElement.parentElement.querySelector('h3')), targets:rect(targets), report:rect(document.getElementById('test-last-report-btn')), run:rect(document.getElementById('run-tests-btn')) };
      });
      assert.ok(heading.x + heading.width < targets.x && targets.x + targets.width < report.x);
      assert.ok(Math.abs(heading.y + heading.height / 2 - targets.y - targets.height / 2) < 2);
      assert.ok(Math.abs(targets.y - report.y) < 2 && Math.abs(report.x + report.width - run.x - run.width) < 2);
      await page.locator('#test-targets-btn').locator('xpath=../../..').screenshot({ path: `src-tauri/target/strategy-test-qa/tests-panel-${theme}.png` });
      await page.locator('#test-targets-btn').click();
      await page.waitForSelector('#test-targets-input:enabled');
      await page.locator('#test-targets-input').fill('example.com\nhttp://bad.example');
      await page.locator('#test-targets-save').click();
      await page.locator('#test-targets-error').waitFor({ state: 'visible' });
      assert.match(await page.locator('#test-targets-error').textContent(), /2/);
      await page.locator('#test-targets-input').fill('example.com');
      await page.locator('#test-targets-file').setInputFiles({ name:'targets.txt', mimeType:'text/plain', buffer:Buffer.from('https://example.net/path') });
      await page.waitForFunction(() => document.getElementById('test-targets-input').value.includes('https://example.net/path'));
      await page.screenshot({ path: `src-tauri/target/strategy-test-qa/targets-${theme}.png` });
      await page.locator('#test-targets-save').click();
      await page.locator('#test-targets-dialog').waitFor({ state: 'hidden' });
      await page.locator('#test-targets-btn').click();
      await page.waitForSelector('#test-targets-input:enabled');
      assert.equal(await page.locator('#test-targets-input').inputValue(), 'example.com\nhttps://example.net/path');
      await page.locator('#test-targets-input').fill('unsaved.example');
      await page.keyboard.press('Escape');
      await page.locator('#test-targets-btn').click();
      await page.waitForSelector('#test-targets-input:enabled');
      assert.equal(await page.locator('#test-targets-input').inputValue(), 'example.com\nhttps://example.net/path');
      await page.locator('#test-targets-cancel').click();
      await page.locator('#run-tests-btn').click();
      await page.locator('#wizard-results').waitFor({ state: 'visible' });
      const summary = page.locator('#wizard-results-list details summary').first();
      await summary.focus();
      assert.equal(await summary.locator('..').getAttribute('open'), '');
      await page.locator('#wizard-results-list details[open]').waitFor();
      assert.match(await page.locator('#wizard-results-list details[open]').textContent(), /403/);
      assert.match(await page.locator('#wizard-results-list details[open]').textContent(), /TCP :443/);
      assert.equal(await page.locator('#wizard-results-list details[open] [data-status="failed"]').count(), 3);
      await page.locator('#wizard-report-search').fill('example.net');
      assert.equal(await page.locator('.test-report-target').count(),1);
      await page.locator('#wizard-report-filter').selectOption('success');
      assert.equal(await page.locator('.test-report-target').count(),0);
      await page.locator('#wizard-report-search').fill('');
      await page.locator('#wizard-report-filter').selectOption('all');
      await page.locator('#wizard-export-csv').click();
      await page.waitForFunction(() => window.exportedTestReport?.format === 'csv');
      assert.match(await page.evaluate(() => window.exportedTestReport.content), /example.net/);
      await page.screenshot({ path: `src-tauri/target/strategy-test-qa/report-${theme}.png` });
      await page.evaluate(() => Object.defineProperty(navigator, 'clipboard', {
        configurable: true, value: { writeText: async text => { window.copiedReport = text; } },
      }));
      await page.locator('#wizard-copy-report-btn').click();
      await page.waitForFunction(() => window.copiedReport?.includes('https://example.net/'));
      assert.match(await page.evaluate(() => window.copiedReport), /TLS 1.3: 403/);
      await page.locator('#wizard-done-btn').click();
      await page.reload();
      await navigate();
      await page.locator('#test-last-report-btn').click();
      await page.locator('#wizard-results').waitFor({ state: 'visible' });
      await page.locator('#wizard-results-list details[open]').waitFor();
      assert.match(await page.locator('#wizard-results-list details[open]').textContent(), /Example site/);
      const bounds = await page.locator('#test-wizard-modal .ui-dialog-surface').boundingBox();
      assert.ok(bounds.x >= 0 && bounds.y >= 0 && bounds.x + bounds.width <= 900 && bounds.y + bounds.height <= 750);
      await page.locator('#wizard-done-btn').click();
      await page.locator('#run-selected-tests-btn').click();
      await page.locator('#wizard-results').waitFor({state:'visible'});
      assert.equal(await page.evaluate(() => window.lastTestArgs.testMode), 'selected');
      assert.ok(await page.evaluate(() => window.lastTestArgs.strategy));
      await page.locator('#wizard-history-select').waitFor({state:'visible'});
      await page.locator('#wizard-history-select').selectOption('1');
      assert.equal(await page.locator('#wizard-results-list > details').count(),2);
      assert.deepEqual(errors, []);
      await page.close();
    }
  } finally { await browser?.close(); await server.close(); }
});
