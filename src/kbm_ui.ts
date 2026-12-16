import { invoke } from "@tauri-apps/api/core";

export interface KbmBindings {
  enabled: boolean;
  sensitivity: number;
  nativeAim: boolean;
  aimSensitivity: number;
  invertY: boolean;
  menuMouse: boolean;
  prompts: string;
  keyboardDriving: boolean;
  vehicleAutoCenter: string;
  nativeActions: boolean;
  wheelWeaponSwitch: boolean;
  sprintMode: string;
  keys: Record<string, string[]>;
}

interface KbmLoadResponse {
  path: string;
  exists: boolean;
  bindings: KbmBindings;
}

export interface KbmContext {
  getVodkaDir: () => string | null;
  showToast: (m: string) => void;
  askConfirm: (t: string, b: string, ok?: string) => Promise<boolean>;
}

type BoolKey =
  | "enabled"
  | "nativeAim"
  | "invertY"
  | "menuMouse"
  | "keyboardDriving"
  | "nativeActions"
  | "wheelWeaponSwitch";

type NumKey = "sensitivity" | "aimSensitivity";
type SelectKey = "prompts" | "vehicleAutoCenter" | "sprintMode";

interface ToggleDef {
  key: BoolKey;
  title: string;
  desc: string;
}

interface NumberDef {
  key: NumKey;
  title: string;
  desc: string;
  step: string;
  min: string;
  max: string;
}

interface SelectDef {
  key: SelectKey;
  title: string;
  desc: string;
  options: Array<{ value: string; label: string }>;
}

interface ActionDef {
  action: string;
  title: string;
  desc: string;
}

interface ActionGroup {
  title: string;
  items: ActionDef[];
}

const TOGGLE_DEFS: ToggleDef[] = [
  { key: "enabled", title: "키보드/마우스 활성화", desc: "VODKA 키마 입력 에뮬레이션 사용 여부" },
  { key: "nativeAim", title: "네이티브 조준", desc: "마우스 원시 입력을 조준 카메라에 직접 반영" },
  { key: "invertY", title: "Y축 반전", desc: "마우스 상하 시점 이동 방향 반전" },
  { key: "menuMouse", title: "메뉴 마우스 커서", desc: "일시정지 및 지도 화면에서 마우스 포인터 사용" },
  { key: "keyboardDriving", title: "키보드 운전 보정", desc: "WASD 조향 감쇠 및 주행 보조 활성화" },
  { key: "nativeActions", title: "네이티브 액션 매핑", desc: "게임 내 전용 행동 입력을 직접 전달" },
  { key: "wheelWeaponSwitch", title: "휠 무기 전환", desc: "마우스 휠 스크롤로 무기 빠른 전환" },
];

const NUMBER_DEFS: NumberDef[] = [
  {
    key: "sensitivity",
    title: "시점 감도",
    desc: "일반 시점 마우스 감도 (기본값 0.135)",
    step: "0.005",
    min: "0.001",
    max: "10",
  },
  {
    key: "aimSensitivity",
    title: "조준 감도",
    desc: "정조준 상태 마우스 감도 (기본값 0.0015)",
    step: "0.0001",
    min: "0.0001",
    max: "1",
  },
];

const SELECT_DEFS: SelectDef[] = [
  {
    key: "prompts",
    title: "버튼 아이콘 표시",
    desc: "화면 하단 조작 가이드 아이콘 유형",
    options: [
      { value: "auto", label: "자동 (auto)" },
      { value: "keys", label: "키보드/마우스 (keys)" },
      { value: "xbox", label: "Xbox (xbox)" },
      { value: "playstation", label: "PlayStation (playstation)" },
    ],
  },
  {
    key: "vehicleAutoCenter",
    title: "차량 카메라 자동 정렬",
    desc: "주행 중 시점 자동 중앙 복귀 동작",
    options: [
      { value: "auto", label: "자동 (auto)" },
      { value: "off", label: "끄기 (off)" },
      { value: "on", label: "켜기 (on)" },
    ],
  },
  {
    key: "sprintMode",
    title: "전력질주 방식",
    desc: "전력질주 키 입력 처리 모드",
    options: [
      { value: "tap", label: "연타/탭 (tap)" },
      { value: "hold", label: "홀드 (hold)" },
      { value: "click", label: "클릭 토글 (click)" },
      { value: "holda", label: "A 키 홀드 (holda)" },
    ],
  },
];

