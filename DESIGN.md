# UI conventions

This is an operating desktop application. Keep controls consistent across sections. The existing home page is the visual reference; preserve its appearance when extracting shared patterns.

## Sources of truth

- Theme colors: `src/styles.css` (`@theme` and theme overrides).
- Shared controls and geometry tokens: `src/ui.css`, imported by `src/styles.css`. Change shared appearance there, then check all consumers.
- Fonts: locally bundled Inter (`font-headline` / `--font-headline`).
- Icons: bundled Material Symbols Outlined; decorative icons use `aria-hidden="true"`. After adding an icon name to HTML or JavaScript, regenerate the local WOFF2 with `python scripts/subset-material-symbols.py` (requires Python packages `fonttools` and `brotli`). Use `--check` to verify the generated file.
- Text: `src/i18n/ru.js` and `src/i18n/en.js`; use `data-i18n` or the translation helper.
- Feature styles own layout, spacing between components, and domain-specific state. Do not copy a visual skin into a feature selector or a long Tailwind class list.

## Shared controls

| Pattern | Classes | Notes |
| --- | --- | --- |
| Regular action | `ui-button` | Outlined action, shared 40px minimum height, focus, disabled and busy states |
| Main action | `ui-button ui-button-primary` | Save, apply, confirm |
| Accent action | `ui-button ui-button-accent` | Existing secondary-color actions |
| Destructive action | `ui-button ui-button-danger` | Destructive confirmation; do not use for ordinary cancellation |
| Tertiary action | `ui-button ui-button-tertiary` | Existing IP exclusion accent |
| Compact action | `ui-button ui-button-sm` | Dense toolbars and editors |
| Icon action | `ui-icon-button` | Accessible name required; optional `ui-icon-button-sm` or `ui-tone-danger` |
| Text/number/password input | `ui-field` | Width may be set by its parent layout |
| Textarea | `ui-field ui-field-multiline` | Optional `font-mono` for technical content |
| Search with leading icon | `ui-field ui-field-search` | Reserves room for the icon |
| Checkbox/radio | `ui-check` | Theme previews and invisible switch inputs retain their own wrappers |
| Switch | `ui-switch` | Native checkbox track uses `is-on`/`is-off`; button uses `data-enabled`; optional `ui-switch-sm` |
| Select | `ui-select-trigger`, `ui-select-popup`, `ui-select-option` | Shared skin; keep feature selection/search behavior; selected option uses `dropdown-option-selected` |
| Tab/filter | `ui-tab` | Active state via `aria-selected` or `aria-pressed` |
| Segmented choice | `ui-tab-group` containing `ui-tab` buttons | Equal-width options on one surface. Use `role="group"` with an accessible name and `aria-pressed` on each option. Reference: tunnel client switch on Home. |
| Page title | `ui-page-title` | Use on the localized `<h2>`. Reference: `src/components/sections/zapret-settings.html` |
| Tab content transition | `transitionTabContent` from `src/lib/tab-transition.js` | Fade out for 100ms, switch panels, fade in for 180ms; latest selection wins; instant with reduced motion |
| Panel | `ui-panel` | Add layout/padding utilities, e.g. `p-6`; shared frame and theme surface |
| Native dialog | `ui-dialog` | Shared popup surface and backdrop |
| Existing overlay dialog | `ui-dialog-surface` | Apply to the inner panel; preserve outer visibility, stacking and behavior |
| Overlay backdrop | `ui-overlay` | Apply to the existing outer overlay; keep its visibility and stacking classes |
| Progress bar | `ui-progress` | Keep the existing ID, value and accessible label |
| User list row | `ui-list-row` | Shared row treatment, with an icon action for deletion |
| Update component | `ui-update-row`, `ui-update-status` | The shared update window uses one panel per component. Use `data-available="true"` for the availability pill, and `ui-button ui-button-sm` with the applicable action variant. |

Geometry tokens: `--ui-radius-control`, `--ui-radius-panel`, `--ui-control-height`, `--ui-border`, `--ui-focus`, `--ui-duration`. Colors always resolve through the current theme; never bake a dark-theme color into a component.

