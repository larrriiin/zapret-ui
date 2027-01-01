import { snapshotReader } from '../lib/polling.js';
import { $, invoke } from '../lib/core.js';
import { t } from '../lib/i18n.js';
import { setStrategyValue, setPollStatus as setStrategyPollStatus } from './strategies.js';
import { setPollStatus } from '../lib/restart.js';
import { state } from '../lib/state.js';
import { setZapretSummary } from './connection-summary.js';

export function updateStatusUI(status) {
  // During a controlled restart winws/service is briefly absent. Keep the
  // explicit "Restarting" state instead of flashing "Disconnected".
  if (state.restartInProgress) return;
  setZapretSummary(status);

  const trigger = $('strategy-trigger');
  const tempBtn = $('connect-temp-btn');
  const restartBtn = $('restart-zapret-btn');
  if (restartBtn) {
    restartBtn.hidden = !status.running;
    restartBtn.disabled = state.connectionInProgress || !status.running || !status.strategy ||
      !['service', 'temporary'].includes(status.mode);
  }
  if (status.running) {

    const lamp = $('status-lamp-divider');
    if (lamp) {
      lamp.classList.remove('is-off');
      if (!lamp.classList.contains('is-on')) {
        lamp.classList.add('is-on');
      }
    }

    const hero = $('hero-status');
    if (hero) {
      hero.textContent = t('status_connected');
      hero.className = 'text-secondary';
    }

    const btnText = $('connect-btn-text');
    if (btnText) btnText.textContent = t('stop_service');
    const btnIcon = $('connect-btn-icon');
    if (btnIcon) btnIcon.textContent = 'power_settings_new';
    const btn = $('connect-btn');
    if (btn) btn.dataset.action = 'stop';

    if (tempBtn) {
      tempBtn.disabled = true;
      tempBtn.classList.add('hidden');
    }

    if (status.strategy) {
      setStrategyValue(status.strategy, status.strategy);
    }
  } else {
 
    const lamp = $('status-lamp-divider');
    if (lamp) {
      lamp.classList.remove('is-on');
      if (!lamp.classList.contains('is-off')) {
        lamp.classList.add('is-off');
      }
    }

    const hero = $('hero-status');
    if (hero) {
      hero.textContent = t('status_disconnected');
      hero.className = 'text-error-dim';
    }

    const btnText = $('connect-btn-text');
    if (btnText) btnText.textContent = t('run_service');
    const btnIcon = $('connect-btn-icon');
    if (btnIcon) btnIcon.textContent = 'bolt';
    const btn = $('connect-btn');
    if (btn) btn.dataset.action = 'start';

    if (tempBtn) {
      tempBtn.disabled = state.connectionInProgress;
      tempBtn.classList.remove('hidden');
    }
    if (trigger) trigger.disabled = false;
  }
}

export const pollStatus = snapshotReader(
  () => invoke('get_zapret_status'), updateStatusUI,
  () => !state.connectionInProgress && !state.restartInProgress,
);

setPollStatus(pollStatus);
setStrategyPollStatus(pollStatus);
