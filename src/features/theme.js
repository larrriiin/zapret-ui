import { t, onLangChange } from '../lib/i18n.js';
import { invoke } from '../lib/core.js';
import { COLOR_FIELDS, isHex, ink, luminance, contrast, customTokens, windowsColors, validateTheme, parseThemeFile, serializeTheme } from './theme-palette.js';
import './theme-editor.css';

const STORAGE_KEY = 'zapret_theme';
const ACCENT_KEY = 'zapret_accents';
// Each palette pairs the accent with a darker shade and readable button text.
const PALETTES = {
  zapret: {
    violet: ['#ba9eff', '#8455ef', '#39008c'],
    cyan: ['#73dded', '#3594a4', '#09343c'],
    blue: ['#94baff', '#5b86cc', '#142c52'],
    mint: ['#87ddbd', '#469d80', '#133c30'],
    rose: ['#f6a4d0', '#bd7398', '#351425'],
    coral: ['#ffb09b', '#c77b67', '#38190f'],
  },
  graphite: {
    steel: ['#b8c7e0', '#8199bb', '#172334'],
    sage: ['#b1cbb0', '#7c9c7b', '#233523'],
    sand: ['#dec69f', '#ac8d5f', '#3c2e19'],
    lavender: ['#c8b8df', '#9983b7', '#30223f'],
    rose: ['#dda0c2', '#b9789b', '#341325'],
    coral: ['#e3ad9d', '#b47c6d', '#2f1b15'],
  },
  light: {
    violet: ['#6539b7', '#54299f', '#ffffff'],
    blue: ['#245bb5', '#19488f', '#ffffff'],
    teal: ['#086d60', '#075b51', '#ffffff'],
    plum: ['#873c79', '#6b2f60', '#ffffff'],
    rose: ['#a61d62', '#81234f', '#ffffff'],
    coral: ['#a74130', '#8d3527', '#ffffff'],
  },
};
const THEMES = ['zapret', 'graphite', 'light', 'system'];
const SECONDARY_KEY = 'zapret_secondary_accents';
const CUSTOM_KEY = 'zapret_custom_themes_v1';
const WINDOWS_KEY = 'zapret_windows_palette';
const systemScheme = window.matchMedia('(prefers-color-scheme: dark)');
const root = document.documentElement;
const $ = id => document.getElementById(id);
let preference = 'zapret';
let accents = {}, secondaryAccents = {}, customThemes = [];
let systemColors = null, systemWarning = false, systemPending = false, systemTimer = null;
let appliedTokens = [];
let editorId = null, deleteId = null;
let initialized = false;
let pendingSave = Promise.resolve();
let revision = 0;
let queuedSnapshot = null;
let saving = false;
let colorSaveTimer = null;

function read(key, fallback) {
  try { return JSON.parse(localStorage.getItem(key)) ?? fallback; } catch { return fallback; }
}
function write(key, value) { localStorage.setItem(key, JSON.stringify(value)); }
function selectedTheme() { return customThemes.find(theme => preference === `custom:${theme.id}`); }
function validPreference(value) { return THEMES.includes(value) || customThemes.some(theme => value === `custom:${theme.id}`); }
function selectedAccent(theme) { return accents[theme] || Object.keys(PALETTES[theme])[0]; }
function cachedPreferences() {
  let value;
  try { value = localStorage.getItem(STORAGE_KEY); } catch { /* Optional cache. */ }
  return { preference: value, accents: read(ACCENT_KEY, {}), secondaryAccents: read(SECONDARY_KEY, {}), customThemes: read(CUSTOM_KEY, []) };
}

