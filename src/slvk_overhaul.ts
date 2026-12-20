// src/slvk_overhaul.ts
// UI controller for 8 built-in mods + conflict guard + GitHub/ZIP auto-updater + Vice-Kor-Sub 3.3.0 + TrueKeys/Mod hotkeys
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";

export interface SlvkOverhaulCtx {
  getVodkaDir: () => string | null;
  getGameDir: () => string | null;
  getDataDir: () => string | null;
  toast: (msg: string, isError?: boolean) => void;
  refreshAll?: () => Promise<void>;
}

interface BuiltinModStatus {
  id: string;
  name: string;
  category: string;
  installed: boolean;
  enabled: boolean;
  version: string | null;
  repo: string | null;
  detail: string;
  warning: string | null;
}

interface ModConflictItem {
  severity: string;
  code: string;
  title: string;
  detail: string;
  auto_fixable: boolean;
}

interface BuiltinUpdateInfo {
  id: string;
  name: string;
  repo: string;
  current_version: string | null;
  latest_version: string | null;
  update_available: boolean;
  release_url: string | null;
  asset_url: string | null;
  asset_name: string | null;
  warning: string | null;
}

interface ZipInspectResult {
  detected_id: string;
  detected_name: string;
  version_hint: string | null;
  entry_count: number;
  summary: string;
  warning: string | null;
  can_install: boolean;
}

interface ViceKorSubStatus {
  vise_installed: boolean;
  vise_version: string | null;
  sub_installed: boolean;
  sub_enabled: boolean;
  sub_version: string | null;
  has_lyrics: boolean;
  has_settings: boolean;
  has_backup: boolean;
  plugins_dir: string;
}

interface ViceSubSettings {
  enabled: boolean;
  dual_voices: boolean;
  dialogue_hold_ms: number;
  outline: number;
  backdrop: boolean;
  ambient: boolean;
  officers: boolean;
  central: boolean;
  air: boolean;
  dialogue_x: number;
  dialogue_y: number;
  dialogue_size: number;
  dialogue_opacity: number;
  dialogue_language: number;
  radio_enabled: boolean;
  lyrics_enabled: boolean;
  dispatch_enabled: boolean;
}

interface TrueKeysBindingRow {
  line_index: number;
  section: string;
  key: string;
  value: string;
}

interface TrueKeysConfigPayload {
  installed: boolean;
  enabled: boolean;
  ini_exists: boolean;
  ini_path: string;
  game_dir: string | null;
  hooked_in_game_dir: boolean;
  amd_loader_present: boolean;
  status_txt: string | null;
  status_problems: number;
  vodka_kbm_enabled: boolean | null;
  active_preset: string; // "default" | "gall" | "custom"
  raw_text: string;
  sections: Record<string, Record<string, string>>;
  bindings: TrueKeysBindingRow[];
}

interface LuciaComboInfo {
  folder_name: string;
  path: string;
  style: string;
  texture: string;
  active: boolean;
}

interface LuciaStatus {
  extracted: boolean;
  mod_version: string;
  whitehorse_installed: boolean;
  whitehorse_active: boolean;
  legacy_lucia_combos: string[];
  legacy_lucia_active: boolean;
  orig_game_dir: string | null;
  active_game_dir: string | null;
  active_style: string | null;
  active_texture: string | null;
  installed_combos: LuciaComboInfo[];
  last_log_tail: string | null;
  studio_dir: string | null;
  studio_ready: boolean;
  present_files: string[];
  missing_files: string[];
  studio_url: string;
  legacy_v1019_dir: boolean;
}

interface ModHotkeyEntry {
  mod_id: string;
  mod_name: string;
  key_id: string;
  section: string;
  action: string;
  description: string;
  key_name: string;
  config_path: string;
  editable: boolean;
  conflict_with: string[];
}

const byId = <T extends HTMLElement = HTMLElement>(id: string): T | null =>
  document.getElementById(id) as T | null;

const escHtml = (s: string): string =>
  s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

