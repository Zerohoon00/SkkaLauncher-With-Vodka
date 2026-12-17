# Module: Core UI, Diagnostics, Saves/Cache & KBM (`core-diagnostics`)

Scope: App shell/tray/theme/paths, diagnostics/auto-fix/safe mode, shader cache, save snapshots, PC check, KBM keybindings.

## Files
- `src-tauri/src/main.rs` (2823L): Tauri bootstrap, tray, all `#[tauri::command]` registrations (partial read only)
- `src/main.ts` (1437L): UI shell, tabs/sidebar/theme/titlebar, controller wiring
- `index.html` (91KB) / `src/style.css`: single-page markup & theme styles (partial read only)
- `src/slvk_features.ts` (393L): `setupSlvkFeatures` (diagnostics, cache, snapshots UI)
- `src/kbm_ui.ts` (719L) / `src-tauri/src/kbm.rs` (446L): KBM bindings UI & R/W/reset/import/export
- `src-tauri/src/pc_check.rs` (906L): CPU compat, PC specs, system check & `pc_fix`
- `src-tauri/src/slvk_tools.rs` (657L): anonymized diag ZIP (`%USERNAME%` masked), crash detect, cache/snapshots/safe mode
- `src-tauri/src/extras.rs` (492L): launcher prefs, save export/import, misc utils

## Tauri Commands (`main.rs`)
- App/Paths: `get_status`, `set_vodka_dir`, `get_game_dir`, `set_game_dir`, `set_data_dir`, `reset_data_dir`, `get_launcher_prefs`, `save_launcher_prefs`, `open_folder`, `open_url`, `hide_to_tray`, `exit_app`
- Diag/PC: `run_diagnostics`, `auto_fix_diagnostics`, `detect_crashes`, `create_diag_bundle`, `is_safe_mode_active`, `launch_safe_mode`, `restore_safe_mode`, `check_cpu_compat`, `run_pc_check`, `get_pc_specs`, `pc_fix`
- Cache/Saves: `get_default_cache_dir`, `get_cache_status`, `clear_cache`, `backup_cache`, `export_saves`, `import_saves`, `list_snapshots`, `update_snapshot_meta`, `delete_snapshot`
- KBM: `get_kbm_bindings`, `save_kbm_bindings`, `reset_kbm_bindings`, `export_kbm_bindings`, `import_kbm_bindings`