function loadPreferences(data = cachedPreferences()) {
  const saved = data.accents;
  const secondary = data.secondaryAccents;
  accents = {}; secondaryAccents = {};
  for (const theme of Object.keys(PALETTES)) {
    const name = saved?.[theme] === 'amber' ? 'rose' : saved?.[theme];
    if (Object.hasOwn(PALETTES[theme], name)) accents[theme] = name;
    if (isHex(secondary?.[theme])) secondaryAccents[theme] = secondary[theme];
  }
  const stored = data.customThemes;
  const seen = new Set();
  customThemes = (Array.isArray(stored) ? stored : []).flatMap(theme => {
    try {
      if (typeof theme.id !== 'string' || seen.has(theme.id)) return [];
      const valid = validateTheme(theme);
      seen.add(theme.id);
      return [{ id: theme.id, ...valid }];
    } catch { return []; }
  });
  const cachedWindows = windowsColors(read(WINDOWS_KEY, null));
  if (cachedWindows) systemColors = cachedWindows;
  preference = validPreference(data.preference) ? data.preference : 'zapret';
}

function cachePreferences() {
  try {
    localStorage.setItem(STORAGE_KEY, preference);
    write(ACCENT_KEY, accents);
    write(SECONDARY_KEY, secondaryAccents);
    write(CUSTOM_KEY, customThemes);
  } catch { /* Native storage is authoritative; WebView cache is optional. */ }
}

function savePreferences() {
  if (colorSaveTimer !== null) { clearTimeout(colorSaveTimer); colorSaveTimer = null; }
  revision++;
  cachePreferences();
  if (!window.__TAURI__) return pendingSave;
  // Capture a complete snapshot and serialize writes so a rapid change cannot
  // be overwritten by an older IPC request completing later.
  queuedSnapshot = structuredClone({ version: 1, preference, accents, secondaryAccents, customThemes });
  if (!saving) {
    saving = true;
    pendingSave = (async () => {
      while (queuedSnapshot) {
        const preferences = queuedSnapshot; queuedSnapshot = null;
        try { await invoke('save_appearance_preferences', { preferences }); }
        catch (error) { console.error('Could not save appearance preferences:', error); status('theme_save_failed', true); }
      }
      saving = false;
    })();
  }
  return pendingSave;
}
export async function flushThemePreferences() {
  if (colorSaveTimer !== null) savePreferences();
  while (saving) await pendingSave;
}
function scheduleColorSave() {
  revision++;
  if (colorSaveTimer !== null) clearTimeout(colorSaveTimer);
  colorSaveTimer = setTimeout(savePreferences, 200);
}

function setPreference(value) {
  if (!validPreference(value)) return;
  preference = value;
  savePreferences();
  applyTheme();
  scheduleSystem();
}

function renderAccents(theme) {
  const container = $('accent-options');
  if (!container) return;
  if (container.dataset.theme !== theme) {
    container.replaceChildren();
    container.dataset.theme = theme;
    for (const [name, colors] of Object.entries(PALETTES[theme])) {
      const label = document.createElement('label');
      label.className = 'accent-choice';
      const radio = document.createElement('input');
      radio.type = 'radio';
      radio.name = 'accent-pref';
      radio.value = name;
      const swatch = document.createElement('span');
      swatch.className = 'accent-swatch';
      swatch.style.backgroundColor = colors[0];
      swatch.style.setProperty('--swatch-ink', ink(colors[0]));
      swatch.setAttribute('aria-hidden', 'true');
      const text = document.createElement('span');
      text.className = 'accent-label';
      text.dataset.i18n = `accent_${name}`;
      text.textContent = t(`accent_${name}`);
      label.append(radio, swatch, text);
      container.append(label);
      radio.addEventListener('change', () => {
        if (!radio.checked) return;
        accents[theme] = name;
        savePreferences();
        applyTheme();
      });
    }
  }
  container.querySelectorAll('input').forEach(input => { input.checked = input.value === selectedAccent(theme); });
}

function resolveBase(custom) {
  if (custom) return luminance(custom.colors.background) > .5 ? 'light' : 'graphite';
  if (preference === 'system') return systemColors
    ? (luminance(systemColors.background) > .5 ? 'light' : 'graphite')
    : (systemScheme.matches ? 'graphite' : 'light');
  return preference;
}