Shared rules live in Tailwind's `components` layer so layout and state utilities such as `hidden`, `w-full`, and `flex-1` remain effective. Native `hidden` attributes must always hide their element, including buttons and switches.

Connection actions use `ui-button-connect` / `ui-button-status` in addition to the base button. They retain their prominent size and runtime state. The window titlebar, navigation rail, theme previews, charts, diagnostics reports, and onboarding window composition have distinct roles; share primitives inside them without forcing their layouts to match.

Home uses `updateConnectionMotion(card, button, state)` from `src/lib/connection-motion.js`. The two `ui-connection-frame` paths close only on confirmation. During disconnect the active border gives way to the animated paths, which retain the bottom 13% of the perimeter until the stop is confirmed. The button keeps its size, shape, accessible label and cancel action while an aria-hidden `ui-connection-indicator` replaces its visible contents. Respect reduced motion.

Home uses `ui-button ui-button-quiet` for the subtle outline on secondary connection actions. Both tunnel panels instantiate `#tunnel-actions` in `<div class="warp-secondary-actions" data-provider="warp"></div>` (or `wiresock`).

For the Cloudflare and WireSock status-check buttons, also use `ui-button-status-check` with a direct `query_stats` Material Symbol. Its 18px icon and hover motion stay identical when the provider changes.

Do not override shared height, radius, font or padding just because a control lives in WARP or Telegram. Add a named reusable variant if an actual density or semantic difference is necessary. Preserve IDs and behavior hooks when replacing visual classes.

The update window in `src/features/updates.js` is the row reference. Place the component name and versions on the left and the status and action on the right. A module with update checks turned off shows its installed version and the disabled status.

## Collapsible panels

Reference: `#advanced-settings` in `src/components/sections/home.html`.
Shared implementation: `.ui-disclosure*` in `src/ui.css`.
Consumers: home advanced settings, Telegram advanced settings and logs, WARP advanced settings.

```html
<details class="ui-disclosure glass-panel">
  <summary class="ui-disclosure-summary">
    <span class="ui-disclosure-heading">
      <span class="material-symbols-outlined" aria-hidden="true">tune</span>
      <span>
        <span class="ui-disclosure-title" data-i18n="advanced_settings"></span>
        <!-- Optional: a short, feature-specific description. -->
        <span class="ui-disclosure-description" data-i18n="advanced_settings_desc"></span>
      </span>
    </span>
    <span class="material-symbols-outlined ui-disclosure-chevron" aria-hidden="true">expand_more</span>
  </summary>
  <!-- Feature content; retain existing IDs and behavior. -->
</details>
```

The shared classes own the panel frame, header padding, typography, icon colors, hover, focus, and open arrow rotation. Descriptions are optional; use feature-specific text. Keep native `details`/`summary` keyboard interaction. Do not add `data-i18n` to the whole summary, because translation would replace its children.

Feature content may have its own layout. Compact disclosures inside a modal (for example, wizard help) have a different role and need not use a full settings panel.

Check closed and open states, keyboard toggling, theme variants, long translated labels, and the minimum supported window size after changes.

## Rule cards and action menus

Reference: `src/features/automations.js` and `src/features/automations-interactions.js`.
`ui-icon-tile` is a 48px decorative icon container using the current theme accent. Use a bundled Material Symbol with `aria-hidden="true"` inside it. Icon pickers use `ui-tab` buttons with an accessible name and `aria-pressed`.

Rule action menus reuse `ui-select-popup` and `ui-select-option` surfaces with menu/menuitem roles. An `ui-icon-button` trigger has `aria-haspopup="menu"`, `aria-expanded` and `aria-controls`. Support arrow keys, Home/End, Escape, outside clicks and dismissal on scrolling. Keep popup placement in behavior code.

The WireSock profile menu uses `ui-select-option-group` for a selectable row and its adjacent icon action. The selected background covers the whole row. Give the selection `role="menuitemradio"` and the delete action `role="menuitem"` with the profile name in its accessible label. Cap the scroll area to the space available above or below the trigger.

Reordering uses an `ui-icon-button` handle with pointer capture and Up/Down/Home/End keyboard alternatives. Persist only on drop, announce the new position in a live region, and restore the original order on Escape, pointer cancellation or save failure.

