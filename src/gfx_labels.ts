// src/gfx_labels.ts

const PERCENT_PATTERN = /^\d+(?:\.\d+)?%$/;
const POSITIVE_INT_PATTERN = /^[1-9]\d*$/;

const CHOICE_LABELS: Readonly<Record<string, string>> = {
  // 공통 / 상태
  default: "기본값",
  auto: "자동",
  off: "끄기",
  false: "끄기",
  none: "끄기",
  on: "켜기",
  true: "켜기",
  unlimited: "무제한",

  // 품질 프리셋
  low: "낮음",
  medium: "중간",
  med: "중간",
  high: "높음",
  very_high: "매우 높음",
  veryhigh: "매우 높음",
  ultra: "울트라",
  full: "전체 (최고)",

  // 업스케일링 품질 모드 (Vodka v0.7.0)
  native: "네이티브 (DLAA · 100%)",
  ultra_quality: "울트라 퀄리티 (77%)",
  ultraquality: "울트라 퀄리티 (77%)",
  quality: "품질 (67%)",
  balanced: "균형 (58%)",
  performance: "성능 (50%)",
  ultra_performance: "초고성능 (33%)",
  ultraperformance: "초고성능 (33%)",

  // 업스케일러 / 프레임 생성 / 샤프닝
  dlaa: "DLAA",
  dlss: "DLSS",
  fsr: "FSR",
  xess: "XeSS",
  dlss_fg: "DLSS FG",
  fsr_fg: "FSR FG",
  xefg: "XeSS FG",
  xess_fg: "XeSS FG",
  rcas: "AMD RCAS (기본)",
  cas: "AMD CAS",
  nis: "NVIDIA NIS",
  "2x": "2×",
  "3x": "3×",
  "4x": "4×",

  // 지연 시간 / 표시 모드
  boost: "켜기 + 부스트",
  borderless: "테두리 없는 창 모드",
  windowed: "창 모드",
  fullscreen: "전체 화면",
  full_screen: "전체 화면",

  // 렌더링 / 강도 / 동작 방식
  hardware: "하드웨어",
  software: "소프트웨어",
  weak: "약함",
  strong: "강함",
  static: "고정",
  dynamic: "다이나믹",
  linear: "선형 (Linear)",
  quadratic: "2차 곡선 (Quadratic)",
  launcher: "런처 설정 따름",
  always: "항상 표시",

  // 텍스처 디테일 단계 (Vodka v0.7.0)
  "1_level_down": "1단계 낮춤 (-1 · VRAM 절약)",
  "2_levels_down": "2단계 낮춤 (-2 · 최대 절약)",

  // 기술 약어 원문 유지
  hdr: "HDR",
  hdr10: "HDR10",
  rt: "RT",
  vram: "VRAM",
  int8: "INT8",
  taa: "TAA",
  msaa: "MSAA",
  fxaa: "FXAA",
  vsync: "VSync",
  reflex: "Reflex",
  mfg: "MFG",
  vodka: "VODKA",
  xbox: "Xbox",
};

const CONTEXT_CHOICE_LABELS: Readonly<
  Record<string, Readonly<Record<string, string>>>
> = {
  taa: {
    "0": "끄기 (0)",
    "1": "켜기 · 기본 (1)",
    "2": "높음 (2)",
  },
  upscaler: {
    off: "게임 기본값 (TAAU)",
    dlss: "NVIDIA DLSS",
    fsr: "AMD FSR",
    xess: "Intel XeSS",
  },
  perf_alerts: {
    auto: "자동 (문제 시 표시 · F11 닫기)",
    always: "항상 표시 (상단 병목 표시)",
    off: "끄기",
  },
  rain_fix: {
    default: "런처 설정 따름",
    off: "끄기 (강제)",
    on: "켜기 (강제)",
  },
};

function normalizeToken(input: string): string {
  return input.trim().toLowerCase().replace(/[\s-]+/g, "_");
}

function hasOwn<T extends object>(obj: T, key: string): key is keyof T & string {
  return Object.prototype.hasOwnProperty.call(obj, key);
}

/**
 * SkkaLauncher With Vodka 그래픽 설정 옵션값(영문 원문 유지)을
 * 드롭다운 표시용 한국어 라벨로 변환한다.
 */
export function localizeChoice(value: string, key?: string): string {
  const trimmed = value.trim();
  if (trimmed === "") {
    return value;
  }

  if (PERCENT_PATTERN.test(trimmed)) {
    return trimmed;
  }

  const normalizedKey = key !== undefined ? normalizeToken(key) : undefined;
  const normalizedValue = normalizeToken(trimmed);

  if (normalizedKey === "frame_rate" || normalizedKey === "desired_fps") {
    if (normalizedValue === "0" || normalizedValue === "unlimited") {
      return "무제한";
    }
    if (POSITIVE_INT_PATTERN.test(trimmed)) {
      return `${trimmed} FPS`;
    }
  }

  if (normalizedKey !== undefined && hasOwn(CONTEXT_CHOICE_LABELS, normalizedKey)) {
    const contextMap = CONTEXT_CHOICE_LABELS[normalizedKey];
    if (contextMap !== undefined && hasOwn(contextMap, normalizedValue)) {
      return contextMap[normalizedValue]!;
    }
  }

  if (hasOwn(CHOICE_LABELS, normalizedValue)) {
    return CHOICE_LABELS[normalizedValue]!;
  }

  return value;
}

export function localizeSelectOptions(
  select: HTMLSelectElement,
  key?: string
): void {
  const resolvedKey = key ?? select.dataset.gfxKey ?? select.name ?? undefined;
  for (const option of Array.from(select.options)) {
    option.textContent = localizeChoice(option.value, resolvedKey);
  }
}

export { CHOICE_LABELS };