function applyTheme() {
  const custom = selectedTheme();
  const resolved = resolveBase(custom);
  root.dataset.theme = resolved;
  root.dataset.themePreference = custom ? 'custom' : preference;
  root.classList.toggle('dark', resolved !== 'light');
  root.style.colorScheme = resolved === 'light' ? 'light' : 'dark';
  for (const token of appliedTokens) root.style.removeProperty(`--color-${token}`);
  const accent = selectedAccent(resolved);
  const base = PALETTES[resolved][accent];
  const chosen = custom?.colors || (preference === 'system' ? systemColors : null);
  const tokens = chosen ? customTokens(chosen) : { primary: base[0], 'primary-dim': base[1], 'on-primary': base[2] };
  root.dataset.accent = chosen ? (custom ? 'custom' : 'system') : accent;
  if (!chosen && secondaryAccents[resolved]) {
    tokens.secondary = secondaryAccents[resolved];
    tokens['on-secondary'] = ink(tokens.secondary);
  }
  appliedTokens = Object.keys(tokens);
  for (const [token, value] of Object.entries(tokens)) root.style.setProperty(`--color-${token}`, value);

  const controls = $('builtin-accent-settings');
  if (controls) controls.hidden = Boolean(custom) || preference === 'system';
  const hint = document.querySelector('.theme-system-hint');
  if (hint) {
    hint.hidden = preference !== 'system';
    const key = systemWarning ? 'theme_system_unavailable' : 'theme_system_hint';
    hint.dataset.i18n = key; hint.textContent = t(key);
  }
  if (!custom && preference !== 'system') {
    renderAccents(resolved);
    const secondary = $('theme-secondary-color');
    if (secondary) {
      secondary.value = currentColors().secondary;
      $('theme-secondary-value').textContent = secondary.value.toUpperCase();
      $('theme-secondary-reset').disabled = !secondaryAccents[resolved];
    }
  }
  document.querySelectorAll('.theme-preview').forEach(preview => {
    const isSystem = preview.dataset.preview === 'system';
    const theme = isSystem ? (systemScheme.matches ? 'graphite' : 'light') : preview.dataset.preview;
    preview.style.setProperty('--preview-accent', isSystem && systemColors ? systemColors.primary : PALETTES[theme][selectedAccent(theme)][0]);
    const second = isSystem && systemColors ? systemColors.secondary : secondaryAccents[theme];
    if (second) preview.style.setProperty('--preview-secondary', second);
    else preview.style.removeProperty('--preview-secondary');
    if (isSystem && systemColors) {
      preview.style.background = systemColors.background;
      preview.style.setProperty('--preview-panel', systemColors.panel);
    }
  });
  document.querySelectorAll('input[name="theme-pref"]').forEach(input => { input.checked = input.value === preference; });
  renderCustomList();
  document.dispatchEvent(new CustomEvent('zapret:theme-changed'));
}

function currentColors() {
  const computed = getComputedStyle(root);
  const keys = { primary: 'primary', secondary: 'secondary', background: 'background', panel: 'surface-container-high', text: 'on-surface' };
  return Object.fromEntries(Object.entries(keys).map(([field, token]) => [field, computed.getPropertyValue(`--color-${token}`).trim()]));
}

async function refreshSystem() {
  if (preference !== 'system' || systemPending || document.hidden || !window.__TAURI__) return;
  systemPending = true;
  try {
    const raw = await invoke('get_windows_palette');
    const next = windowsColors(raw);
    if (!next) throw new Error('Invalid system palette');
    const changed = JSON.stringify(next) !== JSON.stringify(systemColors) || systemWarning;
    systemColors = next;
    systemWarning = false;
    try {
      if (JSON.stringify(read(WINDOWS_KEY, null)) !== JSON.stringify(raw)) write(WINDOWS_KEY, raw);
    } catch { /* Windows palette is also available in-memory. */ }
    if (changed && preference === 'system') applyTheme();
  } catch {
    if (!systemWarning) {
      systemWarning = true;
      if (preference === 'system') applyTheme();
    }
  } finally { systemPending = false; }
}

