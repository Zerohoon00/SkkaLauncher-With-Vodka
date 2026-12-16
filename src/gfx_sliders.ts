export interface SliderSpec {
  min: number;
  max: number;
  step: number;
  defaultVal: number;
  unit?: string;
  offAtMin?: boolean;
  hint: string;
}

export const SLIDER_SPECS: Record<string, SliderSpec> = {
  draw_scale: { min: 20, max: 150, step: 1, defaultVal: 100, unit: "%", hint: "20% ~ 150% (기본 100%)" },
  crowd_density: { min: 0, max: 150, step: 1, defaultVal: 100, unit: "%", hint: "0% ~ 150% (기본 100%)" },
  traffic_density: { min: 0, max: 150, step: 1, defaultVal: 100, unit: "%", hint: "0% ~ 150% (기본 100%)" },
  upscaler_sharpening: { min: 0, max: 1, step: 0.05, defaultVal: 0.2, offAtMin: true, hint: "끄기(0) ~ 1.0 (기본 0.2)" },
  first_person_fov: { min: 70, max: 120, step: 1, defaultVal: 90, unit: "°", hint: "70° ~ 120° (기본 90°)" },
  gamma: { min: 0, max: 30, step: 1, defaultVal: 15, hint: "0 ~ 30 (기본 15 = 감마 2.4)" },
  motion_blur_limit: { min: 4, max: 32, step: 1, defaultVal: 16, hint: "4 ~ 32 (기본 16)" },
  motion_blur_scale: { min: 0.25, max: 2, step: 0.05, defaultVal: 1, hint: "0.25 ~ 2.0 (기본 1)" },
  sync_interval: { min: 1, max: 4, step: 1, defaultVal: 1, hint: "1 ~ 4 (기본 1)" },
  panel_scale: { min: 75, max: 200, step: 5, defaultVal: 100, unit: "%", hint: "75% ~ 200% (기본 100%)" },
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

function clamp(spec: SliderSpec, num: number): number {
  return Math.min(spec.max, Math.max(spec.min, num));
}

function formatBadgeDisplay(spec: SliderSpec, num: number): string {
  const clean = roundToStepDecimals(spec, num);
  if (spec.offAtMin && clean <= spec.min) return "끄기";
  return spec.unit ? `${clean}${spec.unit}` : String(clean);
}

export function formatSliderIniValue(spec: SliderSpec, num: number): string {
  const safe = Number.isFinite(num) ? num : spec.defaultVal;
  const clean = roundToStepDecimals(spec, clamp(spec, safe));
  if (spec.offAtMin && clean <= spec.min) return "off";
  return spec.unit ? `${clean}${spec.unit}` : String(clean);
}

export function parseSliderIniValue(spec: SliderSpec, raw: string): number {
  const t = (raw ?? "").trim();
  if (!t || t.toLowerCase() === "default") return roundToStepDecimals(spec, spec.defaultVal);
  if (spec.offAtMin && t.toLowerCase() === "off") return roundToStepDecimals(spec, spec.min);
  const cleaned = spec.unit && t.endsWith(spec.unit) ? t.slice(0, -spec.unit.length).trim() : t;
  const parsed = Number(cleaned);
  return Number.isFinite(parsed) ? roundToStepDecimals(spec, clamp(spec, parsed)) : roundToStepDecimals(spec, spec.defaultVal);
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
  range.min = String(spec.min);
  range.max = String(spec.max);
  range.step = String(spec.step);
  range.value = String(currentNum);

  const updateFill = (num: number) => {
    const pct = ((num - spec.min) / (spec.max - spec.min)) * 100;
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
    const clean = roundToStepDecimals(spec, clamp(spec, nextNum));
    currentNum = clean;
    range.value = String(clean);
    updateFill(clean);
    badge.textContent = formatBadgeDisplay(spec, clean);
    const iniVal = formatSliderIniValue(spec, clean);
    onChange(iniVal, iniVal !== defaultIniVal);
  };

  range.addEventListener("input", () => {
    const p = Number(range.value);
    if (Number.isFinite(p)) applyValue(p);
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
      const nextNum = roundToStepDecimals(spec, parsed);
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
