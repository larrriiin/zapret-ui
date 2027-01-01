import { $, invoke } from '../lib/core.js';
import { t } from '../lib/i18n.js';
import { state } from '../lib/state.js';
import { beginRestart, endRestart, updateRestartBanner } from '../lib/restart.js';
import { showAlert } from '../lib/dom.js';
import { getStrategyValue } from './strategies.js';
import { pollStatus } from './status.js';
import { updateConnectionMotion } from '../lib/connection-motion.js';

export async function handleConnectClick(event) {
  if (state.connectionInProgress || state.restartInProgress) return;
  state.connectionInProgress = true;
  const btn = event.currentTarget;
  const action = btn.dataset.action;
  const card = btn.closest('.has-warp > .zapret-connection, #section-home > section:not(.has-warp)');
  const mode = btn.dataset.mode || 'service';

  const mainBtn = $('connect-btn');
  const tempBtn = $('connect-temp-btn');
  const restartBtn = $('restart-zapret-btn');
  if (mainBtn) mainBtn.disabled = true;
  if (tempBtn) tempBtn.disabled = true;
  if (restartBtn) restartBtn.disabled = true;

  try {
    const hero = $('hero-status');
    if (action === 'start') {
      const strategy = getStrategyValue();
      if (!strategy) return;
      updateConnectionMotion(card, mainBtn, 'connecting');
      if (hero) {
        hero.textContent = mode === 'service' ? t('starting_service') : t('starting_temp');
        hero.className = 'text-secondary';
      }
      await invoke('start_zapret', { strategy, mode });
      if (hero) hero.textContent = t('service_started');
    } else {
      updateConnectionMotion(card, mainBtn, 'disconnecting');
      if (hero) hero.textContent = t('stopping');
      await invoke('stop_zapret');
      if (hero) hero.textContent = t('disconnected');
    }
  } catch (err) {
    updateConnectionMotion(card, mainBtn, 'error');
    console.error('Ошибка действия:', err);
    const hero = $('hero-status');
    if (hero) {
      hero.textContent = `${t('error')}: ${err}`;
      hero.className = 'text-error-dim text-2xl';
    }
  } finally {
    state.connectionInProgress = false;
    await pollStatus();
    updateConnectionMotion(card, mainBtn, mainBtn?.dataset.action === 'stop' ? 'connected' : 'disconnected');
    if (mainBtn) mainBtn.disabled = false;
    if (tempBtn && mainBtn?.dataset.action === 'start') tempBtn.disabled = false;
  }
}

export async function handleRestartClick(event) {
  const btn = event.currentTarget;
  if (btn.disabled || btn.hidden || state.connectionInProgress || state.restartInProgress) return;
  const mainBtn = $('connect-btn');
  btn.disabled = true;
  if (mainBtn) mainBtn.disabled = true;
  beginRestart(t('restart_zapret_progress'));
  let failure;
  try {
    await invoke('restart_zapret');
    state.pendingRestart = false;
    updateRestartBanner();
  } catch (error) {
    failure = error;
  } finally {
    endRestart();
    await pollStatus();
    if (mainBtn) mainBtn.disabled = false;
  }
  if (failure && failure.code !== 'elevation_required') {
    await showAlert(t(String(failure)), t('restart_zapret_failed'));
  }
}

export function initConnectButtons() {
  $('connect-btn')?.addEventListener('click', handleConnectClick);
  $('connect-temp-btn')?.addEventListener('click', handleConnectClick);
  $('restart-zapret-btn')?.addEventListener('click', handleRestartClick);
}
