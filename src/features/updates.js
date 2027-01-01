import { $, invoke, listen, getUpdater } from '../lib/core.js';
import { t, onLangChange } from '../lib/i18n.js';
import { coreUiRequirementError, coreUiRequirementMessage } from '../lib/core-update-errors.js';
import { state } from '../lib/state.js';
import {
  beginRestart,
  endRestart,
  markRestartIfServiceRunning,
  updateRestartBanner,
  updateRestartOverlay,
} from '../lib/restart.js';
import { pollFakes } from './fakes.js';
import { pollFilters } from './filters.js';
import { pollStatus } from './status.js';
import { refreshCoreVersion } from './versions.js';
import { loadStrategies } from './strategies.js';
import { showConfirm, showAlert } from '../lib/dom.js';
import { checkTelegramUpdate, mountTelegramUpdate, isTelegramUpdating } from './telegram-updates.js';
import {
  applyTunnelUpdatePreferences,
  getTunnelUpdateOptions,
  initTunnelUpdatePreferences,
  mountTunnelUpdates,
} from './tunnel-updates.js';

import { notifyUpdates } from './update-notifications.js';

let currentUpdateObject = null;
let updateCheck = null;
let latestUpdateData = null;
let updatesInitialized = false;

export function coreCurrentVersionLabel(core, translate = t) {
  if (core.status === 'not_installed' || (core.status === 'requires_ui_update' && !core.current)) {
    return translate('core_not_installed');
  }
  return core.current ? `v${core.current}` : translate('core_version_unknown');
}

export function shouldSurfaceUpdateCheckFailure({
  hasUIUpdate,
  hasCoreUpdate,
  coreRequiresUiUpdate = false,
  hasTelegramUpdate,
  hasTunnelUpdate,
  uiFailed,
  coreFailed,
}) {
  return !hasUIUpdate && !hasCoreUpdate && !coreRequiresUiUpdate && !hasTelegramUpdate && !hasTunnelUpdate && (uiFailed || coreFailed);
}

async function withTimeout(promise, timeoutMs) {
  let timeoutId;
  try {
    return await Promise.race([
      promise,
      new Promise((_, reject) => {
        timeoutId = setTimeout(() => reject(new Error('Timeout')), timeoutMs);
      }),
    ]);
  } finally {
    clearTimeout(timeoutId);
  }
}

async function downloadAndInstallUIUpdate(event, updateObj) {
  if (!updateObj) return;
  const btn = event.currentTarget;
  try {
    btn.disabled = true;
    btn.innerHTML = `<span class="material-symbols-outlined text-sm animate-spin" aria-hidden="true">refresh</span><span>${t('downloading_installing')}</span>`;
    await (await import('../lib/preferences.js')).flushPreferences();
    if (typeof window.matchMedia === 'function') await (await import('./theme.js')).flushThemePreferences();
    await updateObj.downloadAndInstall();
    btn.innerHTML = t('update_installed_restarting');
  } catch (err) {
    console.error('UI update failed:', err);
    alert(`${t('ui_update_failed')}: ${err}`);
    if (btn) {
      btn.disabled = false;
      btn.innerHTML = t('update_now');
    }
  }
}

