# SLVK Architecture

## Stack
- **Shell**: Tauri v2 (`custom-protocol`, `tray-icon`, `tauri-plugin-dialog`)
- **Backend**: Rust 2024 (`src-tauri/`): `anyhow`, `reqwest`(blocking+rustls), `serde`/`serde_json`, `sha2`, `zip`, `tempfile`, `windows` 0.61
- **Frontend**: Vanilla TS (`~5.9.3`) + Vite (`^7.3.0`), modular DOM controllers (`index.html` + `src/*.ts`)
- **CI (Windows-only, no local Rust build)**:
  - `.github/workflows/build.yml`: release `.exe` + `SHA256SUMS.txt` on `main` / `v*` tags / dispatch (`docs/**`, `*.md` ignored)
  - `.github/workflows/check.yml`: fast `npm run build` (`tsc` + `vite`) + `cargo check` on `dev`, `feat/**`, `fix/**`, PRs

## Tree
```text
AGENTS.md                   # Agent rules (no local cargo, doc rules)
docs/                       # INDEX, STATE, ARCHITECTURE, DECISIONS, modules/*
.github/workflows/          # build.yml, check.yml
index.html                  # Single-page UI (~91KB; partial read only)
src/                        # main.ts, types.ts, style.css, graphics.ts, gfx_*.ts, vodka_suite.ts, kbm_ui.ts, slvk_features.ts
src-tauri/src/              # main.rs (IPC router), settings_ini.rs, addon_installer.rs, mods.rs, mfg_config.rs, vodka_*.rs, veyra_sub.rs, pc_check.rs, kbm.rs, slvk_tools.rs, extras.rs
```

## IPC Pattern
All `#[tauri::command]` handlers (~100) are registered in `src-tauri/src/main.rs` and delegate logic to domain `.rs` modules. Frontend calls them via `@tauri-apps/api` `invoke()`.
