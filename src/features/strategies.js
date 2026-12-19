import { preferences } from '../lib/preferences.js';
import { $, invoke } from '../lib/core.js';
import { t } from '../lib/i18n.js';
import { state } from '../lib/state.js';
import { beginRestart, endRestart } from '../lib/restart.js';
import { getStrategyNote, readStrategyNotes, saveStrategyNote, MAX_STRATEGY_NOTE_LENGTH } from './strategy-notes.js';

// Re-exported so other features (wizard, titlebar search, etc.) can refresh
// the list after mutating favourites, cached test results or strategy files.

let _strategyValue = '';
let _allStrategies = [];
const FAVORITES_KEY = 'zapret.favorites';
const LAST_STRATEGY_KEY = 'zapret.lastStrategy';
const MAX_CUSTOM_STRATEGY_SIZE = 256 * 1024;
let noteEditor = null;

// Injected by status.js to avoid a static import cycle. See setPollStatus.
let _pollStatus = null;
export function setPollStatus(fn) { _pollStatus = fn; }

export function readRememberedStrategy(storage) {
  try {
    const value = (storage || preferences)?.getItem(LAST_STRATEGY_KEY);
    return typeof value === 'string' && value.length > 0 ? value : '';
  } catch {
    return '';
  }
}

export function chooseStrategy(strategies, preferredStrategy = '', currentStrategy = '', rememberedStrategy = '') {
  for (const candidate of [preferredStrategy, currentStrategy, rememberedStrategy]) {
    if (candidate && strategies.includes(candidate)) return candidate;
  }
  return strategies.includes('general') ? 'general' : strategies[0] || '';
}

export function setStrategyValue(value, label) {
  const changed = _strategyValue !== value;
  _strategyValue = value;
  const lbl = $('strategy-label');
  if (lbl) {
    lbl.removeAttribute('data-i18n');
    lbl.textContent = label;
    lbl.classList.remove('text-on-surface/60');
    lbl.classList.add('text-on-surface');
  }
  const sel = $('strategy-select');
  if (sel) sel.value = value;
  if (changed && value) {
    try { preferences.setItem(LAST_STRATEGY_KEY, value); } catch { /* Session-only selection. */ }
    if (globalThis.window?.__TAURI__) {
      invoke('remember_strategy_selection', { strategy: value }).catch((error) => {
        console.warn('Could not synchronize the selected strategy:', error);
      });
    }
  }
}

export function getStrategyValue() {
  return _strategyValue;
}

export function closeStrategyDropdown() {
  noteEditor = null;
  const panel = $('strategy-options');
  const chevron = $('strategy-chevron');
  if (panel) panel.classList.add('hidden');
  if (chevron) chevron.style.transform = '';
}

export function initStrategyDropdown() {
  const trigger = $('strategy-trigger');
  const panel = $('strategy-options');
  const chevron = $('strategy-chevron');
  if (!trigger || !panel) return;

  trigger.addEventListener('click', (e) => {
    e.stopPropagation();
    const isOpen = !panel.classList.contains('hidden');
    if (isOpen) {
      closeStrategyDropdown();
    } else {
      const rect = trigger.getBoundingClientRect();
      panel.style.top = rect.bottom + 4 + 'px';
      panel.style.left = rect.left + 'px';
      panel.style.width = rect.width + 'px';
      panel.classList.remove('hidden');
      if (chevron) chevron.style.transform = 'rotate(180deg)';
    }
  });
  document.addEventListener('click', (e) => {
    if (!$('strategy-dropdown')?.contains(e.target)) closeStrategyDropdown();
  });

  const search = $('strategy-search');
  if (search) {
    search.addEventListener('input', () => renderStrategyList());
    trigger.addEventListener('click', () => {
      search.value = '';
      renderStrategyList();
    });
  }
}

function normConfigName(s) {
  return String(s || '')
    .replace(/\.bat$/i, '')
    .trim()
    .toLowerCase();
}

export function findCachedResult(configName) {
  const cached = state.cachedTestResults;
  if (!cached || !cached.results) return null;
  const target = normConfigName(configName);
  return cached.results.find((r) => normConfigName(r.config) === target) || null;
}

export function isCachedBest(configName) {
  const cached = state.cachedTestResults;
  if (!cached || !cached.best || cached.selected_strategy) return false;
  return normConfigName(cached.best) === normConfigName(configName);
}

export async function loadCachedTestResults() {
  try {
    state.cachedTestResults = await invoke('load_test_results');
  } catch (err) {
    state.cachedTestResults = null;
  }
  return state.cachedTestResults;
}