async function downloadAndInstallCoreUpdate(useProxy = false, customProxy = null) {
  const modal = $('update-modal');
  const modalTitle = $('update-modal-title') || modal?.querySelector('h3');
  const modalPhase = $('update-modal-phase');
  const closeBtn = $('modal-close-btn');
  const updateBtn = $('modal-update-core-btn');
  let restartOverlayVisible = false;
  let unlistenProgress;
  let unlistenPhase;

  const setPhase = (key) => {
    const message = t(key);
    if (modalPhase) modalPhase.textContent = message;
    if (restartOverlayVisible) updateRestartOverlay(message);
  };

  try {
    if (modalTitle) modalTitle.textContent = t('downloading_installing');
    if (closeBtn) closeBtn.disabled = true;
    if (updateBtn) updateBtn.disabled = true;

    unlistenProgress = await listen('download-progress', (event) => {
      const pct = Number(event.payload) || 0;
      if (pct >= 90 && !restartOverlayVisible) setPhase('extracting_installing');
      else if (!restartOverlayVisible) setPhase('downloading_installing');
    });
    unlistenPhase = await listen('core-update-phase', (event) => {
      const phase = event.payload;
      const phaseKeys = {
        stopping: 'stopping_before_update',
        activating: 'core_update_activating',
        updating_ipset: 'core_update_updating_ipset',
        restarting: 'core_update_restarting',
        complete: 'core_update_finishing',
      };
      if (phase === 'stopping' && !restartOverlayVisible) {
        restartOverlayVisible = true;
        beginRestart(t('stopping_before_update'));
      }
      if (phaseKeys[phase]) setPhase(phaseKeys[phase]);
    });

    const result = await invoke('download_and_install_update', { useProxy, customProxy });
    if (restartOverlayVisible) endRestart();
    restartOverlayVisible = false;

    await Promise.all([refreshCoreVersion(), loadStrategies().then(() => pollStatus()), pollFilters(), pollFakes()]);
    if (modalTitle) modalTitle.textContent = result.status === 'up_to_date'
      ? t('up_to_date')
      : t('core_update_complete_title');
    if (modalPhase) {
      const completionKey = result.status === 'up_to_date'
        ? 'up_to_date_desc'
        : result.restartAttempted && !result.restarted
          ? 'core_update_complete_restart_failed'
          : result.restarted && result.ipsetUpdated
            ? 'core_update_complete_restarted_ipset'
            : result.restarted
              ? 'core_update_complete_restarted'
              : 'core_update_complete_stopped';
      modalPhase.textContent = t(completionKey);
      if (result.warnings?.length) {
        modalPhase.textContent += ` ${t('update_warning')}: ${result.warnings.join('; ')}`;
        modalPhase.classList.add('text-primary');
      }
    }
    if (updateBtn) updateBtn.classList.add('hidden');
    if (closeBtn) {
      closeBtn.disabled = false;
      closeBtn.textContent = t('close');
    }
    return result;
  } catch (err) {
    if (restartOverlayVisible) endRestart();
    restartOverlayVisible = false;
    if (closeBtn) closeBtn.disabled = false;
    const requirement = coreUiRequirementError(err);
    if (requirement) {
      if (modalTitle) modalTitle.textContent = t('core_update_requires_ui');
      if (modalPhase) modalPhase.textContent = requirement;
      else showAlert(requirement, t('core_update_requires_ui'));
      if (updateBtn) updateBtn.hidden = true;
      const releaseLink = $('modal-core-ui-releases');
      if (releaseLink && !$('modal-update-ui-btn')) releaseLink.hidden = false;
      throw err;
    }
    if (updateBtn) updateBtn.disabled = false;
    console.error('Core update failed:', err);
    showProxyFallbackModal(err, 
      () => downloadAndInstallCoreUpdate(true),
      (proxy) => downloadAndInstallCoreUpdate(true, proxy),
      () => downloadAndInstallCoreUpdate(false)
    );
    throw err;
  } finally {
    if (unlistenProgress) unlistenProgress();
    if (unlistenPhase) unlistenPhase();
  }
}