const ACTION_GROUPS: ActionGroup[] = [
  {
    title: "이동 · 시점",
    items: [
      { action: "MoveUp", title: "앞으로 이동", desc: "MoveUp" },
      { action: "MoveDown", title: "뒤로 이동", desc: "MoveDown" },
      { action: "MoveLeft", title: "왼쪽 이동", desc: "MoveLeft" },
      { action: "MoveRight", title: "오른쪽 이동", desc: "MoveRight" },
      { action: "Sprint", title: "전력질주 (전용)", desc: "Sprint" },
      { action: "RightStickMouse", title: "우측 스틱 마우스 전환", desc: "RightStickMouse" },
      { action: "LookUp", title: "시점 위", desc: "LookUp" },
      { action: "LookDown", title: "시점 아래", desc: "LookDown" },
      { action: "LookLeft", title: "시점 왼쪽", desc: "LookLeft" },
      { action: "LookRight", title: "시점 오른쪽", desc: "LookRight" },
    ],
  },
  {
    title: "전투 · 행동",
    items: [
      { action: "RT", title: "발사 / 가속 (RT)", desc: "RT" },
      { action: "LT", title: "조준 / 브레이크 (LT)", desc: "LT" },
      { action: "A", title: "달리기 / 확인 (A)", desc: "A" },
      { action: "B", title: "재장전 / 취소 (B)", desc: "B" },
      { action: "X", title: "점프 / 회피 (X)", desc: "X" },
      { action: "Y", title: "탑승 / 상호작용 (Y)", desc: "Y" },
      { action: "LB", title: "무기 휠 (LB)", desc: "LB" },
      { action: "RB", title: "엄폐 / 수류탄 (RB)", desc: "RB" },
      { action: "LS", title: "은신 / 웅크리기 (LS)", desc: "LS" },
      { action: "RS", title: "뒤돌아보기 / 특수 (RS)", desc: "RS" },
      { action: "QuickThrow", title: "빠른 투척", desc: "QuickThrow" },
      { action: "SwitchShoulder", title: "견착 전환", desc: "SwitchShoulder" },
      { action: "Dive", title: "다이빙", desc: "Dive" },
      { action: "Focus", title: "특수 능력 / 집중", desc: "Focus" },
    ],
  },
  {
    title: "차량 · 항공기",
    items: [
      { action: "VehicleAim", title: "차량 조준", desc: "VehicleAim" },
      { action: "Handbrake", title: "핸드브레이크", desc: "Handbrake" },
      { action: "Horn", title: "경적", desc: "Horn" },
      { action: "Headlights", title: "전조등", desc: "Headlights" },
      { action: "AircraftYawLeft", title: "항공기 좌선회", desc: "AircraftYawLeft" },
      { action: "AircraftYawRight", title: "항공기 우선회", desc: "AircraftYawRight" },
      { action: "AircraftPitchForward", title: "항공기 기수 하강", desc: "AircraftPitchForward" },
      { action: "AircraftPitchBack", title: "항공기 기수 상승", desc: "AircraftPitchBack" },
      { action: "AircraftGear", title: "랜딩기어", desc: "AircraftGear" },
    ],
  },
  {
    title: "UI · 기타",
    items: [
      { action: "Menu", title: "일시정지 메뉴", desc: "Menu" },
      { action: "View", title: "카메라 전환 (View)", desc: "View" },
      { action: "DpadUp", title: "십자키 위", desc: "DpadUp" },
      { action: "DpadDown", title: "십자키 아래", desc: "DpadDown" },
      { action: "DpadLeft", title: "십자키 왼쪽", desc: "DpadLeft" },
      { action: "DpadRight", title: "십자키 오른쪽", desc: "DpadRight" },
    ],
  },
];

const KNOWN_ACTIONS = new Set(
  ACTION_GROUPS.flatMap((g) => g.items.map((item) => item.action))
);

const KEY_CODE_MAP: Record<string, string> = {
  ControlLeft: "Ctrl",
  ControlRight: "Ctrl",
  ShiftLeft: "Shift",
  ShiftRight: "Shift",
  AltLeft: "Alt",
  AltRight: "Alt",
  Space: "Space",
  Enter: "Enter",
  NumpadEnter: "Enter",
  Backspace: "Backspace",
  Tab: "Tab",
  CapsLock: "CapsLock",
  ArrowUp: "Up",
  ArrowDown: "Down",
  ArrowLeft: "Left",
  ArrowRight: "Right",
  Insert: "Insert",
  Delete: "Delete",
  Home: "Home",
  End: "End",
  PageUp: "PageUp",
  PageDown: "PageDown",
  Backquote: "`",
  Minus: "-",
  Equal: "=",
  BracketLeft: "[",
  BracketRight: "]",
  Backslash: "\\",
  Semicolon: ";",
  Quote: "'",
  Comma: ",",
  Period: ".",
  Slash: "/",
};

