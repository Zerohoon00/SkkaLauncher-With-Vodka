// src/slvk_overhaul.ts
// UI controller for 8 built-in mods + conflict guard + GitHub/ZIP auto-updater + Vice-Kor-Sub 3.3.0 + TrueKeys/Mod hotkeys
import { invoke } from "@tauri-apps/api/core";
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

interface TrueKeysConfigPayload {
  installed: boolean;
  enabled: boolean;
  ini_exists: boolean;
  ini_path: string;
  raw_text: string;
}

interface ModHotkeyEntry {
  mod_id: string;
  mod_name: string;
  action: string;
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
  let lastTkEnabled = false;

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
        dataDir: ctx.getDataDir(),
      });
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

  const refreshBuiltins = async () => {
    syncCoreUpdateBadges();
    const dir = ctx.getVodkaDir();
    const listEl = byId("slvk-extra-builtin-list");
    if (!listEl) return;
    if (!dir) {
      listEl.innerHTML = `<li class="component-row ctrl-row"><div class="component-sub">VODKA 폴더를 지정하면 기본 지원 모드 상태를 표시해요.</div></li>`;
      return;
    }
    try {
      const allMods = await invoke<BuiltinModStatus[]>("list_builtin_mods", { vodkaDir: dir });
      const extraMods = allMods.filter(
        (m) => m.id !== "menyoo" && m.id !== "optiscaler" && m.id !== "mfg"
      );
      listEl.innerHTML = extraMods
        .map((m) => {
          const upd = lastUpdates.get(m.id);
          const pill = m.installed
            ? m.enabled
              ? `<span class="status-pill" data-state="ok">활성</span>`
              : `<span class="status-pill" data-state="warn">비활성</span>`
            : `<span class="status-pill">미설치</span>`;
          const ver = m.version ? `v${escHtml(m.version.replace(/^v/, ""))}` : "";
          const updBadge =
            upd && upd.update_available && upd.latest_version
              ? `<span class="status-pill" data-state="warn">신규 ${escHtml(upd.latest_version)}</span>`
              : "";
          const warnHtml = m.warning
            ? `<div style="color:var(--danger,#f87171); font-size:12px; margin-top:3px;">⚠ ${escHtml(m.warning)}</div>`
            : "";

          let extraBtns = "";
          if (m.id === "kerosene" && m.installed) {
            extraBtns += `<button type="button" class="btn btn-soft btn-sm" data-slvk-act="toggle-kerosene" data-enable="${m.enabled ? "0" : "1"}">${m.enabled ? "끄기" : "켜기"}</button>`;
          } else if (m.id === "truekeys" && m.installed) {
            extraBtns += `<button type="button" class="btn btn-soft btn-sm" data-slvk-act="toggle-tk" data-enable="${m.enabled ? "0" : "1"}">${m.enabled ? "끄기" : "켜기"}</button>`;
          } else if (m.id === "vice_kor_sub") {
            extraBtns += `<button type="button" class="btn btn-ghost btn-sm" data-slvk-act="goto-korsub">자막 탭</button>`;
          } else if (m.id === "evail_speedometer" && m.installed) {
            extraBtns += `<button type="button" class="btn btn-danger-soft btn-sm" data-slvk-act="remove-evail">원본 복원</button>`;
          } else if (m.id === "lucia") {
            if (m.installed) {
              extraBtns += `<button type="button" class="btn btn-primary btn-sm" data-slvk-act="launch-lucia">설치기 실행</button>`;
            }
            extraBtns += `<button type="button" class="btn btn-soft btn-sm" data-slvk-act="pick-zip">ZIP 선택</button>`;
          }

          const onlineBtn = m.repo
            ? `<button type="button" class="btn btn-soft btn-sm" data-slvk-act="online-update" data-id="${escHtml(m.id)}">${m.installed ? "원격 업데이트" : "온라인 설치"}</button>`
            : "";
          const repoBtn = m.repo
            ? `<button type="button" class="btn btn-ghost btn-sm" data-slvk-act="open-repo" data-repo="${escHtml(m.repo)}">저장소</button>`
            : "";

          return `
            <li class="component-row ctrl-row">
              <div style="min-width:0;">
                <div class="component-name" style="display:flex; align-items:center; gap:6px; flex-wrap:wrap;">
                  <span>${escHtml(m.name)}</span>
                  ${pill}
                  ${ver ? `<span class="subtext num" style="font-weight:400;">${ver}</span>` : ""}
                  ${updBadge}
                </div>
                <div class="component-sub">${escHtml(m.detail)}</div>
                ${warnHtml}
              </div>
              <div class="inline-actions wrap">
                ${onlineBtn}
                ${extraBtns}
                ${repoBtn}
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
          if (act === "pick-zip") {
            byId("btn-slvk-pick-zip")?.click();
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
            } else if (act === "remove-evail") {
              const msg = await invoke<string>("remove_evail_speedometer", { vodkaDir: dir });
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

      const cfg = await invoke<ViceSubSettings>("get_vice_kor_sub_settings", { vodkaDir: dir });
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
    const getNum = (id: string, fallback: number) =>
      Number(byId<HTMLInputElement>(id)?.value ?? fallback) || fallback;
    const settings: ViceSubSettings = {
      enabled: getChk("vks-opt-enabled"),
      dual_voices: getChk("vks-opt-dual"),
      dialogue_hold_ms: getNum("vks-opt-hold", 3000),
      outline: getNum("vks-opt-outline", 60),
      backdrop: getChk("vks-opt-backdrop"),
      ambient: true,
      officers: getChk("vks-opt-dispatch"),
      central: getChk("vks-opt-dispatch"),
      air: getChk("vks-opt-dispatch"),
      dialogue_x: getNum("vks-opt-x", 50),
      dialogue_y: getNum("vks-opt-y", 92),
      dialogue_size: getNum("vks-opt-size", 26),
      dialogue_opacity: getNum("vks-opt-opacity", 100),
      dialogue_language: 1,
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

  // --- 4. TrueKeys (Gall Binding Preset) & Unified Mod Hotkeys ---
  const refreshTrueKeys = async () => {
    const dir = ctx.getVodkaDir();
    const statusEl = byId("tk-status-text");
    const editor = byId<HTMLTextAreaElement>("tk-raw-editor");
    if (!dir) {
      if (statusEl) statusEl.textContent = "VODKA 폴더를 먼저 지정해 주세요.";
      return;
    }
    try {
      const payload = await invoke<TrueKeysConfigPayload>("get_truekeys_config", { vodkaDir: dir });
      lastTkEnabled = payload.enabled;
      if (statusEl) {
        statusEl.textContent = payload.installed
          ? `TrueKeys ${payload.enabled ? "활성화됨" : "비활성화됨"} · ${payload.ini_exists ? "truekeys.ini 적용 중" : "truekeys.ini 미생성 (갤산 프리셋 미리보기)"}`
          : "TrueKeys 미설치 (모드 탭에서 온라인 설치 또는 ZIP 업로드 가능)";
      }
      if (editor) editor.value = payload.raw_text;
    } catch (e) {
      if (statusEl) statusEl.textContent = `조회 오류: ${e}`;
    }
  };

  byId("btn-tk-toggle")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    if (!dir) return;
    try {
      const msg = await invoke<string>("toggle_truekeys", {
        vodkaDir: dir,
        dataDir: ctx.getDataDir(),
        enable: !lastTkEnabled,
      });
      ctx.toast(msg);
      await refreshTrueKeys();
      await renderConflicts();
    } catch (e) {
      ctx.toast(`TrueKeys 전환 실패: ${e}`, true);
    }
  });

  byId("btn-tk-apply-gall")?.addEventListener("click", async () => {
    const dir = requireVodkaDir();
    if (!dir) return;
    try {
      const msg = await invoke<string>("apply_truekeys_gall_preset", {
        vodkaDir: dir,
        dataDir: ctx.getDataDir(),
      });
      ctx.toast(msg);
      await refreshTrueKeys();
    } catch (e) {
      ctx.toast(`갤산 프리셋 적용 실패: ${e}`, true);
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
        rawText: editor.value,
      });
      ctx.toast(msg);
      await refreshTrueKeys();
    } catch (e) {
      ctx.toast(`truekeys.ini 저장 실패: ${e}`, true);
    }
  });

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
      listEl.innerHTML = entries
        .map((e) => {
          const conflictBadge = e.conflict_with.length
            ? `<span class="status-pill" data-state="warn">충돌: ${escHtml(e.conflict_with.join(", "))}</span>`
            : "";
          return `
            <div class="mod-row" style="display:flex; justify-content:space-between; align-items:center; gap:10px; padding:10px 12px; border-radius:10px; background:var(--surface-2, rgba(255,255,255,0.03));">
              <div>
                <div style="display:flex; align-items:center; gap:8px;">
                  <strong>${escHtml(e.mod_name)}</strong>
                  <span class="subtext">${escHtml(e.action)}</span>
                  ${conflictBadge}
                </div>
                <div class="subtext" style="font-size:11.5px; margin-top:2px;">${escHtml(e.config_path)}</div>
              </div>
              <div class="inline-actions">
                <input type="text" class="input-field" data-hk-input="${escHtml(e.mod_id)}" value="${escHtml(e.key_name)}" ${e.editable ? "" : "disabled"} style="width:96px; text-align:center;" />
                ${e.editable ? `<button type="button" class="btn btn-primary btn-xs" data-hk-save="${escHtml(e.mod_id)}">저장</button>` : `<span class="subtext">고정</span>`}
              </div>
            </div>
          `;
        })
        .join("");

      listEl.querySelectorAll<HTMLButtonElement>("button[data-hk-save]").forEach((btn) => {
        btn.addEventListener("click", async () => {
          const modId = btn.dataset.hkSave;
          if (!modId) return;
          const inp = listEl.querySelector<HTMLInputElement>(`input[data-hk-input="${modId}"]`);
          const keyName = inp?.value.trim() ?? "";
          try {
            const msg = await invoke<string>("save_mod_hotkey", {
              vodkaDir: dir,
              modId,
              keyName,
            });
            ctx.toast(msg);
            await refreshModHotkeys();
          } catch (e) {
            ctx.toast(`단축키 저장 실패: ${e}`, true);
          }
        });
      });
    } catch (e) {
      listEl.innerHTML = `<p class="subtext">단축키 조회 실패: ${escHtml(String(e))}</p>`;
    }
  };

  byId("btn-mod-hotkeys-refresh")?.addEventListener("click", () => void refreshModHotkeys());

  // Wire KBM subtabs (`data-subtab-group="kbm"`)
  const kbmSubBtns = document.querySelectorAll<HTMLButtonElement>(
    '.subtab-bar[data-subtab-group="kbm"] .subtab-btn'
  );
  const kbmPanels = document.querySelectorAll<HTMLElement>(
    '.subpanel[data-subtab-group="kbm"]'
  );
  kbmSubBtns.forEach((btn) => {
    btn.addEventListener("click", () => {
      const target = btn.dataset.subtab;
      kbmSubBtns.forEach((b) => {
        const active = b.dataset.subtab === target;
        b.classList.toggle("active", active);
        b.setAttribute("aria-selected", String(active));
      });
      kbmPanels.forEach((p) => {
        const active = p.dataset.subtab === target;
        p.classList.toggle("active", active);
        p.hidden = !active;
      });
      if (target === "truekeys") void refreshTrueKeys();
      if (target === "mod-hotkeys") void refreshModHotkeys();
    });
  });

  const refreshAllOverhaul = async () => {
    await Promise.all([
      refreshBuiltins(),
      renderConflicts(),
      refreshViceKorSub(),
      refreshTrueKeys(),
      refreshModHotkeys(),
    ]);
  };

  return {
    refreshAllOverhaul,
    refreshBuiltins,
    refreshViceKorSub,
    refreshTrueKeys,
    refreshModHotkeys,
  };
}