function showProxyFallbackModal(errStr, onTryProxy, onCustomProxy, onRetryNoProxy, isCustomProxyStage = false, operation = 'download') {
  const oldModal = $('proxy-fallback-modal');
  if (oldModal) oldModal.remove();

  const modal = document.createElement('div');
  modal.id = 'proxy-fallback-modal';
  modal.className = 'fixed inset-0 z-[2000] flex items-center justify-center p-6 ui-overlay animate-fade-in';
  
  let content = '';
  if (!isCustomProxyStage) {
    const errorTitle = operation === 'check' ? t('update_check_error_title') : t('download_error_title');
    const errorDescription = operation === 'check' ? t('update_check_error_desc') : t('download_error_desc');
    content = `
      <div class="ui-dialog-surface max-w-md w-full animate-scale-in">
        <h3 class="font-headline text-xl font-black text-error mb-4">${errorTitle}</h3>
        <p class="text-on-surface-variant text-sm mb-6">${errorDescription}</p>
        <p data-proxy-error class="text-[10px] text-error-dim font-mono bg-error/10 p-2 rounded mb-6 break-words max-h-32 overflow-y-auto"></p>
        <div class="flex flex-col gap-3">
          <button id="proxy-btn-vpn" class="ui-button w-full">${t('vpn_enabled')}</button>
          <button id="proxy-btn-proxy" class="ui-button ui-button-accent w-full">${t('via_project_proxy')}</button>
          <button id="proxy-btn-close" class="ui-button w-full mt-2">${t('close')}</button>
        </div>
      </div>
    `;
  } else {
    const proxyErrorDescription = operation === 'check' ? t('update_check_proxy_failed_desc') : t('proxy_failed_desc');
    content = `
      <div class="ui-dialog-surface max-w-md w-full animate-scale-in">
        <h3 class="font-headline text-xl font-black text-error mb-4">${t('proxy_failed_title')}</h3>
        <p class="text-on-surface-variant text-sm mb-4">${proxyErrorDescription}</p>
        <input type="text" id="custom-proxy-input" placeholder="socks5://user:pass@ip:port" class="ui-field w-full mb-6">
        <div class="flex flex-col gap-3">
          <button id="proxy-btn-custom" class="ui-button ui-button-accent w-full">${t('download')}</button>
          <button id="proxy-btn-close" class="ui-button w-full mt-2">${t('close')}</button>
        </div>
      </div>
    `;
  }

  modal.innerHTML = content;
  const errorDetails = modal.querySelector('[data-proxy-error]');
  if (errorDetails) errorDetails.textContent = String(errStr);
  document.body.appendChild(modal);

  modal.querySelector('#proxy-btn-close')?.addEventListener('click', () => modal.remove());
  if (!isCustomProxyStage) {
    modal.querySelector('#proxy-btn-vpn')?.addEventListener('click', () => {
      modal.remove();
      onRetryNoProxy();
    });
    modal.querySelector('#proxy-btn-proxy')?.addEventListener('click', () => {
      const btn = modal.querySelector('#proxy-btn-proxy');
      btn.disabled = true;
      btn.innerHTML = `<span class="material-symbols-outlined text-sm animate-spin">refresh</span> ${t('loading')}`;
      onTryProxy().then(() => modal.remove()).catch(err => {
        modal.remove();
        showProxyFallbackModal(err, onTryProxy, onCustomProxy, onRetryNoProxy, true, operation);
      });
    });
  } else {
    modal.querySelector('#proxy-btn-custom')?.addEventListener('click', () => {
      const val = modal.querySelector('#custom-proxy-input').value.trim();
      if (!val) return;
      const btn = modal.querySelector('#proxy-btn-custom');
      btn.disabled = true;
      btn.innerHTML = `<span class="material-symbols-outlined text-sm animate-spin">refresh</span> ${t('loading')}`;
      onCustomProxy(val).then(() => modal.remove()).catch(async (err) => {
        btn.disabled = false;
        btn.innerHTML = t('download');
        await showAlert(`${t('error')}: ${err}`, t('error'));
      });
    });
  }
}