function mapKeyboardEvent(e: KeyboardEvent): string | null {
  if (e.key === "Escape" || e.code === "Escape") return null;

  if (e.code) {
    if (KEY_CODE_MAP[e.code]) return KEY_CODE_MAP[e.code];
    if (/^Key[A-Z]$/.test(e.code)) return e.code.slice(3);
    if (/^Digit[0-9]$/.test(e.code)) return e.code.slice(5);
    if (/^F([1-9]|1[0-2])$/.test(e.code)) return e.code;
    if (/^Numpad[0-9]$/.test(e.code)) return e.code;
  }

  switch (e.key) {
    case "Control":
      return "Ctrl";
    case "Shift":
      return "Shift";
    case "Alt":
      return "Alt";
    case " ":
      return "Space";
    case "ArrowUp":
      return "Up";
    case "ArrowDown":
      return "Down";
    case "ArrowLeft":
      return "Left";
    case "ArrowRight":
      return "Right";
    case "Enter":
    case "Backspace":
    case "Tab":
    case "CapsLock":
      return e.key;
    default:
      if (e.key.length === 1) return e.key.toUpperCase();
      return e.key || null;
  }
}

function mapMouseButton(button: number): string | null {
  switch (button) {
    case 0:
      return "Mouse1";
    case 2:
      return "Mouse2";
    case 1:
      return "Mouse3";
    case 3:
      return "Mouse4";
    case 4:
      return "Mouse5";
    default:
      return null;
  }
}

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
  text?: string
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function formatError(err: unknown): string {
  if (err instanceof Error) return err.message;
  return String(err);
}

