import { GFX_META } from "./gfx_meta";

export interface PaletteItem {
  id: string;
  group: "탭 이동" | "빠른 실행" | "그래픽 설정";
  title: string;
  subtitle: string;
  keywords: string;
  badge?: string;
  run: () => void;
}

export interface CommandPaletteOptions {
  navigateTo: (tab: string, subtab?: string) => void;
  focusGfxSetting: (subtab: string, key: string) => void;
  runAction: (actionId: string) => void;
  onSaveShortcut?: () => void;
}

function buildItems(opts: CommandPaletteOptions): PaletteItem[] {
  const navItems: PaletteItem[] = [
    { id: "nav-home", group: "탭 이동", title: "홈", subtitle: "게임 실행 및 빠른 설정", keywords: "home play launch 시작 실행", badge: "Ctrl+1", run: () => opts.navigateTo("home") },
    { id: "nav-mods-core", group: "탭 이동", title: "모드 · 런타임 — 편하게 모드 설치", subtitle: "핵심 모드 8종 · 충돌 점검 · 업데이트", keywords: "mods core menyoo optiscaler mfg 모드 충돌", badge: "Ctrl+2", run: () => opts.navigateTo("mods", "core") },
    { id: "nav-mods-korsub", group: "탭 이동", title: "한국어 자막 (Vice-Kor-Sub)", subtitle: "VISE 로더 및 자막 · 가사 설정", keywords: "korean subtitle 자막 vice-kor-sub vise", run: () => opts.navigateTo("mods", "kor-sub") },
    { id: "nav-mods-lucia", group: "탭 이동", title: "외형모드 (WhiteHorse MOD STUDIO v1.1.0)", subtitle: "9개 파일 다운로드 · Studio 실행 · 조합 전환", keywords: "lucia whitehorse studio 외형모드 루시아 화이트호스", run: () => opts.navigateTo("mods", "lucia") },
    { id: "nav-mods-manage", group: "탭 이동", title: "모드 관리 (GitHub · VISE · 네이티브)", subtitle: "외부 모드 추가 및 폴더 관리", keywords: "manage github vise native plugins 모드관리", run: () => opts.navigateTo("mods", "manage") },
    { id: "nav-mods-runtimes", group: "탭 이동", title: "런타임 DLL", subtitle: "VC++ · DX · 필수 런타임 점검", keywords: "runtime dll 런타임", run: () => opts.navigateTo("mods", "runtimes") },
    { id: "nav-gfx-display", group: "탭 이동", title: "그래픽 — 디스플레이 · DLSS", subtitle: "해상도, 콘솔 프로파일, DLSS 설정", keywords: "graphics display dlss 그래픽 해상도", badge: "Ctrl+3", run: () => opts.navigateTo("graphics", "display") },
    { id: "nav-gfx-ingame", group: "탭 이동", title: "그래픽 — 인게임 그래픽", subtitle: "업스케일러, 텍스처, FPS 제한", keywords: "graphics ingame texture fps 인게임", run: () => opts.navigateTo("graphics", "ingame") },
    { id: "nav-gfx-exp", group: "탭 이동", title: "그래픽 — 실험적 그래픽", subtitle: "거울, RT 그림자, BVH, 스트리밍 품질", keywords: "graphics experimental rt bvh 실험적", run: () => opts.navigateTo("graphics", "experimental") },
    { id: "nav-gfx-adv", group: "탭 이동", title: "그래픽 — VRAM · 고급 · 컨트롤러", subtitle: "카드 예산, 워커 수, DualSense", keywords: "graphics advanced vram cardbudget 고급", run: () => opts.navigateTo("graphics", "advanced") },
    { id: "nav-kbm", group: "탭 이동", title: "조작 · 키마 (KBM)", subtitle: "기본 키보드/마우스 바인딩", keywords: "kbm keybind controls 조작 키마", badge: "Ctrl+4", run: () => opts.navigateTo("kbm") },
    { id: "nav-kbm-tk", group: "탭 이동", title: "조작 — TrueKeys", subtitle: "TrueKeys 프리셋 및 키 리바인딩", keywords: "truekeys tk 키바인딩", run: () => opts.navigateTo("kbm", "truekeys") },
    { id: "nav-kbm-hk", group: "탭 이동", title: "조작 — 모드 단축키 모음", subtitle: "OptiScaler · DLSS5 · Menyoo 단축키", keywords: "hotkey 단축키 f8 del", run: () => opts.navigateTo("kbm", "mod-hotkeys") },
    { id: "nav-save", group: "탭 이동", title: "세이브 백업 · 스냅샷", subtitle: "세이브 백업, 복원, 자동 백업 설정", keywords: "save backup snapshot 세이브 백업", badge: "Ctrl+5", run: () => opts.navigateTo("save") },
    { id: "nav-diag", group: "탭 이동", title: "진단 · 복구", subtitle: "로그 점검, 진단 번들, 안전 모드", keywords: "diagnostics diag crash 로그 진단", badge: "Ctrl+6", run: () => opts.navigateTo("diag", "overview") },
    { id: "nav-diag-pc", group: "탭 이동", title: "PC 사양 · 환경 점검", subtitle: "GPU/RAM/디스크/런타임 종합 진단", keywords: "pc check specs 사양 점검", run: () => opts.navigateTo("diag", "pccheck") },
    { id: "nav-paths", group: "탭 이동", title: "런처 설정 · 경로", subtitle: "게임 원본, VODKA, 데이터 폴더 및 종료 동작", keywords: "settings paths config 설정 경로", badge: "Ctrl+7", run: () => opts.navigateTo("paths") },
  ];

  const actionItems: PaletteItem[] = [
    { id: "act-play", group: "빠른 실행", title: "게임 바로 시작 / 종료", subtitle: "vodka.exe 실행 또는 실행 중 종료", keywords: "play launch start stop 게임 시작 종료", run: () => opts.runAction("launch") },
    { id: "act-shader", group: "빠른 실행", title: "셰이더 사전 준비 실행", subtitle: "선택한 모드로 셰이더 미리 컴파일", keywords: "shader prepare 셰이더 준비", run: () => opts.runAction("prepare-shaders") },
    { id: "act-conflicts", group: "빠른 실행", title: "모드 충돌 점검 실행", subtitle: "중복 DLL · 레거시 모드 · 설정 충돌 확인", keywords: "conflict check 충돌 점검", run: () => opts.runAction("check-conflicts") },
    { id: "act-wh-studio", group: "빠른 실행", title: "WhiteHorse MOD STUDIO 실행", subtitle: "관리자 권한(UAC)으로 외형모드 스튜디오 열기", keywords: "whitehorse studio launch 외형모드 실행", run: () => opts.runAction("launch-whitehorse") },
    { id: "act-preset-rtx8", group: "빠른 실행", title: "RTX 8GB DLSS5 균형 최적 적용", subtitle: "Series S · cardBudget 6200 · Quality · m-int8", keywords: "rtx 3070 8gb dlss5 preset optimize 최적 프리셋", run: () => opts.runAction("preset-rtx8-dlss5") },
    { id: "act-theme", group: "빠른 실행", title: "라이트 / 다크 테마 전환", subtitle: "시스템 → 주간 → 야간 순환", keywords: "theme dark light 테마 다크 라이트", run: () => opts.runAction("cycle-theme") },
    { id: "act-diag", group: "빠른 실행", title: "진단 점검 즉시 실행", subtitle: "진단 · 복구 탭으로 이동해 로그 검사", keywords: "diag bundle log 진단 번들", run: () => opts.runAction("run-diag") },
  ];

  const gfxItems: PaletteItem[] = Object.entries(GFX_META).map(([key, meta]) => {
    const subtab = meta.section === "untested" ? "experimental" : "ingame";
    return {
      id: `gfx-${key}`,
      group: "그래픽 설정",
      title: meta.label,
      subtitle: `${meta.section === "untested" ? "실험적" : "인게임"} · ${key}`,
      keywords: `${key} ${meta.label} ${meta.desc}`,
      run: () => {
        opts.navigateTo("graphics");
        window.requestAnimationFrame(() => opts.focusGfxSetting(subtab, key));
      },
    };
  });

  return [...navItems, ...actionItems, ...gfxItems];
}