function getFavorites() {
  try {
    const raw = preferences.getItem(FAVORITES_KEY);
    if (!raw) return new Set();
    const arr = JSON.parse(raw);
    return new Set(Array.isArray(arr) ? arr : []);
  } catch {
    return new Set();
  }
}

function toggleFavorite(name) {
  const favs = getFavorites();
  if (favs.has(name)) favs.delete(name);
  else favs.add(name);
  try { preferences.setItem(FAVORITES_KEY, JSON.stringify([...favs])); } catch {}
  renderStrategyList();
}

function focusNoteButton(name) {
  const buttons = $('strategy-options-list')?.querySelectorAll('[data-note-strategy]') || [];
  [...buttons].find(button => button.dataset.noteStrategy === name)?.focus();
}

function createNoteEditor(name) {
  const form = document.createElement('form');
  form.className = 'strategy-note-editor';
  form.setAttribute('aria-label', `${t('strategy_note')}: ${name}`);
  form.addEventListener('click', event => event.stopPropagation());

  const input = document.createElement('input');
  input.type = 'text';
  input.className = 'ui-field strategy-note-input';
  input.maxLength = MAX_STRATEGY_NOTE_LENGTH;
  input.value = noteEditor.value;
  input.placeholder = t('strategy_note_placeholder');
  input.setAttribute('aria-label', `${t('strategy_note')}: ${name}`);
  input.setAttribute('aria-describedby', 'strategy-note-error');
  const counter = document.createElement('span');
  counter.className = 'strategy-note-counter';
  const updateCount = () => { counter.textContent = `${input.value.length}/${MAX_STRATEGY_NOTE_LENGTH}`; };
  updateCount();
  const error = document.createElement('p');
  error.id = 'strategy-note-error';
  error.className = 'strategy-note-error';
  error.setAttribute('role', 'alert');
  error.hidden = !noteEditor.error;
  error.textContent = noteEditor.error ? t('strategy_note_save_error') : '';
  input.addEventListener('input', () => {
    noteEditor.value = input.value;
    noteEditor.error = false;
    error.hidden = true;
    updateCount();
  });
  const finish = () => {
    noteEditor = null;
    renderStrategyList();
    focusNoteButton(name);
  };
  const persist = value => {
    try {
      saveStrategyNote(name, value);
      finish();
    } catch {
      noteEditor.error = true;
      error.hidden = false;
      error.textContent = t('strategy_note_save_error');
    }
  };
  form.addEventListener('submit', event => {
    event.preventDefault();
    event.stopPropagation();
    persist(input.value);
  });
  form.addEventListener('keydown', event => {
    if (event.key !== 'Escape') return;
    event.preventDefault();
    event.stopPropagation();
    finish();
  });
  const actions = document.createElement('div');
  actions.className = 'strategy-note-actions';
  if (getStrategyNote(name)) {
    const remove = document.createElement('button');
    remove.type = 'button';
    remove.className = 'ui-button ui-button-sm ui-tone-danger strategy-note-delete';
    remove.textContent = t('strategy_note_delete');
    remove.addEventListener('click', () => persist(''));
    actions.appendChild(remove);
  }
  const cancel = document.createElement('button');
  cancel.type = 'button';
  cancel.className = 'ui-button ui-button-sm';
  cancel.textContent = t('cancel');
  cancel.addEventListener('click', finish);
  const save = document.createElement('button');
  save.type = 'submit';
  save.className = 'ui-button ui-button-sm ui-button-primary strategy-note-save';
  save.textContent = t('save');
  actions.append(counter, cancel, save);
  form.append(input, actions, error);
  return form;
}

