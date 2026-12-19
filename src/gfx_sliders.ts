export interface SliderSpec {
  min: number;
  max: number;
  step: number;
  defaultVal: number;
  unit?: string;
  displayUnit?: string;
  values?: readonly number[];
  offAtMin?: boolean;
  hint: string;
}

export const SLIDER_SPECS: Record<string, SliderSpec> = {
  draw_scale: {
    min: 20, max: 150, step: 1, defaultVal: 100, unit: "%",
    values: [20, 30, 40, 50, 60, 70, 80, 90, 100, 125, 150],
    hint: "20% ~ 150% (기본 100% · VODKA 허용 단계 자동 스냅)",
  },
  crowd_density: {
    min: 0, max: 150, step: 1, defaultVal: 100, unit: "%",
    values: [0, 10, 25, 40, 50, 65, 75, 85, 100, 125, 150],
    hint: "0% ~ 150% (기본 100% · VODKA 허용 단계 자동 스냅)",
  },
  traffic_density: {
    min: 0, max: 150, step: 1, defaultVal: 100, unit: "%",
    values: [0, 10, 25, 40, 50, 65, 75, 85, 100, 125, 150],
    hint: "0% ~ 150% (기본 100% · VODKA 허용 단계 자동 스냅)",
  },
  upscaler_sharpening: {
    min: 0, max: 1, step: 0.1, defaultVal: 0.2, offAtMin: true,
    hint: "끄기(0) ~ 1.0 (0.1 단위 · 기본 0.2)",
  },
  first_person_fov: {
    min: 70, max: 120, step: 1, defaultVal: 90, displayUnit: "°",
    hint: "70° ~ 120° (기본 90° · INI에는 숫자만 저장)",
  },
  hdr_black_level: {
    min: 0, max: 100, step: 5, defaultVal: 50,
    hint: "0 ~ 100 (5 단위 · 기본 50)",
  },
  hdr_brightness: {
    min: 0, max: 100, step: 5, defaultVal: 50,
    hint: "0 ~ 100 (5 단위 · 기본 50)",
  },
  gamma: {
    min: 0, max: 30, step: 1, defaultVal: 15,
    hint: "0 ~ 30 (기본 15 = 감마 2.4)",
  },
  motion_blur_limit: {
    min: 4, max: 32, step: 1, defaultVal: 16,
    values: [4, 8, 12, 16, 24, 32],
    hint: "4 / 8 / 12 / 16 / 24 / 32 (기본 16)",
  },
  motion_blur_scale: {
    min: 0.25, max: 2, step: 0.05, defaultVal: 1,
    values: [0.25, 0.5, 0.75, 1, 1.5, 2],
    hint: "0.25 / 0.5 / 0.75 / 1 / 1.5 / 2 (기본 1)",
  },
  sync_interval: {
    min: 1, max: 4, step: 1, defaultVal: 1,
    hint: "1 ~ 4 (기본 1)",
  },
  panel_scale: {
    min: 75, max: 200, step: 25, defaultVal: 100, unit: "%",
    values: [75, 100, 125, 150, 200],
    hint: "75% / 100% / 125% / 150% / 200% (기본 100%)",
  },
  left_stick_sensitivity: {
    min: 25, max: 200, step: 5, defaultVal: 100, unit: "%",
    values: [25, 50, 60, 70, 80, 90, 100, 110, 120, 130, 140, 150, 175, 200],
    hint: "25% ~ 200% (기본 100% · VODKA 허용 단계 자동 스냅)",
  },
  right_stick_sensitivity: {
    min: 25, max: 200, step: 5, defaultVal: 100, unit: "%",
    values: [25, 50, 60, 70, 80, 90, 100, 110, 120, 130, 140, 150, 175, 200],
    hint: "25% ~ 200% (기본 100% · VODKA 허용 단계 자동 스냅)",
  },
};

function getStepDecimals(step: number): number {
  const s = String(step);
  const dot = s.indexOf(".");
  return dot === -1 ? 0 : s.length - dot - 1;
}

function roundToStepDecimals(spec: SliderSpec, num: number): number {
  const decimals = getStepDecimals(spec.step);
  const factor = Math.pow(10, decimals);
  const r = Number((Math.round(num * factor + (num >= 0 ? 1e-12 : -1e-12)) / factor).toFixed(decimals));
  return Object.is(r, -0) ? 0 : r;
}

function snapValue(spec: SliderSpec, num: number): number {
  const clamped = Math.min(spec.max, Math.max(spec.min, num));
  if (spec.values && spec.values.length > 0) {
    let best = spec.values[0]!;
    let bestDist = Math.abs(clamped - best);
    for (const candidate of spec.values) {
      const dist = Math.abs(clamped - candidate);
      if (dist < bestDist) {
        best = candidate;
        bestDist = dist;
      }
    }
    return Object.is(best, -0) ? 0 : best;
  }
  return roundToStepDecimals(spec, clamped);
}

function formatBadgeDisplay(spec: SliderSpec, num: number): string {
  const clean = snapValue(spec, num);
  if (spec.offAtMin && clean <= spec.min) return "끄기";
  const u = spec.displayUnit ?? spec.unit;
  return u ? `${clean}${u}` : String(clean);
}