function scoreItem(item: PaletteItem, q: string): number {
  if (!q) return item.group === "그래픽 설정" ? 1 : 10;
  const low = q.toLowerCase();
  const title = item.title.toLowerCase();
  const sub = item.subtitle.toLowerCase();
  const kw = item.keywords.toLowerCase();
  if (title === low) return 100;
  if (title.startsWith(low)) return 85;
  if (title.includes(low)) return 70;
  if (sub.includes(low)) return 50;
  if (kw.includes(low)) return 35;
  // Simple subsequence match for quick jumping
  let ti = 0;
  for (let i = 0; i < title.length && ti < low.length; i++) {
    if (title[i] === low[ti]) ti++;
  }
  return ti === low.length ? 20 : 0;
}

function isEditableFocused(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  const tag = target.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || target.isContentEditable;
}

export function setupCommandPalette(opts: CommandPaletteOptions) {
  const dialog = document.getElementById("cmd-palette-dialog") as HTMLDialogElement | null;
  const input = document.getElementById("cmd-palette-input") as HTMLInputElement | null;
  const listEl = document.getElementById("cmd-palette-list") as HTMLElement | null;
  const triggerBtn = document.getElementById("btn-cmd-palette");

  const items = buildItems(opts);
  let filtered: PaletteItem[] = [];
  let activeIdx = 0;
  let lastFocus: HTMLElement | null = null;

  const esc = (s: string) =>
    s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

  const render = () => {
    if (!listEl || !input) return;
    const q = input.value.trim();
    const ranked = items
      .map((item) => ({ item, score: scoreItem(item, q) }))
      .filter((x) => x.score > 0)
      .sort((a, b) => b.score - a.score);
    filtered = ranked.slice(0, q ? 24 : 18).map((x) => x.item);
    if (activeIdx >= filtered.length) activeIdx = 0;
    if (activeIdx < 0) activeIdx = Math.max(0, filtered.length - 1);

    if (!filtered.length) {
      listEl.innerHTML = `<div class="cmd-empty">일치하는 명령이나 설정이 없어요.</div>`;
      input.removeAttribute("aria-activedescendant");
      return;
    }

    let html = "";
    let lastGroup = "";
    filtered.forEach((item, idx) => {
      if (item.group !== lastGroup) {
        lastGroup = item.group;
        html += `<div class="cmd-group-label" role="presentation">${esc(lastGroup)}</div>`;
      }
      const selected = idx === activeIdx;
      const optId = `cmd-opt-${idx}`;
      html += `<button type="button" id="${optId}" role="option" aria-selected="${selected}" data-cmd-idx="${idx}" class="cmd-item${selected ? " active" : ""}">
        <div class="cmd-item-main">
          <span class="cmd-item-title">${esc(item.title)}</span>
          <span class="cmd-item-sub">${esc(item.subtitle)}</span>
        </div>
        ${item.badge ? `<kbd class="cmd-kbd">${esc(item.badge)}</kbd>` : ""}
      </button>`;
    });
    listEl.innerHTML = html;
    input.setAttribute("aria-activedescendant", `cmd-opt-${activeIdx}`);
    const activeEl = listEl.querySelector<HTMLElement>(`#cmd-opt-${activeIdx}`);
    activeEl?.scrollIntoView({ block: "nearest" });
  };

  const closePalette = () => {
    if (!dialog?.open) return;
    dialog.close();
    if (lastFocus && document.contains(lastFocus)) {
      window.requestAnimationFrame(() => lastFocus?.focus());
    }
  };

  const openPalette = () => {
    if (!dialog || !input) return;
    if (dialog.open) {
      closePalette();
      return;
    }
    lastFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    input.value = "";
    activeIdx = 0;
    render();
    dialog.showModal();
    window.requestAnimationFrame(() => input.focus());
  };

  const runSelected = (idx: number) => {
    const item = filtered[idx];
    if (!item) return;
    closePalette();
    item.run();
  };

  // Fallback light dismiss when native closedby="any" is unsupported
  if (dialog && !("closedBy" in HTMLDialogElement.prototype)) {
    dialog.addEventListener("click", (ev) => {
      if (ev.target === dialog) closePalette();
    });
  }

  dialog?.addEventListener("close", () => {
    if (lastFocus && document.contains(lastFocus)) {
      window.requestAnimationFrame(() => lastFocus?.focus());
    }
  });

  triggerBtn?.addEventListener("click", () => openPalette());

  input?.addEventListener("input", () => {
    activeIdx = 0;
    render();
  });

  input?.addEventListener("keydown", (ev) => {
    if (ev.key === "ArrowDown") {
      ev.preventDefault();
      if (filtered.length) {
        activeIdx = (activeIdx + 1) % filtered.length;
        render();
      }
    } else if (ev.key === "ArrowUp") {
      ev.preventDefault();
      if (filtered.length) {
        activeIdx = (activeIdx - 1 + filtered.length) % filtered.length;
        render();
      }
    } else if (ev.key === "Enter") {
      ev.preventDefault();
      runSelected(activeIdx);
    } else if (ev.key === "Escape") {
      ev.preventDefault();
      closePalette();
    }
  });

  listEl?.addEventListener("click", (ev) => {
    const btn = (ev.target as HTMLElement | null)?.closest<HTMLButtonElement>("[data-cmd-idx]");
    if (!btn) return;
    runSelected(Number(btn.dataset.cmdIdx));
  });

  listEl?.addEventListener("mousemove", (ev) => {
    const btn = (ev.target as HTMLElement | null)?.closest<HTMLButtonElement>("[data-cmd-idx]");
    if (!btn) return;
    const idx = Number(btn.dataset.cmdIdx);
    if (Number.isFinite(idx) && idx !== activeIdx) {
      activeIdx = idx;
      listEl.querySelectorAll(".cmd-item").forEach((el, i) => {
        const sel = i === activeIdx;
        el.classList.toggle("active", sel);
        el.setAttribute("aria-selected", String(sel));
      });
      input?.setAttribute("aria-activedescendant", `cmd-opt-${activeIdx}`);
    }
  });

  const TAB_ORDER = ["home", "mods", "graphics", "kbm", "save", "diag", "paths"];

  window.addEventListener("keydown", (ev) => {
    const key = ev.key.toLowerCase();
    const ctrlOrMeta = ev.ctrlKey || ev.metaKey;

    if (ctrlOrMeta && key === "k") {
      ev.preventDefault();
      openPalette();
      return;
    }

    if (dialog?.open) return;
    if (document.querySelector("dialog[open]")) return;

    if (ctrlOrMeta && key === "s" && opts.onSaveShortcut) {
      ev.preventDefault();
      opts.onSaveShortcut();
      return;
    }

    if (ctrlOrMeta && key === "f") {
      const gfxPanel = document.getElementById("panel-graphics");
      const modsPanel = document.getElementById("panel-mods");
      if (gfxPanel?.classList.contains("active")) {
        const s = document.getElementById("gfx-search") as HTMLInputElement | null;
        if (s) { ev.preventDefault(); s.focus(); s.select(); return; }
      }
      if (modsPanel?.classList.contains("active")) {
        const s = document.getElementById("mods-search-input") as HTMLInputElement | null;
        if (s) { ev.preventDefault(); s.focus(); s.select(); return; }
      }
      ev.preventDefault();
      openPalette();
      return;
    }

    if (isEditableFocused(ev.target)) return;

    if (ev.key === "/" && !ctrlOrMeta && !ev.altKey) {
      const gfxPanel = document.getElementById("panel-graphics");
      const modsPanel = document.getElementById("panel-mods");
      if (gfxPanel?.classList.contains("active")) {
        const s = document.getElementById("gfx-search") as HTMLInputElement | null;
        if (s) { ev.preventDefault(); s.focus(); return; }
      }
      if (modsPanel?.classList.contains("active")) {
        const s = document.getElementById("mods-search-input") as HTMLInputElement | null;
        if (s) { ev.preventDefault(); s.focus(); return; }
      }
      ev.preventDefault();
      openPalette();
      return;
    }

    if (ctrlOrMeta && /^[1-7]$/.test(ev.key) && !ev.altKey && !ev.shiftKey) {
      const idx = Number(ev.key) - 1;
      const tab = TAB_ORDER[idx];
      if (tab) {
        ev.preventDefault();
        opts.navigateTo(tab);
      }
    }
  });

  return { open: openPalette, close: closePalette };
}
