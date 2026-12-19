import { preferences } from '../lib/preferences.js';
import { $ } from '../lib/core.js';
import { t } from '../lib/i18n.js';

const CLIENTS = {
  warp: {
    name: 'updates_component_warp',
    releases: 'https://developers.cloudflare.com/cloudflare-one/team-and-resources/devices/cloudflare-one-client/download/#windows',
  },
  wiresock: {
    name: 'updates_component_wiresock',
    releases: 'https://wiresock.net/wiresock-secure-connect/download-wiresock-vpn-client/',
  },
};

const STATUS_LABELS = {
  update_available: 'update_available_short',
  up_to_date: 'up_to_date',
  ahead: 'updates_ahead_of_stable',
  unknown: 'tg_update_check_failed',
  disabled: 'updates_check_disabled',
};

const preferenceKey = client => `zapret.updateChecks.${client}`;

function checksEnabled(client) {
  try { return preferences.getItem(preferenceKey(client)) !== 'false'; }
  catch { return true; }
}

export function getTunnelUpdateOptions() {
  return { checkWarp: checksEnabled('warp'), checkWiresock: checksEnabled('wiresock') };
}

export function applyTunnelUpdatePreferences(tunnels) {
  return Object.fromEntries(Object.keys(CLIENTS).map(key => {
    const info = tunnels?.[key];
    if (!info || checksEnabled(key)) return [key, info];
    return [key, { ...info, available: false, latest: null, status: null }];
  }));
}

export function initTunnelUpdatePreferences() {
  for (const key of Object.keys(CLIENTS)) {
    const button = $(`${key}-settings-updates`);
    if (!button) continue;
    const render = () => {
      button.dataset.enabled = String(checksEnabled(key));
      button.setAttribute('aria-checked', button.dataset.enabled);
    };
    button.addEventListener('click', () => {
      try { preferences.setItem(preferenceKey(key), String(!checksEnabled(key))); }
      catch { /* Leave the switch at the saved value if storage is unavailable. */ }
      render();
    });
    render();
  }
}

export function mountTunnelUpdates(container, tunnels) {
  const reports = applyTunnelUpdatePreferences(tunnels);
  for (const [key, client] of Object.entries(CLIENTS)) {
    const info = reports[key];
    if (!info) continue;

    const row = document.createElement('section');
    const name = info.pro ? t('updates_component_wiresock_pro') : t(client.name);
    row.className = 'ui-update-row flex items-center justify-between gap-3';
    row.dataset.updateClient = key;
    row.setAttribute('aria-label', name);
    row.innerHTML = `
      <div class="flex min-w-0 flex-col items-start text-left">
        <h4 class="text-[10px] font-bold text-primary/70 uppercase tracking-wider mb-1"></h4>
        <div class="flex flex-wrap items-center gap-2">
          <span data-current class="text-sm font-bold text-on-surface"></span>
          <span data-candidate class="contents" hidden>
            <span class="material-symbols-outlined text-xs text-on-surface-variant/40" aria-hidden="true">arrow_forward</span>
            <span data-latest class="text-sm font-bold text-primary"></span>
          </span>
        </div>
      </div>
      <div class="flex shrink-0 flex-col items-end gap-3 text-right">
        <span data-status class="ui-update-status"></span>
        <a class="ui-button ui-button-primary ui-button-sm" target="_blank" rel="noopener noreferrer" hidden></a>
      </div>
    `;
    row.querySelector('h4').textContent = name;
    row.querySelector('[data-current]').textContent = info.current ? `v${info.current}` : t('updates_version_unknown');
    const status = row.querySelector('[data-status]');
    status.textContent = t(STATUS_LABELS[info.status ?? 'disabled'] ?? 'tg_update_check_failed');
    status.dataset.available = String(info.available);
    if (info.available) {
      row.querySelector('[data-candidate]').hidden = false;
      row.querySelector('[data-latest]').textContent = `v${info.latest}`;
      const link = row.querySelector('a');
      link.href = info.pro ? 'https://wiresock.net/wiresock-secure-connect/pro' : client.releases;
      link.textContent = t(info.pro ? 'updates_vendor_site' : 'updates_vendor_download');
      link.hidden = false;
    }
    container.append(row);
  }
}
