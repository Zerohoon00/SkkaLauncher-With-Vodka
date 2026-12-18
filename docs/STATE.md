# Project State

> Updated: 2026-12-19 | Overwrite in place. Max 5 recent items.

## Active Task
- Ready for user in-game verification on latest `main` (`b18918c`) release `SkkaLauncher-With-Vodka.exe` (Kerosene full Korean, Vice-Kor-Sub `Ctrl+Alt+E`, VISE F4 de-conflict, TrueKeys visual UI).

## Recent Completed (max 5)
- `[2026-12-19]` (`b18918c`, run `50343822815`) Embedded full Kerosene Korean locale (`assets/kerosene_ko.ini`, 21,290/23,277 strings) mirrored to `ko-KR.ini` + `zh-CN.ini` (`language=zh-CN`) and auto-disabled `vise-menu.asi`/`vise-mnk.asi` to prevent F4/KBM conflicts; updated `.exe` + clean `SkkaLauncher-With-Vodka-Source.zip` + `DC_PATCH_NOTES.html`.
- `[2026-12-19]` (`e5ae5e2`) Fixed Vice-Kor-Sub `Ctrl+Alt+E` failure by copying VISE `profiles/` (`1.0.2.1.json`, `natives.1.0.2.1.json`) in `vice_kor_sub.rs` and restoring user `VODKA_v0.6.0/profiles/`; added Menyoo/Kerosene Korean JSON updater + update preservation.
- `[2026-12-19]` (`dfc3c78`) Added one-click hotkey unbind (`해제`), removed `auto` display, renamed unified tab to `편하게 모드 설치`, and added toggle/remove for all 8 built-in mods.
- `[2026-12-19]` (`2d3c255`) Rebuilt TrueKeys tab with 2-column green/red status dashboard (TrueKeys + VODKA `bindings.ini`), `TrueKeys (기본)` / `TrueKeys (갤산)` presets, visual options/bindings editor, `auto` conflict fix, and realtime hotkey auto-save.
- `[2026-12-19]` (`3bd1fbf`, `22b330a`) Redesigned mods hub with green/red state tiles, removed redundant CTA card, fixed MFG `.dll`->`.asi` remote update & OptiScaler `d3d12.dll` direct ZIP/7z install, and added collapsible full per-mod hotkey accordions.

## Known Constraints / Gotchas
- **No local cargo**: Never run `cargo` locally (low disk). Push & verify via GitHub Actions (`gh run watch`). `src-tauri/target/` must stay absent.
- **Kerosene locale table**: `Kerosene.asi` hardcodes supported locale codes (`zh-CN`, etc., no `ko-KR`); SLVK writes Korean to both `locales/ko-KR.ini` and `locales/zh-CN.ini` (backing up `.orig`) with `language=zh-CN`.
- **VISE profiles & plugins**: `vise_core.dll` requires `profiles/1.0.2.1.json` to attach and load `ViceSubNative.asi`; `vise-menu.asi` (F4) & `vise-mnk.asi` are placed in `plugins/.disabled/` to avoid Evail/TrueKeys conflicts.
- **OptiScaler vs Menyoo**: OptiScaler must install as `d3d12.dll` (never `dxgi.dll`, which belongs to Menyoo).
- **Evail Speedometer**: Must match installed `vodka.exe` version; mismatched ZIPs are blocked.

## Next Action
- Collect user in-game feedback (Kerosene Korean rendering, `Ctrl+Alt+E` subtitle menu, Evail F4 without VISE conflict) and wire optional Vodka 0.7.7 shareable profiles UI (`profiles.rs`) if requested.
