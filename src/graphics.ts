import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { GFX_META } from "./gfx_meta";
import { localizeChoice } from "./gfx_labels";
import { SLIDER_SPECS, createSliderControl, formatSliderIniValue } from "./gfx_sliders";
import { EXP_CATEGORIES } from "./gfx_categories";
import { setupProfilesBar } from "./profiles_ui";
import { GPU_PRESETS, setupVramFit, type GpuPresetDef, type VramStatusSummary } from "./vram_fit";

export interface IniOption {
  section: string;
  key: string;
  value: string;
  choices: string[];
  description: string;
}

export interface GraphicsPreset {
  version: number;
  launch: Record<string, unknown>;
  settings_ini: Record<string, string>;
}

export interface GraphicsController {
  reload: () => Promise<void>;
  focusSetting: (subtab: string, targetIdOrKey: string) => void;
  applyPresetById: (presetId: string) => Promise<void>;
  getVramSummary: () => VramStatusSummary;
}

type FormControl = HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement;
type SaveState = "saved" | "saving" | "locked" | "error";

function formatError(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

function isFormControl(el: Element | null): el is FormControl {
  return (
    el instanceof HTMLInputElement ||
    el instanceof HTMLSelectElement ||
    el instanceof HTMLTextAreaElement
  );
}

function setSelectValue(select: HTMLSelectElement, value: string, key?: string): void {
  const hasOption = Array.from(select.options).some((opt) => opt.value === value);
  if (!hasOption && value !== "") {
    const custom = document.createElement("option");
    custom.value = value;
    custom.textContent = localizeChoice(value, key);
    select.appendChild(custom);
  }
  select.value = value;
}

function isOnValue(val: string): boolean {
  const low = val.trim().toLowerCase();
  return low === "on" || low === "true" || low === "1";
}

function makeSegToggle(
  activeOn: boolean,
  onLabel: string,
  offLabel: string,
  onChange: (nextOn: boolean) => void
): HTMLDivElement {
  const wrap = document.createElement("div");
  wrap.className = "seg-toggle";

  const offBtn = document.createElement("button");
  offBtn.type = "button";
  offBtn.className = `seg-btn${!activeOn ? " active" : ""}`;
  offBtn.textContent = offLabel;

  const onBtn = document.createElement("button");
  onBtn.type = "button";
  onBtn.className = `seg-btn${activeOn ? " active" : ""}`;
  onBtn.textContent = onLabel;

  const set = (state: boolean) => {
    offBtn.classList.toggle("active", !state);
    onBtn.classList.toggle("active", state);
  };

  offBtn.addEventListener("click", () => {
    set(false);
    onChange(false);
  });
  onBtn.addEventListener("click", () => {
    set(true);
    onChange(true);
  });

  wrap.appendChild(offBtn);
  wrap.appendChild(onBtn);
  return wrap;
}

export function setupGraphics(
  showToast: (msg: string) => void,
  askConfirm?: (title: string, body: string, okText?: string) => Promise<boolean>,
  getDataDir?: () => string | null,
  extras?: {
    onVramSummary?: (s: VramStatusSummary) => void;
    showToastWithAction?: (msg: string, actionLabel: string, onAction: () => void) => void;
  }
): GraphicsController {
  let cachedLaunch: Record<string, unknown> = {};
  let cachedIniValues: Record<string, string> = {};
  let isSaving = false;
  let pendingSave = false;
  let saveTimer: number | null = null;
  let activeSubtab = "display";
  let isHydrating = false;

  const warnEl = document.getElementById("gfx-launcher-warn");
  const statusEl = document.getElementById("gfx-save-status");
  const saveBtn = document.getElementById("btn-save-graphics") as HTMLButtonElement | null;
  const resetBtn = document.getElementById("btn-reset-graphics") as HTMLButtonElement | null;
  const exportBtn = document.getElementById("btn-export-preset") as HTMLButtonElement | null;
  const importBtn = document.getElementById("btn-import-preset") as HTMLButtonElement | null;
  const iniContainer = document.getElementById("gfx-ini-container");
  const expContainer = document.getElementById("gfx-exp-container");
  const searchInput = document.getElementById("gfx-search") as HTMLInputElement | null;
  const searchClearBtn = document.getElementById("btn-gfx-search-clear") as HTMLButtonElement | null;
  const searchCountEl = document.getElementById("gfx-search-count");
  const searchEmptyEl = document.getElementById("gfx-search-empty");
  const filterModifiedBtn = document.getElementById("btn-gfx-filter-modified") as HTMLButtonElement | null;
  const expUnlockChk = document.getElementById("chk-exp-unlock") as HTMLInputElement | null;
  const panelRoot = document.getElementById("panel-graphics");

  let filterModifiedOnly = false;
  let detectedGpuName = "";
  let vramFit: ReturnType<typeof setupVramFit> | null = null;
  const jumpTimers = new WeakMap<HTMLElement, number>();

  const EXP_UNLOCK_KEY = "slvk-exp-unlocked";
  const applyExpQuarantine = (unlocked: boolean): void => {
    if (expUnlockChk) expUnlockChk.checked = unlocked;
    if (expContainer) {
      expContainer.classList.toggle("exp-locked", !unlocked);
      expContainer.setAttribute("aria-disabled", String(!unlocked));
    }
  };
  try {
    applyExpQuarantine(window.localStorage.getItem(EXP_UNLOCK_KEY) === "true");
  } catch {
    applyExpQuarantine(false);
  }
  expUnlockChk?.addEventListener("change", () => {
    const unlocked = expUnlockChk.checked;
    try { window.localStorage.setItem(EXP_UNLOCK_KEY, unlocked ? "true" : "false"); } catch { /* ignore */ }
    applyExpQuarantine(unlocked);
  });

  const updateModifiedChip = (): void => {
    if (!filterModifiedBtn || !panelRoot) return;
    const count = panelRoot.querySelectorAll(".gfx-row.is-modified").length;
    filterModifiedBtn.textContent = `변경됨 (${count})`;
    filterModifiedBtn.setAttribute("aria-pressed", String(filterModifiedOnly));
    filterModifiedBtn.classList.toggle("active", filterModifiedOnly);
  };

  filterModifiedBtn?.addEventListener("click", () => {
    filterModifiedOnly = !filterModifiedOnly;
    updateModifiedChip();
    applySearchFilter();
  });

  const renderGpuHints = (): void => {
    if (!panelRoot || !detectedGpuName) return;
    panelRoot.querySelectorAll(".gfx-hw-hint").forEach((el) => el.remove());
    const lower = detectedGpuName.toLowerCase();
    const isNvidia = lower.includes("nvidia") || lower.includes("geforce") || lower.includes("rtx") || lower.includes("gtx");
    const isRtx = lower.includes("rtx");
    const isRtx4050 = /rtx\s*(40|50)\d{2}/i.test(detectedGpuName);

    const hints: Array<{ key: string; level: "info" | "warn" | "rec"; text: string }> = [];
    if (!isRtx) {
      hints.push({
        key: "ray_reconstruction",
        level: "warn",
        text: `NVIDIA RTX GPU 전용 옵션이에요. (감지됨: ${detectedGpuName})`,
      });
    }
    if (isNvidia && !isRtx4050) {
      hints.push({
        key: "frame_generation",
        level: "info",
        text: `${detectedGpuName}에서는 DLSS FG 기본 2×까지 지원해요. 3×·4×는 MFG Unlocker 활성화 시 사용 가능해요.`,
      });
    }
    for (const h of hints) {
      const row = panelRoot.querySelector<HTMLElement>(`.gfx-row[data-gfx-key="${h.key}"]`);
      const info = row?.querySelector<HTMLElement>(".gfx-row-info");
      if (!info) continue;
      const span = document.createElement("span");
      span.className = "gfx-hw-hint";
      span.dataset.level = h.level;
      span.textContent = h.text;
      info.appendChild(span);
    }
  };

  const subtabs = Array.from(document.querySelectorAll<HTMLElement>(".gfx-subtab[data-gfx-tab]"));
  const subpanels = Array.from(document.querySelectorAll<HTMLElement>('.gfx-subpanel[id^="gfx-tab-"]'));

  const setSaveStatus = (state: SaveState, label?: string): void => {
    if (!statusEl) return;
    statusEl.classList.remove("ok", "warn", "err", "busy");
    if (state === "saved") {
      statusEl.classList.add("ok");
      statusEl.textContent = label || "자동 저장됨 ✓";
    } else if (state === "saving") {
      statusEl.classList.add("busy");
      statusEl.textContent = label || "저장 중...";
    } else if (state === "locked") {
      statusEl.classList.add("warn");
      statusEl.textContent = label || "⚠ 미저장 (VODKA 런처 실행 중)";
    } else {
      statusEl.classList.add("err");
      statusEl.textContent = label || "⚠ 저장 실패";
    }
  };

  const activateSubtab = (tabKey: string): void => {
    activeSubtab = tabKey;
    for (const tab of subtabs) {
      const active = tab.dataset.gfxTab === tabKey;
      tab.classList.toggle("active", active);
      tab.setAttribute("aria-selected", String(active));
    }
    if (!searchInput?.value.trim()) {
      const targetId = `gfx-tab-${tabKey}`;
      for (const panel of subpanels) {
        const active = panel.id === targetId;
        panel.classList.toggle("active", active);
        panel.hidden = !active;
      }
    }
  };

  for (const tab of subtabs) {
    tab.addEventListener("click", () => {
      if (tab.dataset.gfxTab) {
        if (searchInput && searchInput.value.trim()) {
          searchInput.value = "";
          applySearchFilter();
        }
        activateSubtab(tab.dataset.gfxTab);
      }
    });
  }

  // 정적 HTML .gfx-row 검색 메타데이터 부착
  const annotateStaticRows = (): void => {
    for (const panel of subpanels) {
      panel.querySelectorAll<HTMLElement>(".gfx-row").forEach((row) => {
        if (row.dataset.gfxKey) return;
        const title = row.querySelector(".gfx-row-title")?.textContent ?? "";
        const desc = row.querySelector(".gfx-row-desc")?.textContent ?? "";
        const ctrlId = row.querySelector("[id^='gfx-']")?.id.replace(/^gfx-/, "") ?? "";
        const segKey = row.querySelector<HTMLElement>("[data-seg-bool]")?.dataset.segBool ?? "";
        row.dataset.search = `${ctrlId} ${segKey} ${title} ${desc}`.toLowerCase();
      });
    }
  };

  const applySearchFilter = (): void => {
    annotateStaticRows();
    const raw = (searchInput?.value ?? "").trim();
    const hasModToken = /(?:^|\s)@modified(?=\s|$)/i.test(raw);
    const q = raw.replace(/(?:^|\s)@modified(?=\s|$)/gi, " ").trim().toLowerCase();
    const requireModified = filterModifiedOnly || hasModToken;
    const filtering = q.length > 0 || requireModified;
    searchClearBtn?.classList.toggle("hidden", raw.length === 0);

    if (!filtering) {
      for (const panel of subpanels) {
        panel.querySelectorAll<HTMLElement>(".gfx-row").forEach((r) => {
          r.classList.remove("hidden");
        });
        panel.querySelectorAll<HTMLDetailsElement>("details.exp-cat").forEach((d) => {
          d.classList.remove("hidden");
          d.open = d.dataset.defaultOpen === "1";
        });
      }
      searchCountEl?.classList.add("hidden");
      searchEmptyEl?.classList.add("hidden");
      activateSubtab(activeSubtab);
      return;
    }

    let totalMatches = 0;
    for (const panel of subpanels) {
      let panelMatches = 0;
      panel.querySelectorAll<HTMLElement>(".gfx-row").forEach((row) => {
        const hay = (row.dataset.search || row.textContent || "").toLowerCase();
        const hitText = q.length === 0 || hay.includes(q);
        const hitMod = !requireModified || row.classList.contains("is-modified");
        const hit = hitText && hitMod;
        row.classList.toggle("hidden", !hit);
        if (hit) {
          panelMatches += 1;
          totalMatches += 1;
        }
      });

      panel.querySelectorAll<HTMLDetailsElement>("details.exp-cat").forEach((d) => {
        const visibleRows = d.querySelectorAll(".gfx-row:not(.hidden)").length;
        d.classList.toggle("hidden", visibleRows === 0);
        if (visibleRows > 0) d.open = true;
      });

      panel.classList.toggle("active", panelMatches > 0);
      panel.hidden = panelMatches === 0;
    }

    if (searchCountEl) {
      searchCountEl.textContent = `${totalMatches}개 항목`;
      searchCountEl.classList.remove("hidden");
    }
    searchEmptyEl?.classList.toggle("hidden", totalMatches > 0);
  };

  searchInput?.addEventListener("input", () => applySearchFilter());
  searchInput?.addEventListener("keydown", (ev) => {
    if (ev.key === "Escape" && searchInput.value) {
      searchInput.value = "";
      applySearchFilter();
    }
  });
  searchClearBtn?.addEventListener("click", () => {
    if (searchInput) {
      searchInput.value = "";
      searchInput.focus();
    }
    applySearchFilter();
  });

  // 정적 boolean 토글 동기화
  const staticSegs = Array.from(document.querySelectorAll<HTMLElement>(".seg-toggle[data-seg-bool]"));
  // VODKA v0.8.1 LaunchOptions::default() 기준 기본값이 true인 boolean 키
  const DEFAULT_TRUE_BOOL_KEYS = new Set([
    "skipIntro",
    "autoMinimize",
    "autoRuntimes",
    "allowTearing",
    "asyncCompute",
    "dsTriggers",
    "dsHaptics",
    "useMfgUnlocker",
  ]);
  const resolveBoolLaunch = (launch: Record<string, unknown>, key: string): boolean => {
    const raw = launch[key];
    return typeof raw === "boolean" ? raw : DEFAULT_TRUE_BOOL_KEYS.has(key);
  };
  const syncStaticSegs = (launch: Record<string, unknown>): void => {
    for (const wrap of staticSegs) {
      const key = wrap.dataset.segBool;
      if (!key) continue;
      const val = resolveBoolLaunch(launch, key);
      wrap.querySelectorAll<HTMLButtonElement>(".seg-btn").forEach((b) => {
        b.classList.toggle("active", (b.dataset.val === "true") === val);
      });
    }
  };

  const setStaticSegValue = (key: string, nextVal: boolean): void => {
    cachedLaunch[key] = nextVal;
    const wrap = staticSegs.find((w) => w.dataset.segBool === key);
    if (!wrap) return;
    wrap.querySelectorAll<HTMLButtonElement>(".seg-btn").forEach((b) => {
      b.classList.toggle("active", (b.dataset.val === "true") === nextVal);
    });
  };

  const updateLauncherRunningState = (running: boolean): void => {
    if (warnEl) {
      warnEl.classList.toggle("hidden", !running);
      warnEl.hidden = !running;
      warnEl.style.display = running ? "" : "none";
    }
    if (saveBtn) saveBtn.disabled = running || isSaving;
    if (running) setSaveStatus("locked");
  };

  const resetStaticControlsToDefault = (): void => {
    const defaults: Record<string, string> = {
      console: "series-x",
      resolution: "default",
      rt: "hardware",
      dlssPreset: "default",
      dlssInt8: "default",
      prepareMode: "full",
      dsInput: "auto",
      dsTriggerStrength: "strong",
      dsLightbar: "dynamic",
    };
    document.querySelectorAll<HTMLElement>('[id^="gfx-"]').forEach((el) => {
      if (!isFormControl(el)) return;
      if (el.id === "gfx-search" || el.id === "gfx-overlay-theme" || el.id.startsWith("gfx-profile-")) return;
      const key = el.id.slice("gfx-".length);
      if (!key || key.startsWith("ini-") || key.startsWith("exp-")) return;
      const defVal = defaults[key] ?? "";
      if (el instanceof HTMLInputElement) {
        if (el.type === "checkbox") el.checked = false;
        else el.value = defVal;
      } else if (el instanceof HTMLSelectElement) {
        if (defVal) setSelectValue(el, defVal);
        else el.selectedIndex = 0;
      } else {
        el.value = defVal;
      }
    });
  };

  const syncHomeShaderMode = (mode?: unknown): void => {
    const homeSel = document.getElementById("home-shader-mode") as HTMLSelectElement | null;
    if (!homeSel) return;
    const val = typeof mode === "string" && ["fast", "balanced", "full"].includes(mode) ? mode : "full";
    homeSel.value = val;
  };

  const applyLaunchToUi = (launch: Record<string, unknown>): void => {
    // [C1] Reset static controls before overlaying profile/config values so Default never retains stale DOM state
    resetStaticControlsToDefault();
    syncStaticSegs(launch);
    for (const [key, rawValue] of Object.entries(launch)) {
      const el = document.getElementById(`gfx-${key}`);
      if (!isFormControl(el)) continue;
      const effectiveVal = key === "rt" ? "hardware" : rawValue;
      if (el instanceof HTMLInputElement) {
        if (el.type === "checkbox") el.checked = Boolean(effectiveVal);
        else el.value = effectiveVal == null ? "" : String(effectiveVal);
      } else if (el instanceof HTMLSelectElement) {
        setSelectValue(el, effectiveVal == null ? "" : String(effectiveVal));
      } else {
        el.value = effectiveVal == null ? "" : String(effectiveVal);
      }
    }
    syncHomeShaderMode(launch.prepareMode);
  };

  const collectLaunchFromUi = (): Record<string, unknown> => {
    const result: Record<string, unknown> = { ...cachedLaunch };
    const controls = document.querySelectorAll<HTMLElement>('[id^="gfx-"]');
    for (const el of controls) {
      if (!isFormControl(el)) continue;
      if (
        el.id === "gfx-search" ||
        el.id === "gfx-overlay-theme" ||
        el.id.startsWith("gfx-profile-")
      ) continue;
      const key = el.id.slice("gfx-".length);
      if (!key || key.startsWith("ini-") || key.startsWith("exp-")) continue;
      const prevValue = cachedLaunch[key];
      if (el instanceof HTMLInputElement) {
        if (el.type === "checkbox") {
          result[key] = el.checked;
        } else if (el.type === "number" || el.type === "range") {
          const t = el.value.trim();
          result[key] = t === "" ? null : Number.isFinite(Number(t)) ? Number(t) : el.value;
        } else {
          result[key] = el.value;
        }
      } else if (el instanceof HTMLSelectElement) {
        if (typeof prevValue === "boolean") result[key] = el.value === "true";
        else if (typeof prevValue === "number") {
          const n = Number(el.value);
          result[key] = el.value.trim() !== "" && Number.isFinite(n) ? n : el.value;
        } else {
          result[key] = el.value;
        }
      } else {
        result[key] = el.value;
      }
    }
    // VODKA v0.8.1: rt는 항상 hardware로 정규화
    result.rt = "hardware";
    return result;
  };

  // 자동 저장 및 수동 저장 공통 실행기
  const persistAll = async (notifyToast = false): Promise<void> => {
    if (isHydrating) return;
    if (isSaving) {
      pendingSave = true;
      return;
    }

    try {
      const running = await invoke<boolean>("is_vodka_launcher_running");
      updateLauncherRunningState(running);
      if (running) {
        if (notifyToast) {
          showToast("VODKA 공식 런처가 실행 중이에요. 런처를 종료한 뒤 저장해 주세요.");
        }
        return;
      }
    } catch (err) {
      setSaveStatus("error");
      if (notifyToast) showToast(`상태 확인 실패: ${formatError(err)}`);
      return;
    }

    isSaving = true;
    if (saveBtn) saveBtn.disabled = true;
    setSaveStatus("saving");

    try {
      const launch = collectLaunchFromUi();
      const iniPayload: Record<string, string> = {};
      for (const [k, v] of Object.entries(cachedIniValues)) {
        const trimmed = String(v ?? "").trim();
        if (trimmed !== "") {
          iniPayload[k] = trimmed;
        }
      }
      await Promise.all([
        invoke<string>("save_vodka_graphics", { launch }),
        invoke<string>("save_settings_ini", { values: iniPayload }),
      ]);
      cachedLaunch = launch;
      setSaveStatus("saved");
      vramFit?.refresh({ launch: cachedLaunch, ini: cachedIniValues });
      window.dispatchEvent(
        new CustomEvent("slvk-settings-changed", { detail: { source: "graphics" } })
      );
      if (notifyToast) showToast("그래픽 설정을 저장했어요!");
    } catch (err) {
      setSaveStatus("error");
      showToast(`그래픽 설정 저장 실패: ${formatError(err)}`);
    } finally {
      isSaving = false;
      try {
        updateLauncherRunningState(await invoke<boolean>("is_vodka_launcher_running"));
      } catch {
        updateLauncherRunningState(false);
      }
      if (pendingSave) {
        pendingSave = false;
        void persistAll(false);
      }
    }
  };

  const scheduleAutoSave = (delayMs = 120): void => {
    if (isHydrating) return;
    if (saveTimer !== null) window.clearTimeout(saveTimer);
    setSaveStatus("saving", "저장 대기 중...");
    saveTimer = window.setTimeout(() => {
      saveTimer = null;
      void persistAll(false);
    }, delayMs);
  };

  // 해상도 동기화 (#gfx-resolution <-> settings.ini resolution)
  const syncResolutionFromLaunchUi = (nextRes: string): void => {
    cachedLaunch.resolution = nextRes;
    cachedIniValues["resolution"] = nextRes || "default";
    const iniResSel = iniContainer?.querySelector<HTMLSelectElement>('select[data-ini-key="resolution"]');
    if (iniResSel) {
      setSelectValue(iniResSel, nextRes || "default", "resolution");
    }
  };

  const syncResolutionFromIniUi = (nextRes: string): void => {
    const val = nextRes || "default";
    cachedIniValues["resolution"] = val;
    cachedLaunch.resolution = val;
    const launchSel = document.getElementById("gfx-resolution") as HTMLSelectElement | null;
    if (launchSel) {
      setSelectValue(launchSel, val);
    }
  };

  // 정적 컨트롤 변경 시 즉시 자동 저장 바인딩
  for (const wrap of staticSegs) {
    const key = wrap.dataset.segBool;
    if (!key) continue;
    wrap.querySelectorAll<HTMLButtonElement>(".seg-btn").forEach((b) => {
      b.addEventListener("click", () => {
        const nextVal = b.dataset.val === "true";
        setStaticSegValue(key, nextVal);
        scheduleAutoSave(120);
      });
    });
  }

  document.querySelectorAll<HTMLElement>('[id^="gfx-"]').forEach((el) => {
    if (!isFormControl(el)) return;
    if (el.id === "gfx-search" || el.id === "gfx-overlay-theme" || el.id.startsWith("gfx-profile-")) return;
    const key = el.id.slice("gfx-".length);
    if (!key || key.startsWith("ini-") || key.startsWith("exp-")) return;

    const isTextLike =
      el instanceof HTMLInputElement && (el.type === "text" || el.type === "number" || el.type === "range");
    el.addEventListener(isTextLike ? "input" : "change", () => {
      if (el.id === "gfx-resolution" && el instanceof HTMLSelectElement) {
        syncResolutionFromLaunchUi(el.value);
        scheduleAutoSave(120);
        vramFit?.refresh({ launch: collectLaunchFromUi(), ini: cachedIniValues });
        return;
      }
      if (el.id === "gfx-prepareMode" && el instanceof HTMLSelectElement) {
        syncHomeShaderMode(el.value);
      }
      vramFit?.refresh({ launch: collectLaunchFromUi(), ini: cachedIniValues });
      scheduleAutoSave(isTextLike ? 350 : 120);
    });
  });

  const isModifiedIniValue = (key: string, val: string): boolean => {
    const trimmed = String(val ?? "").trim();
    if (!trimmed || trimmed.toLowerCase() === "default") return false;
    const spec = SLIDER_SPECS[key];
    if (spec) {
      return trimmed.toLowerCase() !== formatSliderIniValue(spec, spec.defaultVal).toLowerCase();
    }
    return true;
  };

  const setTitleDot = (titleEl: HTMLElement, modified: boolean): void => {
    let dot = titleEl.querySelector<HTMLElement>(".modified-dot");
    if (modified) {
      if (!dot) {
        dot = document.createElement("span");
        dot.className = "modified-dot";
        dot.title = "기본값에서 변경된 설정";
        titleEl.appendChild(dot);
      }
    } else if (dot) {
      dot.remove();
    }
  };

  const handleIniChangeSideEffects = (key: string, nextVal: string): void => {
    if (key === "resolution") {
      syncResolutionFromIniUi(nextVal);
    }
    if (key === "frame_generation") {
      const low = nextVal.trim().toLowerCase();
      if ((low === "off" || low === "default" || low === "0") && Boolean(cachedLaunch.useMfgUnlocker)) {
        setStaticSegValue("useMfgUnlocker", false);
        showToast("프레임 생성을 꺼서 MFG Unlocker도 자동으로 껐어요.");
      }
    }
  };

  const buildIniRow = (key: string, value: string, choicesFromFile: string[], descFromFile: string): HTMLDivElement => {
    const meta = GFX_META[key];
    const row = document.createElement("div");
    row.className = "gfx-row";
    row.dataset.gfxKey = key;
    const labelText = meta?.label || key;
    const descText = meta?.desc || descFromFile || key;
    row.dataset.search = `${key} ${labelText} ${descText}`.toLowerCase();

    const info = document.createElement("div");
    info.className = "gfx-row-info";
    const title = document.createElement("div");
    title.className = "gfx-row-title";
    title.textContent = labelText;
    const initMod = isModifiedIniValue(key, value);
    row.classList.toggle("is-modified", initMod);
    setTitleDot(title, initMod);
    const desc = document.createElement("div");
    desc.className = "gfx-row-desc";
    desc.textContent = descText;
    info.appendChild(title);
    info.appendChild(desc);

    const ctrlWrap = document.createElement("div");
    ctrlWrap.className = "gfx-row-ctrl";

    const undoBtn = document.createElement("button");
    undoBtn.type = "button";
    undoBtn.className = `btn-undo${initMod ? "" : " hidden"}`;
    undoBtn.textContent = "↺";
    undoBtn.title = "기본값으로 되돌리기";

    const syncMod = (val: string, explicitMod?: boolean) => {
      const mod = explicitMod !== undefined ? explicitMod : isModifiedIniValue(key, val);
      row.classList.toggle("is-modified", mod);
      setTitleDot(title, mod);
      undoBtn.classList.toggle("hidden", !mod);
      updateModifiedChip();
      if (filterModifiedOnly) applySearchFilter();
    };

    const choices = meta?.choices?.length ? meta.choices : choicesFromFile;
    const lowerChoices = choices.map((c) => c.toLowerCase());
    const looksBool =
      Boolean(meta?.isToggle) ||
      (choices.length === 2 &&
        ((lowerChoices.includes("on") && lowerChoices.includes("off")) ||
          (lowerChoices.includes("true") && lowerChoices.includes("false"))));

    const sliderSpec = SLIDER_SPECS[key];
    let controlNode: HTMLElement;
    const renderControl = (curVal: string) => {
      if (sliderSpec) {
        controlNode = createSliderControl(
          sliderSpec,
          curVal,
          (nextVal, isMod) => {
            cachedIniValues[key] = nextVal;
            syncMod(nextVal, isMod);
            handleIniChangeSideEffects(key, nextVal);
            vramFit?.refresh({ launch: cachedLaunch, ini: cachedIniValues });
            scheduleAutoSave(300);
          },
          (msg) => showToast(msg)
        );
      } else if (looksBool) {
        const seg = makeSegToggle(isOnValue(curVal), "켜기", "끄기", (nextOn) => {
          const nextVal = nextOn ? "on" : "off";
          seg.dataset.isDefault = "false";
          cachedIniValues[key] = nextVal;
          syncMod(nextVal);
          handleIniChangeSideEffects(key, nextVal);
          vramFit?.refresh({ launch: cachedLaunch, ini: cachedIniValues });
          scheduleAutoSave(120);
        });
        if (!curVal.trim() || curVal.trim().toLowerCase() === "default") {
          seg.dataset.isDefault = "true";
          seg.title = "현재 게임 기본값(default)을 사용 중이에요";
        }
        controlNode = seg;
      } else if (choices.length > 0) {
        const select = document.createElement("select");
        select.dataset.iniKey = key;
        const hasDefault = choices.some((c) => c.toLowerCase() === "default");
        const fullChoices = hasDefault ? choices : ["default", ...choices];
        for (const c of fullChoices) {
          const opt = document.createElement("option");
          opt.value = c;
          opt.textContent = localizeChoice(c, key);
          select.appendChild(opt);
        }
        setSelectValue(select, curVal || "default", key);
        select.addEventListener("change", () => {
          cachedIniValues[key] = select.value;
          syncMod(select.value);
          handleIniChangeSideEffects(key, select.value);
          vramFit?.refresh({ launch: cachedLaunch, ini: cachedIniValues });
          scheduleAutoSave(120);
        });
        controlNode = select;
      } else {
        const input = document.createElement("input");
        input.type = "text";
        input.value = curVal === "default" ? "" : curVal;
        input.placeholder = "기본값";
        input.addEventListener("input", () => {
          const v = input.value.trim() || "default";
          cachedIniValues[key] = v;
          syncMod(v);
          handleIniChangeSideEffects(key, v);
          scheduleAutoSave(350);
        });
        controlNode = input;
      }
      ctrlWrap.innerHTML = "";
      ctrlWrap.append(undoBtn, controlNode);
    };

    undoBtn.addEventListener("click", () => {
      cachedIniValues[key] = "default";
      syncMod("default", false);
      renderControl("default");
      handleIniChangeSideEffects(key, "default");
      scheduleAutoSave(120);
    });

    renderControl(value);

    row.appendChild(info);
    row.appendChild(ctrlWrap);
    return row;
  };

  const renderIniSections = (options: IniOption[]): void => {
    const fileMap = new Map<string, IniOption>();
    cachedIniValues = {};
    for (const o of options) {
      fileMap.set(o.key.toLowerCase(), o);
      cachedIniValues[o.key] = o.value;
    }

    // 해상도 초기 일치 보정
    const launchRes = typeof cachedLaunch.resolution === "string" ? cachedLaunch.resolution : "";
    if (launchRes && launchRes !== "default" && (!cachedIniValues["resolution"] || cachedIniValues["resolution"] === "default")) {
      cachedIniValues["resolution"] = launchRes;
    }

    if (iniContainer) {
      iniContainer.innerHTML = "";
      const seen = new Set<string>();
      for (const [key, meta] of Object.entries(GFX_META)) {
        if (meta.section !== "picture") continue;
        seen.add(key.toLowerCase());
        const fo = fileMap.get(key.toLowerCase());
        const val = key === "resolution" && launchRes ? launchRes : (fo?.value ?? "default");
        iniContainer.appendChild(buildIniRow(key, val, fo?.choices ?? [], fo?.description ?? ""));
      }
      for (const fo of options) {
        if (fo.section.toLowerCase() === "picture" && !seen.has(fo.key.toLowerCase())) {
          iniContainer.appendChild(buildIniRow(fo.key, fo.value, fo.choices, fo.description));
        }
      }
    }

    if (expContainer) {
      expContainer.innerHTML = "";
      const placed = new Set<string>();
      for (const cat of EXP_CATEGORIES) {
        const details = document.createElement("details");
        details.className = "exp-cat";
        const defaultOpen = cat.id === "shadows_rt";
        details.dataset.defaultOpen = defaultOpen ? "1" : "0";
        details.open = defaultOpen;

        const summary = document.createElement("summary");
        summary.className = "exp-cat-summary";
        const label = document.createElement("span");
        label.textContent = cat.label;
        const hasAnyMod = cat.keys.some((k) => {
          const fo = fileMap.get(k.toLowerCase());
          return isModifiedIniValue(k, fo?.value ?? "default");
        });
        if (hasAnyMod) {
          const dot = document.createElement("span");
          dot.className = "modified-dot";
          dot.title = "변경된 항목이 있어요";
          label.appendChild(dot);
        }
        const badge = document.createElement("span");
        badge.className = "status-pill num";
        badge.textContent = `${cat.keys.length}개`;
        summary.append(label, badge);

        const body = document.createElement("div");
        body.className = "exp-cat-body gfx-rows";
        for (const key of cat.keys) {
          placed.add(key.toLowerCase());
          const fo = fileMap.get(key.toLowerCase());
          const val = fo?.value ?? "default";
          body.appendChild(buildIniRow(key, val, fo?.choices ?? [], fo?.description ?? ""));
        }
        details.append(summary, body);
        expContainer.appendChild(details);
      }

      const extras = options.filter(
        (fo) => fo.section.toLowerCase() === "untested" && !placed.has(fo.key.toLowerCase())
      );
      if (extras.length > 0) {
        const details = document.createElement("details");
        details.className = "exp-cat";
        details.dataset.defaultOpen = "0";
        const summary = document.createElement("summary");
        summary.className = "exp-cat-summary";
        summary.innerHTML = `<span>추가 항목</span><span class="status-pill num">${extras.length}개</span>`;
        const body = document.createElement("div");
        body.className = "exp-cat-body gfx-rows";
        for (const fo of extras) {
          body.appendChild(buildIniRow(fo.key, fo.value, fo.choices, fo.description));
        }
        details.append(summary, body);
        expContainer.appendChild(details);
      }
    }
  };

  interface PcSpecs {
    cpu: string;
    ram: string;
    gpu: string;
  }

  let pcSpecsLoaded = false;
  const setSpecText = (id: string, value?: string) => {
    const node = document.getElementById(id);
    if (!node) return;
    const text = value?.trim() || "확인 불가";
    node.textContent = text;
    node.title = text;
  };

  const loadPcSpecs = async (): Promise<void> => {
    if (pcSpecsLoaded) return;
    pcSpecsLoaded = true;
    try {
      const specs = await invoke<PcSpecs>("get_pc_specs");
      setSpecText("spec-cpu", specs?.cpu);
      setSpecText("spec-ram", specs?.ram);
      setSpecText("spec-gpu", specs?.gpu);
      detectedGpuName = specs?.gpu ?? "";
      renderGpuHints();
    } catch {
      setSpecText("spec-cpu", "확인 불가");
      setSpecText("spec-ram", "확인 불가");
      setSpecText("spec-gpu", "확인 불가");
    }
  };

  const loadAll = async (): Promise<void> => {
    void loadPcSpecs();
    isHydrating = true;
    try {
      let running = false;
      try {
        running = await invoke<boolean>("is_vodka_launcher_running");
      } catch {
        running = false;
      }
      updateLauncherRunningState(running);

      const [launchResult, iniResult] = await Promise.allSettled([
        invoke<Record<string, unknown>>("get_vodka_graphics"),
        invoke<IniOption[]>("get_settings_ini"),
      ]);

      if (launchResult.status === "fulfilled") {
        cachedLaunch = launchResult.value ?? {};
        applyLaunchToUi(cachedLaunch);
      } else {
        showToast(`그래픽 설정 불러오기 실패: ${formatError(launchResult.reason)}`);
      }

      if (iniResult.status === "fulfilled") {
        renderIniSections(iniResult.value ?? []);
      } else {
        renderIniSections([]);
        showToast(`settings.ini 불러오기 실패: ${formatError(iniResult.reason)}`);
      }

      if (!running) setSaveStatus("saved");
      updateModifiedChip();
      renderGpuHints();
      applySearchFilter();
      vramFit?.refresh({ launch: cachedLaunch, ini: cachedIniValues });
    } finally {
      isHydrating = false;
    }
  };

  saveBtn?.addEventListener("click", () => {
    if (saveTimer !== null) {
      window.clearTimeout(saveTimer);
      saveTimer = null;
    }
    void persistAll(true);
  });

  resetBtn?.addEventListener("click", async () => {
    const ok = askConfirm
      ? await askConfirm(
          "그래픽 설정을 모두 초기화할까요?",
          "변경한 인게임·실험적 그래픽 설정(settings.ini)이 모두 기본값으로 되돌아가요.\n(기존 파일은 .skka.bak으로 자동 백업됩니다)",
          "초기화하기"
        )
      : true;
    if (!ok) return;
    try {
      const msg = await invoke<string>("reset_graphics_settings");
      cachedIniValues = {};
      await loadAll();
      window.dispatchEvent(
        new CustomEvent("slvk-settings-changed", { detail: { source: "graphics" } })
      );
      showToast(msg);
    } catch (err) {
      showToast(`초기화 실패: ${formatError(err)}`);
    }
  });

  exportBtn?.addEventListener("click", async () => {
    try {
      const destPath = await save({
        defaultPath: "vodka-graphics-preset.json",
        filters: [{ name: "Graphics Preset", extensions: ["json"] }],
      });
      if (!destPath) return;
      const launch = collectLaunchFromUi();
      const message = await invoke<string>("export_graphics_preset", { destPath, launch });
      showToast(message || "그래픽 프리셋을 내보냈어요.");
    } catch (err) {
      showToast(`프리셋 내보내기 실패: ${formatError(err)}`);
    }
  });

  importBtn?.addEventListener("click", async () => {
    try {
      const selected = await open({
        multiple: false,
        filters: [{ name: "Graphics Preset", extensions: ["json"] }],
      });
      const srcPath = Array.isArray(selected) ? selected[0] : selected;
      if (!srcPath) return;
      const preset = await invoke<GraphicsPreset>("import_graphics_preset", { srcPath });
      isHydrating = true;
      if (preset.launch && typeof preset.launch === "object") {
        cachedLaunch = { ...cachedLaunch, ...preset.launch };
        applyLaunchToUi(cachedLaunch);
      }
      if (preset.settings_ini && typeof preset.settings_ini === "object") {
        Object.assign(cachedIniValues, preset.settings_ini);
        const list = Object.entries(cachedIniValues).map(([k, v]) => ({
          section: GFX_META[k]?.section ?? "picture",
          key: k,
          value: v,
          choices: GFX_META[k]?.choices ?? [],
          description: GFX_META[k]?.desc ?? "",
        }));
        renderIniSections(list);
      }
      isHydrating = false;
      applySearchFilter();
      await persistAll(false);
      showToast("프리셋을 불러와서 바로 저장했어요!");
    } catch (err) {
      isHydrating = false;
      showToast(`프리셋 불러오기 실패: ${formatError(err)}`);
    }
  });

  // 기본 메뉴 / 인게임 F10 변경 시 자동 동기화
  window.addEventListener("slvk-settings-changed", (ev: Event) => {
    const detail = (ev as CustomEvent<{ source?: string }>).detail;
    if (detail?.source === "graphics" || detail?.source === "profiles") return;
    void loadAll();
  });

  const focusSetting = (subtab: string, targetIdOrKey: string): void => {
    if (searchInput && searchInput.value.trim()) searchInput.value = "";
    if (filterModifiedOnly) {
      filterModifiedOnly = false;
      updateModifiedChip();
    }
    applySearchFilter();
    activateSubtab(subtab);

    if (!targetIdOrKey) return;
    const found =
      document.getElementById(targetIdOrKey) ??
      panelRoot?.querySelector<HTMLElement>(`.gfx-row[data-gfx-key="${targetIdOrKey}"]`) ??
      null;
    if (!found) return;
    const row = found.closest<HTMLElement>(".gfx-row") ?? found;

    let anc: HTMLElement | null = row;
    while (anc) {
      if (anc instanceof HTMLDetailsElement) anc.open = true;
      anc = anc.parentElement;
    }

    window.requestAnimationFrame(() => {
      row.scrollIntoView({ behavior: "smooth", block: "center" });
      const prev = jumpTimers.get(row);
      if (prev !== undefined) window.clearTimeout(prev);
      row.classList.remove("jump-highlight");
      void row.offsetWidth;
      row.classList.add("jump-highlight");
      jumpTimers.set(
        row,
        window.setTimeout(() => {
          row.classList.remove("jump-highlight");
          jumpTimers.delete(row);
        }, 1450)
      );
    });
  };

  const profilesBar = setupProfilesBar({
    getDataDir: () => getDataDir?.() ?? null,
    showToast,
    askConfirm,
    beforeMutate: async () => {
      if (saveTimer !== null) {
        window.clearTimeout(saveTimer);
        saveTimer = null;
        await persistAll(false);
      }
    },
    onProfileChanged: async () => {
      await loadAll();
      window.dispatchEvent(
        new CustomEvent("slvk-settings-changed", { detail: { source: "profiles" } })
      );
    },
  });

  const applyGpuPreset = async (preset: GpuPresetDef): Promise<void> => {
    const prevLaunch = { ...cachedLaunch };
    const prevIni = { ...cachedIniValues };
    try {
      const nextLaunch = { ...cachedLaunch, ...preset.launch };
      const nextIni: Record<string, string> = { ...cachedIniValues, ...preset.ini };
      await Promise.all([
        invoke<string>("save_vodka_graphics", { launch: nextLaunch }),
        invoke<string>("save_settings_ini", { values: nextIni }),
      ]);
      await loadAll();
      window.dispatchEvent(new CustomEvent("slvk-settings-changed", { detail: { source: "graphics" } }));
      if (extras?.showToastWithAction) {
        extras.showToastWithAction(`${preset.label} 프리셋을 적용했어요!`, "되돌리기", () => {
          void (async () => {
            try {
              await Promise.all([
                invoke<string>("save_vodka_graphics", { launch: prevLaunch }),
                invoke<string>("save_settings_ini", { values: prevIni }),
              ]);
              await loadAll();
              window.dispatchEvent(new CustomEvent("slvk-settings-changed", { detail: { source: "graphics" } }));
              showToast("이전 그래픽 설정으로 되돌렸어요.");
            } catch (e) {
              showToast(`되돌리기 실패: ${formatError(e)}`);
            }
          })();
        });
      } else {
        showToast(`${preset.label} 프리셋을 적용했어요!`);
      }
    } catch (err) {
      showToast(`프리셋 적용 실패: ${formatError(err)}`);
    }
  };

  vramFit = setupVramFit({
    getSnapshot: () => ({ launch: cachedLaunch, ini: cachedIniValues }),
    applyPreset: applyGpuPreset,
    onSummaryChanged: extras?.onVramSummary,
  });

  const applyPresetById = async (presetId: string): Promise<void> => {
    const preset = GPU_PRESETS.find((p) => p.id === presetId);
    if (preset) await applyGpuPreset(preset);
  };

  return {
    reload: async () => {
      await loadAll();
      await profilesBar.reload();
      await vramFit?.reloadHardware();
    },
    focusSetting,
    applyPresetById,
    getVramSummary: () =>
      vramFit?.getStatusSummary() ?? { state: "ok", label: "확인 중", detail: "VRAM 적합도 계산 중" },
  };
}
