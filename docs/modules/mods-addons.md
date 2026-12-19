# Module: Mods, Addons & MFG (`mods-addons`)

Scope: Unified `편하게 모드 설치` hub (8 built-in mods), GitHub/ZIP/7z auto-updater, conflict guard, embedded Korean packs, Vice-Kor-Sub 3.3.0 (+VISE), TrueKeys game-dir CLI + visual editor, per-mod realtime hotkeys, custom GitHub mods, MFG runtime.

## Files
- `src-tauri/src/addon_installer.rs`: core addon online install/update (`.zip`/`.7z`), `pub(crate) extract_7z_to_dir`, Menyoo `languages/ko-KR.json` preservation, OptiScaler `d3d12.dll`, MFG `.dll`->`.asi`
- `src-tauri/src/mod_registry.rs`: 8 built-in mods scanner (`.slvk_mod_registry.json`), `resolve_game_dir`, TrueKeys game-dir proxy detection, `ensure_truekeys_vodka_on`, multi-path `bindings.ini` sync, conflict guard & auto-fix
- `src-tauri/src/mod_updater.rs`: GitHub Releases updater + local ZIP/7z installer (incl. Lucia `.7z` + MOTW unblock + `-Verb RunAs` elevated launch), embedded Kerosene/Menyoo Korean via `apply_embedded_korean_pack` & `install_mod_korean_pack`
- `src-tauri/src/vice_kor_sub.rs`: Vice-Kor-Sub 3.3.0 installer, VISE 0.7.1+ auto-installer (copies `profiles/`, disables `vise-menu.asi`/`vise-mnk.asi`), `settings.ini` editor, `lyrics.tsv` import
- `src-tauri/src/mod_keybinds.rs`: TrueKeys CLI install/uninstall (`truekeys.exe --install <game_dir> --vodka`) with `truekeys.ini.slvk_backup`, `game_dir/truekeys.ini` presets/visual editor, per-mod hotkey scanner/saver
- `src-tauri/src/mods.rs`: `EMBEDDED_MENYOO_KO_JSON`, `read/set_menyoo_ini_language` (`[ui] language`), `ensure_menyoo_korean`, custom GitHub mods
- `src/slvk_overhaul.ts`: frontend controller for unified mods hub, 1-click embedded Korean buttons, Vice-Kor-Sub tab, TrueKeys game-dir dashboard + visual editor, realtime hotkey accordions

## Key Tauri Commands (`main.rs`)
- Built-ins: `list_builtin_mods`, `check_mod_conflicts`, `auto_fix_mod_conflicts`, `check_all_builtin_updates`, `install_builtin_mod_online`, `inspect_mod_zip`, `install_mod_from_zip`, `toggle_kerosene`, `toggle_evail_speedometer`, `remove_builtin_mod`, `install_mod_korean_pack`, `apply_embedded_korean_pack`, `launch_lucia_installer`
- Subtitles: `get_vice_kor_sub_status`, `ensure_vise_online`, `install_vice_kor_sub_zip`, `toggle_vice_kor_sub`, `restore_vice_kor_sub`, `import_vice_kor_sub_lyrics`, `get/save_vice_kor_sub_settings`
- Keybinds: `get_truekeys_config`, `apply_truekeys_default_preset`, `apply_truekeys_gall_preset`, `update_truekeys_option`, `rebind_truekeys_line`, `import_truekeys_ini`, `save_truekeys_raw`, `toggle_truekeys`, `get_all_mod_hotkeys`, `save_mod_hotkey`

## Notes
- Always preserve `menyooStuff/languages/ko-KR.json` + `menyooConfig.ini` (`[ui] language = ko-KR`) and `mods/Kerosene/locales/ko-KR.ini` + `zh-CN.ini` + `settings.ini` across updates.
- Never overwrite `dxgi.dll` (Menyoo) when installing OptiScaler (`d3d12.dll`).
- TrueKeys never reads `vodka_dir/truekeys.ini`; always target `game_dir/truekeys.ini` with `vodka = on` and sync every existing `bindings.ini` (never pointing `bindings.ini` at `truekeys.ini`).
