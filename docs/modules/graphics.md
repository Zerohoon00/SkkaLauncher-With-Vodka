# Module: Graphics & `settings.ini` (`graphics`)

Scope: 4-tab graphics UI (launcher, in-game `settings.ini`, experimental `[untested]`), sliders, presets, reset/revert, save lock.

## Files
- `src/graphics.ts` (991L): `setupGraphics`, `GraphicsController`, `IniOption`, `GraphicsPreset`
- `src/gfx_meta.ts` (704L): `GFX_META`, `GfxMeta` option metadata
- `src/gfx_sliders.ts` (160L): `SLIDER_SPECS`, `createSliderControl`, range validation/format/parse
- `src/gfx_labels.ts` (161L): `localizeChoice`, `localizeSelectOptions` (KR labels)
- `src/gfx_categories.ts` (137L): `EXP_CATEGORIES`, `ExpCategory`
- `src-tauri/src/settings_ini.rs` (487L): `settings.ini` parse/save/mtime & preset JSON I/O

## Tauri Commands (`main.rs`)
- Read/Save: `get_vodka_graphics`, `save_vodka_graphics`, `get_settings_ini`, `save_settings_ini`, `get_settings_ini_mtime`, `reset_graphics_settings`
- Lock/Presets: `is_vodka_launcher_running`, `export_graphics_preset`, `import_graphics_preset`

## Notes
- Save lock prevents editing `settings.ini` while `vodka-launcher.exe` is running.
- Adding an option touches `gfx_meta.ts` + `gfx_labels.ts` (+ `gfx_sliders.ts` if slider) + `index.html` (partial search).