export function formatSliderIniValue(spec: SliderSpec, num: number): string {
  const safe = Number.isFinite(num) ? num : spec.defaultVal;
  const clean = snapValue(spec, safe);
  if (spec.offAtMin && clean <= spec.min) return "off";
  return spec.unit ? `${clean}${spec.unit}` : String(clean);
}

export function parseSliderIniValue(spec: SliderSpec, raw: string): number {
  const t = (raw ?? "").trim();
  if (!t || t.toLowerCase() === "default") return snapValue(spec, spec.defaultVal);
  if (spec.offAtMin && t.toLowerCase() === "off") return snapValue(spec, spec.min);
  const strip = (s: string, u?: string) => (u && s.endsWith(u) ? s.slice(0, -u.length).trim() : s);
  const cleaned = strip(strip(t, spec.unit), spec.displayUnit);
  const parsed = Number(cleaned);
  return Number.isFinite(parsed) ? snapValue(spec, parsed) : snapValue(spec, spec.defaultVal);
}

export function createSliderControl(
  spec: SliderSpec,
  currentValue: string,
  onChange: (iniVal: string, isModified: boolean) => void,
  onInvalid: (msg: string) => void
): HTMLDivElement {
  const defaultIniVal = formatSliderIniValue(spec, spec.defaultVal);
  let currentNum = parseSliderIniValue(spec, currentValue);

  const wrap = document.createElement("div");
  wrap.className = "gfx-slider-wrap";
  const top = document.createElement("div");
  top.className = "gfx-slider-top";

  const range = document.createElement("input");
  range.type = "range";
  range.className = "gfx-range";
  const discrete = spec.values && spec.values.length > 0 ? spec.values : null;
  if (discrete) {
    range.min = "0";
    range.max = String(discrete.length - 1);
    range.step = "1";
    const idx = Math.max(0, discrete.indexOf(currentNum));
    range.value = String(idx);
  } else {
    range.min = String(spec.min);
    range.max = String(spec.max);
    range.step = String(spec.step);
    range.value = String(currentNum);
  }

  const updateFill = (num: number) => {
    const pct = discrete
      ? (Math.max(0, discrete.indexOf(num)) / Math.max(1, discrete.length - 1)) * 100
      : ((num - spec.min) / (spec.max - spec.min)) * 100;
    range.style.setProperty("--pct", `${Math.max(0, Math.min(100, pct))}%`);
  };
  updateFill(currentNum);

  const badge = document.createElement("button");
  badge.type = "button";
  badge.className = "gfx-slider-badge";
  badge.textContent = formatBadgeDisplay(spec, currentNum);
  badge.title = "클릭하여 직접 입력";

  const hint = document.createElement("div");
  hint.className = "gfx-slider-hint";
  hint.textContent = spec.hint;

  const applyValue = (nextNum: number) => {
    const clean = snapValue(spec, nextNum);
    currentNum = clean;
    if (discrete) {
      range.value = String(Math.max(0, discrete.indexOf(clean)));
    } else {
      range.value = String(clean);
    }
    updateFill(clean);
    badge.textContent = formatBadgeDisplay(spec, clean);
    const iniVal = formatSliderIniValue(spec, clean);
    onChange(iniVal, iniVal !== defaultIniVal);
  };

  range.addEventListener("input", () => {
    const p = Number(range.value);
    if (!Number.isFinite(p)) return;
    if (discrete) {
      const idx = Math.min(discrete.length - 1, Math.max(0, Math.round(p)));
      applyValue(discrete[idx]!);
    } else {
      applyValue(p);
    }
  });

  badge.addEventListener("click", () => {
    const input = document.createElement("input");
    input.type = "number";
    input.className = "gfx-badge-input";
    input.min = String(spec.min);
    input.max = String(spec.max);
    input.step = String(spec.step);
    input.value = String(currentNum);
    let settled = false;

    const restore = (focusBadge: boolean) => {
      if (input.parentNode) input.replaceWith(badge);
      if (focusBadge) badge.focus();
    };
    const commit = (focusBadge: boolean) => {
      if (settled) return;
      settled = true;
      const raw = input.value.trim();
      const parsed = raw === "" ? Number.NaN : Number(raw);
      if (!Number.isFinite(parsed) || parsed < spec.min || parsed > spec.max) {
        restore(focusBadge);
        onInvalid(`허용 범위는 ${spec.min} ~ ${spec.max} 사이예요.`);
        return;
      }
      const nextNum = snapValue(spec, parsed);
      const changed = nextNum !== currentNum;
      restore(focusBadge);
      if (changed) applyValue(nextNum);
    };

    input.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter") { ev.preventDefault(); commit(true); }
      else if (ev.key === "Escape") { ev.preventDefault(); settled = true; restore(true); }
    });
    input.addEventListener("blur", () => commit(false));

    badge.replaceWith(input);
    input.focus();
    input.select();
  });

  top.append(range, badge);
  wrap.append(top, hint);
  return wrap;
}