function showDualUpdateModal(data, manual = false) {
  const oldModal = $('update-modal');
  if (oldModal) oldModal.remove();

  if (!data && manual) {
    data = {
      ui: { available: false, current: '...', latest: '...' },
      core: { available: false, current: '...', latest: '...' },
    };
  }

  const modal = document.createElement('div');
  modal.id = 'update-modal';
  modal.className = 'fixed inset-0 z-[1000] flex items-center justify-center p-6 ui-overlay animate-fade-in';

  const uiStatus = `<span class="ui-update-status" data-available="${data.ui.available}">${t(data.ui.available ? 'update_available_short' : data.ui.error ? 'tg_update_check_failed' : 'up_to_date')}</span>`;
  const coreStatusLabels = {
    update_available: t('update_available_short'),
    not_installed: t('core_not_installed'),
    requires_ui_update: t('core_update_requires_ui'),
    up_to_date: t('up_to_date'),
    ahead: t('core_update_ahead'),
    unknown: t('core_update_unknown'),
  };
  const coreStatus = `<span class="ui-update-status${data.core.available ? ' text-secondary' : ''}">${coreStatusLabels[data.core.status] || t('core_update_unknown')}</span>`;
  const coreCurrentVersion = coreCurrentVersionLabel(data.core);
  const coreRequiresUi = data.core.status === 'requires_ui_update';

  modal.innerHTML = `
    <div class="ui-dialog-surface max-w-lg w-full animate-scale-in flex flex-col overflow-hidden">
      <div class="flex shrink-0 flex-col items-center mb-4">
        <div class="w-16 h-16 bg-primary/10 rounded-2xl flex items-center justify-center mb-6">
          <span class="material-symbols-outlined text-3xl text-primary">system_update_alt</span>
        </div>
        <h3 id="update-modal-title" class="font-headline text-2xl font-black text-on-surface mb-2 uppercase tracking-tight">${t('check_updates')}</h3>
        <p id="update-modal-phase" class="text-xs text-on-surface-variant text-center empty:hidden"></p>
      </div>

      <div id="update-components" class="min-h-0 w-full space-y-3 overflow-y-auto">
        <div class="ui-update-row flex items-center justify-between">
          <div class="flex flex-col items-start text-left">
            <span class="text-[10px] font-bold text-primary/70 uppercase tracking-wider mb-1">${t('app_ui')}</span>
            <div class="flex items-center gap-2">
              <span class="text-sm font-bold text-on-surface">v${data.ui.current}</span>
              ${data.ui.available ? `<span class="material-symbols-outlined text-xs text-on-surface-variant/40">arrow_forward</span> <span class="text-sm font-bold text-primary">v${data.ui.latest}</span>` : ''}
            </div>
          </div>
          <div class="flex flex-col items-end gap-3">
            ${uiStatus}
            ${data.ui.available ? `<button id="modal-update-ui-btn" class="ui-button ui-button-primary ui-button-sm">${t('update_now')}</button>` : ''}
          </div>
        </div>

        <div class="ui-update-row flex items-center justify-between">
          <div class="flex flex-col items-start text-left">
            <span class="text-[10px] font-bold text-secondary/70 uppercase tracking-wider mb-1">${t('zapret_core')} · ${t('core_stable_channel')}</span>
            <div class="flex items-center gap-2">
              <span class="text-sm font-bold text-on-surface">${coreCurrentVersion}</span>
              ${data.core.available || coreRequiresUi ? '<span class="material-symbols-outlined text-xs text-on-surface-variant/40">arrow_forward</span> <span id="modal-core-candidate" class="text-sm font-bold text-secondary"></span>' : ''}
            </div>
            ${coreRequiresUi ? '<p id="modal-core-requirement" class="mt-1 text-xs text-on-surface-variant"></p>' : ''}
          </div>
          <div class="flex flex-col items-end gap-3">
            ${coreStatus}
            ${(data.core.status === 'update_available' || data.core.status === 'not_installed') ? `<button id="modal-update-core-btn" class="ui-button ui-button-accent ui-button-sm">${t('update_now')}</button>` : ''}
            <a id="modal-core-ui-releases" class="ui-button ui-button-sm" href="https://github.com/larrriiin/zapret-ui/releases/latest" target="_blank" rel="noopener noreferrer" ${coreRequiresUi && !data.ui.available ? '' : 'hidden'}>${t('core_update_ui_download')}</a>
          </div>
        </div>
      </div>

      <button id="modal-close-btn" class="ui-button mt-4 w-full shrink-0">
        ${t('close')}
      </button>
    </div>
  `;
  const coreCandidate = modal.querySelector('#modal-core-candidate');
  if (coreCandidate) coreCandidate.textContent = data.core.latest === 'Error' ? t('error') : `v${data.core.latest}`;
  const coreRequirement = modal.querySelector('#modal-core-requirement');
  if (coreRequirement) coreRequirement.textContent = coreUiRequirementMessage(data.core.minUiVersion);
  currentUpdateObject = data.ui.updateObj;
  document.body.appendChild(modal);
  mountTelegramUpdate(modal, data.telegram);
  mountTunnelUpdates(modal.querySelector('#update-components'), data);

  modal.querySelector('#modal-close-btn')?.addEventListener('click', () => modal.remove());
  modal.querySelector('#modal-update-ui-btn')?.addEventListener('click', async (e) => {
    const telegramButton = modal.querySelector('#modal-update-telegram-btn');
    if (telegramButton) telegramButton.disabled = true;
    try { await downloadAndInstallUIUpdate(e, currentUpdateObject); }
    finally { if (telegramButton) telegramButton.disabled = false; }
  });
  modal.querySelector('#modal-update-core-btn')?.addEventListener('click', (event) => {
    event.currentTarget.disabled = true;
    const telegramButton = modal.querySelector('#modal-update-telegram-btn');
    if (telegramButton) telegramButton.disabled = true;
    downloadAndInstallCoreUpdate().catch(console.error).finally(() => { if (telegramButton) telegramButton.disabled = false; });
  });
}

