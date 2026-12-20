# Module: Mods, Addons & MFG (`mods-addons`)

Scope: Zero-external-setup `편하게 모드 설치` hub (8 built-in mods + live search + overflow menus), pure-Rust `.7z`/ZIP installer, WhiteHorse MOD STUDIO v1.1.0 on-demand 9-file downloader, Vice-Kor-Sub 3.3.0 (+VISE), TrueKeys v0.6.2, per-mod hotkeys, VODKA online install.

## Files
- `src-tauri/src/lucia.rs`: WhiteHorse MOD STUDIO v1.1.0 (`tools/WhitehorseStudio`, 9 files ~171 MB), pure-Rust HTML URL parser from `preview77.tistory.com/33`, `.part` Range resume, `DOWNLOAD_CANCEL`, `whitehorse-progress` events, PE `MZ` check, Zone.Identifier strip, `tools/orig_game_dir.txt` auto-migration, `import_whitehorse_studio_folder`, `launch_whitehorse_studio`, `activate_whitehorse_combo`, legacy `Mods/Lucia_*` guard
- `src-tauri/src/addon_installer.rs`: online install/update (`.zip`/`.7z`), `sevenz-rust` extractor, Menyoo `ko-KR.json` preserve, OptiScaler `d3d12.dll`, MFG `.dll`→`.asi`
- `src-tauri/src/mod_registry.rs`: 8 built-in mods scanner, conflict checks/auto-fix (`TRUEKEYS_*`, `WHITEHORSE_LEGACY_LUCIA_CONFLICT`), last-line `parse_bindings_enabled`, single `vodka = on`
- `src-tauri/src/mod_updater.rs`: GitHub Releases updater + ZIP/7z installer, Zone.Identifier strip, running-process guard
- `src-tauri/src/vice_kor_sub.rs`: Vice-Kor-Sub 3.3.0 + VISE 0.7.1+ auto-installer, `settings.ini`, `lyrics.tsv`
- `src-tauri/src/mod_keybinds.rs`: TrueKeys v0.6.2 `ensure_truekeys_binaries`, `run_truekeys_cli_install`, key normalization, `status_problems`, per-mod hotkeys
- `src-tauri/src/mods.rs`: `pub EMBEDDED_MENYOO_KO_JSON`, `menyooConfig.ini` language, custom GitHub mods
- `src/slvk_overhaul.ts` / `index.html`: WhiteHorse v1.1.0 UI (9/9 checklist, progress bar, combo switcher, [H16] fixed `finally` enable & removed hidden-tab click), [H13] Vice-Kor-Sub `Number.isFinite` + preserved `ambient`/`dialogue_language`, [H15] Korean IME `ev.code` `Key*`/`Digit*`, [M2] dropped dup KBM subtab listener, [M11] `#btn-tk-toggle` `finally`, `#mods-search-input`

## Key Tauri Commands (`main.rs`)
- WhiteHorse / Lucia: `get_lucia_status`, `download_whitehorse_studio`, `cancel_whitehorse_download`, `import_whitehorse_studio_folder`, `launch_whitehorse_studio`, `activate_whitehorse_combo`, `get_lucia_preview`, `install_lucia_combo`, `restore_lucia_stock`, `cleanup_unused_lucia_combos`, `remove_legacy_lucia_mods`
- Built-ins / VODKA: `install_vodka_online`, `list_builtin_mods`, `check_mod_conflicts`, `auto_fix_mod_conflicts`, `check_all_builtin_updates`, `install_builtin_mod_online`, `inspect_mod_zip`, `install_mod_from_zip`, `toggle_kerosene`, `toggle_evail_speedometer`, `remove_builtin_mod`, `install_mod_korean_pack`, `apply_embedded_korean_pack`, `launch_lucia_installer`
- Subtitles & Keybinds: `get_vice_kor_sub_*`, `ensure_vise_online`, `install_vice_kor_sub_zip`, `toggle_vice_kor_sub`, `restore_vice_kor_sub`, `save_vice_kor_sub_settings`, `get_truekeys_config`, `apply_truekeys_*_preset`, `update_truekeys_option`, `rebind_truekeys_line`, `toggle_truekeys`, `get_all_mod_hotkeys`, `save_mod_hotkey`

## Notes
- Active `Mods/Whitehorse_v1_0_19_100_Full` stays intact until user launches `Whitehorse Studio.exe` (game/VODKA closed, UAC).
- Preserve Menyoo `ko-KR.json` and Kerosene `locales/ko-KR.ini` + `zh-CN.ini` across updates.