function scheduleSystem() {
  if (systemTimer !== null) { clearInterval(systemTimer); systemTimer = null; }
  if (preference === 'system') {
    refreshSystem();
    systemTimer = setInterval(refreshSystem, 5000);
  }
}

function status(key, error = false) {
  const el = $('theme-custom-status');
  if (!el) return;
  el.hidden = !key;
  el.textContent = key ? t(key) : '';
  el.classList.toggle('text-error-dim', error);
  el.classList.toggle('text-on-surface-variant', !error);
}
function makeAction(icon, key, action) {
  const button = document.createElement('button');
  button.type = 'button'; button.className = 'ui-icon-button ui-icon-button-sm';
  button.title = t(key); button.setAttribute('aria-label', t(key));
  const symbol = document.createElement('span');
  symbol.className = 'material-symbols-outlined'; symbol.setAttribute('aria-hidden', 'true'); symbol.textContent = icon;
  button.append(symbol);
  button.addEventListener('click', action);
  return button;
}
function renderCustomList(force = false) {
  const list = $('theme-custom-list');
  if (!list) return;
  const signature = JSON.stringify([customThemes, preference]);
  if (!force && list.dataset.signature === signature) return;
  list.dataset.signature = signature;
  const focused = document.activeElement?.dataset.themeId;
  list.replaceChildren();
  for (const theme of customThemes) {
    const row = document.createElement('div'); row.className = 'ui-list-row';
    const label = document.createElement('label'); label.className = 'theme-custom-choice';
    const radio = document.createElement('input');
    radio.className = 'ui-check'; radio.type = 'radio'; radio.name = 'theme-pref';
    radio.value = `custom:${theme.id}`; radio.dataset.themeId = theme.id; radio.checked = preference === radio.value;
    radio.addEventListener('change', () => { if (radio.checked) setPreference(radio.value); });
    const swatches = document.createElement('span'); swatches.className = 'theme-custom-swatches'; swatches.setAttribute('aria-hidden','true');
    for (const field of ['background', 'primary', 'secondary']) {
      const swatch = document.createElement('span'); swatch.style.background = theme.colors[field]; swatches.append(swatch);
    }
    const name = document.createElement('span'); name.className = 'theme-custom-name'; name.textContent = theme.name;
    label.append(radio, swatches, name);
    const actions = document.createElement('div'); actions.className = 'flex items-center gap-1';
    actions.append(
      makeAction('edit', 'theme_edit', () => openEditor(theme)),
      makeAction('download', 'theme_export', () => exportTheme(theme)),
      makeAction('delete', 'theme_delete', () => { deleteId = theme.id; $('theme-delete-name').textContent = theme.name; $('theme-delete-dialog').showModal(); $('theme-delete-cancel').focus(); }),
    );
    row.append(label, actions); list.append(row);
    if (focused === theme.id) radio.focus();
  }
}

function uniqueName(name) {
  const used = new Set(customThemes.map(theme => theme.name.toLocaleLowerCase()));
  if (!used.has(name.toLocaleLowerCase())) return name;
  for (let i = 2; ; i++) {
    const suffix = ` (${i})`;
    const candidate = name.slice(0, 64 - suffix.length) + suffix;
    if (!used.has(candidate.toLocaleLowerCase())) return candidate;
  }
}
function newId() { return globalThis.crypto?.randomUUID?.() || `${Date.now()}-${Math.random().toString(36).slice(2)}`; }

