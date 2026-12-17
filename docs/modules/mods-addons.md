# Module: Mods, Addons & MFG (`mods-addons`)

Scope: Menyoo DX12 (KR preservation), OptiScaler, MFG Unlocker install/toggle/update, GitHub custom mods, `vodka-0.7.0` native mods (`mods\` + ViceHook).

## Files
- `src-tauri/src/addon_installer.rs` (733L): core addon install/update, `ko-KR.json` & `language = ko-KR` protection, KR-only update
- `src-tauri/src/mods.rs` (801L): GitHub URL mod install/update/remove, memos, existing & native mod scan/toggle
- `src-tauri/src/mfg_config.rs` (317L): MFG runtime config R/W, standalone XeMFG prep
- `src/types.ts` (130L): `MenyooStatus`, `OptiScalerStatus`, `MfgStatus`, `ManagedMod`, `DetectedMod`

## Tauri Commands (`main.rs`)
- Addons: `install_all`, `install_component`, `toggle_component`, `remove_component`, `check_updates`, `update_component`, `check_core_mod_updates`
- Menyoo/OptiScaler: `set_optiscaler_option`, `set_menyoo_language`, `get_ko_source_url`, `update_menyoo_korean_only`, `open_config_file`
- Mods: `list_mods`, `add_and_install_mod`, `update_mod_description`, `check_mod_updates`, `update_mod`, `remove_mod`, `scan_existing_mods`, `toggle_detected_mod`, `scan_native_mods`
- MFG: `get_mfg_runtime_config`, `save_mfg_runtime_config`, `prepare_xemfg_standalone`

## Notes
- Never break `ko-KR.json` / `language = ko-KR` protection on Menyoo updates.
- Preserve runtime `packages/` (`menyoo/`, `optiscaler_mfg/`, `manifest.json`) layout next to exe.