export function renderStrategyList() {
  const list = $('strategy-options-list');
  if (!list) return;
  const query = ($('strategy-search')?.value || '').trim().toLowerCase();
  const favs = getFavorites();
  const notes = readStrategyNotes();
  const current = getStrategyValue();

  list.innerHTML = '';

  const filter = (n) => !query || `${n} ${getStrategyNote(n, notes)}`.toLowerCase().includes(query);
  const favItems = _allStrategies.filter((n) => favs.has(n) && filter(n));
  const restItems = _allStrategies.filter((n) => !favs.has(n) && filter(n));

  if (favItems.length === 0 && restItems.length === 0) {
    const empty = document.createElement('div');
    empty.className = 'px-4 py-3 text-xs text-on-surface-variant/60 text-center';
    empty.textContent = t('no_results') || 'No results';
    list.appendChild(empty);
    return;
  }

  const renderGroup = (items, isFavGroup) => {
    if (items.length === 0) return;
    if (isFavGroup) {
      const hdr = document.createElement('div');
      hdr.className = 'px-4 pt-2 pb-1 text-[9px] font-bold uppercase tracking-widest text-primary/50';
      hdr.textContent = t('favorites') || 'Favorites';
      list.appendChild(hdr);
    } else if (favItems.length > 0) {
      const sep = document.createElement('div');
      sep.className = 'my-1 border-t border-outline-variant/10';
      list.appendChild(sep);
    }
    items.forEach((name) => {
      const cached = findCachedResult(name);
      const isBest = isCachedBest(name);
      const isSelected = name === current;
      const item = document.createElement('div');
      item.dataset.value = name;
      const baseCls = 'group strategy-option ui-select-option';
      item.className = baseCls + (isBest ? ' border-l-2 border-secondary' : '') + (isSelected ? ' dropdown-option-selected' : '');

      const icon = document.createElement('span');
      icon.className = 'material-symbols-outlined text-sm item-icon';
      icon.style.color = isSelected ? 'var(--color-secondary)' : '';
      icon.style.opacity = isSelected ? '1' : '0.3';
      icon.textContent = 'chevron_right';
      item.appendChild(icon);

      const copy = document.createElement('div');
      copy.className = 'strategy-option-copy';
      const label = document.createElement('span');
      label.className = 'block truncate';
      label.textContent = name;
      copy.appendChild(label);
      const note = getStrategyNote(name, notes);
      if (note) {
        const caption = document.createElement('span');
        caption.className = 'strategy-note-caption';
        caption.textContent = note;
        caption.title = note;
        copy.appendChild(caption);
      }
      item.appendChild(copy);

      if (cached) {
        const pingTxt = cached.avg_ping_ms > 0 ? `${cached.avg_ping_ms}${t('ms')}` : '—';
        const total = cached.http_ok + cached.http_error;
        const color = cached.status === 'success' ? 'text-secondary'
          : cached.status === 'partial' ? 'text-primary'
          : 'text-error-dim';
        const badge = document.createElement('span');
        badge.className = `text-[10px] ${color} font-mono`;
        badge.textContent = `${isBest ? '★ ' : ''}HTTP ${cached.http_ok}/${total} · ${pingTxt}`;
        item.appendChild(badge);
      }

      const noteButton = document.createElement('button');
      noteButton.type = 'button';
      noteButton.className = 'ui-icon-button ui-icon-button-sm strategy-note-button';
      noteButton.dataset.noteStrategy = name;
      noteButton.title = note ? t('strategy_note_edit') : t('strategy_note_add');
      noteButton.setAttribute('aria-label', `${noteButton.title}: ${name}`);
      noteButton.setAttribute('aria-expanded', String(noteEditor?.name === name));
      const noteIcon = document.createElement('span');
      noteIcon.className = 'material-symbols-outlined';
      noteIcon.setAttribute('aria-hidden', 'true');
      noteIcon.textContent = 'edit_note';
      noteButton.appendChild(noteIcon);
      noteButton.addEventListener('click', event => {
        event.stopPropagation();
        noteEditor = noteEditor?.name === name ? null : { name, value: note, error: false };
        renderStrategyList();
        const input = $('strategy-options-list')?.querySelector('.strategy-note-input');
        if (input) { input.focus(); input.select(); }
        else focusNoteButton(name);
      });
      item.appendChild(noteButton);

      const star = document.createElement('button');
      star.type = 'button';
      star.className = 'ui-icon-button ui-icon-button-sm strategy-note-button';
      star.setAttribute('title', t('toggle_favorite') || 'Toggle favorite');
      star.setAttribute('aria-label', `${t('toggle_favorite')}: ${name}`);
      star.setAttribute('aria-pressed', String(favs.has(name)));
      const starIcon = document.createElement('span');
      starIcon.className = 'material-symbols-outlined text-sm';
      starIcon.textContent = favs.has(name) ? 'star' : 'star_outline';
      starIcon.style.color = favs.has(name) ? 'var(--color-warning)' : '';
      star.appendChild(starIcon);
      star.addEventListener('click', (e) => {
        e.stopPropagation();
        toggleFavorite(name);
      });
      item.appendChild(star);
      if (noteEditor?.name === name) item.appendChild(createNoteEditor(name));

      item.addEventListener('click', () => {
        setStrategyValue(name, name);
        closeStrategyDropdown();
        renderStrategyList();

        invoke('get_zapret_status').then(async (status) => {
          if (status.running) {
            beginRestart(t('switching_strategy'));
            try {
              await invoke('start_zapret', { strategy: name, mode: status.mode || 'service' });
            } catch (err) {
              console.error('Strategy restart failed:', err);
            } finally {
              endRestart();
              // Re-polling is scheduled here so the header/hero reflect the
              // newly applied strategy without waiting for the next tick.
              if (_pollStatus) await _pollStatus();
              setTimeout(() => _pollStatus && _pollStatus(), 500);
            }
          }
        });
      });
      list.appendChild(item);
    });
  };

  renderGroup(favItems, true);
  renderGroup(restItems, false);
}

