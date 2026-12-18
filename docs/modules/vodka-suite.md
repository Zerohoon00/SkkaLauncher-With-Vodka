# Module: VODKA Suite & Veyra (`vodka-suite`)

Scope: Direct VODKA launch/stop, releases/updater/rollback, runtimes, shader prep, telemetry/live logs, VISE, Veyra (online/KR DB/ReShade/Police), NVIDIA profile.

## Files
- `src/vodka_suite.ts` (1814L): `setupVodkaSuite`, `VodkaSuiteCtx` (use `ctx_search`, avoid full read)
- `src-tauri/src/veyra_sub.rs` (1898L): Veyra install/launch, KR DB, ReShade/OptiScaler compat, Police, NVIDIA profile (partial read only)
- `src-tauri/src/vodka_direct.rs` (1035L): direct launch/stop, telemetry, shader prep, live logs
- `src-tauri/src/vodka_extras.rs` (616L): external save import, VISE toggle, VODKA theme/folders
- `src-tauri/src/vodka_updater.rs` (237L): release listing, update check/install, rollback
- `src-tauri/src/vodka_runtimes.rs` (163L): runtime listing & install

## Tauri Commands (`main.rs`)
- Launch/Logs: `launch_vodka`, `launch_vodka_direct`, `launch_official_vodka_launcher`, `stop_vodka`, `get_play_telemetry`, `prepare_shaders`, `stop_prepare_shaders`, `get_live_logs`, `clear_live_logs`
- Updater/Runtimes: `install_vodka_from_zip`, `list_vodka_releases`, `check_vodka_update`, `install_vodka_update`, `rollback_vodka`, `list_runtimes`, `install_runtime`
- VISE/Extras: `find_external_saves`, `import_external_save`, `list_vise_state`, `toggle_vise`, `toggle_vise_item`, `get_vodka_theme`, `save_vodka_theme`, `open_vodka_folder`
- Veyra: `get_veyra_status`, `install_veyra_online`, `install_veyra_kr_db`, `install_veyra_reshade_package`, `toggle_reshade`, `prepare_veyra_police`, `fix_optiscaler_reshade_compat`, `launch_veyra`, `apply_nvidia_profile`