async function exportTheme(theme) {
  try {
    if (await invoke('export_theme_file', { content: serializeTheme(theme) })) status('theme_exported');
  } catch (error) { status('theme_file_error', true); }
}
async function importTheme() {
  try {
    const content = await invoke('import_theme_file');
    if (content == null) return;
    const valid = parseThemeFile(content);
    const theme = { id: newId(), ...valid, name: uniqueName(valid.name) };
    customThemes = [...customThemes, theme];
    setPreference(`custom:${theme.id}`); status('theme_imported');
  } catch (error) { status(String(error?.message || error) === 'theme_file_invalid' ? 'theme_file_invalid' : 'theme_file_error', true); }
}

function fieldLabel(key) { return t(`theme_${key}`); }
function editorColors() {
  return Object.fromEntries(COLOR_FIELDS.map(key => [key, $(`theme-hex-${key}`).value.trim()]));
}
function updateEditorPreview() {
  const colors = editorColors();
  for (const key of COLOR_FIELDS) $(`theme-hex-${key}`).setAttribute('aria-invalid', String(!isHex(colors[key])));
  const valid = COLOR_FIELDS.every(key => isHex(colors[key]));
  $('theme-editor-save').disabled = !valid;
  const warning = $('theme-editor-warning');
  warning.dataset.i18n = valid ? 'theme_contrast_warning' : 'theme_hex_invalid';
  warning.textContent = t(warning.dataset.i18n);
  if (!valid) { warning.hidden = false; return; }
  const preview = $('theme-editor-preview');
  for (const key of COLOR_FIELDS) preview.style.setProperty(`--draft-${key}`, colors[key]);
  preview.style.setProperty('--draft-on-primary', ink(colors.primary));
  preview.style.setProperty('--draft-on-secondary', ink(colors.secondary));
  warning.hidden = [colors.text, colors.primary, colors.secondary]
    .every(color => contrast(color, colors.panel) >= 4.5 && contrast(color, colors.background) >= 4.5);
}
function createEditorFields() {
  const host = $('theme-editor-colors');
  for (const key of COLOR_FIELDS) {
    const field = document.createElement('div'); field.className = 'theme-editor-color';
    const label = document.createElement('label'); label.className = 'text-sm font-bold'; label.htmlFor = `theme-hex-${key}`;
    label.dataset.i18n = `theme_${key}`; label.textContent = fieldLabel(key);
    const controls = document.createElement('div');
    const color = document.createElement('input'); color.type = 'color'; color.className = 'ui-field theme-color-swatch'; color.id = `theme-color-${key}`; color.setAttribute('aria-label', fieldLabel(key)); color.dataset.i18n = `theme_${key}`; color.dataset.i18nAttr = 'aria-label';
    const hex = document.createElement('input'); hex.type = 'text'; hex.id = `theme-hex-${key}`; hex.className = 'ui-field theme-editor-hex'; hex.maxLength = 7; hex.spellcheck = false;
    color.addEventListener('input', () => { hex.value = color.value; updateEditorPreview(); });
    hex.addEventListener('input', () => { if (isHex(hex.value)) color.value = hex.value; updateEditorPreview(); });
    controls.append(color, hex); field.append(label, controls); host.append(field);
  }
}
function openEditor(theme) {
  editorId = theme?.id || null;
  const colors = theme?.colors || currentColors();
  const title = $('theme-editor-title');
  title.dataset.i18n = theme ? 'theme_edit' : 'theme_create';
  title.textContent = t(title.dataset.i18n);
  $('theme-name').value = theme?.name || '';
  for (const key of COLOR_FIELDS) {
    $(`theme-color-${key}`).value = colors[key];
    $(`theme-hex-${key}`).value = colors[key];
  }
  $('theme-editor-error').hidden = true;
  updateEditorPreview();
  $('theme-editor').showModal();
  $('theme-name').focus();
}
function saveEditor() {
  const error = $('theme-editor-error');
  try {
    const name = $('theme-name').value.trim();
    if (!name || name.length > 64) throw new Error('theme_name_required');
    if (customThemes.some(theme => theme.id !== editorId && theme.name.toLocaleLowerCase() === name.toLocaleLowerCase())) throw new Error('theme_name_duplicate');
    const theme = { id: editorId || newId(), ...validateTheme({ name, colors: editorColors() }) };
    const next = editorId ? customThemes.map(item => item.id === editorId ? theme : item) : [...customThemes, theme];
    customThemes = next;
    $('theme-editor').close();
    setPreference(`custom:${theme.id}`);
    status('theme_saved');
  } catch (e) { error.textContent = t(e.message); error.hidden = false; }
}
function initEditor() {
  if (!$('theme-editor')) return;
  createEditorFields();
  $('theme-create').addEventListener('click', () => openEditor(null));
  $('theme-import').addEventListener('click', importTheme);
  $('theme-editor-cancel').addEventListener('click', () => $('theme-editor').close());
  $('theme-editor-save').addEventListener('click', saveEditor);
  $('theme-delete-cancel').addEventListener('click', () => $('theme-delete-dialog').close());
  $('theme-delete-confirm').addEventListener('click', () => {
    customThemes = customThemes.filter(theme => theme.id !== deleteId);
    $('theme-delete-dialog').close();
    if (preference === `custom:${deleteId}`) setPreference('zapret');
    else { savePreferences(); applyTheme(); }
    $('theme-create').focus();
  });
  $('theme-secondary-color').addEventListener('input', event => {
    if (!Object.hasOwn(PALETTES, preference)) return;
    secondaryAccents[preference] = event.target.value;
    scheduleColorSave();
    applyTheme();
  });
  $('theme-secondary-color').addEventListener('change', () => { if (colorSaveTimer !== null) savePreferences(); });
  $('theme-secondary-reset').addEventListener('click', () => {
    delete secondaryAccents[preference];
    savePreferences();
    applyTheme();
  });
}