export async function checkUIUpdate(useProxy = false, customProxy = null) {
  const { check } = getUpdater();

  if (!useProxy) return withTimeout(check(), 5000);

  const proxyUrl = customProxy || await invoke('get_update_proxy');
  if (!proxyUrl) {
    throw new Error('No update proxy is configured');
  }
  return withTimeout(check({ proxy: proxyUrl }), 8000);
}

async function collectUpdateInfo(useProxy, customProxy) {
  const [uiLocal, coreLocal] = await Promise.allSettled([
    invoke('get_ui_version_cmd'), invoke('get_local_version_cmd'),
  ]);
  const uiLocalVersion = uiLocal.status === 'fulfilled' ? uiLocal.value : t('warp_unknown');
  const coreLocalVersion = coreLocal.status === 'fulfilled' ? coreLocal.value : null;
  const [uiResult, coreResult, telegramResult, tunnelsResult] = await Promise.allSettled([
    checkUIUpdate(useProxy, customProxy),
    invoke('get_core_update_info', { useProxy, customProxy }),
    checkTelegramUpdate(),
    invoke('check_tunnel_updates', getTunnelUpdateOptions()),
  ]);
  const telegram = telegramResult.status === 'fulfilled' ? telegramResult.value : null;
  const tunnels = applyTunnelUpdatePreferences(tunnelsResult.status === 'fulfilled' ? tunnelsResult.value : null);
  const uiUpdate = uiResult.status === 'fulfilled' ? uiResult.value : null;
  const coreInfo = coreResult.status === 'fulfilled' ? coreResult.value : { status: 'unknown', currentVersion: coreLocalVersion };
  const hasUIUpdate = Boolean(uiUpdate);
  const hasCoreUpdate = coreInfo.status === 'update_available' || coreInfo.status === 'not_installed';
  if (shouldSurfaceUpdateCheckFailure({ hasUIUpdate, hasCoreUpdate, hasTelegramUpdate: Boolean(telegram?.available),
    hasTunnelUpdate: Boolean(tunnels.warp?.available || tunnels.wiresock?.available),
    coreRequiresUiUpdate: coreInfo.status === 'requires_ui_update',
    uiFailed: uiResult.status === 'rejected', coreFailed: coreResult.status === 'rejected' })) {
    throw uiResult.reason || coreResult.reason;
  }
  return {
    ui: { available: hasUIUpdate, current: uiLocalVersion, latest: hasUIUpdate ? uiUpdate.version : uiLocalVersion, updateObj: uiUpdate, error: uiResult.status === 'rejected' },
    // A missing core is actionable in the manual dialog, but isn't an update notification.
    core: { available: hasCoreUpdate, current: coreInfo.currentVersion || null, latest: coreInfo.stableVersion, minUiVersion: coreInfo.minUiVersion, status: coreInfo.status, error: coreInfo.status === 'unknown' || coreInfo.status === 'not_installed' },
    telegram,
    ...tunnels,
  };
}

