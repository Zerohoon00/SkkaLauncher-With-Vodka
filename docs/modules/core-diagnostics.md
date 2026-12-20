# Module: Core UI, Diagnostics, Saves/Cache & KBM (`core-diagnostics`)

Scope: App shell/tray/theme/paths, Pre-Flight Strip, Command Palette, accessible stackable toasts, diagnostics/auto-fix/safe mode, shader cache, save snapshots, PC check, KBM keybindings.

## Files
- `src-tauri/build.rs`: `/DEPENDENTLOADFLAG:0x800` on Windows MSVC (`slvk-launcher`)
- `src-tauri/src/main.rs`: `SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32)` first in `main()`, BOM-safe `get_game_dir`/`set_game_dir`, emits `slvk-close-requested` when `close_behavior == "ask"`, `run_pc_check(vodka_dir)`, `get_vram_observed`, tray, thin `#[tauri::command]` wrappers
- `src/main.ts`: UI shell, SVG sidebar (`Ctrl+1..7`), `#home-preflight-strip`, stackable `#toast-region` (max 3, error 6s, Undo action), launch in-flight lock + `autoMinimize`, `slvk-close-requested` listener, overflow auto-close, `dispatchTabRefresh` fixes, dead ref cleanup
- `src/command_palette.ts`: native `<dialog closedby="any">` (JS light-dismiss fallback) fuzzy search across 17 routes, 7 actions, 126 `GFX_META` keys; `Ctrl+K`, `Ctrl+1..7`, `Ctrl+F`, `/`, `Ctrl+S`
- `index.html` / `src/style.css`: preserves all 341 original DOM IDs (367 total), Light/Dark semantic tokens, 4-step radius, Container Queries (`@container main`), `prefers-reduced-motion`, `forced-colors`, `:focus-visible`
- `src/slvk_features.ts`: `setupSlvkFeatures` (diagnostics, cache, snapshots UI)
- `src/kbm_ui.ts` / `src-tauri/src/kbm.rs`: KBM bindings UI & flat official PascalCase `bindings.ini` (`Enabled = 1/0`)
- `src-tauri/src/pc_check.rs`: CPU compat, PC specs, system check & `pc_fix`
- `src-tauri/src/slvk_tools.rs`: anonymized diag ZIP (`%USERNAME%` masked), crash detect, cache/snapshots/safe mode
- `src-tauri/src/extras.rs`: BOM-safe `read_skuza_config_value` / launch JSON R/W, launcher prefs, save export/import

## Tauri Commands (`main.rs`)
- App/Paths: `get_status`, `set_vodka_dir`, `get_game_dir`, `set_game_dir`, `set_data_dir`, `reset_data_dir`, `get_launcher_prefs`, `save_launcher_prefs`, `open_folder`, `open_url`, `hide_to_tray`, `exit_app`
- Diag/PC: `run_diagnostics`, `auto_fix_diagnostics`, `detect_crashes`, `create_diag_bundle`, `is_safe_mode_active`, `launch_safe_mode`, `restore_safe_mode`, `check_cpu_compat`, `run_pc_check`, `get_pc_specs`, `pc_fix`
- Cache/Saves: `get_default_cache_dir`, `get_cache_status`, `clear_cache`, `backup_cache`, `export_saves`, `import_saves`, `list_snapshots`, `update_snapshot_meta`, `delete_snapshot`
- KBM: `get_kbm_bindings`, `save_kbm_bindings`, `reset_kbm_bindings`, `export_kbm_bindings`, `import_kbm_bindings`
