# Module: Mods, Addons & MFG (`mods-addons`)

Scope: Unified `편하게 모드 설치` hub (8 built-in mods), GitHub/ZIP/7z auto-updater, conflict guard, Korean pack preservation, Vice-Kor-Sub 3.3.0 (+VISE), TrueKeys visual editor, per-mod realtime hotkeys, custom GitHub mods, MFG runtime.

## Files
- `src-tauri/src/addon_installer.rs`: core addon online install/update (`.zip`/`.7z`), `pub(crate) extract_7z_to_dir`, Menyoo `languages/ko-KR.json` preservation, OptiScaler `d3d12.dll`, MFG `.dll`->`.asi`
- `src-tauri/src/mod_registry.rs`: 8 built-in mods scanner (`.slvk_mod_registry.json`), conflict guard & auto-fix (duplicate ViceHook/Kerosene, TrueKeys↔KBM, Evail version, VISE)
- `src-tauri/src/mod_updater.rs`: GitHub Releases updater + local ZIP/7z inspector/installer, toggle/remove for all 8 built-in mods, embedded `assets/kerosene_ko.ini` + `install_mod_korean_pack` (Menyoo JSON & Kerosene JSON/INI -> `ko-KR.ini` + `zh-CN.ini`)
- `src-tauri/src/vice_kor_sub.rs`: Vice-Kor-Sub 3.3.0 installer, VISE 0.7.1+ auto-installer (copies `profiles/`, disables `vise-menu.asi`/`vise-mnk.asi`), `settings.ini` editor, `lyrics.tsv` import
- `src-tauri/src/mod_keybinds.rs`: TrueKeys (`assets/truekeys_default.ini` + `assets/truekeys_gall.ini`, visual option/line rebind APIs, `bindings.ini` sync) & full per-mod hotkey scanner/saver (Menyoo, Kerosene, OptiScaler, ReShade, Evail; ignores `auto`/unset in conflict detection)
- `src/slvk_overhaul.ts`: frontend controller for unified green/red mods hub, ZIP/7z uploader, Korean JSON buttons, Vice-Kor-Sub tab, TrueKeys visual editor, collapsible realtime hotkey accordions
- `src-tauri/src/mods.rs` / `mfg_config.rs` / `src/types.ts`: custom GitHub mods, MFG runtime config, shared TS types

## Key Tauri Commands (`main.rs`)
- Built-ins: `list_builtin_mods`, `check_mod_conflicts`, `auto_fix_mod_conflicts`, `check_all_builtin_updates`, `install_builtin_mod_online`, `inspect_mod_zip`, `install_mod_from_zip`, `toggle_kerosene`, `toggle_evail_speedometer`, `remove_builtin_mod`, `install_mod_korean_pack`, `launch_lucia_installer`
- Subtitles: `get_vice_kor_sub_status`, `ensure_vise_online`, `install_vice_kor_sub_zip`, `toggle_vice_kor_sub`, `restore_vice_kor_sub`, `import_vice_kor_sub_lyrics`, `get/save_vice_kor_sub_settings`
- Keybinds: `get_truekeys_config`, `apply_truekeys_default_preset`, `apply_truekeys_gall_preset`, `update_truekeys_option`, `rebind_truekeys_line`, `import_truekeys_ini`, `save_truekeys_raw`, `toggle_truekeys`, `get_all_mod_hotkeys`, `save_mod_hotkey`

## Notes
- Always preserve `menyooStuff/languages/ko-KR.json` + `menyooConfig.ini` and `mods/Kerosene/locales/ko-KR.ini` + `zh-CN.ini` + `settings.ini` across updates.
- Never overwrite `dxgi.dll` (Menyoo) when installing OptiScaler (`d3d12.dll`).