export async function loadStrategies(preferredStrategy = '') {
  const sel = $('strategy-select');
  const currentStrategy = getStrategyValue();
  const rememberedStrategy = readRememberedStrategy();
  try {
    const strategies = await invoke('get_strategies');
    _allStrategies = Array.isArray(strategies) ? strategies : [];
    if (sel) sel.innerHTML = '';

    if (_allStrategies.length === 0) {
      const label = $('strategy-label');
      if (label) label.textContent = t('no_strategies');
      const list = $('strategy-options-list');
      if (list) list.innerHTML = '';
      return;
    }

    _allStrategies.forEach((name) => {
      if (sel) {
        const opt = document.createElement('option');
        opt.value = name;
        opt.textContent = name;
        sel.appendChild(opt);
      }
    });

    const defaultName = chooseStrategy(
      _allStrategies,
      preferredStrategy,
      currentStrategy,
      rememberedStrategy,
    );
    setStrategyValue(defaultName, defaultName);
    renderStrategyList();
  } catch (err) {
    console.error('Error loading strategies:', err);
    const label = $('strategy-label');
    if (label) label.textContent = t('error') + ': ' + err;
  }
}

function setCustomStrategyImportStatus(kind, key, params = {}) {
  const status = $('custom-strategy-import-status');
  if (!status) return;
  status.dataset.messageKey = key;
  status.dataset.strategyName = params.name || '';
  status.dataset.messageDetails = '';
  status.textContent = t(key, params);
  status.className = `mt-3 text-xs leading-relaxed break-words ${kind === 'error' ? 'text-error-dim' : kind === 'success' ? 'text-secondary' : 'text-on-surface-variant/80'}`;
}

export function refreshCustomStrategyImportTranslation() {
  const status = $('custom-strategy-import-status');
  const key = status?.dataset.messageKey;
  if (!status || !key) return;
  const message = t(key, { name: status.dataset.strategyName || '' });
  const details = status.dataset.messageDetails || '';
  status.textContent = details ? `${message}: ${details}` : message;
}

function parseImportError(error) {
  const raw = String(error || 'strategy_import_error_unknown');
  const separator = raw.indexOf(':');
  const key = separator === -1 ? raw : raw.slice(0, separator);
  const translated = t(key);
  const details = separator === -1 ? '' : raw.slice(separator + 1).trim();
  if (translated === key) {
    return { key: 'strategy_import_error_unknown', details: '', message: t('strategy_import_error_unknown') };
  }
  return { key, details, message: details ? `${translated}: ${details}` : translated };
}

export function initCustomStrategyImport() {
  const button = $('custom-strategy-import-btn');
  const input = $('custom-strategy-file-input');
  const label = $('custom-strategy-import-label');
  if (!button || !input || !label) return;

  button.addEventListener('click', () => {
    if (!button.disabled) input.click();
  });

  input.addEventListener('change', async () => {
    const file = input.files?.[0];
    input.value = '';
    if (!file) return;
    if (!file.name.toLowerCase().endsWith('.bat')) {
      setCustomStrategyImportStatus('error', 'strategy_import_error_invalid_extension');
      return;
    }
    if (file.size === 0 || file.size > MAX_CUSTOM_STRATEGY_SIZE) {
      setCustomStrategyImportStatus('error', 'strategy_import_error_invalid_content');
      return;
    }

    button.disabled = true;
    button.setAttribute('aria-busy', 'true');
    label.textContent = t('custom_strategy_importing');
    setCustomStrategyImportStatus('info', 'custom_strategy_importing');
    try {
      const content = await file.text();
      const importedName = await invoke('import_custom_strategy', {
        fileName: file.name,
        content,
      });
      await loadStrategies(importedName);
      setCustomStrategyImportStatus('success', 'custom_strategy_import_success', { name: importedName });
    } catch (error) {
      const status = $('custom-strategy-import-status');
      if (status) {
        const localized = parseImportError(error);
        status.dataset.messageKey = localized.key;
        status.dataset.strategyName = '';
        status.dataset.messageDetails = localized.details;
        status.textContent = localized.message;
        status.className = 'mt-3 text-xs leading-relaxed break-words text-error-dim';
      }
    } finally {
      button.disabled = false;
      button.removeAttribute('aria-busy');
      label.textContent = t('custom_strategy_import_button');
    }
  });
}