## Application identity

Use the ZAPRET UI name without a decorative brand symbol in the main application header and setup header. Combine the application identity and window controls in one header; there is no separate titlebar strip. The navigation rail begins with Home, without a logo or reserved logo space.

## Application shell

Reference: `#app-header` and `#app-sidebar` in `src/index.html`; shell layout is in `src/styles.css`. The unified header starts 8px from the top/left/right and is 64px high. It contains the application name/status, version/update controls, and the three window buttons in one row. Use `ui-icon-button` for window buttons and preserve their IDs. The transparent header and brand/status children are native drag regions; buttons are excluded. Do not add a header background or backdrop blur. The rail starts below the header at 84px, leaving a 12px gap, and ends 12px above the bottom. The rail and scrollable content share `--app-content-top` (84px). Content begins 80px from the left and is clipped below the header. Page wrappers have horizontal/bottom padding only, so their first block starts level with the rail, including the Zapret settings wrapper. Check all navigation entries and native button actions at 900×750.

The soft background accents live in a single fixed `.app-backdrop` under the isolated body. Keep the main scroll container and page roots transparent so the backdrop continues from the header into every page without an opaque seam. Individual cards retain their own surfaces. Text-only dialog dismissal uses `ui-button` in a right-aligned footer; `ui-icon-button` is reserved for an actual icon, never a translated Close label. References: `info-help.html`, `status.html`, and the WARP information dialog footer.

Zapret and WireSock status dialogs use the same report elements from `src/features/status-check.js`. Use a summary panel for the overall state, icon rows for individual fields, and a message panel while the status is loading.

The WARP settings and WireSock profile editor share `renderRuleList` in `src/features/warp-rule-list.js`. Use a `warp-rule-grid` list, `warp-rule-card` rows, and `ui-icon-button` details and removal actions. Both site lists open the same site entry dialog. The WireSock editor and profile generator mount `src/components/wiresock-rules.html` for their draft lists.

The plus icon beside the WireSock profile selector opens a `ui-dialog` with creation and import actions. The split-tunneling dialog uses a `ui-switch` to edit the global rules for connections started from ZAPRET UI. Saving the switch applies to the next connection.

Home connection cards keep only the provider switch, mode/profile, status and connection actions. Cloudflare startup and rule switches are in Cloudflare WARP settings; WireSock startup and split-tunneling switches are in the native connection settings dialog, opened by the same Settings action. The WireSock split-tunneling switch controls whether connections started from ZAPRET UI use split rules. Changing the switch or selecting another profile reconnects an active WireSock tunnel. If disconnected, the app applies the choice at the next connection. Keep the rule editor accessible while the switch is off so saved rules can be reviewed and edited.

At startup restore the saved main window geometry, clamped to an available monitor work area. Without saved geometry, center the main window within the work area of the monitor under the pointer. Measure Home after detecting the installed tunnel clients and loading local fonts. Fit the measured height with 24px of extra space, applying the monitor's DPI and the configured minimum size where it fits. Keep the same size as the user navigates. Overflow stays in the central scroll area.

