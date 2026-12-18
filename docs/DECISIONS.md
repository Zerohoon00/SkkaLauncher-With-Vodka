# Design Decisions (ADR)

> Keep each ADR 3 lines: Context / Decision / Impact.

## ADR-001: Remote-Only Rust Builds (GitHub Actions)
- **Context**: Low local disk space; `src-tauri/target/` consumes multiple GBs.
- **Decision**: Forbid local `cargo` commands; verify via `check.yml` (`dev`/`feat/*`) and `build.yml` (`main`/tags).
- **Impact**: `paths-ignore` skips CI builds on doc-only commits.

## ADR-002: Concise-English Split Docs (`<= 150L / 4KB`)
- **Context**: Frequent new sessions needed to reduce token usage; `context-mode` cutoff is 8KB; English uses ~40-50% fewer tokens than Korean.
- **Decision**: Split into `STATE`, `INDEX`, `ARCHITECTURE`, `DECISIONS`, and 4 domain modules in compact English.
- **Impact**: Each new session loads only `STATE.md` + 1 domain module.

## ADR-003: Thin Command Wrappers in `main.rs`
- **Context**: `src-tauri/src/main.rs` is already 2,823L with ~100 commands.
- **Decision**: Put new business logic in domain `.rs` modules; keep `main.rs` as thin IPC wrappers only.

## ADR-004: Build `../dist` Before `cargo check` in CI
- **Context**: Tauri v2 `custom-protocol` default feature makes `generate_context!()` require `../dist`.
- **Decision**: Run `npm run build` (`tsc --noEmit && vite build`) before `cargo check` in `check.yml`.
- **Impact**: Prevents false CI failures in `check.yml` while still skipping heavy Rust release bundling.

## ADR-005: Mirror Kerosene Korean Locale to `zh-CN.ini`
- **Context**: `Kerosene.asi` hardcodes its supported locale table without `ko-KR`, ignoring standalone `ko-KR.ini`.
- **Decision**: Embed `assets/kerosene_ko.ini` and mirror Korean updates to both `locales/ko-KR.ini` and `locales/zh-CN.ini` (backing up `.orig`) with `language=zh-CN`.
- **Impact**: Kerosene renders full Korean immediately in-game and remains forward-compatible if upstream adds `ko-KR`.