export async function checkForUpdates(manual = false, useProxy = false, customProxy = null, promptOnFailure = true) {
  if (!window.__TAURI__ || isTelegramUpdating()) return;
  const checkUpdatesBtn = $('check-updates-btn');

  if (manual && checkUpdatesBtn) {
    checkUpdatesBtn.disabled = true;
    checkUpdatesBtn.innerHTML = `<span class="material-symbols-outlined text-base animate-spin">refresh</span>`;
  }

  try {
    // Manual checks join a background request and still show their detailed result.
    updateCheck ||= collectUpdateInfo(useProxy, customProxy).finally(() => { updateCheck = null; });
    const data = await updateCheck;
    latestUpdateData = data;
    if (manual) showDualUpdateModal(data, true);
    else await notifyUpdates(data, current => showDualUpdateModal(current, true));
  } catch (err) {
    console.warn(`Update check failed${useProxy ? ' with proxy' : ' directly'}:`, err);
    if (manual && promptOnFailure) {
      showProxyFallbackModal(
        err,
        () => checkForUpdates(true, true, null, false),
        (proxy) => checkForUpdates(true, true, proxy, false),
        () => checkForUpdates(true, false, null, true),
        false,
        'check',
      );
    } else if (manual) {
      throw err;
    }
  } finally {
    if (manual && checkUpdatesBtn) {
      checkUpdatesBtn.disabled = false;
      checkUpdatesBtn.innerHTML = `<span class="material-symbols-outlined text-base">update</span>`;
    }
  }
}

function initIPSetUpdateButton() {
  const ipsetUpdateBtn = $('ipset-update-btn');
  if (!ipsetUpdateBtn) return;
  ipsetUpdateBtn.addEventListener('click', async () => {
    const statusEl = $('ipset-update-status');
    statusEl.classList.remove('hidden');
    statusEl.textContent = t('updating');
    statusEl.classList.remove('text-error-dim');
    statusEl.classList.add('text-secondary');
    ipsetUpdateBtn.disabled = true;
    try {
      const result = await invoke('update_ipset_list');
      statusEl.textContent = result.changed
        ? t('update_success', { count: result.count })
        : t('ipset_no_changes');
      statusEl.classList.remove('text-error-dim');
      statusEl.classList.add('text-secondary');
      if (result.changed) await Promise.all([pollFilters(), markRestartIfServiceRunning()]);
    } catch (err) {
      statusEl.textContent = `${t('error')}: ${err}`;
      statusEl.classList.remove('text-secondary');
      statusEl.classList.add('text-error-dim');
    } finally {
      ipsetUpdateBtn.disabled = false;
    }
  });
}

function initLegacyUpdateNowButton() {
  $('update-now')?.addEventListener('click', async () => {
    const statusEl = $('update-status');
    const updateNowBtn = $('update-now');
    statusEl.classList.remove('hidden');
    statusEl.className = 'mt-4 text-sm text-secondary';
    updateNowBtn.disabled = true;
    let unlisten;

    try {
      const progressContainer = $('update-status-container');
      const progressText = $('update-progress-text');
      const progressBar = $('update-progress-bar');
      if (progressContainer) {
        progressContainer.classList.remove('hidden');
        statusEl.textContent = t('downloading_installing');
      }

      unlisten = await listen('download-progress', (event) => {
        const pct = event.payload;
        if (progressBar) progressBar.style.width = pct + '%';
        if (progressText) progressText.textContent = pct + '%';
        if (statusEl && pct >= 90) statusEl.textContent = t('extracting_installing');
      });

      await invoke('download_and_install_update', { useProxy: false, customProxy: null });
      if (progressBar) progressBar.style.width = '100%';
      if (progressText) progressText.textContent = '100%';
      statusEl.className = 'text-xs text-secondary font-mono mb-3 text-center';

      statusEl.textContent = t('core_update_complete_title');
      await Promise.all([pollStatus(), pollFilters(), pollFakes(), refreshCoreVersion()]);

      updateNowBtn.textContent = t('done');
      updateNowBtn.disabled = false;
      updateNowBtn.onclick = () => location.reload();
    } catch (err) {
      const requirement = coreUiRequirementError(err);
      statusEl.textContent = requirement || `${t('error')}: ${err}`;
      statusEl.className = 'mt-4 text-sm text-error-dim';
      updateNowBtn.disabled = false;
      if (requirement) return;

      showProxyFallbackModal(err, 
        () => downloadAndInstallCoreUpdate(true),
        (proxy) => downloadAndInstallCoreUpdate(true, proxy),
        () => downloadAndInstallCoreUpdate(false)
      );
    } finally {
      unlisten?.();
    }
  });
}