The first-run setup opens at 880 × 740 logical pixels when the monitor has room. Keep the step indicator and footer in view while the current step scrolls independently. The indicator is an ordered list with `aria-current="step"` on the current item and a screen-reader status for each completed item. `src/features/setup-step-progress.js` reproduces [DesignBookmark Step Progress](https://designbookmark.com/motion#db-step-progress) with a spring-driven rail and markers. The wizard controls advancement. The indicator settles immediately with reduced motion.

The home page restores the WARP card from the last confirmed installation state. While the first status check is pending, its overlay shows the localized initialization message and its controls are inert. A successful check refreshes the saved installation state.

An active automation uses `ui-panel ui-panel-active`: the normal panel border becomes the semantic `--color-success` green, without changing its width, background or adding a glow. The active status remains screen-reader text, not a visible label. Disabled rules and disabled observation use the ordinary border.

Automation creation/editing uses the native `#auto-editor` dialog, with `ui-dialog ui-dialog-wide` (760px maximum width), not a disclosure in the page. Put validation errors inside the dialog. Pass the dialog as `createWarpDropdown().init(dialog)`'s popup host so options remain interactive in the native modal top layer; the default host for other consumers is body. Closing cancels the draft, preserves saved rules and restores focus to the initiating action.


## Optional administrator access

Reference: `src/components/modals/elevation.html` and `src/features/admin-check.js`.
Use a native `ui-dialog` with a reason, a cancel action and an explicit restart action. Focus starts on Cancel; Escape cancels unless a restart is in progress. Permission errors from user actions open the dialog; background rules use the non-modal `ui-panel` notice and never open UAC themselves. Restart returns to the current section; the user repeats the action after elevation.

For confirmed WireSock setup, the elevation handoff carries the selected profile. After approval, the app resumes the operation once and connects WireSock after Zapret starts successfully.

The background notice has an accessible `ui-icon-button ui-icon-button-sm` close action. Dismissing it suppresses the notice until the next application launch, including repeated background polls and events. Explicit user actions still show their permission dialog.

The administrator startup preference uses the shared `ui-switch` in Application behavior. Saving applies to future launches, including Windows autostart. Startup uses the standard Windows UAC prompt and continues in ordinary mode if elevation is declined.

## Tray context menu

Reference: `src/tray.html` and `src/tray.js`. The right-click tray menu is a separate, frameless `tray-menu` window; left click restores the application. Reuse `ui-select-popup` and `ui-select-option` with menu/menuitem roles, local Material Symbols and the shared theme module (including saved accents and system preference). Layout belongs in `src/features/tray.css`. Arrow keys, Home/End and Tab move focus; Escape and losing native focus dismiss the menu. The strategy list scrolls within the same window. Native placement clamps the window to the clicked monitor work area at its DPI scale.

Tray density uses the shared `ui-select-option-sm` variant (32px rows, 12px labels). The `ui-select-popup-window` variant removes the web border, radius and shadow because the native window owns its outer edge; never nest a rounded CSS frame inside an opaque native popup. Provider labels use `ui-status-dot` with `data-active="true"` for the semantic success green, otherwise semantic error red; show the dot in the provider action row, with status text only in its accessible name. Runtime booleans drive these indicators, never translated label parsing.

The tray menu initially focuses its menu container, without selecting a row. Arrow keys and Tab enter the action list. The strategy row displays the current/last strategy name with a trailing chevron and opens the strategy list; do not duplicate strategy or connection statuses in separate summary rows.


## Strategy test reports

Reference: `src/components/modals/wizard.html` and `src/features/wizard.js`.
Each strategy uses the standard `ui-disclosure` summary (name, check counts, and state) and expands into a list of targets. Each target shows the original suite, endpoint, and individual protocol outcomes with text as well as color. HTTP status codes represent received responses; missing checks and TCP connection failures are distinct. Target layout lives in `src/features/strategy-test-report.css`. The custom target editor uses a native `ui-dialog`, a multiline `ui-field`, the TXT import action and the ordinary Cancel/Save actions. Reports keep the ten latest runs (core version and optional selected strategy), expand the best result by default, and use shared search/select fields for target filtering. Export always includes the full report.


## Appearance and user themes

Reference: `src/components/sections/settings.html`, `src/features/theme.js` and `src/features/theme-palette.js`. Built-in themes retain their primary accent swatches and a separately saved secondary accent color. The Windows choice follows native Windows UISettings colors (including accent shades) and generates neutral panel elevations from the system background. Named themes can customize the primary and secondary accents, background, panel and text; the app derives related tokens and independent button foregrounds. Semantic success, warning and error remain separate from branding accents. Appearance preferences and named themes are persisted together in the versioned `appearance.json` in the native application data directory; WebView storage is an optional cache and a migration source. Individual themes use versioned JSON import/export through native file dialogs. Theme editing uses a native `ui-dialog`, shared fields/actions, a compact preview and contrast feedback; cancellation does not apply the draft. The same theme module applies to onboarding and the tray.

Application preferences (language, favorites, strategy notes, close behavior and update switches) are persisted in the native application data directory; legacy WebView values are migrated. Backups include appearance, UI preferences and custom test targets in addition to the original lists.
