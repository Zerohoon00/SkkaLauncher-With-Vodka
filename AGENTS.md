# SLVK Agent Rules

Optimize for low token usage (short sessions) and zero local Rust build artifacts.

## 1. No Local Cargo Builds — GitHub Actions Only
- **FORBIDDEN locally**: `cargo build|check|test|run|clippy|doc`, `npm run tauri build|dev`, or any command creating `src-tauri/target/`.
- **Remote verification flow**:
  1. Commit & `git push` (`dev`/`feat/*`/`fix/*` triggers fast `check.yml`; `main` or `gh workflow run build.yml` builds release `.exe`).
  2. Watch run: `gh run list --limit 3` / `gh run watch --exit-status`.
  3. On failure: `gh run view <run-id> --log-failed`, fix, push again.
- **Frontend**: `npx tsc --noEmit` allowed locally only if `node_modules/` already exists; otherwise rely on CI.

## 2. On-Demand Doc Loading (Session Start)
Never scan the whole repo. Read in this order:
1. `docs/STATE.md` (mandatory — current state & next action)
2. `docs/INDEX.md` (if routing needed)
3. **One** target `docs/modules/<domain>.md`, then open only files listed there.
4. Read `docs/ARCHITECTURE.md` or `docs/DECISIONS.md` only when needed.

## 3. Doc Maintenance Rules
- **Language**: Write all `docs/` files in concise/telegraphic English to minimize tokens.
- **Size cap**: Keep every doc `<= 150 lines` / `<= 4 KB`. Split into sub-modules if exceeded and update `docs/INDEX.md`.
- **No code dumps**: Record `file + command/fn names + 1-line role` only.
- **STATE.md rolling**: Overwrite in place; keep at most 5 recent completed items (Git holds history).

## 4. Session Handoff Trigger (`"세션 마무리해줘"` / `"handoff"`)
1. Update only the touched `docs/modules/<domain>.md` (keep `<= 150L`).
2. Overwrite `docs/STATE.md` with current state, blockers, and next action.
3. Add 3-line ADR to `docs/DECISIONS.md` if an architectural decision changed.
4. Output a 1-line starter prompt for the next session.
