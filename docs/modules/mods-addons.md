# Module: Mods, Addons & MFG (`mods-addons`)

Scope: Menyoo DX12 (KR preservation), OptiScaler, MFG Unlocker install/toggle/update, GitHub custom mods, `vodka-0.7.0` native mods (`mods\` + ViceHook).

## Files
- `src-tauri/src/addon_installer.rs` (734L): core addon install/update, `ko-KR.json` & `language = ko-KR` protection, KR-only update
- `src-tauri/src/mod_registry.rs`: 8 built-in mods registry (`.slvk_mod_registry.json`), conflict guard (duplicate ViceHook/Kerosene, TrueKeys↔KBM, Evail version, VISE)
- `src-tauri/src/mod_updater.rs`: GitHub Releases auto-updater + local ZIP auto-detection & official-spec installers (Menyoo, OptiScaler, MFG, Kerosene, TrueKeys, Vice-Kor-Sub, Evail, Lucia)
- `src-tauri/src/vice_kor_sub.rs`: Vice-Kor-Sub 3.3.0 native installer, VISE 0.7.1+ auto-installer, `settings.ini` editor, `lyrics.tsv` import
- `src-tauri/src/mod_keybinds.rs`: TrueKeys (`truekeys.ini` + `assets/truekeys_gall.ini`), unified per-mod hotkey editor & duplicate detector
- `src/slvk_overhaul.ts`: frontend controller for ZIP updater, 8 built-in mods, Vice-Kor-Sub 3.3.0 tab, TrueKeys & mod hotkeys
- `src-tauri/src/mods.rs` (801L): GitHub URL mod install/update/remove, memos, existing & native mod scan/toggle
- `src-tauri/src/mfg_config.rs` (321L): MFG runtime config R/W, standalone XeMFG prep
- `src/types.ts` (130L): `MenyooStatus`, `OptiScalerStatus`, `MfgStatus`, `ManagedMod`, `DetectedMod`

## Tauri Commands (`main.rs`)
- Addons: `install_all`, `install_component`, `toggle_component`, `remove_component`, `check_updates`, `update_component`, `check_core_mod_updates`
- Menyoo/OptiScaler: `set_optiscaler_option`, `set_menyoo_language`, `get_ko_source_url`, `update_menyoo_korean_only`, `open_config_file`
- Mods: `list_mods`, `add_and_install_mod`, `update_mod_description`, `check_mod_updates`, `update_mod`, `remove_mod`, `scan_existing_mods`, `toggle_detected_mod`, `scan_native_mods`
- MFG: `get_mfg_runtime_config`, `save_mfg_runtime_config`, `prepare_xemfg_standalone`

## Notes
- Never break `ko-KR.json` / `language = ko-KR` protection on Menyoo updates.
- Preserve runtime `packages/` (`menyoo/`, `optiscaler_mfg/`, `manifest.json`) layout next to exe.
