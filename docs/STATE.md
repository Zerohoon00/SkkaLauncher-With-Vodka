# Project State

> Updated: 2026-12-21 | Overwrite in place. Max 5 recent items.

## Active Task
- Committing & pushing full-stack overhaul (WhiteHorse MOD STUDIO v1.1.0, RTX 3070 DLSS 5 + VRAM-Fit, 48-bug fixes, Linear/Modrinth/Toss UX redesign) to `origin main` for GitHub Actions CI build & local `.exe` deployment.

## Recent Completed (max 5)
- `[2026-12-21]` Completed frontend UX overhaul & bug fixes: `src/vram_fit.ts`, `src/command_palette.ts`, `index.html` (all 341 original IDs preserved, 367 total), `src/style.css` (Light/Dark tokens, Container Queries, Modern Web Guidance `<dialog>`/`aria`/reduced-motion), `graphics.ts`, `vodka_suite.ts`, `slvk_overhaul.ts`, `main.ts`. Static check: 196 `invoke()` calls, 0 bad commands/params/imports.
- `[2026-12-21]` Completed Rust backend overhaul (18 files): deleted embedded `assets/whitehorse_v1.0.19.zip`, rewrote `lucia.rs` (v1.1.0 9-file downloader + Range resume + `whitehorse-progress` + combo switcher) & `profiles.rs` [C2/H7], patched 16 `.rs` files, added `get_vram_observed` & `slvk-close-requested`.
- `[2026-12-21]` Applied Pareto RTX 3070 8GB + DLSS 5 + XeFG configs (`launcher-config.json`, `settings.ini`, `OptiScaler.ini`, `dlssg_sm86.ini`, `RTXMFG-Universal.json`, `RTX40MFG-UI.ini`, `RTX3070-8GB-DLSS5-FHD.ini`, `bindings.ini`; backed up to `*.pre-deepopt.bak`).
- `[2026-12-21]` Installed WhiteHorse MOD STUDIO v1.1.0 (9 files ~171 MB) into `01_MyBuild/VODKA_v0.6.0/tools/WhitehorseStudio/`, migrated `tools/orig_game_dir.txt`, updated `.slvk_mod_registry.json`.
- `[2026-12-20]` Previous release `d1655ad` (CI `50515353486`, SHA-256 `1b67f71d...`) deployed locally.

## Known Constraints / Gotchas
- **No local cargo**: Never run `cargo` or `npm run tauri` locally (disk protection). Verify solely via `git push origin main` → GitHub Actions (`gh run watch --exit-status`).
- **WhiteHorse v1.1.0**: Replaces v1.0.19 embedded zip with on-demand 9-file downloader to `tools/WhitehorseStudio/`; requires >=9 GB NTFS free space & UAC; incompatible with legacy `Mods/Lucia_*`. Keep existing `Mods/Whitehorse_v1_0_19_100_Full` until user patches via Studio.
- **Ampere DLSS 5 / XeFG**: Keep `OptiScaler/plugins/MFGUnlocker.asi` enabled (`LoadAsiPlugins=true`) with `useMfgUnlocker=false` + `xemfgStandalone=0`; use `Preset=26` (SM86 INT8) + `dlssInt8="m-int8"` + `reflex=off` + `ToggleKey=0x77` (`F8`).
- **DOM IDs**: Never remove existing `id` attributes in `index.html`; fold secondary controls into `<details class="slvk-overflow-menu">`.
- **Untracked scratch files**: Never commit local release/scratch artifacts in repo root (`*.png`, `DC_PATCH_NOTES.html`, `SHA256SUMS.txt`, `kerosene_ko-KR.json`, `*.rar`, `truekeys 갤산 binding.txt`, `*.exe`).

## Next Action
- Trim spaces in `dlssg_sm86.ini`, push `index.html src src-tauri docs` to `main`, watch CI green, deploy `SkkaLauncher-With-Vodka-Windows` artifact & verify SHA-256 + user build configs.
