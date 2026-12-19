import { $, invoke, listen } from '../lib/core.js';
import { t, onLangChange } from '../lib/i18n.js';
import { escapeHtml } from '../lib/dom.js';
import { state } from '../lib/state.js';
import { setStrategyValue, loadStrategies, getStrategyValue } from './strategies.js';
import { pollStatus } from './status.js';
import { requestAdmin } from './admin-check.js';
import { targetReport, strategyReport, buildTestReport, buildTestCsv, testReportDate } from './strategy-test-report.js';
import './strategy-test-report.css';

const WizardState = { Hidden: 'hidden', Preflight: 'preflight', Progress: 'progress', Results: 'results' };
const logColors = {
  error: 'text-error-dim',
  warning: 'text-primary',
  success: 'text-secondary',
  separator: 'text-on-surface-variant',
  config: 'text-secondary font-bold',
  info: 'text-on-surface/80',
};

let testsRunning = false;
let selectedTestType = 'combined';
let wizardLastTestType = 'combined';
let displayedReport = null;
let selectedStrategy = null;
let history = [];
let prechecking = false;
let reportGeneration = 0;
let wizardUnlisten = { progress: null, configStart: null, best: null };

function showWizardStep(step) {
  const modal = $('test-wizard-modal');
  if (!modal) return;
  if (step === WizardState.Hidden) {
    modal.classList.add('hidden');
    return;
  }
  modal.classList.remove('hidden');
  ['wizard-preflight', 'wizard-progress', 'wizard-results'].forEach((id) => {
    const el = $(id);
    if (el) el.classList.toggle('hidden', !id.endsWith(step));
  });
}

async function unlistenWizard() {
  for (const key of Object.keys(wizardUnlisten)) {
    const fn = wizardUnlisten[key];
    if (typeof fn === 'function') { try { fn(); } catch {} }
    wizardUnlisten[key] = null;
  }
}

async function startWizardProgress(testType) {
  wizardLastTestType = testType;
  testsRunning = true;
  const runTestsBtn = $('run-tests-btn');
  if (runTestsBtn) runTestsBtn.disabled = true;
  $('test-targets-btn').disabled = true;
  $('run-selected-tests-btn').disabled = true;
  $('test-last-report-btn').disabled = true;
  showWizardStep(WizardState.Progress);
  $('wizard-overall-bar').style.width = '0%';
  $('wizard-overall-counter').textContent = '0 / 0';
  $('wizard-current-name').textContent = '—';
  $('wizard-best-so-far').classList.add('hidden');
  const logEl = $('wizard-log');
  logEl.innerHTML = '';

  try {
    wizardUnlisten.progress = await listen('test-progress', (event) => {
      const { line, messageKey, params, kind } = event.payload;
      const row = document.createElement('div');
      row.className = logColors[kind] || 'text-on-surface/80';
      row.textContent = messageKey ? t(messageKey, params || {}) : line;
      logEl.appendChild(row);
      logEl.scrollTop = logEl.scrollHeight;
    });
    wizardUnlisten.configStart = await listen('test-config-start', (event) => {
      const { index, total, name } = event.payload;
      $('wizard-overall-counter').textContent = `${index} / ${total}`;
      const pct = total > 0 ? Math.min(100, ((index - 1) / total) * 100) : 0;
      $('wizard-overall-bar').style.width = `${pct}%`;
      $('wizard-current-name').textContent = name;
    });
    wizardUnlisten.best = await listen('test-best', (event) => {
      const { config } = event.payload;
      $('wizard-best-so-far').classList.remove('hidden');
      $('wizard-best-name').textContent = config;
    });

    const hero = $('hero-status');
    if (hero) {
      hero.textContent = t('testing');
      hero.className = 'text-primary';
    }
    const header = $('header-status');
    if (header) header.innerHTML = `<span class="text-primary">${t('status_label')}:</span> <span class="text-primary">${t('testing')}</span>`;

    const results = await invoke('run_tests', { testType, testMode: selectedStrategy ? 'selected' : 'all', strategy: selectedStrategy });
    $('wizard-overall-bar').style.width = '100%';
    results.sort((a, b) => (b.score || 0) - (a.score || 0));
    const best = results.find(r => !r.incomplete && (r.http_ok > 0 || r.ping_ok > 0)) || null;
    const payload = {
      timestamp: new Date().toISOString(),
      test_type: testType,
      selected_strategy: selectedStrategy,
      core_version: await invoke('get_local_version_cmd').catch(() => null),
      best: best ? best.config : null,
      results,
    };
    let saveError;
    try { await invoke('save_test_results', { payload }); } catch (err) { saveError = err; }
    if (!selectedStrategy || !state.cachedTestResults || state.cachedTestResults.selected_strategy) state.cachedTestResults = payload;
    history = [payload, ...history.filter(item => item.timestamp !== payload.timestamp)].slice(0,10);
    renderWizardResults(payload);
    if (!saveError) void refreshHistory();
    else { $('wizard-apply-error').textContent = `${t('test_history_save_failed')}: ${saveError}`; $('wizard-apply-error').hidden = false; }
    await loadStrategies();
  } catch (err) {
    const logBox = $('wizard-log');
    if (logBox) {
      logBox.closest('details').open = true;
      const row = document.createElement('div');
      row.className = 'text-error-dim';
      row.textContent = `${t('error')}: ${t(String(err))}`;
      logBox.appendChild(row);
      logBox.scrollTop = logBox.scrollHeight;
    }
  } finally {
    await unlistenWizard();
    testsRunning = false;
    if (runTestsBtn) runTestsBtn.disabled = false;
    $('test-targets-btn').disabled = false;
    $('run-selected-tests-btn').disabled = false;
    $('test-last-report-btn').disabled = false;
    await pollStatus();
  }
}

