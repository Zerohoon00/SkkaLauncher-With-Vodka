import { invoke } from "@tauri-apps/api/core";

export interface PcSpecs {
  cpu: string;
  ram: string;
  gpu: string;
}

export interface VramObserved {
  schema?: number;
  gpu?: string;
  driverVersion?: string;
  console?: string;
  resolution?: string;
  peakUsedMb?: number;
  medianUsedMb?: number;
  medianBudgetMb?: number;
  maxPressureLevel?: number;
  overTargetSamples?: number;
  totalSamples?: number;
  cardBudget?: number;
}

export interface VramUiSnapshot {
  launch: Record<string, unknown>;
  ini: Record<string, string>;
}

export interface VramStatusSummary {
  state: "ok" | "warn" | "error";
  label: string;
  detail: string;
}

export interface GpuPresetDef {
  id: string;
  label: string;
  subtitle: string;
  recommended?: boolean;
  launch: Record<string, unknown>;
  ini: Record<string, string>;
}

export const GPU_PRESETS: GpuPresetDef[] = [
  {
    id: "rtx8-dlss5",
    label: "RTX 8GB DLSS5 균형 최적",
    subtitle: "Series S · 예산 6200 · Quality · m-int8",
    recommended: true,
    launch: {
      console: "series-s",
      cardBudget: 6200,
      dlssInt8: "m-int8",
      dlssPreset: "default",
      dstorageCacheGb: 8,
      keptMipsMb: 256,
      subrenderWorkers: 6,
      lazyPipelines: true,
      asyncCompute: true,
      allowTearing: true,
      vsync: false,
      useMfgUnlocker: false,
      resolution: "1920x1080",
      rt: "hardware",
    },
    ini: {
      reflex: "off",
      frame_rate: "60",
      frame_generation: "off",
      frame_generator: "dlss",
      motion_blur: "off",
      upscaler: "dlss",
      upscaler_mode: "quality",
      upscaler_sharpening: "off",
      taa: "0",
      texture_detail: "full",
      ray_reconstruction: "off",
      draw_scale: "80%",
      crowd_density: "65%",
      traffic_density: "65%",
      display_mode: "borderless",
      perf_alerts: "auto",
      mirror_quality: "medium",
      texture_streaming_quality: "medium",
      pom_quality: "high",
      rt_local_shadows: "low",
      shadow_grass_shadows: "low",
      weapon_max_texture_quality: "high",
      timecycle_quality: "high",
    },
  },
  {
    id: "quality-12gb",
    label: "화질 우선 (12GB+ GPU)",
    subtitle: "Series X · 무제한 · Full 텍스처 · 100%",
    launch: {
      console: "series-x",
      cardBudget: 0,
    },
    ini: {
      texture_detail: "full",
      draw_scale: "100%",
      crowd_density: "100%",
      traffic_density: "100%",
      mirror_quality: "high",
      rt_local_shadows: "medium",
      upscaler: "dlss",
      upscaler_mode: "quality",
    },
  },
  {
    id: "vram-saver",
    label: "VRAM 절약 · 고프레임",
    subtitle: "Series S · 예산 5600 · Balanced · 75%",
    launch: {
      console: "series-s",
      cardBudget: 5600,
    },
    ini: {
      texture_detail: "high",
      upscaler: "dlss",
      upscaler_mode: "balanced",
      draw_scale: "75%",
      crowd_density: "50%",
      traffic_density: "50%",
      mirror_quality: "low",
      rt_local_shadows: "low",
      shadow_grass_shadows: "low",
      motion_blur: "off",
      reflex: "off",
    },
  },
];

export interface VramFitOptions {
  getSnapshot: () => VramUiSnapshot;
  applyPreset: (preset: GpuPresetDef) => Promise<void>;
  onSummaryChanged?: (summary: VramStatusSummary) => void;
}

