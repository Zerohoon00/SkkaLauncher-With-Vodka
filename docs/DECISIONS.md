# Design Decisions (ADR)

> Keep each ADR 3 lines: Context / Decision / Impact.

## ADR-001: Remote-Only Rust Builds (GitHub Actions)
- **Context**: Low local disk space; `src-tauri/target/` consumes GBs.
- **Decision**: Forbid local `cargo`; verify via `check.yml` and `build.yml`.
- **Impact**: `paths-ignore` skips CI on doc-only commits.

## ADR-002: Concise-English Split Docs (`<= 150L / 4KB`)
- **Context**: Sessions need minimal token footprints.
- **Decision**: Split into `STATE`, `INDEX`, `ARCHITECTURE`, `DECISIONS`, and 4 domain docs in English.
- **Impact**: Load only `STATE.md` + 1 domain module.

## ADR-003: Thin Command Wrappers in `main.rs`
- **Context**: `main.rs` hosts ~155 IPC commands.
- **Decision**: Keep business logic in domain `.rs` modules; `main.rs` stays thin.

## ADR-004: Build `../dist` Before `cargo check` in CI
- **Context**: Tauri v2 `custom-protocol` requires `../dist`.
- **Decision**: Run `npm run build` before `cargo check`.
- **Impact**: Avoids false CI failures without heavy bundling.

## ADR-005: Mirror Kerosene Korean Locale to `zh-CN.ini`
- **Context**: `Kerosene.asi` lacks `ko-KR`.
- **Decision**: Mirror `assets/kerosene_ko.ini` to `ko-KR.ini` + `zh-CN.ini` (`language=zh-CN`).
- **Impact**: Korean works immediately and stays forward-compatible.

## ADR-006: TrueKeys Game-Dir CLI Integration
- **Context**: TrueKeys loads via `game_dir/amd_fidelityfx_loader_xbox.dll`.
- **Decision**: Run `truekeys.exe --install <game_dir> --vodka`, preserve `ini::upgrade`, single `vodka = on`, dedup `Enabled = 0`.
- **Impact**: Removes manual CLI setup and stops stale snapshots clobbering upgrades.

## ADR-007: Zero-External-Setup Bundling
- **Context**: Standalone users need zero external installers.
- **Decision**: Bundle `sevenz-rust`, `menyoo_ko.json`, `kerosene_ko.ini`, `truekeys_*.ini`, and 1-click online installers.
- **Impact**: Single exe covers install, config, and recovery.

## ADR-008: System32-Only DLL Search & VODKA v0.8.1 Parity
- **Context**: Proxy DLLs beside the launcher crashed startup; config diverged from v0.8.1.
- **Decision**: `/DEPENDENTLOADFLAG:0x800` + `LOAD_LIBRARY_SEARCH_SYSTEM32`, SHA-256 runtimes, `app.skuza.vodka\launcher-config.json`, `LARP_RT=hardware`.
- **Impact**: Stops proxy crashes and matches official VODKA.

## ADR-009: TrueKeys v0.6.2 Launch Isolation
- **Context**: VODKA MnK/raw-thread, `vise-mnk.asi`, duplicate `Enabled=`, and legacy presets broke TrueKeys.
- **Decision**: Force `LARP_MNK=0` + `LARP_MOUSE_RAW_THREAD=0` when active, upgrade `truekeys_gall.ini` to v0.6.2, validate key names.
- **Impact**: Consistent TrueKeys behavior across installs.

## ADR-010: WhiteHorse MOD STUDIO v1.1.0 On-Demand Downloader
- **Context**: Embedded `whitehorse_v1.0.19.zip` bloated the exe and became obsolete (v1.1.0 ships 9 files, ~171 MB).
- **Decision**: Delete zip; pure-Rust HTML parser (`preview77.tistory.com/33`), `.part` Range resume, `whitehorse-progress`, PE `MZ` + Zone strip, `tools/orig_game_dir.txt`.
- **Impact**: Smaller exe, cancellable download, direct `Mods/*` combo switching.

## ADR-011: VRAM-Observed Telemetry & RTX 3070 DLSS 5 Preset
- **Context**: Real RTX 3070 logs showed 62.8% VRAM over-budget, XeFG 4× oscillations, and `reflex=boost` stalls.
- **Decision**: Add `get_vram_observed` + `src/vram_fit.ts` with 3 one-click presets (`rtx8-dlss5`: `series-s`, `cardBudget=6200`, `m-int8`, `XeFG 2x`, `Preset=26`).
- **Impact**: Grounds tuning in DXGI telemetry with instant Undo.

## ADR-012: Linear/Modrinth/Toss Launcher UX Overhaul
- **Context**: 6-tier graphics header, emoji nav, hidden errors, and 48 audited bugs hurt usability.
- **Decision**: Add Pre-Flight Strip, `<dialog>` Command Palette (`Ctrl+K`), `<details>` overflow menus, stackable toasts, Container Queries, fix C1–M12, keep all 341 DOM IDs.
- **Impact**: Keyboard-first UX, accessible Light/Dark contrast, race-free state.