function renderHistory() {
  const select = $('wizard-history-select');
  $('wizard-history').hidden = history.length < 2;
  select.replaceChildren(...history.map((item, index) => new Option(testReportDate(item) + (item.selected_strategy ? ` - ${item.selected_strategy}` : ''), index)));
  select.value = String(Math.max(0, history.findIndex(item => item.timestamp === displayedReport?.timestamp)));
}
async function refreshHistory() {
  const generation = ++reportGeneration;
  try { const items = await invoke('load_test_history'); if (generation === reportGeneration && Array.isArray(items)) history = items; } catch {}
  renderHistory();
}
function renderWizardResults(payload, filtering = false) {
  const changed = displayedReport !== payload;
  displayedReport = payload;
  if (changed) { $('wizard-report-search').value = ''; $('wizard-report-filter').value = 'all'; }
  if (!filtering) $('wizard-apply-error').hidden = true;
  const results = payload?.results || [];
  const best = results.find(r => r.config === payload?.best && !r.incomplete);
  wizardLastTestType = payload?.test_type || selectedTestType;
  showWizardStep(WizardState.Results);
  $('wizard-report-date').textContent = testReportDate(payload);
  $('wizard-copy-report-btn').disabled = !results.length;
  $('wizard-export-txt').disabled = $('wizard-export-csv').disabled = !results.length;
  renderHistory();
  $('wizard-copy-report-label').textContent = t('copy_report');
  const box = $('wizard-best-box');
  if (best) {
    box.classList.remove('hidden');
    $('wizard-best-final-name').textContent = best.config.replace(/\.bat$/i, '');
    $('wizard-best-final-meta').textContent = strategyReport(best);
    const applyBest = async (mode) => {
      const buttons = [$('wizard-apply-service-btn'), $('wizard-apply-temp-btn')];
      buttons.forEach(button => button.disabled = true);
      $('wizard-apply-error').hidden = true;
      try {
        const strategyName = best.config.replace(/\.bat$/i, '');
        await invoke('start_zapret', { strategy: strategyName, mode });
        setStrategyValue(strategyName, strategyName);
        showWizardStep(WizardState.Hidden);
      } catch (err) {
        $('wizard-apply-error').textContent = `${t('error')}: ${t(String(err))}`;
        $('wizard-apply-error').hidden = false;
      } finally { buttons.forEach(button => button.disabled = false); await pollStatus(); }
    };
    $('wizard-apply-service-btn').onclick = () => applyBest('service');
    $('wizard-apply-temp-btn').onclick = () => applyBest('temporary');
  } else {
    box.classList.add('hidden');
  }

  const list = $('wizard-results-list');
  const opened = new Set([...list.querySelectorAll('details[open]')].map(row => row.dataset.config));
  list.replaceChildren();
  if (!results.length) {
    list.textContent = t('test_report_empty');
    return;
  }
  const query = $('wizard-report-search').value.trim().toLowerCase();
  const filter = $('wizard-report-filter').value;
  const active = query || filter !== 'all';
  results.forEach(r => {
    const targets = (r.targets || []).filter(target => {
      const status = targetReport(target).status;
      return (!query || `${target.name} ${target.endpoint}`.toLowerCase().includes(query)) && (filter === 'all' || status === filter || (filter === 'partial' && status === 'http_error'));
    });
    if (active && !targets.length) return;
    const row = document.createElement('details');
    row.className = 'ui-disclosure test-report-strategy';
    row.dataset.config = r.config;
    row.open = Boolean(active || (changed && best?.config === r.config) || (!changed && opened.has(r.config)));
    const icon = r.incomplete || r.status === 'partial' ? 'warning' : r.status === 'success' ? 'check_circle' : 'error';
    const isBest = best && r.config === best.config;
    const status = r.incomplete ? 'partial' : r.status;
    row.innerHTML = `
      <summary class="ui-disclosure-summary">
        <span class="ui-disclosure-heading">
          <span class="material-symbols-outlined test-report-status" data-status="${escapeHtml(status)}" aria-hidden="true">${icon}</span>
          <span class="min-w-0">
            <span class="ui-disclosure-title break-all">${escapeHtml(r.config.replace(/\.bat$/i, ''))}</span>
            <span class="ui-disclosure-description">${escapeHtml(strategyReport(r))}
              ${isBest ? ' · ' + escapeHtml(t('wizard_best_badge')) : ''}
            </span>
          </span>
        </span>
        <span class="material-symbols-outlined ui-disclosure-chevron" aria-hidden="true">expand_more</span>
      </summary>
      <div class="test-report-targets">
        ${targets.length ? targets.map(target => {
          const report = targetReport(target);
          return `<div class="test-report-target">
            <div class="min-w-0">
              <p class="text-sm font-bold break-all">${escapeHtml(target.name)}</p>
              <p class="text-xs text-on-surface-variant break-all">${escapeHtml(target.endpoint)}</p>
              <p class="text-xs text-on-surface-variant mt-1">${escapeHtml(report.suite)}</p>
            </div>
            <div class="test-report-checks">
              <p class="text-xs font-bold test-report-status" data-status="${report.status}">${escapeHtml(report.label)}</p>
              ${report.checks.map(check => `<div class="test-report-check">
                <span>${escapeHtml(check.name)}</span>
                <span class="test-report-status" data-status="${check.status}">${escapeHtml(check.value)}</span>
              </div>`).join('')}
            </div>
          </div>`;
        }).join('') : `<p class="text-sm text-on-surface-variant">${escapeHtml(t('test_report_no_details'))}</p>`}
      </div>`;
    list.appendChild(row);
  });
  if (!list.children.length) list.textContent = t('test_report_no_matches');
}

