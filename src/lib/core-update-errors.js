import { t } from './i18n.js';

export function coreUiRequirementMessage(version) {
  return t('core_update_requires_ui_desc', { version });
}

export function coreUiRequirementError(error) {
  const match = /^core_requires_ui_update:(\d+\.\d+\.\d+)$/.exec(error?.message ?? String(error));
  return match ? coreUiRequirementMessage(match[1]) : null;
}
