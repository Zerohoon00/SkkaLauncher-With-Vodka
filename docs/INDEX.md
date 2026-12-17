# SLVK Doc Index

> Load on demand only. Keep all docs concise English, `<= 150 lines / 4 KB`.

## Core Docs
| Doc | Purpose | Load When |
| :--- | :--- | :--- |
| [STATE.md](STATE.md) | Active task, last 5 done, issues, next action | Every session start |
| [ARCHITECTURE.md](ARCHITECTURE.md) | Stack, tree, IPC pattern | Repo structure lookup |
| [DECISIONS.md](DECISIONS.md) | Short ADRs (why things are built this way) | Before changing design |

## Domain Modules (`docs/modules/`) — Load 1 Only
| Keywords | Doc | Primary Files |
| :--- | :--- | :--- |
| graphics, sliders, presets, `settings.ini`, labels | [graphics.md](modules/graphics.md) | `src/graphics.ts`, `gfx_*.ts`, `settings_ini.rs` |
| Menyoo, OptiScaler, MFG, custom/native mods | [mods-addons.md](modules/mods-addons.md) | `addon_installer.rs`, `mods.rs`, `mfg_config.rs` |
| VODKA launch, updater, runtimes, Veyra, ReShade, VISE | [vodka-suite.md](modules/vodka-suite.md) | `vodka_suite.ts`, `vodka_*.rs`, `veyra_sub.rs` |
| app shell/UI, PC check, cache, snapshots, KBM | [core-diagnostics.md](modules/core-diagnostics.md) | `main.rs`, `main.ts`, `index.html`, `pc_check.rs`, `kbm*`, `slvk_*` |