function initCustomTargets() {
  const dialog = $('test-targets-dialog');
  const input = $('test-targets-input');
  const errorBox = $('test-targets-error');
  const save = $('test-targets-save');
  const cancel = $('test-targets-cancel');
  const file = $('test-targets-file');
  $('test-targets-import').addEventListener('click', () => { if (!loading && !saving) file.click(); });
  file.addEventListener('change', async () => {
    const selected = file.files?.[0]; file.value = '';
    if (!selected || loading || saving) return;
    try {
      if (selected.size > 256 * 1024) throw new Error('test_targets_file_large');
      const text = await selected.text();
      if (dialog.open) input.value = [input.value.trim(), text.trim()].filter(Boolean).join('\n');
    } catch (error) { errorMessage(error.message || error); }
  });
  let loading = false;
  let saving = false;

  function errorMessage(error) {
    const raw = String(error);
    const invalid = /^invalid_target_line:(\d+)$/.exec(raw);
    errorBox.textContent = invalid ? t('test_targets_invalid', { line: invalid[1] }) : t(raw);
    errorBox.classList.remove('hidden');
  }

  $('test-targets-btn').addEventListener('click', async () => {
    if (testsRunning || loading || saving) return;
    loading = true;
    input.value = '';
    input.disabled = save.disabled = true;
    errorBox.classList.add('hidden');
    dialog.showModal();
    try {
      input.value = await invoke('load_custom_test_targets');
      input.disabled = save.disabled = false;
      if (dialog.open) input.focus();
    } catch (error) {
      errorMessage(error);
    } finally {
      loading = false;
    }
  });
  input.addEventListener('input', () => errorBox.classList.add('hidden'));
  cancel.addEventListener('click', () => dialog.close());
  dialog.addEventListener('cancel', event => { if (saving) event.preventDefault(); });
  save.addEventListener('click', async () => {
    if (loading || saving || testsRunning) return;
    saving = true;
    input.disabled = save.disabled = cancel.disabled = true;
    errorBox.classList.add('hidden');
    try {
      await invoke('save_custom_test_targets', { content: input.value });
      dialog.close();
    } catch (error) {
      errorMessage(error);
    } finally {
      saving = false;
      input.disabled = save.disabled = cancel.disabled = false;
      if (dialog.open) input.focus();
    }
  });
}

