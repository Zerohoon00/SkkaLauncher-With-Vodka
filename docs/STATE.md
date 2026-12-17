# Project State

> Updated: 2026-12-17 | Overwrite in place. Max 5 recent items.

## Active Task
- None (ready for next feature/fix in a fresh session).

## Recent Completed (max 5)
- `[2026-12-17]` Added concise-English split `docs/` structure + `AGENTS.md` + global Rust remote-build rule.
- `[2026-12-17]` Connected local folder to `Zerohoon00/SkkaLauncher-With-Vodka`, added `paths-ignore` to `build.yml` and fast `check.yml`.
- `[init]` SLVK v1.0.0 source + Windows release workflow (`7b7cb8c`).

## Known Constraints / Gotchas
- **No local cargo**: Never run `cargo` locally (low disk). Push & verify via GitHub Actions (`gh run watch`).
- **Large files**: `src-tauri/src/main.rs` (2823L), `index.html` (91KB), `veyra_sub.rs` (1895L), `vodka_suite.ts` (1810L) — use `ctx_search` or line-ranged reads only.

## Next Action
- Pick task -> load 1 matching `docs/modules/<domain>.md` -> edit -> push to `dev`/`feat/*` for fast `check.yml` verification.
