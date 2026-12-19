export const COLOR_FIELDS = ['primary', 'secondary', 'background', 'panel', 'text'];
export const isHex = value => typeof value === 'string' && /^#[0-9a-f]{6}$/i.test(value);

function rgb(hex) { return [1, 3, 5].map(i => parseInt(hex.slice(i, i + 2), 16)); }
export function mix(a, b, amount) {
  const other = rgb(b);
  return '#' + rgb(a).map((value, i) => Math.round(value * (1 - amount) + other[i] * amount).toString(16).padStart(2, '0')).join('');
}
export function luminance(hex) {
  return rgb(hex).map(v => v / 255).map(v => v <= .04045 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4)
    .reduce((sum, v, i) => sum + v * [.2126, .7152, .0722][i], 0);
}
export function contrast(a, b) {
  const x = luminance(a), y = luminance(b);
  return (Math.max(x, y) + .05) / (Math.min(x, y) + .05);
}
export function ink(color) { return contrast(color, '#000000') >= contrast(color, '#ffffff') ? '#000000' : '#ffffff'; }

export function validateTheme(value) {
  if (!value || typeof value.name !== 'string' || value.name.trim().length < 1 || value.name.trim().length > 64 ||
      !COLOR_FIELDS.every(key => isHex(value.colors?.[key]))) throw new Error('theme_file_invalid');
  return { name: value.name.trim(), colors: Object.fromEntries(COLOR_FIELDS.map(key => [key, value.colors[key].toLowerCase()])) };
}
export function parseThemeFile(content) {
  let data;
  try { data = JSON.parse(content.replace(/^\uFEFF/, '')); } catch { throw new Error('theme_file_invalid'); }
  if (data?.format !== 'zapret-ui-theme' || data.version !== 1) throw new Error('theme_file_invalid');
  return validateTheme(data);
}
export function serializeTheme(theme) {
  return JSON.stringify({ format: 'zapret-ui-theme', version: 1, ...validateTheme(theme) }, null, 2);
}

export function customTokens(colors) {
  const { primary, secondary, background, panel, text } = colors;
  return {
    primary, 'primary-dim': mix(primary, ink(primary), .18), 'on-primary': ink(primary),
    secondary, 'on-secondary': ink(secondary),
    background, surface: background, 'on-background': text, 'on-surface': text,
    'on-surface-variant': mix(text, panel, .25), 'outline-variant': mix(panel, text, .36),
    'surface-container-low': mix(background, panel, .65), 'surface-container-high': panel,
    'surface-container-highest': mix(panel, text, .08), popup: panel,
    sidebar: mix(background, panel, .65), log: mix(background, panel, .4),
  };
}
export function windowsColors(palette) {
  if (!palette || !['background','foreground','accent','light1','light2','light3','dark1','dark2','dark3'].every(k => isHex(palette[k]))) return null;
  const dark = luminance(palette.background) < .5;
  const panel = mix(palette.background, palette.foreground, dark ? .12 : .05);
  const candidates = [palette.accent, ...(dark ? [palette.light1, palette.light2, palette.light3] : [palette.dark1, palette.dark2, palette.dark3])];
  // Prefer the actual system accent, using another native shade if its text contrast is too low.
  const readable = candidates.filter(c => contrast(c, panel) >= 4.5);
  const primary = readable[0] || candidates.at(-1);
  const secondary = readable.find(c => c !== primary) || primary;
  return { primary, secondary, background: palette.background, panel, text: palette.foreground };
}