async function copyTestReport() {
  if (!displayedReport?.results?.length) return;
  const label = $('wizard-copy-report-label');
  const report = buildTestReport(displayedReport);
  try {
    try {
      await navigator.clipboard.writeText(report);
    } catch {
      const area = document.createElement('textarea');
      area.value = report;
      area.style.position = 'fixed';
      area.style.opacity = '0';
      $('wizard-results').append(area);
      try {
        area.select();
        if (!document.execCommand('copy')) throw new Error('copy failed');
      } finally {
        area.remove();
      }
    }
    label.textContent = t('test_report_copied');
  } catch {
    label.textContent = t('test_report_copy_failed');
  }
  $('wizard-copy-report-btn').focus();
}

function renderPreflight(blockers, testType) {
  const box = $('wizard-preflight-blockers');
  box.innerHTML = '';
  const hasOnlyFixable = blockers.length > 0 && blockers.every((b) => b.action === 'stop');
  blockers.forEach((b) => {
    const row = document.createElement('div');
    const borderColor = b.severity === 'error' ? 'border-error-dim/40' : 'border-primary/40';
    row.className = `rounded-xl border ${borderColor} p-3 flex items-center gap-3`;
    row.innerHTML = `
      <span class="material-symbols-outlined text-primary text-xl">${b.icon}</span>
      <span class="text-sm text-on-surface flex-1">${escapeHtml(b.text)}</span>
    `;
    box.appendChild(row);
  });

  const fixBtn = $('wizard-preflight-fix-btn');
  fixBtn.disabled = !hasOnlyFixable;
  fixBtn.classList.toggle('opacity-50', !hasOnlyFixable);
  fixBtn.classList.toggle('cursor-not-allowed', !hasOnlyFixable);
  fixBtn.onclick = async () => {
    fixBtn.disabled = true;
    try {
      await invoke('stop_zapret');
      await new Promise((r) => setTimeout(r, 1500));
      await runWizard(testType, selectedStrategy);
    } catch (err) {
      console.error('stop_zapret failed:', err);
      fixBtn.disabled = false;
    }
  };
}