export function setupKbm(ctx: KbmContext): { reload: () => Promise<void> } {
  let state: KbmLoadResponse | null = null;
  let busy = false;
  let cancelCapture: (() => void) | null = null;

  function stopCapture(): void {
    if (cancelCapture) {
      const fn = cancelCapture;
      cancelCapture = null;
      fn();
    }
  }

  function startCapture(
    btn: HTMLButtonElement,
    originalLabel: string,
    onCaptured: (token: string) => void
  ): void {
    stopCapture();

    btn.textContent = "키 입력 대기...";
    btn.classList.remove("btn-soft");
    btn.classList.add("btn-primary");

    const cleanup = () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("mousedown", onMouseDown, true);
      window.removeEventListener("contextmenu", onContextMenu, true);
      window.removeEventListener("blur", onBlur);
      btn.textContent = originalLabel;
      btn.classList.remove("btn-primary");
      btn.classList.add("btn-soft");
      if (cancelCapture === cleanup) {
        cancelCapture = null;
      }
    };

    const finish = (token: string | null) => {
      cleanup();
      if (token) onCaptured(token);
    };

    const onKeyDown = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape" || e.code === "Escape") {
        finish(null);
        return;
      }
      const mapped = mapKeyboardEvent(e);
      if (mapped) finish(mapped);
    };

    const onMouseDown = (e: MouseEvent) => {
      e.preventDefault();
      e.stopPropagation();
      const mapped = mapMouseButton(e.button);
      if (mapped) finish(mapped);
    };

    const onContextMenu = (e: MouseEvent) => {
      e.preventDefault();
      e.stopPropagation();
    };

    const onBlur = () => finish(null);

    cancelCapture = cleanup;
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("mousedown", onMouseDown, true);
    window.addEventListener("contextmenu", onContextMenu, true);
    window.addEventListener("blur", onBlur);
  }

  function makeRow(title: string, desc: string): { row: HTMLDivElement; ctrl: HTMLDivElement } {
    const row = el("div", "gfx-row");
    const info = el("div", "gfx-row-info");
    info.appendChild(el("div", "gfx-row-title", title));
    info.appendChild(el("div", "gfx-row-desc", desc));
    const ctrl = el("div", "gfx-row-ctrl");
    row.append(info, ctrl);
    return { row, ctrl };
  }

  function renderHeaderCard(root: HTMLElement, data: KbmLoadResponse): void {
    const card = el("div", "card");
    const rows = el("div", "gfx-rows");

    const statusDesc = data.exists
      ? data.path
      : `${data.path} (파일 없음 · 기본값 표시 중)`;
    const { row, ctrl } = makeRow("VODKA 키보드/마우스 설정", statusDesc);

    const resetBtn = el("button", "btn btn-danger-soft btn-sm", "기본값 초기화");
    resetBtn.type = "button";
    resetBtn.disabled = busy;
    resetBtn.addEventListener("click", () => {
      void handleReset();
    });

    const saveBtn = el("button", "btn btn-primary btn-sm", "키마 설정 저장");
    saveBtn.type = "button";
    saveBtn.disabled = busy;
    saveBtn.addEventListener("click", () => {
      void handleSave();
    });

    ctrl.append(resetBtn, saveBtn);
    rows.appendChild(row);
    card.appendChild(rows);
    root.appendChild(card);
  }

  function renderSettingsCard(root: HTMLElement, bindings: KbmBindings): void {
    const card = el("div", "card");
    const rows = el("div", "gfx-rows");

    for (const def of TOGGLE_DEFS) {
      const { row, ctrl } = makeRow(def.title, def.desc);
      const seg = el("div", "seg-toggle");

      const offBtn = el("button", "seg-btn", "꺼짐");
      offBtn.type = "button";
      const onBtn = el("button", "seg-btn", "켜짐");
      onBtn.type = "button";

      const sync = () => {
        const val = bindings[def.key];
        onBtn.classList.toggle("active", val);
        offBtn.classList.toggle("active", !val);
        onBtn.setAttribute("aria-pressed", String(val));
        offBtn.setAttribute("aria-pressed", String(!val));
      };

      offBtn.addEventListener("click", () => {
        bindings[def.key] = false;
        sync();
      });
      onBtn.addEventListener("click", () => {
        bindings[def.key] = true;
        sync();
      });

      sync();
      seg.append(offBtn, onBtn);
      ctrl.appendChild(seg);
      rows.appendChild(row);
    }

    for (const def of NUMBER_DEFS) {
      const { row, ctrl } = makeRow(def.title, def.desc);
      const input = el("input");
      input.type = "number";
      input.step = def.step;
      input.min = def.min;
      input.max = def.max;
      input.value = String(bindings[def.key]);
      input.addEventListener("change", () => {
        const parsed = Number.parseFloat(input.value);
        if (Number.isFinite(parsed) && parsed > 0) {
          bindings[def.key] = parsed;
        } else {
          input.value = String(bindings[def.key]);
        }
      });
      ctrl.appendChild(input);
      rows.appendChild(row);
    }

    for (const def of SELECT_DEFS) {
      const { row, ctrl } = makeRow(def.title, def.desc);
      const select = el("select");
      for (const opt of def.options) {
        const optionEl = el("option", undefined, opt.label);
        optionEl.value = opt.value;
        select.appendChild(optionEl);
      }
      select.value = bindings[def.key];
      select.addEventListener("change", () => {
        bindings[def.key] = select.value;
      });
      ctrl.appendChild(select);
      rows.appendChild(row);
    }

    card.appendChild(rows);
    root.appendChild(card);
  }

  function renderActionRow(
    bindings: KbmBindings,
    def: ActionDef
  ): HTMLDivElement {
    const { row, ctrl } = makeRow(def.title, def.desc);

    const redrawCtrl = () => {
      ctrl.replaceChildren();
      const current = bindings.keys[def.action] ?? [];

      if (current.length === 0) {
        const emptyBtn = el("button", "btn btn-soft btn-sm", "미할당");
        emptyBtn.type = "button";
        emptyBtn.addEventListener("click", () => {
          startCapture(emptyBtn, "미할당", (token) => {
            bindings.keys[def.action] = [token];
            redrawCtrl();
          });
        });
        ctrl.appendChild(emptyBtn);
        return;
      }

      current.forEach((keyToken, idx) => {
        const bindBtn = el("button", "btn btn-soft btn-sm", keyToken);
        bindBtn.type = "button";
        bindBtn.title = "클릭하여 키 변경 (Esc 취소)";
        bindBtn.addEventListener("click", () => {
          startCapture(bindBtn, keyToken, (token) => {
            const next = [...(bindings.keys[def.action] ?? [])];
            next[idx] = token;
            bindings.keys[def.action] = Array.from(new Set(next));
            redrawCtrl();
          });
        });
        ctrl.appendChild(bindBtn);
      });

      const addBtn = el("button", "btn btn-soft btn-sm", "+");
      addBtn.type = "button";
      addBtn.title = "보조 키 추가";
      addBtn.addEventListener("click", () => {
        startCapture(addBtn, "+", (token) => {
          const next = [...(bindings.keys[def.action] ?? [])];
          if (!next.includes(token)) next.push(token);
          bindings.keys[def.action] = next;
          redrawCtrl();
        });
      });

      const clearBtn = el("button", "btn btn-danger-soft btn-sm", "해제");
      clearBtn.type = "button";
      clearBtn.title = "할당된 키 모두 제거";
      clearBtn.addEventListener("click", () => {
        stopCapture();
        bindings.keys[def.action] = [];
        redrawCtrl();
      });

      ctrl.append(addBtn, clearBtn);
    };

    redrawCtrl();
    return row;
  }

  function renderKeybindCards(root: HTMLElement, bindings: KbmBindings): void {
    const extraActions = Object.keys(bindings.keys)
      .filter((k) => !KNOWN_ACTIONS.has(k))
      .sort()
      .map<ActionDef>((action) => ({ action, title: action, desc: action }));

    ACTION_GROUPS.forEach((group, groupIdx) => {
      const card = el("div", "card");
      const rows = el("div", "gfx-rows");

      const headerRow = el("div", "gfx-row");
      const headerInfo = el("div", "gfx-row-info");
      headerInfo.appendChild(el("div", "gfx-row-title", group.title));
      headerInfo.appendChild(
        el("div", "gfx-row-desc", "버튼 클릭 후 키보드/마우스 입력 · Esc 취소")
      );
      headerRow.appendChild(headerInfo);
      rows.appendChild(headerRow);

      const items =
        groupIdx === ACTION_GROUPS.length - 1
          ? [...group.items, ...extraActions]
          : group.items;

      for (const item of items) {
        rows.appendChild(renderActionRow(bindings, item));
      }

      card.appendChild(rows);
      root.appendChild(card);
    });
  }

  function render(): void {
    stopCapture();
    const root = document.getElementById("kbm-root");
    if (!root) return;
    root.replaceChildren();

    const vodkaDir = ctx.getVodkaDir();
    if (!vodkaDir) {
      const card = el("div", "card");
      const rows = el("div", "gfx-rows");
      const { row } = makeRow(
        "VODKA 경로가 설정되지 않았습니다",
        "먼저 VODKA 폴더를 지정한 뒤 다시 불러오세요."
      );
      rows.appendChild(row);
      card.appendChild(rows);
      root.appendChild(card);
      return;
    }

    if (!state) {
      const card = el("div", "card");
      const rows = el("div", "gfx-rows");
      const { row } = makeRow("키마 설정 불러오는 중...", vodkaDir);
      rows.appendChild(row);
      card.appendChild(rows);
      root.appendChild(card);
      return;
    }

    renderHeaderCard(root, state);
    renderSettingsCard(root, state.bindings);
    renderKeybindCards(root, state.bindings);
  }

  async function handleSave(): Promise<void> {
    if (busy || !state) return;
    const vodkaDir = ctx.getVodkaDir();
    if (!vodkaDir) {
      ctx.showToast("VODKA 경로가 설정되지 않았습니다.");
      return;
    }

    stopCapture();
    busy = true;
    render();
    try {
      const savedPath = await invoke<string>("save_kbm_bindings", {
        vodkaDir,
        bindings: state.bindings,
      });
      state = { ...state, path: savedPath, exists: true };
      ctx.showToast("키마 설정을 저장했습니다.");
    } catch (err) {
      ctx.showToast(`키마 설정 저장 실패: ${formatError(err)}`);
    } finally {
      busy = false;
      render();
    }
  }

  async function handleReset(): Promise<void> {
    if (busy) return;
    const vodkaDir = ctx.getVodkaDir();
    if (!vodkaDir) {
      ctx.showToast("VODKA 경로가 설정되지 않았습니다.");
      return;
    }

    stopCapture();
    const ok = await ctx.askConfirm(
      "키마 기본값 초기화",
      "모든 키보드/마우스 설정과 키 바인딩을 VODKA 기본값으로 되돌릴까요?",
      "초기화"
    );
    if (!ok) return;

    busy = true;
    render();
    try {
      const bindings = await invoke<KbmBindings>("reset_kbm_bindings", { vodkaDir });
      if (state) {
        state = { ...state, exists: true, bindings };
      } else {
        await reload();
        return;
      }
      ctx.showToast("키마 설정을 기본값으로 초기화했습니다.");
    } catch (err) {
      ctx.showToast(`기본값 초기화 실패: ${formatError(err)}`);
    } finally {
      busy = false;
      render();
    }
  }

  async function reload(): Promise<void> {
    stopCapture();
    const vodkaDir = ctx.getVodkaDir();
    if (!vodkaDir) {
      state = null;
      render();
      return;
    }

    state = null;
    render();
    try {
      state = await invoke<KbmLoadResponse>("get_kbm_bindings", { vodkaDir });
    } catch (err) {
      ctx.showToast(`키마 설정 불러오기 실패: ${formatError(err)}`);
      state = null;
    }
    render();
  }

  return { reload };
}
