# Project State

> Updated: 2026-12-19 | Overwrite in place. Max 5 recent items.

## Active Task
- Verifying latest hotfix on `main` (TrueKeys game-dir CLI install + `vodka = on` + backup, Menyoo/Kerosene embedded Korean packs + `[ui] language = ko-KR`, Lucia `.7z` + elevated launch).

## Recent Completed (max 5)
- `[2026-12-19]` Fixed community-reported TrueKeys reset/AMD error (switched to `truekeys.exe --install <game_dir> --vodka`, `game_dir/truekeys.ini` + `vodka = on`, multi-path `bindings.ini` sync, backup/restore), embedded Menyoo `ko-KR.json` with `[ui] language = ko-KR` + 1-click Kerosene/Menyoo Korean buttons, and fixed Lucia `.7z` + MOTW unblock + `-Verb RunAs` elevated launch.
- `[2026-12-19]` (`b18918c`, run `50343822815`) Embedded full Kerosene Korean locale (`assets/kerosene_ko.ini`, 21,290/23,277 strings) mirrored to `ko-KR.ini` + `zh-CN.ini` (`language=zh-CN`) and auto-disabled `vise-menu.asi`/`vise-mnk.asi` to prevent F4/KBM conflicts.
- `[2026-12-19]` (`e5ae5e2`) Fixed Vice-Kor-Sub `Ctrl+Alt+E` failure by copying VISE `profiles/` (`1.0.2.1.json`, `natives.1.0.2.1.json`) in `vice_kor_sub.rs`.
- `[2026-12-19]` (`dfc3c78`) Added one-click hotkey unbind (`해제`), removed `auto` display, renamed unified tab to `편하게 모드 설치`, and added toggle/remove for all 8 built-in mods.
- `[2026-12-19]` (`2d3c255`) Rebuilt TrueKeys tab with 2-column green/red status dashboard, `TrueKeys (기본)` / `TrueKeys (갤산)` presets, visual options/bindings editor, and realtime hotkey auto-save.

## Known Constraints / Gotchas
- **No local cargo**: Never run `cargo` locally (low disk). Push & verify via GitHub Actions (`gh run watch`). `src-tauri/target/` must stay absent.
- **TrueKeys game-dir hook**: TrueKeys loads from `game_dir` via `amd_fidelityfx_loader_xbox.dll` proxy and reads `game_dir/truekeys.ini` (`vodka = on`), NOT `vodka_dir/truekeys.dll`.
- **Menyoo DX12 language section**: Upstream reads `language` strictly under `[ui]`, `[settings]`, or root (never EOF/`[world]`).
- **Kerosene locale table**: `Kerosene.asi` hardcodes supported locale codes (`zh-CN`, etc., no `ko-KR`); SLVK writes Korean to both `locales/ko-KR.ini` and `locales/zh-CN.ini` with `language=zh-CN`.
- **VISE profiles & plugins**: `vise_core.dll` requires `profiles/1.0.2.1.json`; `vise-menu.asi` (F4) & `vise-mnk.asi` stay in `plugins/.disabled/`.

## Next Action
- Confirm green Windows build on GitHub Actions, then collect user in-game feedback or wire optional Vodka 0.7.7 shareable profiles UI (`profiles.rs`).
