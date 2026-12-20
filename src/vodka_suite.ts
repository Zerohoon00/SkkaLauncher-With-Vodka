import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";

interface PlayTelemetry {
  running: boolean;
  pid: number | null;
  elapsed_secs: number;
  session_label: string;
  fps: number | null;
  frame_time_ms: number | null;
}

interface RuntimeItem {
  id: string;
  name: string;
  description: string;
  installed: boolean;
  optional?: boolean;
  file_count: number;
  size_bytes: number;
  install_url: string;
}

interface VodkaUpdateInfo {
  current_version: string;
  latest_version: string | null;
  update_available: boolean;
  release_name: string;
  download_url: string | null;
  asset_name: string | null;
  asset_size: number | null;
  notes: string;
  can_rollback: boolean;
  source: string;
  error: string | null;
}

export interface VodkaSuiteCtx {
  getVodkaDir: () => string | null;
  showToast: (msg: string) => void;
  askConfirm: (title: string, body: string, okText?: string) => Promise<boolean>;
  refreshStatus: () => Promise<void>;
}

function escHtml(s: string): string {
  return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

function fmtBytes(bytes: number): string {
  if (bytes <= 0) return "0 KB";
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function setupVodkaSuite(ctx: VodkaSuiteCtx) {
  const el = (id: string) => document.getElementById(id);
  let lastUpdateInfo: VodkaUpdateInfo | null = null;
  let lastRuntimes: RuntimeItem[] = [];

  let vodkaIsRunning = false;
  let telemetryTickCount = 0;
  let lastIniMtime = 0;
  let lastLocalSaveAt = 0;

  const refreshIniMtimeBaseline = async () => {
    try {
      const mtime = await invoke<number>("get_settings_ini_mtime");
      if (mtime > 0) lastIniMtime = mtime;
    } catch { /* ignore */ }
  };

  const checkExternalIniSync = async () => {
    try {
      const mtime = await invoke<number>("get_settings_ini_mtime");
      if (mtime > 0 && lastIniMtime === 0) {
        lastIniMtime = mtime;
        return;
      }
      if (mtime > 0 && lastIniMtime > 0 && mtime !== lastIniMtime && Date.now() - lastLocalSaveAt > 1800) {
        lastIniMtime = mtime;
        await loadHomeControls();
        window.dispatchEvent(new CustomEvent("slvk-settings-changed", { detail: { source: "external" } }));
        ctx.showToast("인게임(F10)에서 변경된 그래픽 설정을 SLVK에 반영했어요.");
      }
    } catch { /* ignore */ }
  };

  // 1. Live Play Telemetry Polling (direct vodka.exe — 1초 단위 갱신 + 인게임 F10 변경 감지)
  const pollTelemetry = async () => {
    telemetryTickCount += 1;
    try {
      const dir = ctx.getVodkaDir();
      const t = await invoke<PlayTelemetry>("get_play_telemetry", { vodkaDir: dir });
      vodkaIsRunning = t.running;

      const homeCard = el("home-playing-card");
      homeCard?.classList.toggle("hidden", !t.running);
      const fpsEl = el("stat-fps");
      const ftEl = el("stat-frametime");
      const ptEl = el("stat-playtime");
      if (fpsEl) fpsEl.textContent = t.fps != null ? t.fps.toFixed(1) : "--";
      if (ftEl) ftEl.textContent = t.frame_time_ms != null ? t.frame_time_ms.toFixed(1) : "--";
      if (ptEl) ptEl.textContent = t.running ? t.session_label : "00:00";

      const launchBtn = el("btn-launch") as HTMLButtonElement | null;
      if (launchBtn) {
        launchBtn.classList.toggle("btn-stop-state", t.running);
        launchBtn.title = t.running ? "게임 종료" : "게임 시작";
        const icon = launchBtn.querySelector(".nav-icon");
        const label = launchBtn.querySelector(".nav-label");
        if (icon) icon.textContent = t.running ? "■" : "▶";
        if (label) label.textContent = t.running ? "게임 종료" : "게임 시작";
      }
    } catch {
      /* ignore */
    }
    if (telemetryTickCount % 2 === 0) {
      void checkExternalIniSync();
    }
  };
  void pollTelemetry();
  window.setInterval(() => {
    if (document.hidden) return;
    void pollTelemetry();
  }, 1000);
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden) {
      void pollTelemetry();
      void checkExternalIniSync();
    }
  });
  window.addEventListener("focus", () => { void checkExternalIniSync(); });

  // Quick Home Controls (2-row Upscaler & FG + Dynamic Render Resolution + GPU-aware FG Limits)
  const UPSCALER_SCALES: Record<string, { label: string; scale: number }> = {
    native: { label: "네이티브 (DLAA)", scale: 1.0 },
    "ultra quality": { label: "울트라 퀄리티", scale: 0.77 },
    quality: { label: "품질", scale: 2 / 3 },
    balanced: { label: "균형", scale: 0.58 },
    performance: { label: "성능", scale: 0.5 },
    "ultra performance": { label: "초고성능", scale: 1 / 3 },
  };

  const normalizeDefaultToken = (raw?: string | null): string => {
    const v = (raw || "default").trim().toLowerCase();
    return !v || v === "auto" ? "default" : v;
  };

  const normalizeUpscalerMode = (raw?: string | null): string => {
    const v = (raw || "default").trim().toLowerCase().replace(/[_-]+/g, " ");
    if (v === "auto" || v === "default" || !v) return "default";
    if (v === "ultra quality") return "ultra quality";
    if (v === "ultra performance") return "ultra performance";
    if (v in UPSCALER_SCALES) return v;
    return "default";
  };

  let cachedGpuName: string | null = null;
  let cachedUseMfgUnlocker = false;
  let currentFgEnabled = false;
  let currentFgModel = "default";
  let currentFgMult = "2x";

  const ensureGpuName = async (): Promise<string> => {
    if (cachedGpuName !== null) return cachedGpuName;
    try {
      const specs = await invoke<{ gpu?: string }>("get_pc_specs");
      cachedGpuName = (specs?.gpu || "").trim();
    } catch {
      cachedGpuName = "";
    }
    return cachedGpuName;
  };

  const getOutputResolution = (): { width: number; height: number } => {
    const resSel = el("home-resolution") as HTMLSelectElement | null;
    const raw = resSel?.value?.trim() || "default";
    if (raw !== "default") {
      const m = raw.match(/^(\d+)\s*[xX×]\s*(\d+)$/);
      if (m) return { width: Number(m[1]), height: Number(m[2]) };
    }
    const dpr = window.devicePixelRatio || 1;
    return {
      width: Math.round(window.screen.width * dpr),
      height: Math.round(window.screen.height * dpr),
    };
  };

  const updateUpscalerModeLabels = () => {
    const modeSel = el("home-upscaler-mode") as HTMLSelectElement | null;
    if (!modeSel) return;
    const { width, height } = getOutputResolution();
    for (const opt of Array.from(modeSel.options)) {
      if (opt.value === "default" || opt.value === "auto") {
        opt.textContent = "기본";
        continue;
      }
      const spec = UPSCALER_SCALES[opt.value];
      if (!spec) continue;
      const w = Math.round(width * spec.scale);
      const h = Math.round(height * spec.scale);
      opt.textContent = `${spec.label} (${w}×${h})`;
    }
  };

  const updateUpscalerModeEnabled = (upscalerVal: string) => {
    const modeSel = el("home-upscaler-mode") as HTMLSelectElement | null;
    if (!modeSel) return;
    modeSel.disabled = upscalerVal === "off";
  };

  interface MfgRuntimeConfig {
    mode: string;
    followGame: boolean;
    multiplier: number;
    dynamicTargetFrameRate: number;
    xemfgStandalone: boolean;
    xemfgStreamline: number;
    xemfgFrames: number;
    xemfgDynamic: boolean;
    xemfgTargetFps: number;
    xemfgRounding: number;
    xemfgAllow1x: boolean;
    xemfgTargetAsCap: boolean;
    mfgDllInstalled: boolean;
    xemfgRuntimeReady: boolean;
    optiscalerPresent: boolean;
  }

  let mfgRuntimeCfg: MfgRuntimeConfig = {
    mode: "follow",
    followGame: true,
    multiplier: 2,
    dynamicTargetFrameRate: 0,
    xemfgStandalone: false,
    xemfgStreamline: 0,
    xemfgFrames: 2,
    xemfgDynamic: false,
    xemfgTargetFps: 0,
    xemfgRounding: 1,
    xemfgAllow1x: true,
    xemfgTargetAsCap: false,
    mfgDllInstalled: false,
    xemfgRuntimeReady: false,
    optiscalerPresent: false,
  };
  let mfgSaveTimer: number | null = null;

  const clampInt = (n: number, min: number, max: number): number =>
    Number.isFinite(n) ? Math.max(min, Math.min(max, Math.round(n))) : min;

  const persistMfgConfig = async (debounced = false): Promise<void> => {
    if (mfgSaveTimer !== null) {
      window.clearTimeout(mfgSaveTimer);
      mfgSaveTimer = null;
    }
    const run = async () => {
      const dir = ctx.getVodkaDir();
      if (!dir) return;
      try {
        mfgRuntimeCfg = await invoke<MfgRuntimeConfig>("save_mfg_runtime_config", {
          vodkaDir: dir,
          config: mfgRuntimeCfg,
        });
        syncMfgAdvancedUi();
      } catch (e) {
        ctx.showToast(`MFG 설정 저장 실패: ${String(e)}`);
      }
    };
    if (debounced) {
      mfgSaveTimer = window.setTimeout(() => { mfgSaveTimer = null; void run(); }, 300);
    } else {
      await run();
    }
  };

  const loadMfgRuntimeConfig = async (): Promise<void> => {
    const dir = ctx.getVodkaDir();
    if (!dir) return;
    try {
      mfgRuntimeCfg = await invoke<MfgRuntimeConfig>("get_mfg_runtime_config", { vodkaDir: dir });
    } catch {
      // keep defaults
    }
    syncMfgAdvancedUi();
  };

  const computeMaxFgMultiplier = (model: string, gpuName: string, useMfg: boolean): { max: number; reason: string } => {
    const m = model.toLowerCase();
    if (m === "xess") {
      if (mfgRuntimeCfg.xemfgStandalone) {
        return {
          max: 6,
          reason: "XeMFG 단독 모드 활성: OptiScaler 없이 모든 GPU에서 최대 6× 및 Dynamic 목표 FPS를 지원해요.",
        };
      }
      return {
        max: 2,
        reason: "기본 XeSS FG는 2× 제한이에요. 아래 [XeMFG 배수 해제]를 켜면 OptiScaler 없이 최대 6×까지 열 수 있어요.",
      };
    }
    if (m === "fsr") {
      const isRadeon = /radeon|amd\s+rx/i.test(gpuName);
      return isRadeon
        ? { max: 4, reason: "" }
        : { max: 2, reason: "FSR 3×/4×는 AMD Radeon GPU에서만 지원돼요." };
    }
    // DLSS 및 자동(auto): 5×/6× 노출 금지 — 최대 4×까지만 지원
    if (/rtx\s*(40|50)\d\d/i.test(gpuName)) {
      return { max: 4, reason: "" };
    }
    if (/rtx\s*(20|30)\d\d/i.test(gpuName)) {
      return useMfg
        ? { max: 4, reason: "" }
        : { max: 2, reason: "RTX 20/30 시리즈에서 3×/4×를 쓰려면 MFG Unlocker를 켜야 해요." };
    }
    return useMfg
      ? { max: 4, reason: "" }
      : { max: 2, reason: "현재 GPU에서는 기본 최대 2×까지 지원돼요 (MFG Unlocker 사용 시 4× 가능)." };
  };

  const syncMfgAdvancedUi = () => {
    const m = currentFgModel.toLowerCase();
    const isXess = m === "xess";
    const isFsr = m === "fsr";

    // 1) Home conditional MFG bar — XeSS (XeMFG) 선택 시에만 노출 (DLSS/FSR/자동에서 혼선 제거)
    const homeBar = el("home-mfg-bar");
    const fsrNote = el("home-mfg-fsr-note");
    const btnHomeXemfg = el("btn-home-xemfg-standalone");
    const btnHomePrep = el("btn-home-xemfg-prepare");
    const btnHomeDyn = el("btn-home-dyn-mfg");
    const dynWrap = el("home-dyn-fps-wrap");
    const dynInp = el("home-dyn-target-fps") as HTMLInputElement | null;

    if (homeBar) {
      homeBar.classList.toggle("hidden", !currentFgEnabled || !isXess);
    }
    if (fsrNote) {
      fsrNote.classList.toggle("hidden", !currentFgEnabled || !isFsr);
    }

    const ready = mfgRuntimeCfg.mfgDllInstalled && mfgRuntimeCfg.xemfgRuntimeReady;
    if (btnHomeXemfg) {
      btnHomeXemfg.classList.toggle("hidden", !isXess);
      btnHomeXemfg.classList.toggle("active", mfgRuntimeCfg.xemfgStandalone);
      btnHomeXemfg.setAttribute("aria-pressed", String(mfgRuntimeCfg.xemfgStandalone));
    }
    if (btnHomePrep) {
      btnHomePrep.classList.toggle("hidden", !isXess || ready);
    }

    // Dynamic 목표 FPS는 XeSS (XeMFG 단독 모드 ON)일 때만 사용 가능
    const canDyn = isXess && mfgRuntimeCfg.xemfgStandalone;
    const dynActive = mfgRuntimeCfg.xemfgDynamic;
    const dynTarget = mfgRuntimeCfg.xemfgTargetFps;

    if (btnHomeDyn) {
      btnHomeDyn.classList.toggle("hidden", !canDyn);
      btnHomeDyn.classList.toggle("active", dynActive);
      btnHomeDyn.setAttribute("aria-pressed", String(dynActive));
    }
    if (dynWrap) {
      dynWrap.classList.toggle("hidden", !canDyn || !dynActive);
    }
    if (dynInp && document.activeElement !== dynInp) {
      dynInp.value = dynTarget > 0 ? String(dynTarget) : "";
    }
    dynWrap?.querySelectorAll<HTMLButtonElement>(".mfg-preset-btn").forEach((b) => {
      const v = Number(b.dataset.fps ?? "0");
      b.classList.toggle("active", v === dynTarget);
    });

    // 2) Graphics tab advanced XeMFG card
    const badge = el("gfx-xemfg-status-badge");
    if (badge) {
      if (ready) {
        badge.dataset.state = "ok";
        badge.textContent = mfgRuntimeCfg.optiscalerPresent
          ? "런타임 준비됨 (OptiScaler 감지됨)"
          : "XeMFG 단독 준비 완료 ✓";
      } else {
        badge.dataset.state = "warn";
        const missing: string[] = [];
        if (!mfgRuntimeCfg.mfgDllInstalled) missing.push("MFGUnlocker");
        if (!mfgRuntimeCfg.xemfgRuntimeReady) missing.push("XeSS 3.0.2");
        badge.textContent = `누락: ${missing.join(", ")}`;
      }
    }

    const chkStandalone = el("chk-xemfg-standalone") as HTMLInputElement | null;
    const selFrames = el("sel-xemfg-frames") as HTMLSelectElement | null;
    const chkXemfgDyn = el("chk-xemfg-dynamic") as HTMLInputElement | null;
    const inpXemfgFps = el("inp-xemfg-target-fps") as HTMLInputElement | null;
    const selRounding = el("sel-xemfg-rounding") as HTMLSelectElement | null;
    const chkAllow1x = el("chk-xemfg-allow1x") as HTMLInputElement | null;
    const chkCap = el("chk-xemfg-cap") as HTMLInputElement | null;

    if (chkStandalone) chkStandalone.checked = mfgRuntimeCfg.xemfgStandalone;
    if (selFrames) {
      selFrames.value = String(mfgRuntimeCfg.xemfgFrames);
      selFrames.disabled = !mfgRuntimeCfg.xemfgStandalone;
    }
    if (chkXemfgDyn) {
      chkXemfgDyn.checked = mfgRuntimeCfg.xemfgDynamic;
      chkXemfgDyn.disabled = !mfgRuntimeCfg.xemfgStandalone;
    }
    if (inpXemfgFps) {
      if (document.activeElement !== inpXemfgFps) {
        inpXemfgFps.value = String(mfgRuntimeCfg.xemfgTargetFps);
      }
      inpXemfgFps.disabled = !mfgRuntimeCfg.xemfgStandalone || !mfgRuntimeCfg.xemfgDynamic;
    }
    if (selRounding) {
      selRounding.value = String(mfgRuntimeCfg.xemfgRounding);
      selRounding.disabled = !mfgRuntimeCfg.xemfgStandalone || !mfgRuntimeCfg.xemfgDynamic;
    }
    if (chkAllow1x) {
      chkAllow1x.checked = mfgRuntimeCfg.xemfgAllow1x;
      chkAllow1x.disabled = !mfgRuntimeCfg.xemfgStandalone || !mfgRuntimeCfg.xemfgDynamic;
    }
    if (chkCap) {
      chkCap.checked = mfgRuntimeCfg.xemfgTargetAsCap;
      chkCap.disabled = !mfgRuntimeCfg.xemfgStandalone || !mfgRuntimeCfg.xemfgDynamic;
    }
  };

  const setSegActive = (containerId: string, val: string) => {
    const wrap = el(containerId);
    if (!wrap) return;
    wrap.querySelectorAll<HTMLButtonElement>(".home-seg-btn").forEach((btn) => {
      const active = btn.dataset.val === val;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-pressed", String(active));
    });
  };

  const setSegGroupDisabled = (containerId: string, disabled: boolean, tooltip = "") => {
    const wrap = el(containerId);
    if (!wrap) return;
    wrap.classList.toggle("is-disabled", disabled);
    wrap.querySelectorAll<HTMLButtonElement>(".home-seg-btn").forEach((btn) => {
      btn.disabled = disabled;
      btn.classList.toggle("is-disabled", disabled);
      btn.title = disabled ? tooltip : "";
    });
  };

  const syncFgUi = async (persistClamp = false) => {
    setSegActive("home-fg-toggle-seg", currentFgEnabled ? "on" : "off");
    setSegActive("home-fggen-seg", currentFgModel);
    const reasonEl = el("home-fg-reason");

    if (!currentFgEnabled) {
      setSegActive("home-fg-seg", currentFgMult);
      setSegGroupDisabled("home-fggen-seg", true, "프레임 생성이 꺼져 있어요.");
      setSegGroupDisabled("home-fg-seg", true, "프레임 생성이 꺼져 있어요.");
      if (reasonEl) {
        reasonEl.textContent = "프레임 생성이 꺼져 있어 모델·배수 선택이 잠겨 있어요.";
        reasonEl.classList.remove("hidden", "warn");
      }
      syncMfgAdvancedUi();
      return;
    }

    setSegGroupDisabled("home-fggen-seg", false);
    const wrap = el("home-fg-seg");
    if (!wrap) return;
    wrap.classList.remove("is-disabled");

    const gpuName = await ensureGpuName();
    const { max, reason } = computeMaxFgMultiplier(currentFgModel, gpuName, cachedUseMfgUnlocker);
    if (reasonEl) {
      if (reason) {
        reasonEl.textContent = reason;
        reasonEl.classList.remove("hidden");
        reasonEl.classList.toggle("warn", max < 4);
      } else {
        reasonEl.textContent = "";
        reasonEl.classList.add("hidden");
        reasonEl.classList.remove("warn");
      }
    }
    let clamped = false;
    wrap.querySelectorAll<HTMLButtonElement>(".home-seg-btn").forEach((btn) => {
      const val = btn.dataset.val || "2x";
      const mult = Number(val.replace("x", "")) || 2;
      if (mult >= 5) {
        btn.classList.toggle("hidden", max < 5);
      }
      const over = mult > max;
      btn.disabled = over;
      btn.classList.toggle("is-disabled", over);
      btn.title = over ? reason : "";
    });

    const effectiveMult =
      currentFgModel.toLowerCase() === "xess" && mfgRuntimeCfg.xemfgStandalone
        ? `${mfgRuntimeCfg.xemfgFrames}x`
        : currentFgMult;
    const curNum = Number(effectiveMult.replace("x", "")) || 2;
    if (curNum > max) {
      currentFgMult = "2x";
      clamped = true;
    } else {
      currentFgMult = effectiveMult;
    }
    setSegActive("home-fg-seg", currentFgMult);
    syncMfgAdvancedUi();
    if (clamped && persistClamp) {
      await saveHomeIniPatch("frame_generation", currentFgMult);
    }
  };

  const bindSegGroup = (containerId: string, onPick: (val: string) => void) => {
    const wrap = el(containerId);
    if (!wrap) return;
    wrap.querySelectorAll<HTMLButtonElement>(".home-seg-btn").forEach((btn) => {
      btn.addEventListener("click", () => {
        if (btn.disabled) return;
        const val = btn.dataset.val;
        if (!val) return;
        setSegActive(containerId, val);
        onPick(val);
      });
    });
  };

  const loadHomeControls = async () => {
    // [C1] Reset defaults first so switching back to Default clears stale values
    setSegActive("home-console-seg", "series-x");
    const rReset = el("home-resolution") as HTMLSelectElement | null;
    if (rReset) rReset.value = "default";
    setSegActive("home-hide-pipeline-seg", "false");
    setSegActive("home-upscaler-seg", "default");
    const umReset = el("home-upscaler-mode") as HTMLSelectElement | null;
    if (umReset) umReset.value = "default";
    setSegActive("home-fps-seg", "default");

    let launchRes = "";
    try {
      const launch = await invoke<Record<string, unknown>>("get_vodka_graphics");
      if (typeof launch.console === "string") setSegActive("home-console-seg", launch.console);
      const r = el("home-resolution") as HTMLSelectElement | null;
      if (r && typeof launch.resolution === "string") {
        launchRes = launch.resolution;
        r.value = launch.resolution;
      }
      setSegActive("home-hide-pipeline-seg", Boolean(launch.hidePipelineBanner) ? "true" : "false");
      // [H8] Default is enabled unless explicitly set to false
      cachedUseMfgUnlocker = launch.useMfgUnlocker !== false;
      const shaderSel = el("home-shader-mode") as HTMLSelectElement | null;
      if (shaderSel && typeof launch.prepareMode === "string" && ["fast", "balanced", "full"].includes(launch.prepareMode)) {
        shaderSel.value = launch.prepareMode;
      }
    } catch { /* ignore */ }
    try {
      const opts = await invoke<{ key: string; value: string }[]>("get_settings_ini");
      const map = new Map(opts.map((o) => [o.key.toLowerCase(), o.value]));
      const iniRes = map.get("resolution");
      const r = el("home-resolution") as HTMLSelectElement | null;
      if (r && iniRes && iniRes !== "default" && (!launchRes || launchRes === "default")) {
        r.value = iniRes;
      }
      const upscalerVal = normalizeDefaultToken(map.get("upscaler"));
      setSegActive("home-upscaler-seg", upscalerVal);
      updateUpscalerModeEnabled(upscalerVal);
      const um = el("home-upscaler-mode") as HTMLSelectElement | null;
      if (um) um.value = normalizeUpscalerMode(map.get("upscaler_mode"));

      const fgRaw = (map.get("frame_generation") || "off").toLowerCase();
      currentFgEnabled = fgRaw !== "off" && fgRaw !== "0" && fgRaw !== "false" && fgRaw !== "default";
      currentFgMult = ["2x", "3x", "4x"].includes(fgRaw) ? fgRaw : "2x";
      currentFgModel = normalizeDefaultToken(map.get("frame_generator") || map.get("frame_generation_provider"));
      await loadMfgRuntimeConfig();
      await syncFgUi(false);

      setSegActive("home-fps-seg", normalizeDefaultToken(map.get("frame_rate")));
    } catch { /* ignore */ }
    updateUpscalerModeLabels();
    void refreshIniMtimeBaseline();
  };

  const notifyHomeSettingsChanged = () => {
    lastLocalSaveAt = Date.now();
    window.setTimeout(() => { void refreshIniMtimeBaseline(); }, 300);
    window.dispatchEvent(new CustomEvent("slvk-settings-changed", { detail: { source: "home" } }));
  };

  const saveHomeLaunchPatch = async (patch: Record<string, unknown>, silent = false) => {
    try {
      const cur = await invoke<Record<string, unknown>>("get_vodka_graphics");
      await invoke("save_vodka_graphics", { launch: { ...cur, ...patch } });
      notifyHomeSettingsChanged();
      if (!silent) ctx.showToast("빠른 설정을 저장했어요.");
    } catch (e) { ctx.showToast(String(e)); }
  };

  const saveHomeIniPatch = async (key: string, value: string, silent = false) => {
    try {
      lastLocalSaveAt = Date.now();
      await invoke("save_settings_ini", { values: { [key]: value } });
      notifyHomeSettingsChanged();
      if (!silent) ctx.showToast("빠른 설정을 저장했어요.");
    } catch (e) { ctx.showToast(String(e)); }
  };

  bindSegGroup("home-console-seg", (v) => void saveHomeLaunchPatch({ console: v }));
  el("home-resolution")?.addEventListener("change", (ev) => {
    const val = (ev.target as HTMLSelectElement).value || "default";
    updateUpscalerModeLabels();
    void (async () => {
      await saveHomeLaunchPatch({ resolution: val }, true);
      await saveHomeIniPatch("resolution", val, false);
    })();
  });
  bindSegGroup("home-upscaler-seg", (v) => {
    updateUpscalerModeEnabled(v);
    void saveHomeIniPatch("upscaler", v);
  });
  el("home-upscaler-mode")?.addEventListener("change", (ev) => {
    const mode = normalizeUpscalerMode((ev.target as HTMLSelectElement).value);
    void saveHomeIniPatch("upscaler_mode", mode);
  });
  bindSegGroup("home-fg-toggle-seg", (v) => {
    currentFgEnabled = v === "on";
    void (async () => {
      if (!currentFgEnabled) {
        cachedUseMfgUnlocker = false;
        await syncFgUi(false);
        await saveHomeIniPatch("frame_generation", "off", true);
        await saveHomeLaunchPatch({ useMfgUnlocker: false }, true);
        ctx.showToast("프레임 생성을 껐어요 (MFG Unlocker 자동 해제).");
      } else {
        await syncFgUi(false);
        await saveHomeIniPatch("frame_generation", currentFgMult);
      }
    })();
  });
  bindSegGroup("home-fggen-seg", (v) => {
    currentFgModel = v;
    void (async () => {
      await saveHomeIniPatch("frame_generator", v);
      await syncFgUi(true);
    })();
  });
  bindSegGroup("home-fg-seg", (v) => {
    currentFgMult = v;
    const multNum = clampInt(Number(v.replace("x", "")), 2, 6);
    const iniVal = multNum > 4 ? "4x" : `${multNum}x`;
    if (currentFgEnabled) {
      void saveHomeIniPatch("frame_generation", iniVal);
      if (currentFgModel.toLowerCase() === "xess" && mfgRuntimeCfg.xemfgStandalone) {
        mfgRuntimeCfg.xemfgFrames = multNum;
        syncMfgAdvancedUi();
        void persistMfgConfig(false);
      } else if (currentFgModel.toLowerCase() === "dlss" || currentFgModel.toLowerCase() === "default") {
        mfgRuntimeCfg.multiplier = multNum;
        syncMfgAdvancedUi();
        void persistMfgConfig(false);
      }
    }
  });

  // XeMFG 단독 배수 해제 & Dynamic 목표 FPS 컨트롤 바인딩 (홈 ↔ 그래픽 양방향 동기화)
  const runPrepareXemfg = async (triggerBtn: HTMLButtonElement | null) => {
    const dir = ctx.getVodkaDir();
    if (!dir) { ctx.showToast("먼저 런처 설정에서 VODKA 폴더를 지정해 주세요."); return; }
    const origText = triggerBtn?.textContent || "";
    if (triggerBtn) { triggerBtn.disabled = true; triggerBtn.textContent = "자동 준비 중..."; }
    try {
      const msg = await invoke<string>("prepare_xemfg_standalone", { vodkaDir: dir });
      ctx.showToast(msg);
      await loadMfgRuntimeConfig();
      await syncFgUi(false);
    } catch (e) {
      ctx.showToast(`XeMFG 준비 실패: ${String(e)}`);
    } finally {
      if (triggerBtn) { triggerBtn.disabled = false; triggerBtn.textContent = origText; }
    }
  };

  const setXemfgStandalone = async (enabled: boolean) => {
    mfgRuntimeCfg.xemfgStandalone = enabled;
    if (enabled) {
      cachedUseMfgUnlocker = true;
      await saveHomeLaunchPatch({ useMfgUnlocker: true }, true);
    }
    await persistMfgConfig(false);
    await syncFgUi(false);
    ctx.showToast(
      enabled
        ? "XeMFG 단독 배수 해제를 켰어요! (OptiScaler 없이 2×~6× + Dynamic 지원)"
        : "XeMFG 단독 배수 해제를 껐어요."
    );
  };

  el("btn-home-xemfg-standalone")?.addEventListener("click", () => {
    void setXemfgStandalone(!mfgRuntimeCfg.xemfgStandalone);
  });
  el("btn-home-xemfg-prepare")?.addEventListener("click", (ev) => {
    void runPrepareXemfg(ev.currentTarget as HTMLButtonElement);
  });
  el("btn-gfx-xemfg-prepare")?.addEventListener("click", (ev) => {
    void runPrepareXemfg(ev.currentTarget as HTMLButtonElement);
  });
  const maybeUncapFrameRateForDynamic = async (): Promise<void> => {
    const activeFpsBtn = document.querySelector<HTMLElement>("#home-fps-seg .home-seg-btn.active");
    const cap = activeFpsBtn?.dataset.val ?? "";
    if (["20", "30", "40", "60"].includes(cap)) {
      setSegActive("home-fps-seg", "default");
      await saveHomeIniPatch("frame_rate", "default", true);
      ctx.showToast("목표 FPS가 60을 넘을 수 있도록 게임 FPS 제한을 '제한 없음(default)'으로 해제했어요.");
    }
  };

  el("btn-home-dyn-mfg")?.addEventListener("click", () => {
    if (currentFgModel.toLowerCase() !== "xess" || !mfgRuntimeCfg.xemfgStandalone) return;
    mfgRuntimeCfg.xemfgDynamic = !mfgRuntimeCfg.xemfgDynamic;
    mfgRuntimeCfg.xemfgStreamline = 2;
    syncMfgAdvancedUi();
    void (async () => {
      if (mfgRuntimeCfg.xemfgDynamic) await maybeUncapFrameRateForDynamic();
      await persistMfgConfig(false);
      if (vodkaIsRunning) ctx.showToast("Dynamic 목표 FPS 변경을 실시간 반영했어요.");
    })();
  });
  el("home-dyn-target-fps")?.addEventListener("input", (ev) => {
    if (currentFgModel.toLowerCase() !== "xess" || !mfgRuntimeCfg.xemfgStandalone) return;
    mfgRuntimeCfg.xemfgTargetFps = clampInt(Number((ev.target as HTMLInputElement).value || "0"), 0, 360);
    syncMfgAdvancedUi();
    void persistMfgConfig(true);
  });
  document.querySelectorAll<HTMLButtonElement>("#home-dyn-fps-wrap .mfg-preset-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (currentFgModel.toLowerCase() !== "xess" || !mfgRuntimeCfg.xemfgStandalone) return;
      mfgRuntimeCfg.xemfgTargetFps = clampInt(Number(btn.dataset.fps ?? "0"), 0, 360);
      syncMfgAdvancedUi();
      void persistMfgConfig(false).then(() => {
        if (vodkaIsRunning) ctx.showToast("목표 FPS를 실시간 반영했어요.");
      });
    });
  });

  el("chk-xemfg-standalone")?.addEventListener("change", (ev) => {
    void setXemfgStandalone((ev.target as HTMLInputElement).checked);
  });
  el("sel-xemfg-frames")?.addEventListener("change", (ev) => {
    mfgRuntimeCfg.xemfgFrames = clampInt(Number((ev.target as HTMLSelectElement).value), 2, 6);
    void persistMfgConfig(false).then(() => {
      void syncFgUi(false);
      if (vodkaIsRunning) ctx.showToast(`XeMFG 배수(${mfgRuntimeCfg.xemfgFrames}×)를 실시간 반영했어요.`);
    });
  });
  el("chk-xemfg-dynamic")?.addEventListener("change", (ev) => {
    mfgRuntimeCfg.xemfgDynamic = (ev.target as HTMLInputElement).checked;
    mfgRuntimeCfg.xemfgStreamline = 2;
    syncMfgAdvancedUi();
    void (async () => {
      if (mfgRuntimeCfg.xemfgDynamic) await maybeUncapFrameRateForDynamic();
      await persistMfgConfig(false);
      if (vodkaIsRunning) ctx.showToast("Dynamic 목표 FPS 변경을 실시간 반영했어요.");
    })();
  });
  el("inp-xemfg-target-fps")?.addEventListener("input", (ev) => {
    mfgRuntimeCfg.xemfgTargetFps = clampInt(Number((ev.target as HTMLInputElement).value || "0"), 0, 360);
    syncMfgAdvancedUi();
    void persistMfgConfig(true);
  });
  el("sel-xemfg-rounding")?.addEventListener("change", (ev) => {
    mfgRuntimeCfg.xemfgRounding = clampInt(Number((ev.target as HTMLSelectElement).value), 0, 2);
    syncMfgAdvancedUi();
    void persistMfgConfig(false);
  });
  el("chk-xemfg-allow1x")?.addEventListener("change", (ev) => {
    mfgRuntimeCfg.xemfgAllow1x = (ev.target as HTMLInputElement).checked;
    syncMfgAdvancedUi();
    void persistMfgConfig(false);
  });
  el("chk-xemfg-cap")?.addEventListener("change", (ev) => {
    mfgRuntimeCfg.xemfgTargetAsCap = (ev.target as HTMLInputElement).checked;
    syncMfgAdvancedUi();
    void persistMfgConfig(false);
  });

  window.setTimeout(() => { void loadMfgRuntimeConfig().then(() => syncFgUi(false)); }, 500);
  bindSegGroup("home-fps-seg", (v) => void saveHomeIniPatch("frame_rate", v));
  bindSegGroup("home-hide-pipeline-seg", (v) => void saveHomeLaunchPatch({ hidePipelineBanner: v === "true" }));

  // 그래픽 설정 탭 / 인게임 F10 변경 시 기본 메뉴 실시간 동기화
  window.addEventListener("slvk-settings-changed", (ev: Event) => {
    const src = (ev as CustomEvent<{ source?: string }>).detail?.source;
    if (src === "home" || src === "graphics") {
      lastLocalSaveAt = Date.now();
      window.setTimeout(() => { void refreshIniMtimeBaseline(); }, 300);
    }
    if (src !== "home") {
      void loadHomeControls();
    }
  });
  el("home-shader-mode")?.addEventListener("change", (ev) => {
    const mode = (ev.target as HTMLSelectElement).value || "full";
    const gfxSel = el("gfx-prepareMode") as HTMLSelectElement | null;
    if (gfxSel) gfxSel.value = mode;
    void saveHomeLaunchPatch({ prepareMode: mode }, true);
  });
  el("btn-prepare-shaders")?.addEventListener("click", async () => {
    const dir = ctx.getVodkaDir();
    if (!dir) { ctx.showToast("먼저 런처 설정에서 VODKA 폴더를 지정해 주세요."); return; }
    const mode = (el("home-shader-mode") as HTMLSelectElement | null)?.value || "full";
    try {
      const pid = await invoke<number>("prepare_shaders", { vodkaDir: dir, mode });
      ctx.showToast(`셰이더 준비를 시작했어요! (${mode}, PID ${pid})`);
    } catch (e) { ctx.showToast(String(e)); }
  });
  el("btn-open-cache-dir")?.addEventListener("click", () => {
    void invoke("open_vodka_folder", { folder: "cache" }).catch((e) => ctx.showToast(`캐시 폴더 열기 실패: ${String(e)}`));
  });
  el("btn-open-log-dir")?.addEventListener("click", () => {
    void invoke("open_vodka_folder", { folder: "logs" }).catch((e) => ctx.showToast(`로그 폴더 열기 실패: ${String(e)}`));
  });

  // Display Parity Controls: In-Game Overlay Theme & NVIDIA Profile
  const themeSel = el("gfx-overlay-theme") as HTMLSelectElement | null;
  if (themeSel) {
    void invoke<{ preset?: string }>("get_vodka_theme")
      .then((res) => {
        const p = res?.preset?.toLowerCase() ?? "ember";
        const hasOpt = Array.from(themeSel.options).some((o) => o.value === p);
        themeSel.value = hasOpt ? p : "ember";
      })
      .catch(() => { themeSel.value = "ember"; });
    themeSel.addEventListener("change", () => {
      void invoke("save_vodka_theme", { preset: themeSel.value })
        .then(() => ctx.showToast(`인게임 오버레이 테마를 ${themeSel.value}(으)로 저장했어요.`))
        .catch((e) => ctx.showToast(`테마 저장 실패: ${String(e)}`));
    });
  }
  el("btn-apply-nvprofile")?.addEventListener("click", async () => {
    const dir = ctx.getVodkaDir();
    if (!dir) { ctx.showToast("먼저 런처 설정에서 VODKA 폴더를 지정해 주세요."); return; }
    const btn = el("btn-apply-nvprofile") as HTMLButtonElement | null;
    if (btn) { btn.disabled = true; btn.textContent = "적용 중..."; }
    try {
      await invoke("apply_nvidia_profile", { vodkaDir: dir });
      ctx.showToast("VODKA 권장 NVIDIA 드라이버 프로필을 적용했어요.");
    } catch (e) {
      ctx.showToast(`NVIDIA 프로필 적용 실패: ${String(e)}`);
    } finally {
      if (btn) { btn.disabled = false; btn.textContent = "NVIDIA 프로필 적용"; }
    }
  });

  void loadHomeControls();

  // PC Check Tab (with 1-click pc_fix)
  interface PcCheckItem {
    id: string;
    label: string;
    status: "ok" | "warn" | "error" | string;
    detail: string;
    fix_id?: string | null;
    fix_label?: string | null;
  }

  const runPcCheck = async () => {
    const list = el("pc-check-list");
    if (!list) return;
    list.innerHTML = '<div class="empty-state">PC 설정을 점검하고 있어요...</div>';
    try {
      const items = await invoke<PcCheckItem[]>("run_pc_check", { vodkaDir: ctx.getVodkaDir() ?? "" });
      list.innerHTML = "";
      for (const item of items) {
        const row = document.createElement("div");
        row.className = "pc-check-row";
        const top = document.createElement("div");
        top.className = "pc-check-head";
        const dot = document.createElement("span");
        const st = item.status === "ok" || item.status === "warn" || item.status === "error" ? item.status : "warn";
        dot.className = `pc-dot ${st}`;
        const title = document.createElement("span");
        title.className = "pc-check-title";
        title.textContent = item.label;
        const badge = document.createElement("span");
        badge.className = `status-pill ${st === "ok" ? "ok" : "warn"}`;
        badge.textContent = st === "ok" ? "정상" : st === "error" ? "오류" : "확인 필요";
        top.append(dot, title, badge);
        if (item.fix_id) {
          const fixId = item.fix_id;
          const fixLabel = item.fix_label || "자동 수정";
          const fixBtn = document.createElement("button");
          fixBtn.type = "button";
          fixBtn.className = "btn btn-soft btn-xs pc-fix-btn";
          fixBtn.textContent = fixLabel;
          fixBtn.addEventListener("click", async () => {
            const dir = ctx.getVodkaDir();
            if (!dir) { ctx.showToast("먼저 런처 설정에서 VODKA 폴더를 지정해 주세요."); return; }
            const ok = await ctx.askConfirm(
              `${fixLabel}을(를) 진행할까요?`,
              `"${item.label}" 항목을 자동으로 수정해요. 관리자 권한(UAC) 창이 뜰 수 있어요.`,
              "적용하기"
            );
            if (!ok) return;
            fixBtn.disabled = true;
            fixBtn.textContent = "적용 중...";
            try {
              const msg = await invoke<string>("pc_fix", { id: fixId, vodkaDir: dir });
              ctx.showToast(msg);
              await runPcCheck();
            } catch (e) {
              ctx.showToast(`자동 수정 실패: ${String(e)}`);
              fixBtn.disabled = false;
              fixBtn.textContent = fixLabel;
            }
          });
          top.appendChild(fixBtn);
        }
        const detail = document.createElement("div");
        detail.className = "pc-check-detail";
        detail.textContent = item.detail;
        row.append(top, detail);
        list.appendChild(row);
      }
    } catch (e) {
      list.innerHTML = `<div class="empty-state">점검 실패: ${escHtml(String(e))}</div>`;
    }
  };
  el("btn-run-pccheck")?.addEventListener("click", () => void runPcCheck());

  // 2. Runtimes Tab
  const refreshRuntimes = async () => {
    const dir = ctx.getVodkaDir();
    const wrap = el("runtime-list");
    if (!wrap) return;
    if (!dir) {
      wrap.innerHTML = '<div class="empty-state">먼저 런처 설정에서 VODKA 폴더를 지정해 주세요.</div>';
      return;
    }
    try {
      lastRuntimes = await invoke<RuntimeItem[]>("list_runtimes", { vodkaDir: dir });
      wrap.innerHTML = "";
      for (const r of lastRuntimes) {
        const row = document.createElement("div");
        row.className = "detected-row";

        const info = document.createElement("div");
        const title = document.createElement("div");
        title.className = "mod-card-title";
        title.textContent = r.name;
        const meta = document.createElement("div");
        meta.className = "mod-card-repo";
        meta.textContent = `${r.description}${r.installed ? ` · ${r.file_count}개 (${fmtBytes(r.size_bytes)})` : ""}`;
        info.append(title, meta);

        const right = document.createElement("div");
        right.className = "inline-actions";
        const pill = document.createElement("span");
        pill.className = `status-pill ${r.installed ? "ok" : r.optional ? "" : "warn"}`;
        pill.textContent = r.installed ? "설치됨" : r.optional ? "선택" : "미설치";

        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = `btn ${r.installed ? "btn-soft" : "btn-primary"} btn-sm`;
        btn.textContent = r.installed ? "재설치" : "설치";
        btn.addEventListener("click", async () => {
          btn.disabled = true;
          btn.textContent = "받는 중...";
          try {
            const msg = await invoke<string>("install_runtime", { vodkaDir: dir, id: r.id });
            ctx.showToast(msg);
            await refreshRuntimes();
          } catch (e) {
            ctx.showToast(`설치 실패: ${String(e)}`);
            btn.disabled = false;
            btn.textContent = r.installed ? "재설치" : "설치";
          }
        });

        right.append(pill, btn);
        row.append(info, right);
        wrap.appendChild(row);
      }
    } catch (e) {
      ctx.showToast(`런타임 확인 실패: ${String(e)}`);
    }
  };

  el("btn-refresh-runtimes")?.addEventListener("click", () => void refreshRuntimes());
  el("btn-install-missing-runtimes")?.addEventListener("click", async () => {
    const dir = ctx.getVodkaDir();
    if (!dir) return;
    const missing = lastRuntimes.filter((r) => !r.installed && !r.optional);
    if (missing.length === 0) {
      ctx.showToast("모든 필수 런타임이 이미 설치되어 있어요.");
      return;
    }
    const btn = el("btn-install-missing-runtimes") as HTMLButtonElement | null;
    if (btn) { btn.disabled = true; btn.textContent = "설치 중..."; }
    try {
      for (const r of missing) {
        const msg = await invoke<string>("install_runtime", { vodkaDir: dir, id: r.id });
        ctx.showToast(msg);
      }
      await refreshRuntimes();
    } catch (e) {
      ctx.showToast(String(e));
    } finally {
      if (btn) { btn.disabled = false; btn.textContent = "누락 항목 모두 설치"; }
    }
  });

  // 3. VODKA Self-Updater
  const renderVodkaUpdate = (info: VodkaUpdateInfo) => {
    const statusEl = el("vodka-upd-status");
    const applyBtn = el("btn-apply-vodka-upd") as HTMLButtonElement | null;
    const rbBtn = el("btn-rollback-vodka") as HTMLButtonElement | null;
    if (rbBtn) rbBtn.classList.toggle("hidden", !info.can_rollback);
    if (statusEl) {
      if (info.error) {
        statusEl.textContent = `확인 실패: ${info.error}`;
      } else if (info.update_available && info.latest_version) {
        statusEl.textContent = `현재 v${info.current_version || "?"} → 최신 ${info.latest_version} (${info.source})`;
      } else {
        statusEl.textContent = `최신 상태를 유지 중이에요 (현재 v${info.current_version || "?"})`;
      }
    }
    if (applyBtn) {
      applyBtn.disabled = !(info.update_available && info.download_url);
      applyBtn.classList.toggle("hidden", !(info.update_available && info.download_url));
    }
  };

  el("btn-check-vodka-upd")?.addEventListener("click", async () => {
    const dir = ctx.getVodkaDir();
    if (!dir) { ctx.showToast("먼저 런처 설정에서 VODKA 폴더를 지정해 주세요."); return; }
    const btn = el("btn-check-vodka-upd") as HTMLButtonElement | null;
    if (btn) { btn.disabled = true; btn.textContent = "확인 중..."; }
    try {
      lastUpdateInfo = await invoke<VodkaUpdateInfo>("check_vodka_update", { vodkaDir: dir });
      renderVodkaUpdate(lastUpdateInfo);
      ctx.showToast(lastUpdateInfo.update_available ? `새 버전 ${lastUpdateInfo.latest_version} 발견!` : "VODKA가 최신 버전이에요.");
    } catch (e) {
      ctx.showToast(String(e));
    } finally {
      if (btn) { btn.disabled = false; btn.textContent = "업데이트 확인"; }
    }
  });

  el("btn-apply-vodka-upd")?.addEventListener("click", async () => {
    const dir = ctx.getVodkaDir();
    if (!dir || !lastUpdateInfo?.download_url) return;
    const ok = await ctx.askConfirm(
      `VODKA ${lastUpdateInfo.latest_version}(으)로 업데이트할까요?`,
      "기존 vodka.exe는 vodka.exe.prev.bak으로 백업되고, Menyoo·OptiScaler·모드 폴더는 그대로 보존돼요.",
      "업데이트하기"
    );
    if (!ok) return;
    const btn = el("btn-apply-vodka-upd") as HTMLButtonElement | null;
    if (btn) { btn.disabled = true; btn.textContent = "업데이트 중..."; }
    try {
      const msg = await invoke<string>("install_vodka_update", { vodkaDir: dir, downloadUrl: lastUpdateInfo.download_url });
      await ctx.refreshStatus();
      ctx.showToast(msg);
      if (lastUpdateInfo) {
        lastUpdateInfo.update_available = false;
        lastUpdateInfo.can_rollback = true;
        renderVodkaUpdate(lastUpdateInfo);
      }
    } catch (e) {
      ctx.showToast(`업데이트 실패: ${String(e)}`);
    } finally {
      if (btn) { btn.disabled = false; btn.textContent = "지금 업데이트"; }
    }
  });

  el("btn-rollback-vodka")?.addEventListener("click", async () => {
    const dir = ctx.getVodkaDir();
    if (!dir) return;
    const ok = await ctx.askConfirm("직전 버전으로 롤백할까요?", "vodka.exe.prev.bak 파일로 되돌려요.", "롤백하기");
    if (!ok) return;
    try {
      const msg = await invoke<string>("rollback_vodka", { vodkaDir: dir });
      await ctx.refreshStatus();
      ctx.showToast(msg);
    } catch (e) {
      ctx.showToast(String(e));
    }
  });

  // Bottombar VODKA version indicator (clickable update check + badge) + GitHub link
  const renderBottomUpdateBadge = (info: VodkaUpdateInfo | null) => {
    const btn = el("btn-sidebar-vodka-upd");
    const badge = el("vodka-upd-badge");
    if (!btn || !badge) return;
    if (info?.update_available) {
      badge.textContent = info.latest_version ? `업데이트 가능 · ${info.latest_version}` : "업데이트 가능";
      badge.classList.remove("hidden");
      btn.classList.add("has-update");
      btn.title = `새 버전(${info.latest_version ?? "최신"}) 업데이트 가능 — 클릭해서 설치`;
    } else {
      badge.textContent = "";
      badge.classList.add("hidden");
      btn.classList.remove("has-update");
      btn.title = "클릭해 VODKA 최신 버전 확인 및 업데이트";
    }
  };

  const syncVodkaVerModalHeader = () => {
    const curEl = el("ver-sheet-current");
    const statusEl = el("ver-sheet-status");
    const installBtn = el("btn-ver-install-latest") as HTMLButtonElement | null;
    const curText = (el("vodka-ver-text")?.textContent || "확인 중").trim();
    if (curEl) curEl.textContent = curText;
    if (lastUpdateInfo?.update_available && lastUpdateInfo.download_url) {
      if (statusEl) statusEl.textContent = `새 버전(${lastUpdateInfo.latest_version ?? "최신"}) 업데이트가 준비되어 있어요.`;
      if (installBtn) {
        installBtn.classList.remove("hidden");
        installBtn.disabled = false;
      }
    } else {
      if (statusEl) statusEl.textContent = "현재 설치된 버전을 확인하고 업데이트하거나 이전 릴리스로 롤백해요.";
      if (installBtn) installBtn.classList.add("hidden");
    }
  };

  const openVodkaVersionModal = () => {
    const modal = el("vodka-ver-sheet");
    if (!modal) return;
    modal.classList.remove("hidden");
    syncVodkaVerModalHeader();
    const listEl = el("vodka-releases-list");
    if (listEl && listEl.querySelector(".empty-state")) {
      void loadVodkaReleases();
    }
  };

  const closeVodkaVersionModal = () => {
    el("vodka-ver-sheet")?.classList.add("hidden");
  };

  el("btn-ver-sheet-close")?.addEventListener("click", closeVodkaVersionModal);
  el("vodka-ver-sheet")?.addEventListener("click", (ev) => {
    if (ev.target === el("vodka-ver-sheet")) closeVodkaVersionModal();
  });
  document.addEventListener("keydown", (ev) => {
    const modal = el("vodka-ver-sheet");
    if (ev.key === "Escape" && modal && !modal.classList.contains("hidden")) {
      closeVodkaVersionModal();
    }
  });

  const runVodkaUpdateCheck = async (silent = false) => {
    const dir = ctx.getVodkaDir();
    if (!dir) {
      if (!silent) ctx.showToast("먼저 런처 설정에서 VODKA 폴더를 지정해 주세요.");
      return;
    }
    const statusEl = el("ver-sheet-status");
    if (statusEl && !silent) statusEl.textContent = "최신 릴리스 정보를 확인하는 중...";
    try {
      const info = await invoke<VodkaUpdateInfo>("check_vodka_update", { vodkaDir: dir });
      lastUpdateInfo = info;
      renderBottomUpdateBadge(info);
      syncVodkaVerModalHeader();
      window.dispatchEvent(new CustomEvent("slvk-vodka-update-state"));
      if (!silent) {
        if (info.error) ctx.showToast(`업데이트 확인 실패: ${info.error}`);
        else if (!info.update_available) ctx.showToast(`VODKA가 최신 버전이에요! (v${info.current_version || "?"})`);
      }
    } catch (e) {
      if (!silent) ctx.showToast(String(e));
    }
  };

  window.setTimeout(() => { void runVodkaUpdateCheck(true); }, 1500);

  el("btn-sidebar-vodka-upd")?.addEventListener("click", () => {
    openVodkaVersionModal();
    void runVodkaUpdateCheck(true);
  });

  el("btn-ver-check-now")?.addEventListener("click", () => {
    void runVodkaUpdateCheck(false);
  });

  el("btn-ver-install-latest")?.addEventListener("click", async () => {
    const dir = ctx.getVodkaDir();
    if (!dir || !lastUpdateInfo?.download_url) return;
    const ok = await ctx.askConfirm(
      `VODKA ${lastUpdateInfo.latest_version ?? "최신"} 업데이트를 설치할까요?`,
      `현재: v${lastUpdateInfo.current_version || "?"} → 최신: ${lastUpdateInfo.latest_version ?? "최신"}\n모드와 설정은 보존하고 vodka.exe만 안전하게 업데이트해요.`,
      "업데이트하기"
    );
    if (!ok) return;
    const btn = el("btn-ver-install-latest") as HTMLButtonElement | null;
    if (btn) { btn.disabled = true; btn.textContent = "설치 중..."; }
    try {
      const msg = await invoke<string>("install_vodka_update", { vodkaDir: dir, downloadUrl: lastUpdateInfo.download_url });
      await ctx.refreshStatus();
      lastUpdateInfo = null;
      renderBottomUpdateBadge(null);
      syncVodkaVerModalHeader();
      window.dispatchEvent(new CustomEvent("slvk-vodka-update-state"));
      ctx.showToast(msg);
      await loadVodkaReleases();
    } catch (e) {
      ctx.showToast(String(e));
    } finally {
      if (btn) { btn.disabled = false; btn.textContent = "최신 버전 업데이트"; }
    }
  });

  el("btn-sidebar-vodka-gh")?.addEventListener("click", () => {
    void invoke("open_url", { url: "https://github.com/skuza-oss/vodka" });
  });

  // === v3 Features: Shader Live Progress, Live Game Logs, Previous Releases, External Saves, VISE ===
  const appendLogLine = (pre: HTMLPreElement | null, line: string, maxLines: number, placeholder?: string) => {
    if (!pre) return;
    const cur = pre.textContent ?? "";
    const lines = placeholder && cur.trim() === placeholder ? [] : cur ? cur.split("\n") : [];
    lines.push(line);
    if (lines.length > maxLines) lines.splice(0, lines.length - maxLines);
    pre.textContent = lines.join("\n");
    pre.scrollTop = pre.scrollHeight;
  };

  // 1) Shader Preparation Live Progress & Logs
  const shaderBox = el("shader-progress-box");
  const shaderLabel = el("shader-progress-label");
  const shaderPct = el("shader-progress-pct");
  const shaderFill = el("shader-progress-fill");
  const shaderPre = el("shader-log-pre") as HTMLPreElement | null;
  el("btn-stop-shaders")?.addEventListener("click", async () => {
    try {
      await invoke("stop_prepare_shaders");
      if (shaderLabel) shaderLabel.textContent = "셰이더 준비 중단을 요청했어요...";
      ctx.showToast("셰이더 준비를 중단했어요.");
    } catch (e) { ctx.showToast(`중단 실패: ${String(e)}`); }
  });
  void listen<{ done: number; total: number; percent: number; line?: string }>("shader-progress", (ev) => {
    const p = ev.payload;
    if (!p) return;
    shaderBox?.classList.remove("hidden");
    const pct = Math.max(0, Math.min(100, Math.round(p.percent ?? 0)));
    if (shaderFill) shaderFill.style.width = `${pct}%`;
    if (shaderPct) shaderPct.textContent = `${pct}%`;
    if (shaderLabel) {
      shaderLabel.textContent = p.total > 0 ? `셰이더 준비 중 · ${p.done}/${p.total} (${pct}%)` : (p.line || "셰이더 준비 중...");
    }
  });
  void listen<{ line: string }>("shader-log", (ev) => {
    if (!ev.payload?.line) return;
    shaderBox?.classList.remove("hidden");
    appendLogLine(shaderPre, ev.payload.line, 200);
  });
  void listen<{ success: boolean; message: string }>("shader-done", (ev) => {
    const p = ev.payload;
    if (!p) return;
    if (p.success) {
      if (shaderFill) shaderFill.style.width = "100%";
      if (shaderPct) shaderPct.textContent = "100%";
    }
    if (shaderLabel) shaderLabel.textContent = p.message;
    ctx.showToast(p.message);
  });

  // 2) Live Game Log Viewer
  const LIVE_PLACEHOLDER = "게임 실행 시 실시간 로그가 여기에 표시돼요.";
  const livePre = el("live-log-pre") as HTMLPreElement | null;
  if (livePre) {
    void invoke<string[]>("get_live_logs").then((lines) => {
      if (Array.isArray(lines) && lines.length > 0) {
        livePre.textContent = lines.slice(-300).join("\n");
        livePre.scrollTop = livePre.scrollHeight;
      }
    }).catch(() => { /* ignore */ });
  }
  void listen<{ stream: string; line: string }>("vodka-log", (ev) => {
    if (!ev.payload?.line) return;
    appendLogLine(livePre, ev.payload.line, 300, LIVE_PLACEHOLDER);
  });
  el("btn-clear-live-log")?.addEventListener("click", async () => {
    try {
      await invoke("clear_live_logs");
      if (livePre) livePre.textContent = LIVE_PLACEHOLDER;
      ctx.showToast("실행 로그를 비웠어요.");
    } catch (e) { ctx.showToast(String(e)); }
  });
  el("btn-copy-live-log")?.addEventListener("click", async () => {
    const txt = livePre?.textContent ?? "";
    if (!txt || txt.trim() === LIVE_PLACEHOLDER) { ctx.showToast("복사할 로그가 없어요."); return; }
    try {
      await navigator.clipboard.writeText(txt);
      ctx.showToast("실행 로그를 클립보드에 복사했어요.");
    } catch (e) { ctx.showToast(`복사 실패: ${String(e)}`); }
  });

  // 3) Previous VODKA Releases Selector & Rollback
  interface VodkaReleaseItem {
    tag: string;
    name: string;
    published_at: string;
    download_url: string;
    asset_name: string;
    asset_size?: number | null;
    is_current: boolean;
  }
  const loadVodkaReleases = async () => {
    const list = el("vodka-releases-list");
    if (!list) return;
    list.innerHTML = '<div class="empty-state">GitHub에서 VODKA 릴리스 목록을 불러오는 중...</div>';
    const curVerText = (el("vodka-ver-text")?.textContent || "").replace(/^Vodka\s*v?/i, "").trim();
    try {
      const releases = await invoke<VodkaReleaseItem[]>("list_vodka_releases", { currentVersion: curVerText || null });
      if (!releases.length) {
        list.innerHTML = '<div class="empty-state">설치 가능한 릴리스를 찾지 못했어요.</div>';
        return;
      }
      list.innerHTML = "";
      for (const rel of releases) {
        const row = document.createElement("div");
        row.className = "detected-row";
        const info = document.createElement("div");
        const title = document.createElement("div");
        title.className = "mod-card-title";
        title.textContent = `${rel.tag}${rel.name && rel.name !== rel.tag ? ` · ${rel.name}` : ""}`;
        const meta = document.createElement("div");
        meta.className = "mod-card-repo";
        const dateStr = rel.published_at ? rel.published_at.slice(0, 10) : "";
        const sizeStr = rel.asset_size ? fmtBytes(rel.asset_size) : "";
        meta.textContent = [rel.asset_name, dateStr, sizeStr].filter(Boolean).join(" · ");
        info.append(title, meta);

        const right = document.createElement("div");
        right.className = "inline-actions";
        if (rel.is_current) {
          const curBadge = document.createElement("span");
          curBadge.className = "status-pill ok";
          curBadge.textContent = "현재 버전";
          right.appendChild(curBadge);
        }
        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = `btn ${rel.is_current ? "btn-soft" : "btn-primary"} btn-xs`;
        btn.textContent = rel.is_current ? "재설치" : "설치";
        btn.addEventListener("click", async () => {
          const dir = ctx.getVodkaDir();
          if (!dir) { ctx.showToast("먼저 VODKA 폴더를 지정해 주세요."); return; }
          const ok = await ctx.askConfirm(
            `VODKA ${rel.tag} 버전을 설치할까요?`,
            `기존 vodka.exe는 백업되고 Menyoo·OptiScaler·모드 폴더는 그대로 보존돼요.`,
            "설치하기"
          );
          if (!ok) return;
          btn.disabled = true;
          btn.textContent = "설치 중...";
          try {
            const msg = await invoke<string>("install_vodka_update", { vodkaDir: dir, downloadUrl: rel.download_url });
            await ctx.refreshStatus();
            ctx.showToast(msg);
            await loadVodkaReleases();
          } catch (e) {
            ctx.showToast(`설치 실패: ${String(e)}`);
            btn.disabled = false;
            btn.textContent = rel.is_current ? "재설치" : "설치";
          }
        });
        right.appendChild(btn);
        row.append(info, right);
        list.appendChild(row);
      }
    } catch (e) {
      list.innerHTML = `<div class="empty-state">릴리스 조회 실패: ${escHtml(String(e))}</div>`;
    }
  };
  el("btn-load-vodka-releases")?.addEventListener("click", () => void loadVodkaReleases());
  el("btn-rollback-vodka-ver")?.addEventListener("click", async () => {
    const dir = ctx.getVodkaDir();
    if (!dir) { ctx.showToast("먼저 VODKA 폴더를 지정해 주세요."); return; }
    const ok = await ctx.askConfirm("직전 버전으로 롤백할까요?", "vodka.exe.prev.bak 백업으로 되돌려요.", "롤백하기");
    if (!ok) return;
    try {
      const msg = await invoke<string>("rollback_vodka", { vodkaDir: dir });
      await ctx.refreshStatus();
      ctx.showToast(msg);
    } catch (e) { ctx.showToast(String(e)); }
  });

  // 4) External Save Auto-Discovery & Import
  interface ExternalSaveSource {
    data_dir: string;
    label: string;
    slots: number;
    newest_epoch: number;
  }
  const scanExternalSaves = async (extraDir: string | null) => {
    const list = el("ext-save-list");
    if (!list) return;
    list.innerHTML = '<div class="empty-state">외부 세이브 폴더를 탐색하고 있어요...</div>';
    try {
      const sources = await invoke<ExternalSaveSource[]>("find_external_saves", { extraDir });
      if (!sources.length) {
        list.innerHTML = '<div class="empty-state">가져올 수 있는 외부 세이브를 찾지 못했어요. [폴더 직접 찾기]로 지정할 수 있어요.</div>';
        return;
      }
      list.innerHTML = "";
      for (const src of sources) {
        const row = document.createElement("div");
        row.className = "detected-row";
        const info = document.createElement("div");
        const title = document.createElement("div");
        title.className = "mod-card-title";
        const dt = src.newest_epoch > 0 ? new Date(src.newest_epoch * 1000).toLocaleDateString("ko-KR") : "";
        title.textContent = `${src.label} · 슬롯 ${src.slots}개${dt ? ` (${dt})` : ""}`;
        const meta = document.createElement("div");
        meta.className = "mod-card-repo";
        meta.textContent = src.data_dir;
        info.append(title, meta);

        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = "btn btn-primary btn-xs";
        btn.textContent = "가져오기";
        btn.addEventListener("click", async () => {
          const ok = await ctx.askConfirm(
            `"${src.label}" 세이브를 가져올까요?`,
            `기존 세이브는 자동으로 백업(saves.backup.*)된 뒤 복사돼요.`,
            "가져오기"
          );
          if (!ok) return;
          btn.disabled = true;
          btn.textContent = "복사 중...";
          try {
            const msg = await invoke<string>("import_external_save", { sourceDataDir: src.data_dir });
            await ctx.refreshStatus();
            ctx.showToast(msg);
          } catch (e) {
            ctx.showToast(`가져오기 실패: ${String(e)}`);
          } finally {
            btn.disabled = false;
            btn.textContent = "가져오기";
          }
        });
        row.append(info, btn);
        list.appendChild(row);
      }
    } catch (e) {
      list.innerHTML = `<div class="empty-state">탐색 실패: ${escHtml(String(e))}</div>`;
    }
  };
  el("btn-scan-ext-saves")?.addEventListener("click", () => void scanExternalSaves(null));
  el("btn-pick-ext-save")?.addEventListener("click", async () => {
    try {
      const picked = await open({ directory: true, multiple: false, title: "외부 세이브(data) 폴더 선택" });
      if (typeof picked === "string" && picked.trim()) await scanExternalSaves(picked);
    } catch (e) { ctx.showToast(String(e)); }
  });

  // 5) VISE Loader & Per-Item Toggle
  interface ViseItem { name: string; enabled: boolean; size: number; }
  interface ViseState {
    found: boolean;
    dir: string;
    enabled: boolean;
    can_toggle: boolean;
    plugins: ViseItem[];
    scripts: ViseItem[];
  }
  const refreshVise = async () => {
    const list = el("vise-item-list");
    const masterBtn = el("btn-toggle-vise-master") as HTMLButtonElement | null;
    if (!list) return;
    const dir = ctx.getVodkaDir();
    if (!dir) {
      list.innerHTML = '<div class="empty-state">먼저 런처 설정에서 VODKA 폴더를 지정해 주세요.</div>';
      masterBtn?.classList.add("hidden");
      return;
    }
    try {
      const st = await invoke<ViseState>("list_vise_state", { vodkaDir: dir });
      if (masterBtn) {
        if (st.found && st.can_toggle) {
          masterBtn.classList.remove("hidden");
          masterBtn.textContent = st.enabled ? "VISE 끄기" : "VISE 켜기";
          masterBtn.onclick = async () => {
            masterBtn.disabled = true;
            try {
              const msg = await invoke<string>("toggle_vise", { dir: st.dir, enabled: !st.enabled });
              ctx.showToast(msg);
              await refreshVise();
            } catch (e) { ctx.showToast(String(e)); }
            finally { masterBtn.disabled = false; }
          };
        } else {
          masterBtn.classList.add("hidden");
        }
      }
      if (!st.found) {
        list.innerHTML = '<div class="empty-state">감지된 VISE 로더(vise.ini 또는 plugins/scripts)가 없어요.</div>';
        return;
      }
      const combined: { kind: "plugins" | "scripts"; label: string; item: ViseItem }[] = [
        ...st.plugins.map((item) => ({ kind: "plugins" as const, label: "플러그인", item })),
        ...st.scripts.map((item) => ({ kind: "scripts" as const, label: "스크립트", item })),
      ];
      if (!combined.length) {
        list.innerHTML = `<div class="empty-state">VISE(${escHtml(String(st.dir ?? ""))})가 감지되었지만 plugins / scripts 항목이 비어 있어요.</div>`;
        return;
      }
      list.innerHTML = "";
      for (const entry of combined) {
        const row = document.createElement("div");
        row.className = "detected-row";
        const info = document.createElement("div");
        const title = document.createElement("div");
        title.className = "mod-card-title";
        title.textContent = `[${entry.label}] ${entry.item.name}`;
        const meta = document.createElement("div");
        meta.className = "mod-card-repo";
        meta.textContent = `${fmtBytes(entry.item.size)} · ${entry.item.enabled ? "활성" : "비활성"}`;
        info.append(title, meta);

        const right = document.createElement("div");
        right.className = "inline-actions";
        const pill = document.createElement("span");
        pill.className = `status-pill ${entry.item.enabled ? "ok" : "warn"}`;
        pill.textContent = entry.item.enabled ? "켜짐" : "꺼짐";
        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = `btn ${entry.item.enabled ? "btn-soft" : "btn-primary"} btn-xs`;
        btn.textContent = entry.item.enabled ? "끄기" : "켜기";
        btn.addEventListener("click", async () => {
          btn.disabled = true;
          try {
            const msg = await invoke<string>("toggle_vise_item", {
              dir: st.dir,
              kind: entry.kind,
              name: entry.item.name,
              enabled: !entry.item.enabled,
            });
            ctx.showToast(msg);
            await refreshVise();
          } catch (e) {
            ctx.showToast(String(e));
            btn.disabled = false;
          }
        });
        right.append(pill, btn);
        row.append(info, right);
        list.appendChild(row);
      }
    } catch (e) {
      list.innerHTML = `<div class="empty-state">VISE 상태 확인 실패: ${escHtml(String(e))}</div>`;
    }
  };
  el("btn-refresh-vise")?.addEventListener("click", () => void refreshVise());

  // 6) Veyra 2.2.5 RadioSub + GTA6-Kor-Sub + ReShade + OptiScaler 공식 공존 관리
  interface KosubChannels {
    npc: boolean;
    police: boolean;
    radio: boolean;
    music: boolean;
  }

  interface VeyraStatus {
    veyra_installed: boolean;
    veyra_has_gamesub: boolean;
    veyra_version?: string | null;
    veyra_dir: string;
    veyra_exe?: string | null;
    kr_db_installed: boolean;
    kr_db_files: string[];
    police_ready: boolean;
    kosub_installed: boolean;
    reshade_installed: boolean;
    reshade_enabled: boolean;
    reshade_mode: string;
    addon_files: string[];
    optiscaler_installed: boolean;
    optiscaler_compat_ok: boolean;
    compat_note: string;
  }

  let lastReshadeEnabled = false;

  const readSelectedChannels = (): KosubChannels => ({
    npc: (el("veyra-ch-npc") as HTMLInputElement | null)?.checked ?? true,
    police: (el("veyra-ch-police") as HTMLInputElement | null)?.checked ?? true,
    radio: (el("veyra-ch-radio") as HTMLInputElement | null)?.checked ?? false,
    music: (el("veyra-ch-music") as HTMLInputElement | null)?.checked ?? false,
  });

  const setVeyraChip = (id: string, state: "ok" | "warn" | "error" | "unknown", text: string) => {
    const node = el(id);
    if (!node) return;
    node.dataset.state = state;
    node.textContent = text;
    node.title = text;
  };

  const refreshVeyraStatus = async () => {
    const dir = ctx.getVodkaDir();
    if (!dir) {
      setVeyraChip("veyra-chip-app", "unknown", "VODKA 폴더 필요");
      setVeyraChip("veyra-chip-db", "unknown", "VODKA 폴더 필요");
      setVeyraChip("veyra-chip-reshade", "unknown", "VODKA 폴더 필요");
      setVeyraChip("veyra-chip-compat", "unknown", "먼저 런처 설정에서 VODKA 폴더를 지정해 주세요.");
      return;
    }
    try {
      const st = await invoke<VeyraStatus>("get_veyra_status", { vodkaDir: dir });
      lastReshadeEnabled = st.reshade_enabled;

      const verTag = st.veyra_version ? ` v${st.veyra_version}` : "";
      if (!st.veyra_installed) {
        setVeyraChip("veyra-chip-app", "warn", "미설치");
      } else if (st.veyra_has_gamesub) {
        setVeyraChip("veyra-chip-app", "ok", `RadioSub 확인됨${verTag}`);
      } else {
        setVeyraChip("veyra-chip-app", "error", `일반판${verTag} (GameSub 없음 — RadioSub 판 재설치 필요)`);
      }

      if (st.kr_db_installed) {
        const polNote = st.police_ready ? "경찰 준비됨" : "경찰 데이터 미풀림";
        setVeyraChip(
          "veyra-chip-db",
          st.police_ready ? "ok" : "warn",
          `DB ${st.kr_db_files.length}개 · ${polNote}`
        );
      } else {
        setVeyraChip("veyra-chip-db", "warn", "한국어 DB 미적용");
      }

      const kosubNote = st.kosub_installed
        ? "kosub 엔진+ini 정상"
        : st.addon_files.length > 0
          ? `애드온 ${st.addon_files.length}개 (kosub.ini 필요)`
          : "애드온 미설치";
      const rsState: "ok" | "warn" | "error" =
        st.reshade_enabled && st.kosub_installed
          ? "ok"
          : st.reshade_installed
            ? "warn"
            : "warn";
      setVeyraChip("veyra-chip-reshade", rsState, `${st.reshade_mode} · ${kosubNote}`);

      setVeyraChip(
        "veyra-chip-compat",
        st.optiscaler_compat_ok ? "ok" : "error",
        st.compat_note
      );

      const toggleBtn = el("btn-veyra-toggle-reshade") as HTMLButtonElement | null;
      if (toggleBtn) {
        toggleBtn.textContent = st.reshade_enabled ? "ReShade 끄기 (OFF)" : "ReShade 켜기 (ON)";
        toggleBtn.disabled = !st.reshade_installed;
      }

      const prepBtn = el("btn-veyra-prepare-police") as HTMLButtonElement | null;
      if (prepBtn) {
        prepBtn.textContent = st.police_ready ? "경찰 데이터 준비 완료 ✓" : "경찰 데이터 풀기 (약 5GB)";
        prepBtn.disabled = !st.veyra_has_gamesub;
      }
    } catch (e) {
      setVeyraChip("veyra-chip-compat", "error", `상태 확인 오류: ${String(e)}`);
    }
  };

  void ensureGpuName().then((gpu) => {
    const sel = el("veyra-vendor") as HTMLSelectElement | null;
    if (sel && /radeon|amd\s+rx/i.test(gpu)) sel.value = "AMD";
  });

  const veyraProgBox = el("veyra-progress-box");
  const veyraProgLabel = el("veyra-progress-label");
  const veyraProgPct = el("veyra-progress-pct");
  const veyraProgFill = el("veyra-progress-fill");
  void listen<{ stage?: string; percent?: number; message?: string }>("veyra-progress", (ev) => {
    const p = ev.payload;
    if (!p) return;
    veyraProgBox?.classList.remove("hidden");
    const pct = Math.max(0, Math.min(100, Math.round(p.percent ?? 0)));
    if (veyraProgFill) veyraProgFill.style.width = `${pct}%`;
    if (veyraProgPct) veyraProgPct.textContent = `${pct}%`;
    if (veyraProgLabel) veyraProgLabel.textContent = p.message || "Veyra 작업 중...";
  });

  el("btn-veyra-refresh")?.addEventListener("click", () => void refreshVeyraStatus());

  el("btn-veyra-install")?.addEventListener("click", async () => {
    const dir = ctx.getVodkaDir();
    if (!dir) { ctx.showToast("먼저 런처 설정에서 VODKA 폴더를 지정해 주세요."); return; }
    const vendor = (el("veyra-vendor") as HTMLSelectElement | null)?.value || "NVIDIA";
    const ok = await ctx.askConfirm(
      `Veyra 2.2.5 Portable RadioSub (${vendor}) 판을 자동 설치할까요?`,
      "GitHub 공식 RadioSub 분할 파일(.zip.001 + .002, 약 3.1GB)을 자동 병합·SHA-256 검증 후 VODKA\\Veyra 폴더에 설치해요. 기존 한국어 DB(*.ko.sqlite)는 자동 보존돼요.",
      "다운로드 및 설치"
    );
    if (!ok) return;
    const btn = el("btn-veyra-install") as HTMLButtonElement | null;
    if (btn) { btn.disabled = true; btn.textContent = "RadioSub 설치 중..."; }
    veyraProgBox?.classList.remove("hidden");
    if (veyraProgFill) veyraProgFill.style.width = "0%";
    if (veyraProgPct) veyraProgPct.textContent = "0%";
    if (veyraProgLabel) veyraProgLabel.textContent = "Veyra RadioSub 릴리스 조회 중...";
    try {
      const msg = await invoke<string>("install_veyra_online", { vodkaDir: dir, vendor });
      ctx.showToast(msg);
      await refreshVeyraStatus();
    } catch (e) {
      const errText = String(e);
      if (veyraProgFill) veyraProgFill.style.width = "0%";
      if (veyraProgPct) veyraProgPct.textContent = "오류";
      if (veyraProgLabel) veyraProgLabel.textContent = `설치 실패: ${errText}`;
      ctx.showToast(`Veyra 설치 실패: ${errText}`);
    } finally {
      if (btn) { btn.disabled = false; btn.textContent = "1. Veyra 2.2.5 RadioSub 자동 설치"; }
    }
  });

  const runKrDbInstall = async (isDir: boolean, btn: HTMLButtonElement | null) => {
    const dir = ctx.getVodkaDir();
    if (!dir) { ctx.showToast("먼저 런처 설정에서 VODKA 폴더를 지정해 주세요."); return; }
    const prevText = btn?.textContent || "";
    try {
      const picked = await open({
        title: isDir ? "한국어 자막 DB 폴더 선택" : "한국어 자막 DB 파일 선택 (ZIP / .sqlite / .db)",
        multiple: false,
        directory: isDir,
        ...(isDir ? {} : { filters: [{ name: "한국어 자막 DB", extensions: ["zip", "sqlite", "db"] }] }),
      });
      if (typeof picked !== "string" || !picked) return;
      if (btn) { btn.disabled = true; btn.textContent = "적용 중..."; }
      const channels = readSelectedChannels();
      const msg = await invoke<string>("install_veyra_kr_db", { vodkaDir: dir, sourcePath: picked, channels });
      ctx.showToast(msg);
      await refreshVeyraStatus();
    } catch (e) {
      ctx.showToast(`한국어 DB 적용 실패: ${String(e)}`);
    } finally {
      if (btn) { btn.disabled = false; btn.textContent = prevText; }
    }
  };
  const btnDbFile = el("btn-veyra-install-db-file") as HTMLButtonElement | null;
  const btnDbDir = el("btn-veyra-install-db-dir") as HTMLButtonElement | null;
  btnDbFile?.addEventListener("click", () => void runKrDbInstall(false, btnDbFile));
  btnDbDir?.addEventListener("click", () => void runKrDbInstall(true, btnDbDir));

  el("btn-veyra-prepare-police")?.addEventListener("click", async () => {
    const dir = ctx.getVodkaDir();
    if (!dir) { ctx.showToast("먼저 런처 설정에서 VODKA 폴더를 지정해 주세요."); return; }
    const ok = await ctx.askConfirm(
      "경찰 무전 오디오 데이터를 풀까요?",
      "Veyra 내장 Python으로 경찰 무전 인식 데이터(약 5GB)를 준비해요. 최초 1회 몇 분 정도 걸릴 수 있어요.",
      "데이터 풀기"
    );
    if (!ok) return;
    const btn = el("btn-veyra-prepare-police") as HTMLButtonElement | null;
    if (btn) { btn.disabled = true; btn.textContent = "경찰 데이터 푸는 중..."; }
    veyraProgBox?.classList.remove("hidden");
    if (veyraProgFill) veyraProgFill.style.width = "5%";
    if (veyraProgPct) veyraProgPct.textContent = "5%";
    if (veyraProgLabel) veyraProgLabel.textContent = "경찰 무전 데이터 준비 시작 중...";
    try {
      const msg = await invoke<string>("prepare_veyra_police", { vodkaDir: dir });
      ctx.showToast(msg);
      await refreshVeyraStatus();
    } catch (e) {
      const errText = String(e);
      if (veyraProgFill) veyraProgFill.style.width = "0%";
      if (veyraProgPct) veyraProgPct.textContent = "오류";
      if (veyraProgLabel) veyraProgLabel.textContent = `경찰 데이터 준비 실패: ${errText}`;
      ctx.showToast(`경찰 데이터 준비 실패: ${errText}`);
    } finally {
      if (btn) btn.disabled = false;
      await refreshVeyraStatus();
    }
  });

  const runReshadeInstall = async (isDir: boolean, btn: HTMLButtonElement | null) => {
    const dir = ctx.getVodkaDir();
    if (!dir) { ctx.showToast("먼저 런처 설정에서 VODKA 폴더를 지정해 주세요."); return; }
    const prevText = btn?.textContent || "";
    try {
      const picked = await open({
        title: isDir ? "GTA6-Kor-Sub / ReShade 폴더 선택" : "GTA6-Kor-Sub / ReShade 파일 선택 (ZIP / .dll / .addon64)",
        multiple: false,
        directory: isDir,
        ...(isDir ? {} : { filters: [{ name: "GTA6-Kor-Sub / ReShade", extensions: ["zip", "dll", "asi", "addon64", "addon", "ini"] }] }),
      });
      if (typeof picked !== "string" || !picked) return;
      if (btn) { btn.disabled = true; btn.textContent = "안전 설치 중..."; }
      const channels = readSelectedChannels();
      const msg = await invoke<string>("install_veyra_reshade_package", { vodkaDir: dir, sourcePath: picked, channels });
      ctx.showToast(msg);
      await refreshVeyraStatus();
    } catch (e) {
      ctx.showToast(`ReShade 설치 실패: ${String(e)}`);
    } finally {
      if (btn) { btn.disabled = false; btn.textContent = prevText; }
    }
  };
  const btnReshadeFile = el("btn-veyra-install-reshade-file") as HTMLButtonElement | null;
  const btnReshadeDir = el("btn-veyra-install-reshade-dir") as HTMLButtonElement | null;
  btnReshadeFile?.addEventListener("click", () => void runReshadeInstall(false, btnReshadeFile));
  btnReshadeDir?.addEventListener("click", () => void runReshadeInstall(true, btnReshadeDir));

  el("btn-veyra-toggle-reshade")?.addEventListener("click", async () => {
    const dir = ctx.getVodkaDir();
    if (!dir) { ctx.showToast("먼저 런처 설정에서 VODKA 폴더를 지정해 주세요."); return; }
    try {
      const msg = await invoke<string>("toggle_reshade", { vodkaDir: dir, enabled: !lastReshadeEnabled });
      ctx.showToast(msg);
      await refreshVeyraStatus();
    } catch (e) {
      ctx.showToast(`ReShade 전환 실패: ${String(e)}`);
    }
  });

  el("btn-veyra-fix-compat")?.addEventListener("click", async () => {
    const dir = ctx.getVodkaDir();
    if (!dir) { ctx.showToast("먼저 런처 설정에서 VODKA 폴더를 지정해 주세요."); return; }
    try {
      const msg = await invoke<string>("fix_optiscaler_reshade_compat", { vodkaDir: dir });
      ctx.showToast(msg);
      await refreshVeyraStatus();
    } catch (e) {
      ctx.showToast(`호환성 적용 실패: ${String(e)}`);
    }
  });

  el("btn-veyra-launch")?.addEventListener("click", async () => {
    const dir = ctx.getVodkaDir();
    if (!dir) { ctx.showToast("먼저 런처 설정에서 VODKA 폴더를 지정해 주세요."); return; }
    try {
      const pid = await invoke<number>("launch_veyra", { vodkaDir: dir });
      ctx.showToast(`Veyra 자막기를 실행했어요! (PID ${pid})`);
    } catch (e) {
      ctx.showToast(String(e));
    }
  });

  window.setTimeout(() => { void refreshVeyraStatus(); }, 800);

  return {
    refreshRuntimes,
    pollTelemetry,
    loadHomeControls,
    runPcCheck,
    refreshVise,
    refreshVeyraStatus,
    openVodkaVersionModal,
    hasUpdateAvailable: () => Boolean(lastUpdateInfo?.update_available),
    isRunning: () => vodkaIsRunning,
  };
}