export async function runWizard(testType, strategy = null) {
  if (testsRunning || prechecking) return;
  selectedStrategy = strategy;
  prechecking = true;
  showWizardStep(WizardState.Preflight);
  let pre;
  try {
    pre = await invoke('precheck_tests');
  } catch (err) {
    console.error('precheck_tests failed:', err);
    showWizardStep(WizardState.Hidden);
    return;
  } finally { prechecking = false; }

  if ($('test-wizard-modal').classList.contains('hidden')) return;
  const blockers = [];
  if (!pre.is_admin) {
    showWizardStep(WizardState.Hidden);
    requestAdmin('tests');
    return;
  }
  if (pre.service_installed || pre.service_running) {
    blockers.push({ severity: 'warn', icon: 'build', text: t('wizard_service_blocker'), action: 'stop' });
  } else if (pre.winws_running) {
    blockers.push({ severity: 'warn', icon: 'build', text: t('wizard_winws_blocker'), action: 'stop' });
  }
  if (pre.strategies_count === 0) {
    blockers.push({ severity: 'error', icon: 'folder_off', text: t('wizard_no_strategies') });
  }

  if (blockers.length === 0) {
    await startWizardProgress(testType);
    return;
  }
  renderPreflight(blockers, testType);
}

export function getSelectedTestType() {
  return selectedTestType;
}

export function initWizard() {
  initCustomTargets();
  $('test-last-report-btn').addEventListener('click', async () => {
    if (!testsRunning) { await refreshHistory(); renderWizardResults(history[0] || state.cachedTestResults); }
  });
  $('wizard-history-select').addEventListener('change', event => { const item = history[Number(event.target.value)]; if (item) renderWizardResults(item); });
  $('wizard-report-search').addEventListener('input', () => renderWizardResults(displayedReport, true));
  $('wizard-report-filter').addEventListener('change', () => renderWizardResults(displayedReport, true));
  for (const format of ['txt','csv']) $('wizard-export-'+format).addEventListener('click', async () => {
    if (!displayedReport?.results?.length) return;
    try { await invoke('export_test_report', { format, content: format === 'csv' ? buildTestCsv(displayedReport) : buildTestReport(displayedReport) }); }
    catch (err) { $('wizard-apply-error').textContent = `${t('error')}: ${err}`; $('wizard-apply-error').hidden = false; }
  });
  $('run-selected-tests-btn').addEventListener('click', () => { const strategy = getStrategyValue(); if (strategy) runWizard(selectedTestType, strategy); });
  $('wizard-copy-report-btn').addEventListener('click', copyTestReport);
  onLangChange(() => {
    if (!$('test-wizard-modal').classList.contains('hidden') &&
        !$('wizard-results').classList.contains('hidden')) renderWizardResults(displayedReport);
  });
  const legacyNodes = ['tests-status', 'tests-log', 'tests-results'];
  legacyNodes.forEach((id) => { $(id)?.classList.add('hidden'); });

  document.querySelectorAll('[data-type]').forEach((btn) => {
    btn.addEventListener('click', () => {
      if (testsRunning) return;
      selectedTestType = btn.dataset.type;
      document.querySelectorAll('[data-type]').forEach((b) => {
        b.classList.remove('card-active', 'text-on-background');
        b.classList.add('text-on-surface-variant', 'border-outline-variant/30');
        b.classList.remove('border-primary/30');
      });
      btn.classList.add('card-active', 'border-primary/30');
      btn.classList.remove('text-on-surface-variant', 'border-outline-variant/30');
    });
  });

  $('run-tests-btn')?.addEventListener('click', async () => {
    if (testsRunning) return;
    await runWizard(selectedTestType);
  });

  $('wizard-close-btn')?.addEventListener('click', () => {
    if (testsRunning) invoke('cancel_tests').catch(() => {});
    else showWizardStep(WizardState.Hidden);
  });
  $('wizard-preflight-cancel-btn')?.addEventListener('click', () => showWizardStep(WizardState.Hidden));
  $('wizard-cancel-tests-btn')?.addEventListener('click', async () => {
    try { await invoke('cancel_tests'); } catch (err) { console.error('cancel_tests:', err); }
  });
  $('wizard-done-btn')?.addEventListener('click', () => showWizardStep(WizardState.Hidden));
  $('wizard-rerun-btn')?.addEventListener('click', async () => { await runWizard(wizardLastTestType, displayedReport?.selected_strategy || null); });

  const cancelTestsBtn = $('cancel-tests-btn');
  cancelTestsBtn?.addEventListener('click', async () => {
    cancelTestsBtn.disabled = true;
    try { await invoke('cancel_tests'); } catch (err) { console.error('Cancel error:', err); }
  });
}