loadPreferences();
// Apply on module load, before startup checks or setup.
applyTheme();
scheduleSystem();
systemScheme.addEventListener('change', () => {
  if (preference === 'system') { applyTheme(); refreshSystem(); }
});
window.addEventListener('focus', refreshSystem);
document.addEventListener('visibilitychange', refreshSystem);
window.addEventListener('storage', event => {
  if (!window.__TAURI__ && [STORAGE_KEY, ACCENT_KEY, SECONDARY_KEY, CUSTOM_KEY, WINDOWS_KEY].includes(event.key)) syncThemeFromStorage();
});

export function initTheme() {
  applyTheme();
  if (initialized) return;
  initialized = true;
  initEditor();
  onLangChange(() => {
    document.querySelectorAll('#accent-options [data-i18n]').forEach(label => { label.textContent = t(label.dataset.i18n); });
    renderCustomList(true);
  });
  document.querySelectorAll('.theme-options input[name="theme-pref"]').forEach(input => {
    input.addEventListener('change', () => { if (input.checked) setPreference(input.value); });
  });
}

export async function syncThemeFromStorage({ migrateLegacy = true } = {}) {
  if (window.__TAURI__) {
    const started = revision;
    await flushThemePreferences();
    try {
      const saved = await invoke('load_appearance_preferences');
      if (started !== revision) return;
      if (saved?.version === 1) {
        loadPreferences(saved);
        if (migrateLegacy) cachePreferences();
      } else if (saved === null) {
        // First run after upgrading: migrate existing preferences, if any.
        const cached = cachedPreferences();
        loadPreferences(cached);
        if (migrateLegacy && (cached.preference || customThemes.length || Object.keys(accents).length || Object.keys(secondaryAccents).length)) await savePreferences();
      }
    } catch (error) {
      console.error('Could not load appearance preferences:', error);
      status('theme_load_failed', true);
    }
  } else loadPreferences();
  applyTheme();
  scheduleSystem();
}
