# Project State

> Updated: 2026-12-19 | Overwrite in place. Max 5 recent items.

## Active Task
- Verifying all-in-one zero-external-setup build on `main` (pure-Rust 7z, built-in Lucia R30.8 studio, 1-click TrueKeys auto-download, 1-click OptiScaler & VODKA online install).

## Recent Completed (max 5)
- `[2026-12-19]` All-in-one zero-external-setup upgrade: added `sevenz-rust = "0.6"` pure-Rust `.7z` extractor, embedded `assets/lucia_r308.zip` with native `lucia.rs` studio (front/side previews, elevated `Run.ps1`, auto `gameDir` switch, stock restore, cleanup), 1-click TrueKeys auto-download on toggle/presets, 1-click OptiScaler online install, and `install_vodka_online`.
- `[2026-12-19]` (`187ae42`, run `50487593586`) Fixed TrueKeys reset/AMD error (`truekeys.exe --install <game_dir> --vodka`, `game_dir/truekeys.ini` + `vodka = on`, multi-path `bindings.ini` sync), embedded Menyoo `ko-KR.json` with `[ui] language = ko-KR` + 1-click Kerosene/Menyoo Korean buttons, and fixed Lucia `.7z` + MOTW unblock + elevated launch.
- `[2026-12-19]` (`b18918c`, run `50343822815`) Embedded full Kerosene Korean locale (`assets/kerosene_ko.ini`, 21,290/23,277 strings) mirrored to `ko-KR.ini` + `zh-CN.ini` (`language=zh-CN`) and auto-disabled `vise-menu.asi`/`vise-mnk.asi`.
- `[2026-12-19]` (`e5ae5e2`) Fixed Vice-Kor-Sub `Ctrl+Alt+E` failure by copying VISE `profiles/` (`1.0.2.1.json`, `natives.1.0.2.1.json`) in `vice_kor_sub.rs`.
- `[2026-12-19]` (`dfc3c78`) Added one-click hotkey unbind (`해제`), removed `auto` display, renamed unified tab to `편하게 모드 설치`, and added toggle/remove for all 8 built-in mods.

## Known Constraints / Gotchas
- **No local cargo**: Never run `cargo` locally (low disk). Push & verify via GitHub Actions (`gh run watch`). `src-tauri/target/` must stay absent.
- **TrueKeys game-dir hook**: TrueKeys loads from `game_dir` via `amd_fidelityfx_loader_xbox.dll` proxy and reads `game_dir/truekeys.ini` (`vodka = on`), NOT `vodka_dir/truekeys.dll`.
- **Menyoo DX12 language section**: Upstream reads `language` strictly under `[ui]`, `[settings]`, or root (never EOF/`[world]`).
- **Kerosene locale table**: `Kerosene.asi` hardcodes supported locale codes (`zh-CN`, etc., no `ko-KR`); SLVK writes Korean to both `locales/ko-KR.ini` and `locales/zh-CN.ini` with `language=zh-CN`.
- **Lucia R30.8**: Runs `Run.ps1` elevated via UTF-8 BOM temp script; requires game/VODKA closed and ~8GB free NTFS space on game drive.

## Next Action
- Confirm green Windows CI build, download updated `SkkaLauncher-With-Vodka.exe`, then collect in-game feedback or wire Vodka 0.7.7 shareable profiles UI (`profiles.rs`).
