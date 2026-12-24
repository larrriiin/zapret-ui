# Landing page assets

- `app-screenshot.png`: a copy of the current generated home screenshot (2200 × 1960). Run `npm run screenshots` to refresh it together with `screenshots/` and `docs/screenshots/`. The generator captures the current UI using demonstration data, without reading personal settings or changing system connections.
- `icon.png`: the logo used in the site header and footer and as the favicon. It is a copy of `src-tauri/icons/128x128.png`, which also supplies the GitHub README logo.
- `inter-400.ttf` and `inter-700.ttf`: copied from `src/assets/fonts/` to keep the website typography consistent with the application and avoid external font requests.

The `docs/` site is static and self-contained. Publish the directory as-is without the Tauri/Vite build.

## Landing page

- `demo/*.webp` contains the site's 1650 × 1470 previews. Refresh these separately from the README images. Capture with the repository's `scripts/generate-screenshots.mjs` fixture at 1100 × 980 and 2× density, then resize the PNGs to 75% and encode as WebP at quality 94. To capture `updates.webp`, open the Home screen in the same fixture, click `#check-updates-btn` and wait for `#update-modal`. The current previews show version 26.12.4 with demonstration data.
- After refreshing the previews, check the selected details in the Telegram and automation chapters. The `crops` coordinates in `docs/landing.js` use the logical 1100 × 980 window.
- The four featured screenshots load with the interactive tour. Additional previews are loaded on demand in the gallery. The signal paths are inline SVG in `index.html`.
- The WOFF2 files are local Inter subsets generated from Inter 400, 500 and 700 in `src/assets/fonts/`. Include Cyrillic, Latin, punctuation and symbols when refreshing them.

To refresh the logo across the app, installer, and site, replace the transparent source at `src-tauri/app-icon.png` and run these commands from the repository root in PowerShell:

```powershell
npm run tauri -- icon src-tauri/app-icon.png
npm run installer:assets
Copy-Item src-tauri/icons/128x128.png docs/assets/icon.png
```
