# Project State

> Updated: 2026-12-18 | Overwrite in place. Max 5 recent items.

## Active Task
- Verify `feat/v077-mod-overhaul` branch on GitHub Actions (`check.yml`), then merge to `main` and optionally replace `src-tauri/assets/truekeys_gall.ini` with user's exact Gall preset.

## Recent Completed (max 5)
- `[2026-12-18]` Vodka 0.7.7 sync (`settings_ini.rs`, `vodka_direct.rs`, `profiles.rs`), 8 built-in mods registry & conflict guard (`mod_registry.rs`), GitHub + ZIP auto-updater (`mod_updater.rs`), Vice-Kor-Sub 3.3.0 replacing Veyra UI (`vice_kor_sub.rs`), TrueKeys + unified mod hotkeys (`mod_keybinds.rs`, `slvk_overhaul.ts`).
- `[2026-12-17]` Handoff adversarial verification (Round 1 PASS): fixed `check.yml` (`npm run build` for `../dist`), synced `ARCHITECTURE.md` & 7 doc line counts; `src-tauri/target/` absent.
- `[2026-12-17]` Added concise-English split `docs/` structure + `AGENTS.md` + global Rust remote-build rule.
- `[2026-12-17]` Connected local folder to `Zerohoon00/SkkaLauncher-With-Vodka`, added `paths-ignore` to `build.yml` and fast `check.yml`.

## Known Constraints / Gotchas
- **No local cargo**: Never run `cargo` locally (low disk). Push & verify via GitHub Actions (`gh run watch`).
- **Evail Speedometer**: Must match installed `vodka.exe` version; mismatched ZIPs are blocked by `mod_updater.rs`.
- **TrueKeys ↔ VODKA KBM**: Enabling TrueKeys sets `bindings.ini` `Enabled = 0`; `vodka_direct.rs` blocks `truekeys.ini` from `LARP_MNK_BINDINGS`.

## Next Action
- Watch `check.yml` on `feat/v077-mod-overhaul`, fix any CI issues, and wait for user's Gall `truekeys.ini` + merge approval.