export function setupSlvkOverhaul(ctx: SlvkOverhaulCtx) {
  let pendingZipPath: string | null = null;
  let lastUpdates = new Map<string, BuiltinUpdateInfo>();
  let lastVksEnabled = false;
  let lastVksSettings: ViceSubSettings | null = null;
  let lastTkEnabled = false;
  let lastTkProblems = 0;
  let lastConflictItems: ModConflictItem[] = [];
  let lastLuciaStatus: LuciaStatus | null = null;
  let whDownloading = false;

  const notifyPreflight = () => {
    window.dispatchEvent(new CustomEvent("slvk-preflight-refresh"));
  };

  const requireVodkaDir = (): string | null => {
    const dir = ctx.getVodkaDir();
    if (!dir) {
      ctx.toast("먼저 런처 설정에서 VODKA 폴더를 지정해 주세요.", true);
      return null;
    }
    return dir;
  };

  // --- 1. ZIP Auto-Detect & Conflict Guard ---
  const renderConflicts = async () => {
    const dir = ctx.getVodkaDir();
    const box = byId("slvk-conflict-box");
    if (!box) return;
    if (!dir) {
      box.style.display = "none";
      return;
    }
    try {
      const items = await invoke<ModConflictItem[]>("check_mod_conflicts", {
        vodkaDir: dir,
        gameDir: ctx.getGameDir(),
        dataDir: ctx.getDataDir(),
      });
      lastConflictItems = items;
      notifyPreflight();
      if (!items.length) {
        box.style.display = "none";
        box.innerHTML = "";
        return;
      }
      box.style.display = "block";
      const hasFixable = items.some((i) => i.auto_fixable);
      box.innerHTML = `
        <div style="padding:10px 12px; border-radius:10px; border:1px solid rgba(248,113,113,0.4); background:rgba(248,113,113,0.08);">
          <div style="display:flex; justify-content:space-between; align-items:center; gap:8px;">
            <strong style="font-size:13px;">충돌/주의 항목 ${items.length}건 감지됨</strong>
            ${hasFixable ? `<button type="button" id="btn-slvk-autofix-conflicts" class="btn btn-primary btn-xs">자동 복구</button>` : ""}
          </div>
          <ul style="margin:6px 0 0 18px; padding:0; font-size:12px;">
            ${items.map((i) => `<li><strong>${escHtml(i.title)}</strong>: ${escHtml(i.detail)}</li>`).join("")}
          </ul>
        </div>
      `;
      byId("btn-slvk-autofix-conflicts")?.addEventListener("click", async () => {
        try {
          const logs = await invoke<string[]>("auto_fix_mod_conflicts", {
            vodkaDir: dir,
            gameDir: ctx.getGameDir(),
            dataDir: ctx.getDataDir(),
          });
          ctx.toast(logs.join(" · "));
          await refreshBuiltins();
          await renderConflicts();
        } catch (e) {
          ctx.toast(`자동 복구 실패: ${e}`, true);
        }
      });
    } catch {
      box.style.display = "none";
    }
  };

  byId("btn-slvk-check-conflicts")?.addEventListener("click", async () => {
    if (!requireVodkaDir()) return;
    await renderConflicts();
    const box = byId("slvk-conflict-box");
    if (box && box.style.display === "none") {
      ctx.toast("충돌 항목이 없습니다. 모든 모드가 정상 구성되어 있어요.");
    }
  });

  byId("btn-slvk-pick-zip")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    if (!dir) return;
    const picked = await open({
      multiple: false,
      filters: [{ name: "모드 아카이브 (ZIP / 7z)", extensions: ["zip", "7z"] }],
    });
    if (!picked || Array.isArray(picked)) return;
    try {
      const res = await invoke<ZipInspectResult>("inspect_mod_zip", {
        vodkaDir: dir,
        zipPath: picked,
      });
      pendingZipPath = picked;
      const prev = byId("slvk-zip-preview");
      if (prev) prev.style.display = "block";
      const nameEl = byId("slvk-zip-name");
      const sumEl = byId("slvk-zip-summary");
      const warnEl = byId("slvk-zip-warn");
      const btnInst = byId<HTMLButtonElement>("btn-slvk-install-zip");
      if (nameEl) {
        nameEl.textContent = `${res.detected_name}${res.version_hint ? ` (${res.version_hint})` : ""} · ${res.entry_count}개 파일`;
      }
      if (sumEl) sumEl.textContent = res.summary;
      if (warnEl) warnEl.textContent = res.warning ?? "";
      if (btnInst) btnInst.disabled = !res.can_install;
    } catch (e) {
      ctx.toast(`ZIP 분석 실패: ${e}`, true);
    }
  });

  byId("btn-slvk-install-zip")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    if (!dir || !pendingZipPath) return;
    const btn = byId<HTMLButtonElement>("btn-slvk-install-zip");
    if (btn) btn.disabled = true;
    try {
      const msg = await invoke<string>("install_mod_from_zip", {
        vodkaDir: dir,
        gameDir: ctx.getGameDir(),
        dataDir: ctx.getDataDir(),
        zipPath: pendingZipPath,
        forceEvailVersion: false,
      });
      ctx.toast(msg);
      await ctx.refreshAll?.();
      await refreshBuiltins();
      await renderConflicts();
      await refreshViceKorSub();
      await refreshTrueKeys();
      await refreshModHotkeys();
    } catch (e) {
      ctx.toast(`ZIP 설치 실패: ${e}`, true);
    } finally {
      if (btn) btn.disabled = false;
    }
  });

  // --- OptiScaler: 저장소 열기 + ZIP/7z 직접 설치 ---
  const handleOptiDirectZipInstall = async (btn?: HTMLButtonElement | null) => {
    const dir = requireVodkaDir();
    if (!dir) return;
    const picked = await open({
      multiple: false,
      filters: [{ name: "OptiScaler 아카이브 (ZIP / 7z)", extensions: ["zip", "7z"] }],
    });
    if (!picked || Array.isArray(picked)) return;
    if (btn) btn.disabled = true;
    try {
      const msg = await invoke<string>("install_mod_from_zip", {
        vodkaDir: dir,
        gameDir: ctx.getGameDir(),
        dataDir: ctx.getDataDir(),
        zipPath: picked,
        forceEvailVersion: false,
      });
      ctx.toast(msg);
      await ctx.refreshAll?.();
      await refreshBuiltins();
      await renderConflicts();
    } catch (e) {
      ctx.toast(`OptiScaler 직접 설치 실패: ${e}`, true);
    } finally {
      if (btn) btn.disabled = false;
    }
  };

  byId("btn-opti-repo")?.addEventListener("click", () => {
    void invoke("open_url", { url: "https://github.com/optiscaler/OptiScaler-nightly/releases" });
  });
  byId("btn-opti-install-zip")?.addEventListener("click", () => {
    void handleOptiDirectZipInstall(byId<HTMLButtonElement>("btn-opti-install-zip"));
  });
  byId("btn-inst-opti")?.addEventListener("click", () => {
    void handleOptiDirectZipInstall(byId<HTMLButtonElement>("btn-inst-opti"));
  });

  // Menyoo / Kerosene 한글 JSON 파일 직접 업데이트
  const handleKoreanJsonPick = async (modId: "menyoo" | "kerosene") => {
    const dir = requireVodkaDir();
    if (!dir) return;
    const picked = await open({
      multiple: false,
      filters:
        modId === "menyoo"
          ? [{ name: "Menyoo 한글 JSON", extensions: ["json"] }]
          : [{ name: "Kerosene 한글팩 (JSON / INI)", extensions: ["json", "ini"] }],
    });
    if (!picked || Array.isArray(picked)) return;
    try {
      const msg = await invoke<string>("install_mod_korean_pack", {
        vodkaDir: dir,
        modId,
        filePath: picked,
      });
      ctx.toast(msg);
      await ctx.refreshAll?.();
      await refreshBuiltins();
    } catch (e) {
      ctx.toast(`한글팩 적용 실패: ${e}`, true);
    }
  };

  const handleEmbeddedKorean = async (modId: "menyoo" | "kerosene") => {
    const dir = requireVodkaDir();
    if (!dir) return;
    try {
      const msg = await invoke<string>("apply_embedded_korean_pack", {
        vodkaDir: dir,
        modId,
      });
      ctx.toast(msg);
      await ctx.refreshAll?.();
      await refreshBuiltins();
    } catch (e) {
      ctx.toast(`내장 한글 적용 실패: ${e}`, true);
    }
  };

  byId("btn-menyoo-ko-embedded")?.addEventListener("click", () => {
    void handleEmbeddedKorean("menyoo");
  });
  byId("btn-menyoo-ko-json")?.addEventListener("click", () => {
    void handleKoreanJsonPick("menyoo");
  });

  // Menyoo / MFG 원격 업데이트 버튼 (통합 관리 행)
  document.querySelectorAll<HTMLButtonElement>("button[data-slvk-core-upd]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const dir = requireVodkaDir();
      const id = btn.dataset.slvkCoreUpd;
      if (!dir || !id) return;
      btn.disabled = true;
      const origText = btn.textContent || "원격 업데이트";
      btn.textContent = "적용 중...";
      try {
        const msg = await invoke<string>("install_builtin_mod_online", {
          vodkaDir: dir,
          gameDir: ctx.getGameDir(),
          dataDir: ctx.getDataDir(),
          id,
        });
        ctx.toast(msg);
        await ctx.refreshAll?.();
        await refreshBuiltins();
        await renderConflicts();
      } catch (e) {
        ctx.toast(`원격 업데이트 실패: ${e}`, true);
      } finally {
        btn.disabled = false;
        btn.textContent = origText;
      }
    });
  });

  // --- 2. Unified Built-in Mods (5 Extra Builtins in the same component-list + Core update badges) ---
  const syncCoreUpdateBadges = () => {
    const pairs: [string, string][] = [
      ["menyoo", "upd-badge-menyoo"],
      ["optiscaler", "upd-badge-opti"],
      ["mfg", "upd-badge-mfg"],
    ];
    for (const [id, elId] of pairs) {
      const el = byId(elId);
      if (!el) continue;
      const upd = lastUpdates.get(id);
      if (upd && upd.update_available && upd.latest_version) {
        el.textContent = `신규 ${upd.latest_version}`;
        el.style.display = "inline-flex";
      } else {
        el.style.display = "none";
      }
    }
  };

  const MOD_ROLE_MAP: Record<string, string> = {
    kerosene: "스토리 모드 올인원 트레이너 · 스푸너·노클립·클린 녹화·워크샵",
    truekeys: "네이티브 키보드·마우스 조작 · 갤산 바인딩 지원 (bindings.ini 자동 연동)",
    vice_kor_sub: "VISE 기반 네이티브 한국어 자막 · 라디오·노래 가사 표시",
    evail_speedometer: "차량 종류별 속도계 오버레이 (F4 메뉴 · 원본 vodka.exe 안전 백업)",
    lucia: "WhiteHorse MOD STUDIO v1.1.0 (루시아 외형 커스터마이즈 · 구버전 회춘모드 비호환)",
  };

  const refreshBuiltins = async () => {
    syncCoreUpdateBadges();
    const dir = ctx.getVodkaDir();
    const listEl = byId("slvk-extra-builtin-list");
    if (!listEl) return;
    if (!dir) {
      listEl.innerHTML = `<li class="mod-tile" data-state="uninstalled"><div class="mod-tile-main"><div class="mod-tile-meta">VODKA 폴더를 지정하면 기본 지원 모드 상태를 표시해요.</div></div></li>`;
      return;
    }
    try {
      const allMods = await invoke<BuiltinModStatus[]>("list_builtin_mods", {
        vodkaDir: dir,
        gameDir: ctx.getGameDir(),
      });
      const extraMods = allMods.filter(
        (m) => m.id !== "menyoo" && m.id !== "optiscaler" && m.id !== "mfg"
      );
      listEl.innerHTML = extraMods
        .map((m) => {
          const upd = lastUpdates.get(m.id);
          const state = !m.installed ? "uninstalled" : m.enabled ? "active" : "disabled";
          const pill =
            state === "active"
              ? `<span class="state-badge state-badge-ok">활성</span>`
              : state === "disabled"
                ? `<span class="state-badge state-badge-off">비활성</span>`
                : `<span class="state-badge state-badge-muted">미설치</span>`;
          const ver = m.version ? `v${escHtml(m.version.replace(/^v/, ""))}` : "";
          const updBadge =
            upd && upd.update_available && upd.latest_version
              ? `<span class="state-badge state-badge-warn">신규 ${escHtml(upd.latest_version)}</span>`
              : "";
          const role = MOD_ROLE_MAP[m.id] || m.category;
          const warnHtml = m.warning
            ? `<div class="mod-tile-warn">⚠ ${escHtml(m.warning)}</div>`
            : "";

          let extraBtns = "";
          if (m.id === "kerosene") {
            if (m.installed) {
              extraBtns += `<button type="button" class="btn btn-sm ${m.enabled ? "btn-state-off" : "btn-state-on"}" data-slvk-act="toggle-kerosene" data-enable="${m.enabled ? "0" : "1"}">${m.enabled ? "끄기" : "켜기"}</button>`;
            }
            extraBtns += `<button type="button" class="btn btn-primary btn-sm" data-slvk-act="ko-embedded-kerosene" title="런처 내장 Kerosene 전체 한글팩(ko-KR.ini + zh-CN.ini 미러링) 원클릭 적용">내장 한글 적용</button>`;
            extraBtns += `<button type="button" class="btn btn-soft btn-sm" data-slvk-act="ko-json-kerosene" title="외부 JSON 또는 INI 파일로 Kerosene 한글화">외부 한글 파일</button>`;
          } else if (m.id === "truekeys" && m.installed) {
            extraBtns += `<button type="button" class="btn btn-sm ${m.enabled ? "btn-state-off" : "btn-state-on"}" data-slvk-act="toggle-tk" data-enable="${m.enabled ? "0" : "1"}">${m.enabled ? "끄기" : "켜기"}</button>`;
          } else if (m.id === "vice_kor_sub") {
            if (m.installed) {
              extraBtns += `<button type="button" class="btn btn-sm ${m.enabled ? "btn-state-off" : "btn-state-on"}" data-slvk-act="toggle-vks" data-enable="${m.enabled ? "0" : "1"}">${m.enabled ? "끄기" : "켜기"}</button>`;
            }
            extraBtns += `<button type="button" class="btn btn-soft btn-sm" data-slvk-act="goto-korsub">자막 설정</button>`;
          } else if (m.id === "evail_speedometer" && m.installed) {
            extraBtns += `<button type="button" class="btn btn-sm ${m.enabled ? "btn-state-off" : "btn-state-on"}" data-slvk-act="toggle-evail" data-enable="${m.enabled ? "0" : "1"}">${m.enabled ? "끄기" : "켜기"}</button>`;
          } else if (m.id === "lucia") {
            extraBtns += `<button type="button" class="btn btn-primary btn-sm" data-slvk-act="goto-lucia">외형모드 설정 · 설치</button>`;
            extraBtns += `<button type="button" class="btn btn-ghost btn-sm" data-slvk-act="pick-zip">ZIP·7z 교체</button>`;
          }

          const onlineBtn = m.repo
            ? `<button type="button" class="btn btn-soft btn-sm" data-slvk-act="online-update" data-id="${escHtml(m.id)}">${m.installed ? "업데이트" : "온라인 설치"}</button>`
            : "";
          const repoBtn = m.repo
            ? `<button type="button" class="btn btn-ghost btn-sm" data-slvk-act="open-repo" data-repo="${escHtml(m.repo)}">저장소</button>`
            : "";
          const removeBtn = m.installed
            ? `<button type="button" class="btn btn-danger-soft btn-sm" data-slvk-act="remove-builtin" data-id="${escHtml(m.id)}" data-name="${escHtml(m.name)}">제거</button>`
            : "";

          return `
            <li class="mod-tile" data-state="${state}">
              <div class="mod-tile-main">
                <div class="mod-tile-head">
                  <span class="mod-tile-name">${escHtml(m.name)}</span>
                  ${pill}
                  ${ver ? `<span class="mod-tile-ver num">${ver}</span>` : ""}
                  ${updBadge}
                </div>
                <div class="mod-tile-role">${escHtml(role)}</div>
                <div class="mod-tile-meta">${escHtml(m.detail)}</div>
                ${warnHtml}
              </div>
              <div class="mod-tile-actions">
                ${extraBtns}
                ${onlineBtn}
                ${repoBtn}
                ${removeBtn}
              </div>
            </li>
          `;
        })
        .join("");

      listEl.querySelectorAll<HTMLButtonElement>("button[data-slvk-act]").forEach((btn) => {
        btn.addEventListener("click", async () => {
          const act = btn.dataset.slvkAct;
          if (act === "open-repo" && btn.dataset.repo) {
            void invoke("open_url", { url: `https://github.com/${btn.dataset.repo}` });
            return;
          }
          if (act === "goto-korsub") {
            document.querySelector<HTMLButtonElement>('[data-subtab-group="mods"] [data-subtab="kor-sub"]')?.click();
            return;
          }
          if (act === "goto-lucia") {
            document.querySelector<HTMLButtonElement>('[data-subtab-group="mods"] [data-subtab="lucia"]')?.click();
            return;
          }
          if (act === "pick-zip") {
            byId("btn-slvk-pick-zip")?.click();
            return;
          }
          if (act === "ko-embedded-kerosene") {
            void handleEmbeddedKorean("kerosene");
            return;
          }
          if (act === "ko-json-kerosene") {
            void handleKoreanJsonPick("kerosene");
            return;
          }
          btn.disabled = true;
          try {
            if (act === "online-update" && btn.dataset.id) {
              const msg = await invoke<string>("install_builtin_mod_online", {
                vodkaDir: dir,
                gameDir: ctx.getGameDir(),
                dataDir: ctx.getDataDir(),
                id: btn.dataset.id,
              });
              ctx.toast(msg);
            } else if (act === "launch-lucia") {
              const msg = await invoke<string>("launch_lucia_installer", { vodkaDir: dir });
              ctx.toast(msg);
            } else if (act === "toggle-evail") {
              const enable = btn.dataset.enable === "1";
              const msg = await invoke<string>("toggle_evail_speedometer", {
                vodkaDir: dir,
                enable,
              });
              ctx.toast(msg);
            } else if (act === "toggle-vks") {
              const enable = btn.dataset.enable === "1";
              const msg = await invoke<string>("toggle_vice_kor_sub", {
                vodkaDir: dir,
                enable,
              });
              ctx.toast(msg);
            } else if (act === "remove-builtin" && btn.dataset.id) {
              const modName = btn.dataset.name || btn.dataset.id;
              if (!window.confirm(`${modName}을(를) 제거할까요?`)) {
                return;
              }
              const msg = await invoke<string>("remove_builtin_mod", {
                vodkaDir: dir,
                gameDir: ctx.getGameDir(),
                dataDir: ctx.getDataDir(),
                id: btn.dataset.id,
              });
              ctx.toast(msg);
            } else if (act === "toggle-kerosene") {
              const enable = btn.dataset.enable === "1";
              const msg = await invoke<string>("toggle_kerosene", {
                vodkaDir: dir,
                enable,
              });
              ctx.toast(msg);
            } else if (act === "toggle-tk") {
              const enable = btn.dataset.enable === "1";
              const msg = await invoke<string>("toggle_truekeys", {
                vodkaDir: dir,
                gameDir: ctx.getGameDir(),
                dataDir: ctx.getDataDir(),
                enable,
              });
              ctx.toast(msg);
            }
            await ctx.refreshAll?.();
            await refreshBuiltins();
            await renderConflicts();
          } catch (e) {
            ctx.toast(`작업 실패: ${e}`, true);
          } finally {
            btn.disabled = false;
          }
        });
      });
    } catch (e) {
      listEl.innerHTML = `<li class="component-row ctrl-row"><div class="component-sub">모드 목록 조회 실패: ${escHtml(String(e))}</div></li>`;
    }
  };

  byId("btn-slvk-refresh-builtins")?.addEventListener("click", () => {
    void refreshBuiltins();
    void renderConflicts();
  });

  byId("btn-slvk-check-all-updates")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    if (!dir) return;
    const btn = byId<HTMLButtonElement>("btn-slvk-check-all-updates");
    if (btn) btn.disabled = true;
    try {
      const updates = await invoke<BuiltinUpdateInfo[]>("check_all_builtin_updates", {
        vodkaDir: dir,
      });
      lastUpdates.clear();
      for (const u of updates) lastUpdates.set(u.id, u);
      const avail = updates.filter((u) => u.update_available).length;
      ctx.toast(`원격 저장소 확인 완료: ${updates.length}개 중 ${avail}개 업데이트 가능`);
      await refreshBuiltins();
    } catch (e) {
      ctx.toast(`업데이트 확인 실패: ${e}`, true);
    } finally {
      if (btn) btn.disabled = false;
    }
  });

  // --- 3. Vice-Kor-Sub 3.3.0 (Native Korean Subtitles) ---
  const setChip = (id: string, state: string, text: string) => {
    const el = byId(id);
    if (!el) return;
    el.dataset.state = state;
    el.textContent = text;
  };

  const refreshViceKorSub = async () => {
    const dir = ctx.getVodkaDir();
    if (!dir) {
      setChip("vks-chip-vise", "unknown", "VODKA 폴더 필요");
      setChip("vks-chip-sub", "unknown", "VODKA 폴더 필요");
      setChip("vks-chip-lyrics", "unknown", "VODKA 폴더 필요");
      return;
    }
    try {
      const st = await invoke<ViceKorSubStatus>("get_vice_kor_sub_status", { vodkaDir: dir });
      lastVksEnabled = st.sub_enabled;
      setChip(
        "vks-chip-vise",
        st.vise_installed ? "ok" : "warn",
        st.vise_installed ? `설치됨${st.vise_version ? ` (v${st.vise_version})` : ""}` : "미설치 (0.7.1+ 필요)"
      );
      setChip(
        "vks-chip-sub",
        st.sub_enabled ? "ok" : st.sub_installed ? "warn" : "warn",
        st.sub_enabled
          ? `활성화됨${st.sub_version ? ` (v${st.sub_version})` : ""}`
          : st.sub_installed
            ? "비활성화됨"
            : "미설치"
      );
      setChip("vks-chip-lyrics", st.has_lyrics ? "ok" : "unknown", st.has_lyrics ? "lyrics.tsv 적용됨" : "미연결 (선택)");

      notifyPreflight();
      const cfg = await invoke<ViceSubSettings>("get_vice_kor_sub_settings", { vodkaDir: dir });
      lastVksSettings = cfg;
      const setChk = (id: string, v: boolean) => {
        const el = byId<HTMLInputElement>(id);
        if (el) el.checked = v;
      };
      const setNum = (id: string, v: number) => {
        const el = byId<HTMLInputElement>(id);
        if (el) el.value = String(v);
      };
      setChk("vks-opt-enabled", cfg.enabled);
      setChk("vks-opt-dual", cfg.dual_voices);
      setChk("vks-opt-radio", cfg.radio_enabled);
      setChk("vks-opt-dispatch", cfg.dispatch_enabled);
      setChk("vks-opt-lyrics", cfg.lyrics_enabled);
      setChk("vks-opt-backdrop", cfg.backdrop);
      setNum("vks-opt-size", cfg.dialogue_size);
      setNum("vks-opt-x", cfg.dialogue_x);
      setNum("vks-opt-y", cfg.dialogue_y);
      setNum("vks-opt-opacity", cfg.dialogue_opacity);
      setNum("vks-opt-outline", cfg.outline);
      setNum("vks-opt-hold", cfg.dialogue_hold_ms);
    } catch (e) {
      setChip("vks-chip-sub", "error", `오류: ${e}`);
    }
  };

  byId("btn-vks-refresh")?.addEventListener("click", () => void refreshViceKorSub());

  byId("btn-vks-install-vise")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    if (!dir) return;
    try {
      const msg = await invoke<string>("ensure_vise_online", {
        vodkaDir: dir,
        forceUpdate: true,
      });
      ctx.toast(msg);
      await refreshViceKorSub();
      await refreshBuiltins();
    } catch (e) {
      ctx.toast(`VISE 설치 실패: ${e}`, true);
    }
  });

  byId("btn-vks-install-zip")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    if (!dir) return;
    const picked = await open({
      multiple: false,
      filters: [{ name: "Vice-Kor-Sub ZIP", extensions: ["zip"] }],
    });
    if (!picked || Array.isArray(picked)) return;
    try {
      const msg = await invoke<string>("install_vice_kor_sub_zip", {
        vodkaDir: dir,
        zipPath: picked,
        autoInstallVise: true,
      });
      ctx.toast(msg);
      await refreshViceKorSub();
      await refreshBuiltins();
      await renderConflicts();
    } catch (e) {
      ctx.toast(`Vice-Kor-Sub 설치 실패: ${e}`, true);
    }
  });

  byId("btn-vks-toggle")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    if (!dir) return;
    try {
      const msg = await invoke<string>("toggle_vice_kor_sub", {
        vodkaDir: dir,
        enable: !lastVksEnabled,
      });
      ctx.toast(msg);
      await refreshViceKorSub();
    } catch (e) {
      ctx.toast(`토글 실패: ${e}`, true);
    }
  });

  byId("btn-vks-import-lyrics")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    if (!dir) return;
    const picked = await open({
      multiple: false,
      filters: [{ name: "가사 파일 (TSV)", extensions: ["tsv"] }],
    });
    if (!picked || Array.isArray(picked)) return;
    try {
      const msg = await invoke<string>("import_vice_kor_sub_lyrics", {
        vodkaDir: dir,
        srcPath: picked,
      });
      ctx.toast(msg);
      await refreshViceKorSub();
    } catch (e) {
      ctx.toast(`가사 연결 실패: ${e}`, true);
    }
  });

  byId("btn-vks-restore")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    if (!dir) return;
    try {
      const msg = await invoke<string>("restore_vice_kor_sub", { vodkaDir: dir });
      ctx.toast(msg);
      await refreshViceKorSub();
      await refreshBuiltins();
    } catch (e) {
      ctx.toast(`복원 실패: ${e}`, true);
    }
  });

  byId("btn-vks-save-settings")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    if (!dir) return;
    const getChk = (id: string) => byId<HTMLInputElement>(id)?.checked ?? false;
    const getNum = (id: string, fallback: number) => {
      const raw = byId<HTMLInputElement>(id)?.value;
      const n = raw === undefined || raw.trim() === "" ? NaN : Number(raw);
      return Number.isFinite(n) ? n : fallback;
    };
    const settings: ViceSubSettings = {
      enabled: getChk("vks-opt-enabled"),
      dual_voices: getChk("vks-opt-dual"),
      dialogue_hold_ms: getNum("vks-opt-hold", 3000),
      outline: getNum("vks-opt-outline", 60),
      backdrop: getChk("vks-opt-backdrop"),
      ambient: lastVksSettings?.ambient ?? true,
      officers: getChk("vks-opt-dispatch"),
      central: getChk("vks-opt-dispatch"),
      air: getChk("vks-opt-dispatch"),
      dialogue_x: getNum("vks-opt-x", 50),
      dialogue_y: getNum("vks-opt-y", 92),
      dialogue_size: getNum("vks-opt-size", 26),
      dialogue_opacity: getNum("vks-opt-opacity", 100),
      dialogue_language: lastVksSettings?.dialogue_language ?? 1,
      radio_enabled: getChk("vks-opt-radio"),
      lyrics_enabled: getChk("vks-opt-lyrics"),
      dispatch_enabled: getChk("vks-opt-dispatch"),
    };
    try {
      const msg = await invoke<string>("save_vice_kor_sub_settings", {
        vodkaDir: dir,
        settings,
      });
      ctx.toast(msg);
    } catch (e) {
      ctx.toast(`자막 설정 저장 실패: ${e}`, true);
    }
  });

  // --- 4. TrueKeys Visual Editor (Default / Gall Preset + Realtime Save) & Unified Mod Hotkeys ---
  let lastTkPayload: TrueKeysConfigPayload | null = null;

  const TK_SECTION_LABELS: Record<string, string> = {
    common: "공통 키 (common)",
    foot: "도보 조작 (foot)",
    "aim : -": "조준 (aim)",
    "wheel : -": "무기 휠 (wheel)",
    vehicle: "차량 공통 (vehicle)",
    "car : vehicle": "자동차 (car)",
    "motorbike : vehicle": "오토바이 (motorbike)",
    "bicycle : vehicle": "자전거 (bicycle)",
    "boat : vehicle": "보트 (boat)",
    "heli : vehicle": "헬리콥터 (heli)",
    "plane : vehicle": "비행기 (plane)",
    "passenger : vehicle": "동승자 (passenger)",
    "menu : -": "메뉴 탐색 (menu)",
    "map : -": "지도 (map)",
    "phone_wasd : -": "휴대폰 (phone)",
    "radio : -": "라디오 (radio)",
    "minigame : -": "미니게임 (minigame)",
    native: "네이티브 액션 매핑 (native)",
  };

  const renderTkVisualOptions = (payload: TrueKeysConfigPayload, dir: string) => {
    const optEl = byId("tk-visual-options");
    if (!optEl) return;
    const mouse = payload.sections["mouse"] || {};
    const opts = payload.sections["options"] || {};

    type OptDef =
      | { kind: "num"; sec: "mouse" | "options"; key: string; title: string; desc: string; val: string; step: string; min: string; max: string }
      | { kind: "bool"; sec: "mouse" | "options"; key: string; title: string; desc: string; val: string; onVal: string; offVal: string }
      | { kind: "select"; sec: "mouse" | "options"; key: string; title: string; desc: string; val: string; choices: [string, string][] };

    const defs: OptDef[] = [
      { kind: "num", sec: "mouse", key: "sensitivity", title: "일반 시점 감도", desc: "기본 마우스 시점 이동 속도", val: mouse["sensitivity"] ?? "0.5", step: "0.05", min: "0.05", max: "5" },
      { kind: "num", sec: "mouse", key: "aim_sensitivity", title: "조준 감도 배율", desc: "정조준 상태 마우스 감도", val: mouse["aim_sensitivity"] ?? "1.0", step: "0.05", min: "0.1", max: "5" },
      { kind: "num", sec: "mouse", key: "vehicle_sensitivity", title: "차량 시점 감도", desc: "차량 탑승 시 마우스 감도", val: mouse["vehicle_sensitivity"] ?? "1.0", step: "0.05", min: "0.1", max: "5" },
      { kind: "bool", sec: "mouse", key: "invert_y", title: "Y축 상하 반전", desc: "마우스 상하 시점 방향 반전", val: mouse["invert_y"] ?? "false", onVal: "true", offVal: "false" },
      { kind: "select", sec: "mouse", key: "vehicle_auto_center", title: "차량 카메라 자동 정렬", desc: "주행 중 시점 자동 중앙 복귀", val: mouse["vehicle_auto_center"] ?? "auto", choices: [["auto", "자동 (auto)"], ["on", "켜기 (on)"], ["off", "끄기 (off)"]] },
      { kind: "bool", sec: "mouse", key: "menu_cursor", title: "메뉴 마우스 커서", desc: "일시정지·지도 화면에서 마우스 포인터 표시", val: mouse["menu_cursor"] ?? "true", onVal: "true", offVal: "false" },
      { kind: "bool", sec: "mouse", key: "confine_cursor", title: "창 안에 커서 가두기", desc: "듀얼 모니터에서 커서 이탈 방지", val: mouse["confine_cursor"] ?? "true", onVal: "true", offVal: "false" },
      { kind: "num", sec: "options", key: "tap_ms", title: "짧게 누르기 판정 (ms)", desc: "탭 입력 인식 시간 (기본 120ms)", val: opts["tap_ms"] ?? "120", step: "10", min: "40", max: "500" },
      { kind: "num", sec: "options", key: "hold_ms", title: "길게 누르기 판정 (ms)", desc: "홀드 입력 인식 시간 (기본 220ms)", val: opts["hold_ms"] ?? "220", step: "10", min: "80", max: "800" },
      { kind: "num", sec: "options", key: "map_pan_speed", title: "지도 드래그 속도", desc: "지도 화면 이동 속도 (기본 300)", val: opts["map_pan_speed"] ?? "300", step: "20", min: "50", max: "1000" },
    ];

    optEl.innerHTML = defs
      .map((d) => {
        let ctrl = "";
        if (d.kind === "num") {
          ctrl = `<input type="number" class="hk-key-input" style="width:92px;" data-tk-opt-sec="${d.sec}" data-tk-opt-key="${d.key}" value="${escHtml(d.val)}" step="${d.step}" min="${d.min}" max="${d.max}" />`;
        } else if (d.kind === "bool") {
          const isOn = d.val.toLowerCase() === "true" || d.val.toLowerCase() === "on" || d.val === "1";
          ctrl = `<button type="button" class="btn btn-xs ${isOn ? "btn-state-on" : "btn-soft"}" data-tk-opt-bool="1" data-tk-opt-sec="${d.sec}" data-tk-opt-key="${d.key}" data-on="${d.onVal}" data-off="${d.offVal}" data-cur="${isOn ? "1" : "0"}">${isOn ? "켜짐" : "꺼짐"}</button>`;
        } else {
          ctrl = `<select class="hk-key-input" style="width:128px; text-align:left;" data-tk-opt-sec="${d.sec}" data-tk-opt-key="${d.key}">${d.choices
            .map(([v, lbl]) => `<option value="${escHtml(v)}" ${d.val.toLowerCase() === v ? "selected" : ""}>${escHtml(lbl)}</option>`)
            .join("")}</select>`;
        }
        return `
          <div class="tk-opt-card">
            <div class="tk-opt-info">
              <div class="hk-row-title">${escHtml(d.title)}</div>
              <div class="hk-row-desc">${escHtml(d.desc)}</div>
            </div>
            <div class="hk-row-ctrl">${ctrl}</div>
          </div>
        `;
      })
      .join("");

    optEl.querySelectorAll<HTMLInputElement | HTMLSelectElement>("[data-tk-opt-key]:not([data-tk-opt-bool])").forEach((el) => {
      el.addEventListener("change", async () => {
        const sec = el.dataset.tkOptSec;
        const key = el.dataset.tkOptKey;
        if (!sec || !key) return;
        try {
          const msg = await invoke<string>("update_truekeys_option", {
            vodkaDir: dir,
            gameDir: ctx.getGameDir(),
            section: sec,
            key,
            value: el.value,
          });
          ctx.toast(msg);
          await refreshTrueKeys();
        } catch (e) {
          ctx.toast(`옵션 저장 실패: ${e}`, true);
        }
      });
    });

    optEl.querySelectorAll<HTMLButtonElement>("button[data-tk-opt-bool]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const sec = btn.dataset.tkOptSec;
        const key = btn.dataset.tkOptKey;
        const nextOn = btn.dataset.cur !== "1";
        const val = nextOn ? btn.dataset.on || "true" : btn.dataset.off || "false";
        if (!sec || !key) return;
        try {
          const msg = await invoke<string>("update_truekeys_option", {
            vodkaDir: dir,
            gameDir: ctx.getGameDir(),
            section: sec,
            key,
            value: val,
          });
          ctx.toast(msg);
          btn.dataset.cur = nextOn ? "1" : "0";
          btn.textContent = nextOn ? "켜짐" : "꺼짐";
          btn.className = `btn btn-xs ${nextOn ? "btn-state-on" : "btn-soft"}`;
          await refreshTrueKeys();
        } catch (e) {
          ctx.toast(`옵션 저장 실패: ${e}`, true);
        }
      });
    });
  };

  const renderTkVisualBindings = (payload: TrueKeysConfigPayload, dir: string) => {
    const wrap = byId("tk-visual-bindings");
    if (!wrap) return;
    const query = (byId<HTMLInputElement>("tk-bind-search")?.value || "").trim().toLowerCase();
    const filtered = payload.bindings.filter((b) => {
      if (!query) return true;
      return (
        b.key.toLowerCase().includes(query) ||
        b.value.toLowerCase().includes(query) ||
        b.section.toLowerCase().includes(query)
      );
    });

    if (!filtered.length) {
      wrap.innerHTML = `<p class="subtext">검색 조건과 일치하는 TrueKeys 키 바인딩이 없습니다.</p>`;
      return;
    }

    const groups = new Map<string, TrueKeysBindingRow[]>();
    for (const row of filtered) {
      let arr = groups.get(row.section);
      if (!arr) {
        arr = [];
        groups.set(row.section, arr);
      }
      arr.push(row);
    }

    const openSections = new Set<string>();
    wrap.querySelectorAll<HTMLDetailsElement>("details.hk-accordion[open]").forEach((d) => {
      if (d.dataset.tkSec) openSections.add(d.dataset.tkSec);
    });

    const parts: string[] = [];
    for (const [sec, rows] of groups.entries()) {
      const label = TK_SECTION_LABELS[sec] || `[${sec}]`;
      const isOpen = query.length > 0 || (openSections.size > 0 ? openSections.has(sec) : sec === "foot" || sec === "vehicle");
      const rowsHtml = rows
        .map(
          (r) => `
          <div class="hk-row">
            <div class="hk-row-info">
              <div class="hk-row-title" style="font-size:13px; word-break:break-word;">${escHtml(r.value || "(빈 매핑)")}</div>
            </div>
            <div class="hk-row-ctrl">
              <input
                type="text"
                class="hk-key-input"
                data-tk-line="${r.line_index}"
                value="${escHtml(r.key)}"
                title="클릭 후 원하는 키를 누르면 즉시 저장됩니다"
              />
            </div>
          </div>
        `
        )
        .join("");
      parts.push(`
        <details class="hk-accordion" data-tk-sec="${escHtml(sec)}" ${isOpen ? "open" : ""}>
          <summary class="hk-accordion-head">
            <div class="hk-acc-left">
              <span class="hk-acc-chevron" aria-hidden="true">▸</span>
              <strong class="hk-acc-title">${escHtml(label)}</strong>
              <span class="state-badge state-badge-muted num">${rows.length}개</span>
            </div>
          </summary>
          <div class="hk-accordion-body">${rowsHtml}</div>
        </details>
      `);
    }
    wrap.innerHTML = parts.join("");

    wrap.querySelectorAll<HTMLInputElement>("input[data-tk-line]").forEach((inp) => {
      let lastSaved = inp.value.trim();
      const saveLine = async (newKey: string) => {
        const clean = newKey.trim();
        const lineIdx = Number(inp.dataset.tkLine);
        if (Number.isNaN(lineIdx) || !clean || clean === lastSaved) return;
        try {
          const msg = await invoke<string>("rebind_truekeys_line", {
            vodkaDir: dir,
            gameDir: ctx.getGameDir(),
            lineIndex: lineIdx,
            newKey: clean,
          });
          lastSaved = clean;
          inp.classList.add("hk-saved-flash");
          setTimeout(() => inp.classList.remove("hk-saved-flash"), 700);
          ctx.toast(msg);
          await refreshTrueKeys();
        } catch (e) {
          inp.value = lastSaved;
          ctx.toast(`키 변경 실패: ${e}`, true);
        }
      };
      inp.addEventListener("focus", () => inp.select());
      inp.addEventListener("keydown", (ev) => {
        const captured = keyEventToTrueKeysLabel(ev);
        if (!captured) return;
        ev.preventDefault();
        inp.value = captured;
        void saveLine(captured);
      });
      inp.addEventListener("change", () => {
        void saveLine(inp.value);
      });
    });
  };

  const refreshTrueKeys = async () => {
    const dir = ctx.getVodkaDir();
    const statusEl = byId("tk-status-text");
    const editor = byId<HTMLTextAreaElement>("tk-raw-editor");
    if (!dir) {
      if (statusEl) statusEl.textContent = "VODKA 폴더를 먼저 지정해 주세요.";
      return;
    }
    try {
      const payload = await invoke<TrueKeysConfigPayload>("get_truekeys_config", {
        vodkaDir: dir,
        gameDir: ctx.getGameDir(),
        dataDir: ctx.getDataDir(),
      });
      lastTkPayload = payload;
      lastTkEnabled = payload.enabled;
      lastTkProblems = payload.hooked_in_game_dir ? payload.status_problems : 0;
      notifyPreflight();

      // 1) TrueKeys 상태 타일 (초록=활성, 빨강=비활성, 중립=미설치)
      const tkTile = byId("tk-state-tile");
      const tkPill = byId("tk-pill-main");
      const tkToggleBtn = byId<HTMLButtonElement>("btn-tk-toggle");
      const tkPickGameBtn = byId<HTMLButtonElement>("btn-tk-pick-game");
      const tkState = !payload.installed ? "uninstalled" : payload.hooked_in_game_dir ? "active" : "disabled";
      if (tkTile) tkTile.dataset.state = tkState;
      const hasParseErr = payload.hooked_in_game_dir && payload.status_problems > 0;
      if (tkPill) {
        tkPill.textContent = !payload.installed
          ? "미설치 (원클릭 가능)"
          : hasParseErr
            ? `설정 오류 ${payload.status_problems}건`
            : payload.hooked_in_game_dir
              ? "게임 폴더 적용됨"
              : "미적용 (비활성)";
        tkPill.className = `state-badge ${hasParseErr ? "state-badge-warn" : tkState === "active" ? "state-badge-ok" : tkState === "disabled" ? "state-badge-off" : "state-badge-muted"}`;
      }
      const needsGameDir = !payload.game_dir || !payload.amd_loader_present;
      if (tkPickGameBtn) {
        tkPickGameBtn.style.display = needsGameDir ? "inline-flex" : "none";
      }
      if (statusEl) {
        if (!payload.game_dir) {
          statusEl.textContent = "게임 원본 폴더 미지정 · 오른쪽 '게임 폴더 지정' 버튼으로 game_scarlett_master.exe 폴더를 선택해 주세요.";
        } else if (!payload.amd_loader_present) {
          statusEl.textContent = "지정 폴더에 amd_fidelityfx_loader_xbox.dll 없음 · VODKA 폴더가 아닌 게임 원본 폴더를 선택해 주세요.";
        } else if (payload.hooked_in_game_dir) {
          const extra = payload.status_txt ? ` · 상태: ${payload.status_txt}` : "";
          const errHint = hasParseErr
            ? ` · ⚠ truekeys.ini 파싱 오류 ${payload.status_problems}건 감지: 아래 'TrueKeys (기본)' 또는 'TrueKeys (갤산)' 프리셋을 다시 적용해 복구하세요.`
            : "";
          statusEl.textContent = `게임 폴더 적용됨 (amd_fidelityfx_loader_xbox.dll 프록시 활성) · 설정 파일: ${payload.ini_path}${extra}${errHint}`;
        } else if (payload.installed) {
          statusEl.textContent = "게임 폴더 미적용 · 'TrueKeys 켜기' 또는 프리셋 클릭 시 자동 설치(vodka = on)됩니다.";
        } else {
          statusEl.textContent = "별도 다운로드 불필요 · '자동 설치 및 켜기' 또는 기본/갤산 프리셋 클릭 시 최신 TrueKeys를 자동 받아 적용해요.";
        }
      }
      if (tkToggleBtn) {
        tkToggleBtn.disabled = needsGameDir && !payload.enabled;
        if (payload.enabled) {
          tkToggleBtn.textContent = "TrueKeys 끄기";
          tkToggleBtn.className = "btn btn-sm btn-state-off";
        } else if (!payload.installed) {
          tkToggleBtn.textContent = "자동 설치 및 켜기";
          tkToggleBtn.className = "btn btn-sm btn-primary";
        } else {
          tkToggleBtn.textContent = "TrueKeys 켜기";
          tkToggleBtn.className = "btn btn-sm btn-state-on";
        }
      }

      // 2) VODKA 내장 키마 연동 상태 타일 (충돌 여부 직관화)
      const vkTile = byId("tk-vodka-kbm-tile");
      const vkPill = byId("tk-pill-vodka");
      const vkDesc = byId("tk-vodka-kbm-desc");
      const vkSyncBtn = byId<HTMLButtonElement>("btn-tk-sync-vodka");
      const vkEnabled = payload.vodka_kbm_enabled;
      if (payload.enabled && vkEnabled === true) {
        if (vkTile) vkTile.dataset.state = "disabled"; // 빨강 경고 (충돌!)
        if (vkPill) {
          vkPill.textContent = "충돌 위험 (켜짐)";
          vkPill.className = "state-badge state-badge-off";
        }
        if (vkDesc) vkDesc.textContent = "bindings.ini Enabled = 1 · TrueKeys와 동시 활성화되어 충돌합니다!";
        if (vkSyncBtn) vkSyncBtn.style.display = "inline-flex";
      } else if (vkEnabled === false) {
        if (vkTile) vkTile.dataset.state = "active"; // 초록 (안전하게 비활성화됨)
        if (vkPill) {
          vkPill.textContent = "비활성화됨 (안전)";
          vkPill.className = "state-badge state-badge-ok";
        }
        if (vkDesc) vkDesc.textContent = "bindings.ini Enabled = 0 · TrueKeys와 충돌 없이 정상 연동됨";
        if (vkSyncBtn) vkSyncBtn.style.display = "none";
      } else {
        if (vkTile) vkTile.dataset.state = vkEnabled === true ? "active" : "uninstalled";
        if (vkPill) {
          vkPill.textContent = vkEnabled === true ? "활성 (Enabled = 1)" : "파일 미생성";
          vkPill.className = `state-badge ${vkEnabled === true ? "state-badge-ok" : "state-badge-muted"}`;
        }
        if (vkDesc) {
          vkDesc.textContent =
            vkEnabled === true
              ? "현재 TrueKeys가 꺼져 있어 VODKA 내장 키마가 동작 중이에요."
              : "bindings.ini가 아직 생성되지 않았어요.";
        }
        if (vkSyncBtn) vkSyncBtn.style.display = "none";
      }

      // 3) 프리셋 배지 & 버튼 강조
      const presetBadge = byId("tk-preset-badge");
      const btnDef = byId("btn-tk-apply-default");
      const btnGall = byId("btn-tk-apply-gall");
      if (presetBadge) {
        presetBadge.textContent =
          payload.active_preset === "default"
            ? "현재: TrueKeys (기본)"
            : payload.active_preset === "gall"
              ? "현재: TrueKeys (갤산)"
              : "현재: 사용자 커스텀";
        presetBadge.className = "state-badge state-badge-ok";
      }
      btnDef?.classList.toggle("btn-primary", payload.active_preset === "default");
      btnDef?.classList.toggle("btn-soft", payload.active_preset !== "default");
      btnGall?.classList.toggle("btn-primary", payload.active_preset === "gall");
      btnGall?.classList.toggle("btn-soft", payload.active_preset !== "gall");

      // 4) 비주얼 옵션 + 바인딩 + 원본 에디터
      renderTkVisualOptions(payload, dir);
      renderTkVisualBindings(payload, dir);
      if (editor) editor.value = payload.raw_text;
    } catch (e) {
      if (statusEl) statusEl.textContent = `조회 오류: ${e}`;
    }
  };

  byId("btn-tk-refresh")?.addEventListener("click", () => void refreshTrueKeys());
  byId("tk-bind-search")?.addEventListener("input", () => {
    const dir = ctx.getVodkaDir();
    if (lastTkPayload && dir) renderTkVisualBindings(lastTkPayload, dir);
  });
  byId("btn-tk-expand-all")?.addEventListener("click", () => {
    document.querySelectorAll<HTMLDetailsElement>("#tk-visual-bindings details.hk-accordion").forEach((d) => {
      d.open = true;
    });
  });
  byId("btn-tk-collapse-all")?.addEventListener("click", () => {
    document.querySelectorAll<HTMLDetailsElement>("#tk-visual-bindings details.hk-accordion").forEach((d) => {
      d.open = false;
    });
  });

  byId("btn-tk-sync-vodka")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    if (!dir) return;
    try {
      const msg = await invoke<string>("toggle_truekeys", {
        vodkaDir: dir,
        gameDir: ctx.getGameDir(),
        dataDir: ctx.getDataDir(),
        enable: true,
      });
      ctx.toast(msg);
      await refreshTrueKeys();
      await renderConflicts();
    } catch (e) {
      ctx.toast(`내장 키마 비활성화 실패: ${e}`, true);
    }
  });

  byId("btn-tk-pick-game")?.addEventListener("click", async () => {
    const selected = await open({ directory: true, multiple: false, title: "게임 원본 폴더 선택 (game_scarlett_master.exe · amd_fidelityfx_loader_xbox.dll)" });
    if (!selected || Array.isArray(selected)) return;
    try {
      await invoke<string>("set_game_dir", { path: selected });
      ctx.toast("게임 원본 폴더를 저장했습니다.");
      await ctx.refreshAll?.();
      await refreshTrueKeys();
      await renderConflicts();
    } catch (e) {
      ctx.toast(`게임 폴더 저장 실패: ${e}`, true);
    }
  });

  byId("btn-tk-toggle")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    if (!dir) return;
    const btn = byId<HTMLButtonElement>("btn-tk-toggle");
    if (btn) {
      btn.disabled = true;
      btn.textContent = lastTkEnabled ? "비활성화 중..." : "자동 설치·적용 중...";
    }
    try {
      const msg = await invoke<string>("toggle_truekeys", {
        vodkaDir: dir,
        gameDir: ctx.getGameDir(),
        dataDir: ctx.getDataDir(),
        enable: !lastTkEnabled,
      });
      ctx.toast(msg);
      await refreshTrueKeys();
      await refreshBuiltins();
      await renderConflicts();
    } catch (e) {
      ctx.toast(`TrueKeys 전환 실패: ${e}`, true);
      await refreshTrueKeys();
    } finally {
      if (btn) btn.disabled = false;
    }
  });

  byId("btn-tk-apply-default")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    if (!dir) return;
    const btn = byId<HTMLButtonElement>("btn-tk-apply-default");
    if (btn) {
      btn.disabled = true;
      btn.textContent = "설치·적용 중...";
    }
    try {
      const msg = await invoke<string>("apply_truekeys_default_preset", {
        vodkaDir: dir,
        gameDir: ctx.getGameDir(),
        dataDir: ctx.getDataDir(),
      });
      ctx.toast(msg);
      await refreshTrueKeys();
      await refreshBuiltins();
      await renderConflicts();
    } catch (e) {
      ctx.toast(`기본 프리셋 적용 실패: ${e}`, true);
    } finally {
      if (btn) {
        btn.disabled = false;
        btn.textContent = "TrueKeys (기본)";
      }
    }
  });

  byId("btn-tk-apply-gall")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    if (!dir) return;
    const btn = byId<HTMLButtonElement>("btn-tk-apply-gall");
    if (btn) {
      btn.disabled = true;
      btn.textContent = "설치·적용 중...";
    }
    try {
      const msg = await invoke<string>("apply_truekeys_gall_preset", {
        vodkaDir: dir,
        gameDir: ctx.getGameDir(),
        dataDir: ctx.getDataDir(),
      });
      ctx.toast(msg);
      await refreshTrueKeys();
      await refreshBuiltins();
      await renderConflicts();
    } catch (e) {
      ctx.toast(`갤산 프리셋 적용 실패: ${e}`, true);
    } finally {
      if (btn) {
        btn.disabled = false;
        btn.textContent = "TrueKeys (갤산)";
      }
    }
  });

  byId("btn-tk-import-ini")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    if (!dir) return;
    const picked = await open({
      multiple: false,
      filters: [{ name: "INI 파일", extensions: ["ini", "txt"] }],
    });
    if (!picked || Array.isArray(picked)) return;
    try {
      const msg = await invoke<string>("import_truekeys_ini", {
        vodkaDir: dir,
        gameDir: ctx.getGameDir(),
        srcPath: picked,
      });
      ctx.toast(msg);
      await refreshTrueKeys();
    } catch (e) {
      ctx.toast(`INI 불러오기 실패: ${e}`, true);
    }
  });

  byId("btn-tk-save-raw")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    const editor = byId<HTMLTextAreaElement>("tk-raw-editor");
    if (!dir || !editor) return;
    try {
      const msg = await invoke<string>("save_truekeys_raw", {
        vodkaDir: dir,
        gameDir: ctx.getGameDir(),
        rawText: editor.value,
      });
      ctx.toast(msg);
      await refreshTrueKeys();
    } catch (e) {
      ctx.toast(`truekeys.ini 저장 실패: ${e}`, true);
    }
  });

  const keyEventToTrueKeysLabel = (ev: KeyboardEvent): string | null => {
    const code = ev.code;
    const key = ev.key;
    if (/^F([1-9]|1[0-9]|2[0-4])$/.test(key)) return key;
    if (code.startsWith("Key") && code.length === 4) return code.slice(3).toUpperCase();
    if (code.startsWith("Digit") && code.length === 6) return code.slice(5);
    if (code.startsWith("Numpad")) {
      const rest = code.slice(6);
      if (/^[0-9]$/.test(rest)) return `Num${rest}`;
      if (rest === "Add") return "NumAdd";
      if (rest === "Subtract") return "NumSub";
      if (rest === "Multiply") return "NumMul";
      if (rest === "Divide") return "NumDiv";
      if (rest === "Decimal") return "NumDecimal";
      if (rest === "Enter") return "Enter";
    }
    const codeMap: Record<string, string> = {
      Escape: "Esc",
      CapsLock: "CapsLock",
      ControlLeft: "LCtrl",
      ControlRight: "RCtrl",
      ShiftLeft: "LShift",
      ShiftRight: "RShift",
      AltLeft: "LAlt",
      AltRight: "RAlt",
      Insert: "Insert",
      Home: "Home",
      End: "End",
      PageUp: "PageUp",
      PageDown: "PageDown",
      Delete: "Delete",
      Backspace: "Backspace",
      Tab: "Tab",
      Enter: "Enter",
      Space: "Space",
      Pause: "Pause",
      ArrowUp: "Up",
      ArrowDown: "Down",
      ArrowLeft: "Left",
      ArrowRight: "Right",
      Comma: "Comma",
      Period: "Period",
      Minus: "Minus",
      Equal: "Equals",
      Semicolon: "Semicolon",
      Quote: "Quote",
      Slash: "Slash",
      Backslash: "Backslash",
      Backquote: "Grave",
      BracketLeft: "LBracket",
      BracketRight: "RBracket",
    };
    if (codeMap[code]) return codeMap[code];
    return null;
  };

  const keyEventToLabel = (ev: KeyboardEvent): string | null => {
    const code = ev.code;
    const key = ev.key;
    if (key === "Escape") return "없음";
    if (/^F([1-9]|1[0-9]|2[0-4])$/.test(key)) return key;
    if (code.startsWith("Numpad")) {
      const rest = code.slice(6);
      if (/^[0-9]$/.test(rest)) return `Num${rest}`;
      if (rest === "Add") return "NumAdd";
      if (rest === "Subtract") return "NumSub";
      if (rest === "Multiply") return "NumMul";
      if (rest === "Divide") return "NumDiv";
      if (rest === "Decimal") return "NumDec";
    }
    const map: Record<string, string> = {
      Insert: "Insert",
      Home: "Home",
      End: "End",
      PageUp: "PageUp",
      PageDown: "PageDown",
      Delete: "Delete",
      Backspace: "Backspace",
      Tab: "Tab",
      Enter: "Enter",
      Space: "Space",
      Pause: "Pause",
      PrintScreen: "PrintScreen",
      ArrowUp: "Up",
      ArrowDown: "Down",
      ArrowLeft: "Left",
      ArrowRight: "Right",
      ControlLeft: "Ctrl",
      ControlRight: "Ctrl",
      ShiftLeft: "Shift",
      ShiftRight: "Shift",
      AltLeft: "Alt",
      AltRight: "Alt",
    };
    if (map[code]) return map[code];
    // [H15] Map physical Key*/Digit* codes before ev.key so Korean IME binds cleanly
    const keyCodeMatch = /^Key([A-Z])$/.exec(code);
    if (keyCodeMatch) return keyCodeMatch[1];
    const digitCodeMatch = /^Digit([0-9])$/.exec(code);
    if (digitCodeMatch) return digitCodeMatch[1];
    if (map[key]) return map[key];
    if (key.length === 1 && /[a-zA-Z0-9]/.test(key)) return key.toUpperCase();
    return null;
  };

  const refreshModHotkeys = async () => {
    const dir = ctx.getVodkaDir();
    const listEl = byId("mod-hotkeys-list");
    if (!listEl) return;
    if (!dir) {
      listEl.innerHTML = `<p class="subtext">VODKA 폴더를 먼저 지정해 주세요.</p>`;
      return;
    }
    try {
      const entries = await invoke<ModHotkeyEntry[]>("get_all_mod_hotkeys", { vodkaDir: dir });
      if (!entries.length) {
        listEl.innerHTML = `<p class="subtext">단축키를 설정할 수 있는 설치된 모드가 없습니다.</p>`;
        return;
      }

      // Group entries by mod_id preserving insertion order
      const groups = new Map<string, { modName: string; configPath: string; items: ModHotkeyEntry[] }>();
      for (const e of entries) {
        let g = groups.get(e.mod_id);
        if (!g) {
          g = { modName: e.mod_name, configPath: e.config_path, items: [] };
          groups.set(e.mod_id, g);
        }
        g.items.push(e);
      }

      const openState = new Set<string>();
      listEl.querySelectorAll<HTMLDetailsElement>("details.hk-accordion[open]").forEach((d) => {
        if (d.dataset.modId) openState.add(d.dataset.modId);
      });

      let groupIdx = 0;
      const htmlParts: string[] = [];
      for (const [modId, g] of groups.entries()) {
        const conflictCount = g.items.filter((i) => i.conflict_with.length > 0).length;
        const activeCount = g.items.filter((i) => i.key_name && i.key_name !== "없음").length;
        const shouldOpen = openState.size > 0 ? openState.has(modId) : groupIdx === 0 || conflictCount > 0;
        groupIdx++;

        const rowsHtml = g.items
          .map((e, idx) => {
            const rowKey = `${modId}::${e.key_id}::${idx}`;
            const hasConflict = e.conflict_with.length > 0;
            const conflictHtml = hasConflict
              ? `<div class="hk-conflict-note">⚠ 중복 충돌: ${escHtml(e.conflict_with.join(", "))}</div>`
              : "";
            return `
              <div class="hk-row ${hasConflict ? "hk-row-conflict" : ""}">
                <div class="hk-row-info">
                  <div class="hk-row-title">${escHtml(e.action)}</div>
                  <div class="hk-row-desc">${escHtml(e.description)}</div>
                  ${conflictHtml}
                </div>
                <div class="hk-row-ctrl">
                  <input
                    type="text"
                    class="hk-key-input"
                    data-hk-row="${escHtml(rowKey)}"
                    data-mod-id="${escHtml(e.mod_id)}"
                    data-key-id="${escHtml(e.key_id)}"
                    data-section="${escHtml(e.section)}"
                    value="${escHtml(e.key_name)}"
                    placeholder="키 누르기"
                    ${e.editable ? "" : "disabled"}
                    title="클릭 후 원하는 키를 누르면 즉시 저장됩니다 (Esc: 해제)"
                  />
                  ${
                    e.editable
                      ? `<button type="button" class="btn btn-ghost btn-xs" data-hk-clear="1" data-mod-id="${escHtml(e.mod_id)}" data-key-id="${escHtml(e.key_id)}" data-section="${escHtml(e.section)}" ${e.key_name === "없음" ? "disabled" : ""} title="키 지정 없애기">해제</button>`
                      : `<span class="state-badge state-badge-muted">고정</span>`
                  }
                </div>
              </div>
            `;
          })
          .join("");

        htmlParts.push(`
          <details class="hk-accordion" data-mod-id="${escHtml(modId)}" ${shouldOpen ? "open" : ""}>
            <summary class="hk-accordion-head">
              <div class="hk-acc-left">
                <span class="hk-acc-chevron" aria-hidden="true">▸</span>
                <strong class="hk-acc-title">${escHtml(g.modName)}</strong>
                <span class="state-badge state-badge-muted num">${activeCount}/${g.items.length}개 설정됨</span>
                ${conflictCount > 0 ? `<span class="state-badge state-badge-off">충돌 ${conflictCount}건</span>` : ""}
              </div>
              <span class="hk-acc-path">${escHtml(g.configPath.split(/[\\/]/).slice(-2).join("/"))}</span>
            </summary>
            <div class="hk-accordion-body">
              ${rowsHtml}
            </div>
          </details>
        `);
      }

      listEl.innerHTML = htmlParts.join("");

      // Interactive keyboard capture + instant realtime auto-save (no Save button needed)
      listEl.querySelectorAll<HTMLInputElement>("input.hk-key-input:not(:disabled)").forEach((inp) => {
        const saveRealtime = async (val: string) => {
          const modId = inp.dataset.modId;
          const keyId = inp.dataset.keyId || null;
          const section = inp.dataset.section || null;
          if (!modId || !val.trim()) return;
          try {
            const msg = await invoke<string>("save_mod_hotkey", {
              vodkaDir: dir,
              modId,
              keyId,
              section,
              keyName: val.trim(),
            });
            inp.classList.add("hk-saved-flash");
            ctx.toast(msg);
            await refreshModHotkeys();
          } catch (e) {
            ctx.toast(`단축키 저장 실패: ${e}`, true);
          }
        };

        inp.addEventListener("focus", () => inp.select());
        inp.addEventListener("keydown", (ev) => {
          const captured = keyEventToLabel(ev);
          if (!captured) return;
          ev.preventDefault();
          inp.value = captured;
          void saveRealtime(captured);
        });
        inp.addEventListener("change", () => {
          void saveRealtime(inp.value);
        });
      });

      // One-click Clear ("해제") button to unbind unused hotkeys immediately
      listEl.querySelectorAll<HTMLButtonElement>("button[data-hk-clear]").forEach((btn) => {
        btn.addEventListener("click", async () => {
          const modId = btn.dataset.modId;
          const keyId = btn.dataset.keyId || null;
          const section = btn.dataset.section || null;
          if (!modId) return;
          btn.disabled = true;
          try {
            const msg = await invoke<string>("save_mod_hotkey", {
              vodkaDir: dir,
              modId,
              keyId,
              section,
              keyName: "없음",
            });
            ctx.toast(msg);
            await refreshModHotkeys();
          } catch (e) {
            ctx.toast(`키 해제 실패: ${e}`, true);
            btn.disabled = false;
          }
        });
      });
    } catch (e) {
      listEl.innerHTML = `<p class="subtext">단축키 조회 실패: ${escHtml(String(e))}</p>`;
    }
  };

  byId("btn-hk-expand-all")?.addEventListener("click", () => {
    document.querySelectorAll<HTMLDetailsElement>("#mod-hotkeys-list details.hk-accordion").forEach((d) => {
      d.open = true;
    });
  });
  byId("btn-hk-collapse-all")?.addEventListener("click", () => {
    document.querySelectorAll<HTMLDetailsElement>("#mod-hotkeys-list details.hk-accordion").forEach((d) => {
      d.open = false;
    });
  });
  byId("btn-mod-hotkeys-refresh")?.addEventListener("click", () => void refreshModHotkeys());

  // [M2] KBM subtab switching is handled centrally by main.ts setupTabs()

  // --- 5. Built-in 루시아 외형모드 — WhiteHorse MOD STUDIO v1.1.0 ---
  const formatMb = (bytes: number) => `${(bytes / (1024 * 1024)).toFixed(1)} MB`;

  const applyModsSearchFilter = () => {
    const q = (byId<HTMLInputElement>("mods-search-input")?.value || "").trim().toLowerCase();
    document.querySelectorAll<HTMLElement>("#slvk-unified-mods-card .mod-tile-list > li, #slvk-extra-builtin-list > li").forEach((li) => {
      if (!q) {
        li.classList.remove("hidden");
        return;
      }
      const txt = (li.textContent || "").toLowerCase();
      li.classList.toggle("hidden", !txt.includes(q));
    });
  };
  byId("mods-search-input")?.addEventListener("input", applyModsSearchFilter);

  const canEnableStudioLaunch = (st: LuciaStatus | null): boolean =>
    Boolean(st && st.studio_ready && st.orig_game_dir && st.legacy_lucia_combos.length === 0);

  void listen<{
    stage: string;
    file_index: number;
    total_files: number;
    file_name: string;
    file_downloaded: number;
    file_total: number;
    overall_downloaded: number;
    overall_total: number;
    percent: number;
  }>("whitehorse-progress", (ev) => {
    const p = ev.payload;
    const wrap = byId("wh-dl-progress-wrap");
    const fill = byId("wh-dl-fill");
    const text = byId("wh-dl-text");
    if (wrap) wrap.classList.remove("hidden");
    const pct = Math.max(0, Math.min(100, Number(p.percent || 0)));
    if (fill) fill.style.width = `${pct}%`;
    if (text) {
      const done = p.overall_downloaded > 0 ? `${formatMb(p.overall_downloaded)} / ${formatMb(p.overall_total || p.overall_downloaded)}` : "";
      text.textContent = `[${p.file_index}/${p.total_files}] ${p.file_name} (${pct.toFixed(1)}%)${done ? ` · ${done}` : ""}`;
    }
  });

  const refreshLucia = async () => {
    const dir = ctx.getVodkaDir();
    const statusEl = byId("lucia-status-text");
    const origEl = byId("lucia-orig-path");
    const tile = byId("lucia-state-tile");
    const pill = byId("lucia-pill");
    const pickBtn = byId<HTMLButtonElement>("btn-lucia-pick-game");
    const legacyWrap = byId("lucia-legacy-warn");
    const legacyText = byId("lucia-legacy-text");
    const applyBtn = byId<HTMLButtonElement>("btn-lucia-apply");
    const dlBtn = byId<HTMLButtonElement>("btn-wh-download");
    const countEl = byId("wh-files-count");
    const checklistEl = byId("wh-files-checklist");
    const combosEl = byId("lucia-combos-list");
    const logWrap = byId("lucia-log-wrap");
    const logBox = byId("lucia-log-box");

    if (!dir) {
      if (statusEl) statusEl.textContent = "먼저 런처 설정에서 VODKA 폴더를 지정해 주세요.";
      return;
    }
    try {
      const st = await invoke<LuciaStatus>("get_lucia_status", { vodkaDir: dir, gameDir: ctx.getGameDir() });
      lastLuciaStatus = st;
      notifyPreflight();

      const hasLegacy = st.legacy_lucia_combos.length > 0;
      const present = Array.isArray(st.present_files) ? st.present_files : [];
      const missing = Array.isArray(st.missing_files) ? st.missing_files : [];

      if (tile) {
        tile.dataset.state = !st.orig_game_dir || hasLegacy
          ? "disabled"
          : st.whitehorse_active
            ? "active"
            : st.studio_ready
              ? "installed"
              : "uninstalled";
      }
      if (pill) {
        pill.textContent = !st.orig_game_dir
          ? "게임 폴더 필요"
          : hasLegacy
            ? "구버전 회춘모드 감지"
            : st.whitehorse_active
              ? `적용 중 (${st.mod_version})`
              : st.studio_ready
                ? "Studio 준비 완료"
                : `파일 ${present.length}/9`;
        pill.className = `state-badge ${
          !st.orig_game_dir || hasLegacy
            ? "state-badge-off"
            : st.whitehorse_active || st.studio_ready
              ? "state-badge-ok"
              : "state-badge-muted"
        }`;
      }
      if (statusEl) {
        if (!st.orig_game_dir) {
          statusEl.textContent = "게임 원본 폴더(game_scarlett_master.exe 위치)를 먼저 지정해 주세요.";
        } else if (hasLegacy) {
          statusEl.textContent = "구버전 루시아 회춘모드가 남아 있습니다. WhiteHorse와 호환되지 않으니 먼저 삭제해 주세요.";
        } else if (st.whitehorse_active) {
          statusEl.textContent = `적용 중: ${st.mod_version} · Studio ${present.length}/9 파일 준비됨`;
        } else if (st.studio_ready) {
          statusEl.textContent = `WhiteHorse MOD STUDIO ${st.mod_version} 준비 완료! [실행] 버튼을 눌러 커스터마이즈 · 적용하세요.`;
        } else {
          statusEl.textContent = `스튜디오 파일이 ${missing.length}개 부족해요. 아래 버튼으로 9개 파일을 한 번에 내려받거나 수동으로 가져오세요.`;
        }
      }
      if (origEl) {
        origEl.textContent = st.orig_game_dir ? `게임 원본: ${st.orig_game_dir}` : "";
      }
      if (pickBtn) pickBtn.style.display = st.orig_game_dir ? "none" : "inline-flex";

      if (legacyWrap) legacyWrap.style.display = hasLegacy ? "block" : "none";
      if (legacyText && hasLegacy) {
        legacyText.textContent = `⚠ 구버전 루시아 회춘모드(${st.legacy_lucia_combos.join(", ")})가 감지되었습니다. WhiteHorse와 호환되지 않으니 먼저 삭제해 주세요!`;
      }
      if (applyBtn) {
        applyBtn.disabled = !canEnableStudioLaunch(st);
      }
      if (dlBtn && !whDownloading) {
        dlBtn.textContent = st.studio_ready
          ? "Studio 파일 다시 다운로드 (9개)"
          : "WhiteHorse Studio v1.1.0 다운로드 (9개 파일 · 171 MB)";
      }

      if (countEl) countEl.textContent = `${present.length} / ${present.length + missing.length || 9} 파일 준비됨`;
      if (checklistEl) {
        const chips: string[] = [];
        for (const f of present) {
          chips.push(`<span class="wh-file-chip is-ready">✓ ${escHtml(f)}</span>`);
        }
        for (const f of missing) {
          chips.push(`<span class="wh-file-chip is-missing">○ ${escHtml(f)}</span>`);
        }
        checklistEl.innerHTML = chips.join("");
      }

      if (combosEl) {
        if (!st.installed_combos.length) {
          combosEl.innerHTML = `<p class="subtext" style="margin:0;">설치된 외형모드 폴더가 없습니다.</p>`;
        } else {
          combosEl.innerHTML = st.installed_combos
            .map(
              (c) =>
                `<button type="button" class="wh-combo-btn${c.active ? " is-active" : ""}" data-wh-combo="${escHtml(c.folder_name)}"${c.active ? " disabled" : ""}>${c.active ? "✓ " : ""}${escHtml(c.folder_name)} · ${escHtml(c.style)}/${escHtml(c.texture)}${c.active ? " (적용 중)" : " (전환)"}</button>`
            )
            .join("");
          combosEl.querySelectorAll<HTMLButtonElement>("[data-wh-combo]").forEach((btn) => {
            btn.addEventListener("click", async () => {
              const folderName = btn.dataset.whCombo;
              if (!folderName) return;
              btn.disabled = true;
              try {
                const msg = await invoke<string>("activate_whitehorse_combo", {
                  vodkaDir: dir,
                  gameDir: ctx.getGameDir(),
                  folderName,
                });
                ctx.toast(msg);
                await ctx.refreshAll?.();
                await refreshLucia();
              } catch (e) {
                ctx.toast(`조합 전환 실패: ${e}`, true);
                btn.disabled = false;
              }
            });
          });
        }
      }

      if (logWrap && logBox) {
        if (st.last_log_tail) {
          logWrap.style.display = "block";
          logBox.textContent = st.last_log_tail;
        } else {
          logWrap.style.display = "none";
        }
      }
    } catch (e) {
      if (statusEl) statusEl.textContent = `상태 조회 실패: ${e}`;
    }
  };

  const handleImportStudioFolder = async () => {
    const dir = requireVodkaDir();
    if (!dir) return;
    const selected = await open({
      directory: true,
      multiple: false,
      title: "WhiteHorse MOD STUDIO 9개 파일이 있는 폴더 선택",
    });
    if (!selected || Array.isArray(selected)) return;
    try {
      const msg = await invoke<string>("import_whitehorse_studio_folder", {
        vodkaDir: dir,
        srcDir: selected,
      });
      ctx.toast(msg);
      await refreshLucia();
    } catch (e) {
      ctx.toast(`폴더 가져오기 실패: ${e}`, true);
    }
  };

  byId("btn-lucia-pick-game")?.addEventListener("click", async () => {
    const selected = await open({ directory: true, multiple: false, title: "게임 원본 폴더 선택 (game_scarlett_master.exe 위치)" });
    if (!selected || Array.isArray(selected)) return;
    try {
      await invoke<string>("set_game_dir", { path: selected });
      ctx.toast("게임 원본 폴더를 저장했습니다.");
      await ctx.refreshAll?.();
      await refreshLucia();
    } catch (e) {
      ctx.toast(`게임 폴더 저장 실패: ${e}`, true);
    }
  });

  byId("btn-lucia-refresh")?.addEventListener("click", () => void refreshLucia());
  byId("btn-wh-open-page")?.addEventListener("click", () => {
    const url = lastLuciaStatus?.studio_url || "https://preview77.tistory.com/33";
    void invoke("open_url", { url });
  });
  byId("btn-lucia-open-external")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    if (!dir) return;
    const studioPath = lastLuciaStatus?.studio_dir || `${dir}\\tools\\WhitehorseStudio`;
    try {
      await invoke("open_folder", { path: studioPath });
    } catch (e) {
      ctx.toast(`폴더 열기 실패: ${e}`, true);
    }
  });
  byId("btn-wh-import-folder")?.addEventListener("click", () => void handleImportStudioFolder());
  byId("btn-lucia-replace-zip")?.addEventListener("click", () => void handleImportStudioFolder());

  byId("btn-wh-download")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    if (!dir || whDownloading) return;
    const btn = byId<HTMLButtonElement>("btn-wh-download");
    const wrap = byId("wh-dl-progress-wrap");
    const fill = byId("wh-dl-fill");
    const text = byId("wh-dl-text");
    whDownloading = true;
    if (btn) {
      btn.disabled = true;
      btn.textContent = "다운로드 중...";
    }
    if (wrap) wrap.classList.remove("hidden");
    if (fill) fill.style.width = "0%";
    if (text) text.textContent = "공식 배포 페이지에서 파일 목록 확인 중...";
    try {
      const msg = await invoke<string>("download_whitehorse_studio", { vodkaDir: dir });
      ctx.toast(msg);
    } catch (e) {
      ctx.toast(`다운로드 실패: ${e}`, true);
    } finally {
      whDownloading = false;
      if (btn) btn.disabled = false;
      if (wrap) wrap.classList.add("hidden");
      await refreshLucia();
    }
  });

  byId("btn-wh-dl-cancel")?.addEventListener("click", () => {
    void invoke("cancel_whitehorse_download");
    ctx.toast("다운로드 취소를 요청했어요.");
  });

  byId("btn-lucia-remove-legacy")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    if (!dir) return;
    if (!window.confirm("구버전 루시아 회춘모드 폴더(Mods/Lucia_*, tools/Lucia)를 삭제하고 원본 경로를 복구할까요?")) {
      return;
    }
    const btn = byId<HTMLButtonElement>("btn-lucia-remove-legacy");
    if (btn) btn.disabled = true;
    try {
      const msg = await invoke<string>("remove_legacy_lucia_mods", {
        vodkaDir: dir,
        gameDir: ctx.getGameDir(),
      });
      ctx.toast(msg);
      await ctx.refreshAll?.();
      await refreshBuiltins();
      await renderConflicts();
      await refreshLucia();
    } catch (e) {
      ctx.toast(`구버전 회춘모드 삭제 실패: ${e}`, true);
    } finally {
      if (btn) btn.disabled = false;
    }
  });

  byId("btn-lucia-apply")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    if (!dir) return;
    if (!lastLuciaStatus?.studio_ready) {
      ctx.toast("먼저 WhiteHorse MOD STUDIO 9개 파일을 다운로드하거나 폴더에서 가져와 주세요.", true);
      return;
    }
    const btn = byId<HTMLButtonElement>("btn-lucia-apply");
    const origLabel = btn?.textContent || "WhiteHorse MOD STUDIO 실행 (관리자 권한)";
    if (btn) {
      btn.disabled = true;
      btn.textContent = "스튜디오 실행 중...";
    }
    try {
      const msg = await invoke<string>("launch_whitehorse_studio", {
        vodkaDir: dir,
        gameDir: ctx.getGameDir(),
        dataDir: ctx.getDataDir(),
      });
      ctx.toast(msg);
    } catch (e) {
      ctx.toast(`Studio 실행 실패: ${e}`, true);
    } finally {
      await refreshLucia();
      if (btn) {
        btn.disabled = !canEnableStudioLaunch(lastLuciaStatus);
        btn.textContent = origLabel;
      }
    }
  });

  byId("btn-lucia-stock")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    if (!dir) return;
    try {
      const msg = await invoke<string>("restore_lucia_stock", {
        vodkaDir: dir,
        gameDir: ctx.getGameDir(),
      });
      ctx.toast(msg);
      await ctx.refreshAll?.();
      await refreshBuiltins();
      await refreshLucia();
    } catch (e) {
      ctx.toast(`원본 복구 실패: ${e}`, true);
    }
  });

  byId("btn-lucia-cleanup")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    if (!dir) return;
    if (!window.confirm("현재 적용 중이지 않은 루시아 외형모드 폴더(Whitehorse / Lucia)를 삭제해 공간을 확보할까요?")) {
      return;
    }
    try {
      const msg = await invoke<string>("cleanup_unused_lucia_combos", {
        vodkaDir: dir,
        gameDir: ctx.getGameDir(),
      });
      ctx.toast(msg);
      await refreshLucia();
    } catch (e) {
      ctx.toast(`폴더 정리 실패: ${e}`, true);
    }
  });

  const refreshAllOverhaul = async () => {
    await Promise.all([
      refreshBuiltins(),
      renderConflicts(),
      refreshViceKorSub(),
      refreshTrueKeys(),
      refreshModHotkeys(),
      refreshLucia(),
    ]);
    applyModsSearchFilter();
    notifyPreflight();
  };

  const getPreflightInfo = () => ({
    conflicts: lastConflictItems.length,
    conflictErrors: lastConflictItems.filter((i) => i.severity === "error" || i.severity === "critical").length,
    tkEnabled: lastTkEnabled,
    tkProblems: lastTkProblems,
    luciaActive: Boolean(lastLuciaStatus?.whitehorse_active),
    luciaReady: Boolean(lastLuciaStatus?.studio_ready),
    luciaHasLegacy: Boolean(lastLuciaStatus?.legacy_lucia_combos?.length),
    vksEnabled: lastVksEnabled,
  });

  return {
    refreshAllOverhaul,
    refreshBuiltins,
    renderConflicts,
    refreshViceKorSub,
    refreshTrueKeys,
    refreshModHotkeys,
    refreshLucia,
    getPreflightInfo,
  };
}