function esc(s: string): string {
  return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

function parseGpuBudgetMb(gpuName: string): { budgetMb: number; estimated: boolean } {
  const m = gpuName.match(/(\d+(?:\.\d+)?)\s*gb/i);
  if (m) {
    const gb = Number(m[1]);
    if (Number.isFinite(gb) && gb >= 4 && gb <= 64) {
      return { budgetMb: Math.round(gb * 1024 * 0.88), estimated: true };
    }
  }
  const low = gpuName.toLowerCase();
  if (/rtx\s*(3070|3060\s*ti|4060|2080|2070|3050)/.test(low)) return { budgetMb: 7080, estimated: true };
  if (/rtx\s*(4070|3080\s*12|5070)/.test(low)) return { budgetMb: 10800, estimated: true };
  if (/rtx\s*(4080|3090|4090|5080|5090)/.test(low)) return { budgetMb: 14500, estimated: true };
  return { budgetMb: 7080, estimated: true };
}

function estimateVramMb(snap: VramUiSnapshot): number {
  const consoleVal = String(snap.launch.console ?? "series-s").toLowerCase();
  const res = String(snap.launch.resolution ?? snap.ini.resolution ?? "1920x1080").toLowerCase();
  const tex = String(snap.ini.texture_detail ?? "full").toLowerCase();
  const upMode = String(snap.ini.upscaler_mode ?? "quality").toLowerCase();
  const fg = String(snap.ini.frame_generation ?? "off").toLowerCase();
  const nr = String(snap.ini.neural_rendering ?? "default").toLowerCase();
  const rtShadows = String(snap.ini.rt_local_shadows ?? "low").toLowerCase();
  const bvh = String(snap.ini.bvh_quality ?? "medium").toLowerCase();
  const mirror = String(snap.ini.mirror_quality ?? "medium").toLowerCase();

  let mb = consoleVal === "series-x" ? 5400 : 4400;

  if (res.includes("3840") || res.includes("4096")) mb += 1050;
  else if (res.includes("3440") || res.includes("2560")) mb += 480;
  else if (res.includes("1280")) mb -= 320;

  if (upMode === "native") mb += 300;
  else if (upMode === "balanced" || upMode === "performance") mb -= 220;
  else if (upMode === "ultra performance") mb -= 420;

  if (tex === "full") mb += 600;
  else if (tex === "high") mb += 250;
  else if (tex === "medium") mb -= 150;
  else if (tex === "low") mb -= 400;

  if (fg !== "off" && fg !== "0" && fg !== "false" && fg !== "default") mb += 450;
  if (nr === "on" || nr === "true" || nr === "1") mb += 320;
  if (rtShadows === "high" || rtShadows === "ultra") mb += 350;
  else if (rtShadows === "medium") mb += 150;
  if (bvh === "ultra") mb += 400;
  else if (bvh === "high") mb += 180;
  if (mirror === "high" || mirror === "ultra") mb += 220;

  const budgetOverride = Number(snap.launch.cardBudget ?? 0);
  if (Number.isFinite(budgetOverride) && budgetOverride >= 3500 && budgetOverride < mb) {
    // cardBudget clamps streaming pool, reducing sustained peak slightly
    mb = Math.round(mb - (mb - budgetOverride) * 0.45);
  }
  return Math.max(2400, Math.round(mb));
}

export function setupVramFit(opts: VramFitOptions) {
  let specs: PcSpecs = { cpu: "", ram: "", gpu: "" };
  let observed: VramObserved | null = null;
  let lastSummary: VramStatusSummary = { state: "ok", label: "확인 중", detail: "VRAM 적합도 계산 중" };
  let latestSnap: VramUiSnapshot | null = null;

  const container = document.getElementById("gfx-vram-fit-card");
  const budgetHintEl = document.getElementById("gfx-cardBudget-hint");

  const getBudget = () => {
    if (observed?.medianBudgetMb && observed.medianBudgetMb >= 2000) {
      return { budgetMb: Math.round(observed.medianBudgetMb), estimated: false };
    }
    return parseGpuBudgetMb(observed?.gpu || specs.gpu || "");
  };

  const render = (snapOverride?: VramUiSnapshot) => {
    if (snapOverride) latestSnap = snapOverride;
    const snap = latestSnap ?? opts.getSnapshot();
    const { budgetMb, estimated } = getBudget();
    const usedMb = estimateVramMb(snap);
    const ratio = usedMb / budgetMb;
    const pct = Math.min(100, Math.round(ratio * 100));
    const recBudget = Math.max(3500, Math.round((budgetMb - 880) / 100) * 100);

    if (budgetHintEl) {
      budgetHintEl.textContent = `권장: ${recBudget} MB`;
      budgetHintEl.title = `가용 예산 ${budgetMb} MB 기준 (DLSS5/XeFG 여유 약 880 MB 확보)`;
    }

    let state: "ok" | "warn" | "error" = "ok";
    let statusBadge = "✓ 여유";
    let detail = `추정 ${usedMb.toLocaleString()} / ${budgetMb.toLocaleString()} MB`;
    if (ratio > 0.95) {
      state = "error";
      statusBadge = "⛔ 초과 위험";
      detail = `추정 ${usedMb.toLocaleString()} MB (예산 초과 가능 · cardBudget ${recBudget} MB 권장)`;
    } else if (ratio > 0.85) {
      state = "warn";
      statusBadge = "▲ 주의";
      detail = `추정 ${usedMb.toLocaleString()} MB (여유 ${Math.max(0, budgetMb - usedMb).toLocaleString()} MB)`;
    }

    const overPct =
      observed?.totalSamples && observed.totalSamples > 0
        ? Math.round(((observed.overTargetSamples ?? 0) / observed.totalSamples) * 1000) / 10
        : null;

    if (overPct !== null && overPct > 20 && state === "ok") {
      state = "warn";
      statusBadge = "▲ 과거 초과 이력";
    }

    lastSummary = { state, label: statusBadge, detail };
    opts.onSummaryChanged?.(lastSummary);

    if (!container) return;
    const gpuLabel = observed?.gpu || specs.gpu || "감지되지 않은 GPU";
    const presetHtml = GPU_PRESETS.map(
      (p) => `<button type="button" class="vram-preset-btn${p.recommended ? " is-recommended" : ""}" data-vram-preset="${esc(p.id)}">
        <span class="vram-preset-title">${esc(p.label)}${p.recommended ? ' <em class="vram-rec-tag">추천</em>' : ""}</span>
        <span class="vram-preset-sub">${esc(p.subtitle)}</span>
      </button>`
    ).join("");

    const telemetryRow = observed?.peakUsedMb
      ? `<div class="vram-telemetry-row">
          <span>최근 실측: 최대 <strong class="num">${observed.peakUsedMb.toLocaleString()} MB</strong> · 중앙 <strong class="num">${(observed.medianUsedMb ?? 0).toLocaleString()} / ${(observed.medianBudgetMb ?? budgetMb).toLocaleString()} MB</strong></span>
          ${overPct !== null ? `<span>초과율 <strong class="num ${overPct > 20 ? "vram-warn-num" : ""}">${overPct}%</strong></span>` : ""}
          ${observed.maxPressureLevel !== undefined ? `<span>압박 <strong class="num">Lv.${observed.maxPressureLevel}</strong></span>` : ""}
        </div>
        ${overPct !== null && overPct > 20 ? `<div class="vram-tip">▲ 최근 실측에서 VRAM 예산 초과가 ${overPct}% 발생했어요. 아래 <strong>RTX 8GB DLSS5 균형 최적</strong> 프리셋 적용을 권장해요.</div>` : ""}`
      : `<div class="vram-telemetry-row"><span>실측 로그(vram-observed.json) 없음 — 사양 기반 추정치로 표시 중이에요.</span></div>`;

    container.innerHTML = `
      <div class="vram-fit-head">
        <div class="vram-fit-title-wrap">
          <strong class="vram-fit-title">VRAM 적합도 분석</strong>
          <span class="vram-fit-gpu">${esc(gpuLabel)}${estimated ? " · 추정치" : " · DXGI 실측"}</span>
        </div>
        <div class="vram-fit-right">
          <span class="vram-fit-numbers num">${usedMb.toLocaleString()} / ${budgetMb.toLocaleString()} MB (${pct}%)</span>
          <span class="vram-status-badge is-${state}">${esc(statusBadge)}</span>
        </div>
      </div>
      <div class="vram-bar-track" role="meter" aria-label="추정 VRAM 사용률" aria-valuemin="0" aria-valuemax="${budgetMb}" aria-valuenow="${usedMb}">
        <div class="vram-bar-fill is-${state}" style="width: ${pct}%;"></div>
        <span class="vram-bar-mark" style="left: 85%;" title="주의 임계치 (85%)"></span>
      </div>
      ${telemetryRow}
      <div class="vram-presets-row" role="group" aria-label="원클릭 GPU 프리셋">
        ${presetHtml}
      </div>
    `;

    container.querySelectorAll<HTMLButtonElement>("[data-vram-preset]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const preset = GPU_PRESETS.find((p) => p.id === btn.dataset.vramPreset);
        if (preset) void opts.applyPreset(preset);
      });
    });
  };

  const loadHardware = async () => {
    const [spRes, obRes] = await Promise.allSettled([
      invoke<PcSpecs>("get_pc_specs"),
      invoke<VramObserved | null>("get_vram_observed"),
    ]);
    if (spRes.status === "fulfilled" && spRes.value) specs = spRes.value;
    if (obRes.status === "fulfilled") observed = obRes.value ?? null;
    render();
  };

  void loadHardware();

  return {
    refresh: (snap?: VramUiSnapshot) => render(snap),
    reloadHardware: () => loadHardware(),
    getStatusSummary: () => lastSummary,
  };
}
