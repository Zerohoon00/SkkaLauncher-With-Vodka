# Module: Graphics & `settings.ini` (`graphics`)

Scope: Compact 2-tier sticky graphics toolbar, VRAM-Fit telemetry card with 3 one-click GPU presets, sliders, shareable `.json` profiles vs legacy SLVK `.json` presets, save lock.

## Files
- `src/graphics.ts`: `setupGraphics` (TDZ-safe `vramFit`, [C1] full reset before overlay, [C9] skips `gfx-profile-*` auto-save, [M1] skips duplicate reload on `source==="profiles"`, [H3] syncs `#gfx-prepareMode` <-> `#home-shader-mode`, [M8] `data-is-default` toggle tracking, Undo preset apply)
- `src/vram_fit.ts`: `setupVramFit` (`get_pc_specs` + `get_vram_observed`), DXGI `medianBudgetMb` or GPU-parsed budget, additive estimator, `#gfx-cardBudget-hint`, 3 one-click presets (`rtx8-dlss5` Pareto recommended, `quality-12gb`, `vram-saver`)
- `src/profiles_ui.ts`: shareable profiles bar (select, inline create/rename, delete, export/import)
- `src/gfx_meta.ts`: `GFX_META` incl. v0.8.1 HDR 4, `neural_rendering`/`scale`, `frame_warp_reach`, `rain_fix`, `perf_alerts`, stick 4, `120`, `nis`
- `src/gfx_sliders.ts` / `src/gfx_labels.ts` / `src/gfx_categories.ts`: slider specs, KR labels, `EXP_CATEGORIES`
- `src/vodka_suite.ts`: Home quick settings ([C1] reset, [C4] `"default"` + `120` FPS, [C7] `vodkaDir ?? ""` to `run_pc_check`, [H8] `useMfgUnlocker !== false`, [M6] pause telemetry on `document.hidden`, [M9] `escHtml`)
- `src-tauri/src/settings_ini.rs`: parse/save/mtime, `[untested]` routing, `apply_profile_settings`
- `src-tauri/src/profiles.rs`: non-destructive profile map invariant [C2], `import_profile` active overwrite fix, `rename_profile` ghost-key cleanup, `"Default"` live export [H7]

## Tauri Commands (`main.rs`)
- Read/Save/VRAM: `get_vodka_graphics`, `save_vodka_graphics`, `get_settings_ini`, `save_settings_ini`, `get_settings_ini_mtime`, `reset_graphics_settings`, `get_vram_observed`
- Lock/Presets: `is_vodka_launcher_running`, `export_graphics_preset`, `import_graphics_preset`
- Profiles: `list_vodka_profiles`, `save_vodka_profile`, `switch_vodka_profile`, `rename_vodka_profile`, `delete_vodka_profile`, `export_vodka_profile`, `import_vodka_profile`

## Notes
- Save lock prevents editing `settings.ini` while `vodka-launcher.exe` is running.
- RTX 3070 8GB Pareto baseline: `series-s`, `cardBudget=6200`, `m-int8`, `Quality`, `draw_scale=80%`, `XeFG 2x`, `DLSS 5 Preset=26`, `reflex=off`.