async function refreshRollbackState() {
  const current = $('core-current-install-version');
  const previous = $('core-previous-install-version');
  const previousRow = $('core-previous-version-row');
  const button = $('core-rollback-btn');
  if (!current || !previous || !button) return;
  try {
    const installation = await invoke('get_core_installation_state');
    current.textContent = installation.currentVersion || '—';
    previous.textContent = installation.previousVersion || '—';
    previousRow?.classList.remove('hidden');
    button.classList.remove('hidden');
    button.disabled = !installation.rollbackAvailable;
    if (installation.rollbackAvailable && installation.previousVersion) {
      button.textContent = t('core_rollback_button', { version: installation.previousVersion });
    } else {
      button.textContent = t('core_rollback_unavailable');
    }
  } catch (err) {
    console.error('Cannot read core installation state:', err);
    button.disabled = true;
    button.textContent = t('core_rollback_unavailable');
  }
}

function initCoreRollback() {
  const button = $('core-rollback-btn');
  onLangChange(refreshRollbackState);
  button?.addEventListener('click', async () => {
    const version = $('core-previous-install-version')?.textContent || '';
    const confirmed = await showConfirm(t('core_rollback_confirm', { version }), t('core_rollback_title'));
    if (!confirmed) return;
    button.disabled = true;
    let restartOverlayVisible = false;
    try {
      const status = await invoke('get_zapret_status');
      if (status.running) {
        restartOverlayVisible = true;
        beginRestart(t('core_rollback_restarting'));
      }
      await invoke('rollback_core_update');
      if (restartOverlayVisible) endRestart();
      restartOverlayVisible = false;
      await refreshRollbackState();
      await refreshCoreVersion();
      await Promise.all([loadStrategies().then(() => pollStatus()), pollFilters(), pollFakes()]);
      await showAlert(t('core_rollback_success'), t('core_rollback_title'));
    } catch (err) {
      if (restartOverlayVisible) endRestart();
      await showAlert(`${t('core_rollback_title')}: ${err}`, t('core_rollback_title'));
      await refreshRollbackState();
    }
  });
  refreshRollbackState();
}

export function initUpdates() {
  if (updatesInitialized) return;
  updatesInitialized = true;
  initTunnelUpdatePreferences();
  const openRequested = async () => {
    if (await invoke('take_update_open_request')) {
      if (latestUpdateData) showDualUpdateModal(latestUpdateData, true);
      else await checkForUpdates(true);
    }
  };
  listen('open-updates', openRequested).catch(console.error);
  window.addEventListener('focus', () => openRequested().catch(console.error));
  openRequested().catch(console.error);
  const checkUpdatesBtn = $('check-updates-btn');
  if (checkUpdatesBtn) checkUpdatesBtn.addEventListener('click', () => checkForUpdates(true));
  setTimeout(() => checkForUpdates(false), 3000);
  setInterval(() => checkForUpdates(false), 6 * 60 * 60 * 1000);

  initIPSetUpdateButton();
  initLegacyUpdateNowButton();
  initCoreRollback();
}
