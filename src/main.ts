import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { open, save } from '@tauri-apps/plugin-dialog';
import { setupCommandPalette } from './command_palette';
import { setupGraphics, type GraphicsController } from './graphics';
import { setupKbm } from './kbm_ui';
import { setupSlvkFeatures } from './slvk_features';
import { setupSlvkOverhaul } from './slvk_overhaul';
import { setupVodkaSuite } from './vodka_suite';
import type { VramStatusSummary } from './vram_fit';
import type {
  AppStatus,
  DetectedMod,
  DiagnosticsReport,
  InstallResult,
  LauncherPrefs,
  ManagedMod,
  SaveOpResult,
  UpdateItem,
} from './types';

type ThemePref = 'system' | 'light' | 'dark';
const THEME_KEY = 'slvk-theme';
const SIDEBAR_KEY = 'skka-sidebar-collapsed';

let currentStatus: AppStatus | null = null;
let graphicsCtrl: GraphicsController | null = null;
let kbmCtrl: ReturnType<typeof setupKbm> | null = null;
let slvkCtrl: ReturnType<typeof setupSlvkFeatures> | null = null;
let slvkOverhaul: ReturnType<typeof setupSlvkOverhaul> | null = null;
let vodkaSuite: ReturnType<typeof setupVodkaSuite> | null = null;
let cachedGameDir: string | null = null;
let launcherPrefs: LauncherPrefs = {
  vodka_dir: null,
  save_dir_override: null,
  snapshot_dir: null,
  cache_dir_override: null,
  auto_backup_on_exit: true,
  close_behavior: 'ask',
};
let coreModUpdates: UpdateItem[] = [];
let managedMods: ManagedMod[] = [];
let detectedMods: DetectedMod[] = [];
type ToastKind = 'info' | 'ok' | 'warn' | 'error';

function $(id: string): HTMLElement {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Missing element #${id}`);
  return el;
}

function inferToastKind(msg: string, explicit?: ToastKind): ToastKind {
  if (explicit) return explicit;
  if (/실패|오류|충돌|불가|없어요|필요해요|거부|취소/.test(msg)) return 'error';
  if (/주의|경고/.test(msg)) return 'warn';
  if (/완료|저장했|적용했|복구했|설치했|되돌렸|시작했|종료했/.test(msg)) return 'ok';
  return 'info';
}

function showToast(
  message: string,
  durationOrKind: number | ToastKind = 3500,
  opts?: { actionLabel?: string; onAction?: () => void; durationMs?: number }
): void {
  const region = document.getElementById('toast-region');
  const explicitKind = typeof durationOrKind === 'string' ? durationOrKind : undefined;
  const kind = inferToastKind(message, explicitKind);
  const duration =
    opts?.durationMs ??
    (typeof durationOrKind === 'number' ? durationOrKind : kind === 'error' ? 6000 : 3500);

  if (!region) {
    const el = $('toast');
    el.textContent = message;
    el.classList.remove('hidden');
    window.setTimeout(() => el.classList.add('hidden'), duration);
    return;
  }

  while (region.children.length >= 3) {
    region.firstElementChild?.remove();
  }

  const card = document.createElement('div');
  card.className = `toast-item is-${kind}`;
  card.setAttribute('role', kind === 'error' ? 'alert' : 'status');

  const text = document.createElement('span');
  text.className = 'toast-msg';
  text.textContent = message;
  card.appendChild(text);

  let timer: number | null = null;
  const dismiss = () => {
    if (timer !== null) {
      window.clearTimeout(timer);
      timer = null;
    }
    card.remove();
  };

  if (opts?.actionLabel && opts?.onAction) {
    const actBtn = document.createElement('button');
    actBtn.type = 'button';
    actBtn.className = 'toast-action-btn';
    actBtn.textContent = opts.actionLabel;
    actBtn.addEventListener('click', () => {
      dismiss();
      opts.onAction?.();
    });
    card.appendChild(actBtn);
  }

  const closeBtn = document.createElement('button');
  closeBtn.type = 'button';
  closeBtn.className = 'toast-close-btn';
  closeBtn.setAttribute('aria-label', '알림 닫기');
  closeBtn.textContent = '×';
  closeBtn.addEventListener('click', dismiss);
  card.appendChild(closeBtn);

  region.appendChild(card);
  timer = window.setTimeout(dismiss, duration);
}

function formatBytes(bytes: number): string {
  if (bytes <= 0) return '0 KB';
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

function formatDate(iso: string | null): string {
  if (!iso) return '-';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  const yy = d.getFullYear();
  const mm = String(d.getMonth() + 1).padStart(2, '0');
  const dd = String(d.getDate()).padStart(2, '0');
  const hh = String(d.getHours()).padStart(2, '0');
  const mi = String(d.getMinutes()).padStart(2, '0');
  return `${yy}.${mm}.${dd} ${hh}:${mi}`;
}

function formatStamp(): string {
  const d = new Date();
  const yy = d.getFullYear();
  const mm = String(d.getMonth() + 1).padStart(2, '0');
  const dd = String(d.getDate()).padStart(2, '0');
  const hh = String(d.getHours()).padStart(2, '0');
  const mi = String(d.getMinutes()).padStart(2, '0');
  return `${yy}${mm}${dd}-${hh}${mi}`;
}

function getActiveSaveDir(): string | null {
  return launcherPrefs.save_dir_override || currentStatus?.saves.path || null;
}

function getEffectiveSnapshotDir(): string | null {
  if (launcherPrefs.snapshot_dir) return launcherPrefs.snapshot_dir;
  const sd = getActiveSaveDir();
  if (!sd) return null;
  const idx = Math.max(sd.lastIndexOf('\\'), sd.lastIndexOf('/'));
  return idx > 0 ? `${sd.slice(0, idx)}\\snapshots` : sd;
}

// Theme
function applyTheme(pref: ThemePref): void {
  const prefersDark = window.matchMedia('(prefers-color-scheme: dark)').matches;
  document.documentElement.dataset.theme = pref === 'system' ? (prefersDark ? 'dark' : 'light') : pref;
  document.querySelectorAll<HTMLButtonElement>('.theme-opt').forEach((b) => {
    b.classList.toggle('active', b.dataset.themeOpt === pref);
  });
}

function setupTheme(): void {
  const saved = (localStorage.getItem(THEME_KEY) as ThemePref | null) || 'system';
  applyTheme(saved);
  document.querySelectorAll<HTMLButtonElement>('.theme-opt').forEach((b) => {
    b.addEventListener('click', () => {
      const pref = (b.dataset.themeOpt as ThemePref) || 'system';
      localStorage.setItem(THEME_KEY, pref);
      applyTheme(pref);
    });
  });
  window.matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => {
    if (((localStorage.getItem(THEME_KEY) as ThemePref | null) || 'system') === 'system') {
      applyTheme('system');
    }
  });
}

// Prefs
async function loadPrefs(): Promise<void> {
  try {
    launcherPrefs = await invoke<LauncherPrefs>('get_launcher_prefs');
  } catch {
    // keep default
  }
  ($('chk-auto-backup') as HTMLInputElement).checked = launcherPrefs.auto_backup_on_exit;
  ($('sel-close-behavior') as HTMLSelectElement).value = launcherPrefs.close_behavior || 'ask';
  $('snap-path-text').textContent = launcherPrefs.snapshot_dir || '기본 경로 (세이브 폴더 옆 snapshots)';
  invoke<string>('get_default_cache_dir')
    .then((d) => { $('cache-path-text').textContent = launcherPrefs.cache_dir_override || d; })
    .catch(() => {});
  invoke<string>('get_game_dir')
    .then((g) => { $('game-path-text').textContent = g || '설정되지 않았어요 (VODKA 직접 실행 시 필수)'; })
    .catch(() => {});
}

async function persistPrefs(patch: Partial<LauncherPrefs>): Promise<void> {
  launcherPrefs = { ...launcherPrefs, ...patch };
  try {
    launcherPrefs = await invoke<LauncherPrefs>('save_launcher_prefs', { prefs: launcherPrefs });
  } catch (err) {
    showToast(`설정 저장 실패: ${String(err)}`);
  }
}

// Window Controls + Close Prompt / Tray
function setupWindowControls(): void {
  const win = getCurrentWindow();
  // .titlebar uses Tauri v2 native `data-tauri-drag-region` for drag + double-click maximize
  $('win-min').addEventListener('click', () => { void win.minimize(); });
  $('win-max').addEventListener('click', () => { void win.toggleMaximize(); });
  const openCloseSheet = () => {
    ($('chk-close-remember') as HTMLInputElement).checked = false;
    $('close-sheet').classList.remove('hidden');
  };
  // [M5] Handle OS close button event emitted by Rust when close_behavior == "ask"
  void listen('slvk-close-requested', () => {
    openCloseSheet();
  });

  $('win-close').addEventListener('click', () => {
    if (launcherPrefs.close_behavior === 'tray') {
      void invoke('hide_to_tray');
    } else if (launcherPrefs.close_behavior === 'exit') {
      void invoke('exit_app');
    } else {
      openCloseSheet();
    }
  });

  $('btn-close-cancel').addEventListener('click', () => $('close-sheet').classList.add('hidden'));
  $('btn-close-tray').addEventListener('click', async () => {
    const remember = ($('chk-close-remember') as HTMLInputElement).checked;
    $('close-sheet').classList.add('hidden');
    if (remember) {
      await persistPrefs({ close_behavior: 'tray' });
      ($('sel-close-behavior') as HTMLSelectElement).value = 'tray';
    }
    await invoke('hide_to_tray');
  });
  $('btn-close-exit').addEventListener('click', async () => {
    const remember = ($('chk-close-remember') as HTMLInputElement).checked;
    $('close-sheet').classList.add('hidden');
    if (remember) {
      await persistPrefs({ close_behavior: 'exit' });
    }
    await invoke('exit_app');
  });
}

// Status Render
function renderStatus(status: AppStatus): void {
  currentStatus = status;

  $('vodka-ver-text').textContent = status.vodka_version
    ? `Vodka v${status.vodka_version}`
    : status.vodka_exe_exists ? 'Vodka 설치됨' : 'Vodka 미감지';

  $('vodka-path-text').textContent = status.vodka_dir || 'VODKA 폴더를 찾지 못했어요. 직접 선택하거나 설치해 주세요.';
  ($('btn-open-vodka') as HTMLButtonElement).disabled = !status.vodka_dir;
  ($('btn-launch') as HTMLButtonElement).disabled = !status.vodka_exe_exists;
  ($('btn-install-all') as HTMLButtonElement).disabled = !status.vodka_exe_exists;

  const setCoreTileState = (
    rowId: string,
    pillId: string,
    verId: string,
    installed: boolean,
    enabled: boolean,
    pillText: string,
    verText: string
  ) => {
    const row = document.getElementById(rowId);
    const pill = document.getElementById(pillId);
    const ver = document.getElementById(verId);
    const state = !installed ? 'uninstalled' : enabled ? 'active' : 'disabled';
    if (row) row.dataset.state = state;
    if (pill) {
      pill.textContent = pillText;
      pill.className = `state-badge ${state === 'active' ? 'state-badge-ok' : state === 'disabled' ? 'state-badge-off' : 'state-badge-muted'}`;
    }
    if (ver) ver.textContent = verText;
  };

  setCoreTileState(
    'row-mod-menyoo',
    'pill-menyoo',
    'ver-menyoo',
    status.menyoo.installed,
    status.menyoo.enabled,
    !status.menyoo.installed ? '미설치' : status.menyoo.enabled ? '활성' : '비활성',
    status.menyoo.version || ''
  );
  setCoreTileState(
    'row-mod-opti',
    'pill-opti',
    'ver-opti',
    status.optiscaler.installed,
    status.optiscaler.enabled,
    !status.optiscaler.installed ? '미설치' : !status.optiscaler.enabled ? '비활성' : status.optiscaler.load_asi_plugins ? '활성' : 'ASI 필요',
    status.packages.optiscaler_ver || ''
  );
  setCoreTileState(
    'row-mod-mfg',
    'pill-mfg',
    'ver-mfg',
    status.mfg.installed,
    status.mfg.enabled,
    !status.mfg.installed ? '미설치' : status.mfg.enabled ? '활성' : '비활성',
    status.mfg.sha256_prefix ? `#${status.mfg.sha256_prefix}` : ''
  );

  const mToggle = $('btn-toggle-menyoo') as HTMLButtonElement;
  mToggle.disabled = !status.menyoo.installed;
  mToggle.textContent = status.menyoo.enabled ? '끄기' : '켜기';
  mToggle.classList.toggle('btn-state-off', status.menyoo.installed && status.menyoo.enabled);
  mToggle.classList.toggle('btn-state-on', status.menyoo.installed && !status.menyoo.enabled);
  const mLang = $('btn-lang-menyoo') as HTMLButtonElement;
  mLang.disabled = !status.menyoo.installed;
  const isKo = (status.menyoo.language || 'ko-KR').toLowerCase() === 'ko-kr';
  mLang.textContent = isKo ? '언어: 한국어' : '언어: 영어';
  $('ctrl-menyoo-sub').textContent = status.menyoo.installed
    ? `${status.menyoo.enabled ? '활성화됨' : '비활성화됨 (dxgi.dll 중지)'} · ${isKo ? '한국어' : 'English'}`
    : '미설치 · 오른쪽 업데이트 버튼으로 바로 설치할 수 있어요.';
  ($('btn-cfg-menyoo') as HTMLButtonElement).disabled = !status.menyoo.installed;
  ($('btn-rm-menyoo') as HTMLButtonElement).disabled = !status.menyoo.installed;

  const oToggle = $('btn-toggle-opti') as HTMLButtonElement;
  oToggle.disabled = !status.optiscaler.installed;
  oToggle.textContent = status.optiscaler.enabled ? '끄기' : '켜기';
  oToggle.classList.toggle('btn-state-off', status.optiscaler.installed && status.optiscaler.enabled);
  oToggle.classList.toggle('btn-state-on', status.optiscaler.installed && !status.optiscaler.enabled);
  const oOverlay = $('btn-opti-overlay') as HTMLButtonElement;
  oOverlay.disabled = !status.optiscaler.ini_exists;
  oOverlay.textContent = `오버레이 ${status.optiscaler.overlay_menu ? 'ON' : 'OFF'}`;
  oOverlay.classList.toggle('btn-active-on', status.optiscaler.overlay_menu);
  const oAsi = $('btn-opti-asi') as HTMLButtonElement;
  oAsi.disabled = !status.optiscaler.ini_exists;
  oAsi.textContent = `ASI ${status.optiscaler.load_asi_plugins ? 'ON' : 'OFF'}`;
  oAsi.classList.toggle('btn-active-on', status.optiscaler.load_asi_plugins);
  $('ctrl-opti-sub').textContent = status.optiscaler.installed
    ? `${status.optiscaler.enabled ? '활성화됨' : '비활성화됨 (d3d12.dll 중지)'} · 오버레이 ${status.optiscaler.overlay_menu ? '켬' : '끔'} · ASI ${status.optiscaler.load_asi_plugins ? '켬' : '끔'}`
    : '미설치 · 오른쪽 온라인 설치 버튼으로 바로 설치할 수 있어요.';
  ($('btn-cfg-opti') as HTMLButtonElement).disabled = !status.optiscaler.ini_exists;
  ($('btn-rm-opti') as HTMLButtonElement).disabled = !status.optiscaler.installed;

  const fToggle = $('btn-toggle-mfg') as HTMLButtonElement;
  fToggle.disabled = !status.mfg.installed;
  fToggle.textContent = status.mfg.enabled ? '끄기' : '켜기';
  fToggle.classList.toggle('btn-state-off', status.mfg.installed && status.mfg.enabled);
  fToggle.classList.toggle('btn-state-on', status.mfg.installed && !status.mfg.enabled);
  $('ctrl-mfg-sub').textContent = status.mfg.installed
    ? `${status.mfg.enabled ? '활성화됨' : '비활성화됨'}${status.mfg.sha256_prefix ? ` · #${status.mfg.sha256_prefix}` : ''}`
    : '미설치 · 오른쪽 업데이트 버튼으로 바로 설치할 수 있어요.';
  ($('btn-open-plugins') as HTMLButtonElement).disabled = !status.vodka_exe_exists;
  ($('btn-rm-mfg') as HTMLButtonElement).disabled = !status.mfg.installed;

  const syncOnlineBtn = (id: string, installed: boolean) => {
    const el = document.getElementById(id) as HTMLButtonElement | null;
    if (!el) return;
    el.textContent = installed ? '업데이트' : '온라인 설치';
    el.classList.toggle('btn-primary', !installed);
    el.classList.toggle('btn-soft', installed);
  };
  syncOnlineBtn('btn-upd-menyoo', status.menyoo.installed);
  syncOnlineBtn('btn-upd-opti', status.optiscaler.installed);
  syncOnlineBtn('btn-upd-mfg', status.mfg.installed);

  const installAllBtn = document.getElementById('btn-install-all') as HTMLButtonElement | null;
  if (installAllBtn) {
    installAllBtn.disabled = !status.vodka_exe_exists;
    installAllBtn.textContent = !status.vodka_exe_exists ? 'VODKA 폴더 필요' : '코어 일괄 설치';
  }

  $('save-path-text').textContent = getActiveSaveDir() || '세이브 경로를 찾지 못했어요';
  $('save-file-count').textContent = String(status.saves.file_count);
  $('save-total-size').textContent = formatBytes(status.saves.total_bytes);
  $('save-last-mod').textContent = formatDate(status.saves.last_modified);
  ($('btn-open-save') as HTMLButtonElement).disabled = !getActiveSaveDir();
  ($('btn-export-save') as HTMLButtonElement).disabled = !getActiveSaveDir() || status.saves.file_count === 0;
  ($('btn-import-save') as HTMLButtonElement).disabled = !getActiveSaveDir();

  updateModsDot();
  void refreshOnboardingCard();
  void refreshHealthPill();
  refreshPreflightStrip();
}

function updateModsDot(): void {
  const hasCore = coreModUpdates.some((u) => u.has_update && u.can_update);
  const hasCustom = managedMods.some((m) => m.has_update);
  $('mods-dot').classList.toggle('hidden', !(hasCore || hasCustom));
}

// Graphics logic moved to src/graphics.ts

// Diagnostics
async function handleRunDiagnostics(manual = false): Promise<void> {
  if (!currentStatus?.vodka_dir) {
    showToast('먼저 런처 설정에서 VODKA 폴더를 지정해 주세요.');
    return;
  }
  const btn = $('btn-run-diag') as HTMLButtonElement | null;
  if (btn && manual) {
    btn.disabled = true;
    btn.textContent = '진단 중...';
  }
  try {
    const report = await invoke<DiagnosticsReport>('run_diagnostics', { vodkaDir: currentStatus.vodka_dir });
    const now = new Date();
    const pad = (n: number) => String(n).padStart(2, '0');
    const stamp = `${pad(now.getHours())}:${pad(now.getMinutes())}:${pad(now.getSeconds())}`;
    $('diag-summary').textContent = `${report.summary} (점검 시각 ${stamp})`;
    $('diag-dot').classList.toggle('hidden', !report.has_error);

    const checksEl = $('diag-checks');
    checksEl.innerHTML = '';
    let okCount = 0;
    let warnCount = 0;
    let errCount = 0;
    for (const c of report.checks) {
      if (c.status === 'ok') okCount += 1;
      else if (c.status === 'warn') warnCount += 1;
      else errCount += 1;
      const row = document.createElement('div');
      row.className = 'detected-row';
      const info = document.createElement('div');
      const title = document.createElement('div');
      title.className = 'mod-card-title';
      title.textContent = c.label;
      const meta = document.createElement('div');
      meta.className = 'mod-card-repo';
      meta.textContent = c.detail;
      info.appendChild(title);
      info.appendChild(meta);
      const pill = document.createElement('span');
      pill.className = `status-pill ${c.status}`;
      pill.textContent = c.status === 'ok' ? '정상' : c.status === 'warn' ? '주의' : '오류';
      row.appendChild(info);
      row.appendChild(pill);
      checksEl.appendChild(row);
    }

    const logsEl = $('diag-logs');
    logsEl.innerHTML = '';
    const appendLogBox = (titleText: string, lines: string[]) => {
      const box = document.createElement('div');
      const h = document.createElement('div');
      h.className = 'card-kicker';
      h.textContent = `${titleText} (${lines.length}건)`;
      const pre = document.createElement('div');
      pre.className = 'log-box';
      pre.textContent = lines.length > 0 ? lines.join('\n') : '감지된 오류 로그가 없어요.';
      box.appendChild(h);
      box.appendChild(pre);
      logsEl.appendChild(box);
    };
    appendLogBox('OptiScaler.log', report.optiscaler_errors);
    appendLogBox('menyoo_proxy.log', report.menyoo_errors);
    if (manual) {
      showToast(`진단 완료 · 정상 ${okCount} / 주의 ${warnCount} / 오류 ${errCount}`);
    }
  } catch (err) {
    showToast(`진단 실패: ${String(err)}`);
  } finally {
    if (btn && manual) {
      btn.disabled = false;
      btn.textContent = '진단 실행';
    }
  }
}

// Custom GitHub Mods
function renderMods(): void {
  const container = $('mod-list');
  updateModsDot();
  if (managedMods.length === 0) {
    container.innerHTML = '<div class="empty-state">아직 추가한 모드가 없어요. 위에서 GitHub 링크를 넣어 보세요.</div>';
    return;
  }
  container.innerHTML = '';
  for (const mod of managedMods) {
    const card = document.createElement('div');
    card.className = 'mod-card';
    const top = document.createElement('div');
    top.className = 'mod-card-top';
    const info = document.createElement('div');
    const title = document.createElement('div');
    title.className = 'mod-card-title';
    title.textContent = mod.name;
    const repo = document.createElement('div');
    repo.className = 'mod-card-repo';
    repo.textContent = `${mod.repo} · 파일 ${mod.installed_files.length}개`;
    info.appendChild(title);
    info.appendChild(repo);
    const pill = document.createElement('span');
    pill.className = `status-pill num ${mod.error ? 'error' : mod.has_update ? 'warn' : 'ok'}`;
    pill.textContent = mod.error ? '확인 실패' : mod.has_update ? `${mod.version} → ${mod.latest_version}` : mod.version;
    top.appendChild(info);
    top.appendChild(pill);

    const descInput = document.createElement('textarea');
    descInput.className = 'mod-desc-edit';
    descInput.placeholder = '이 모드에 대한 설명이나 메모를 직접 적어 보세요.';
    descInput.value = mod.description || '';

    const actions = document.createElement('div');
    actions.className = 'mod-card-actions';
    const leftBtns = document.createElement('div');
    leftBtns.className = 'inline-actions';
    const saveDescBtn = document.createElement('button');
    saveDescBtn.type = 'button';
    saveDescBtn.className = 'btn btn-soft btn-sm';
    saveDescBtn.textContent = '설명 저장';
    saveDescBtn.addEventListener('click', async () => {
      try {
        await invoke<ManagedMod>('update_mod_description', { id: mod.id, description: descInput.value });
        mod.description = descInput.value;
        showToast('설명을 저장했어요.');
      } catch (err) {
        showToast(`설명 저장 실패: ${String(err)}`);
      }
    });
    const ghBtn = document.createElement('button');
    ghBtn.type = 'button';
    ghBtn.className = 'btn btn-ghost btn-sm';
    ghBtn.textContent = 'GitHub 열기';
    ghBtn.addEventListener('click', () => { void invoke('open_url', { url: mod.url }); });
    leftBtns.appendChild(saveDescBtn);
    leftBtns.appendChild(ghBtn);

    const rightBtns = document.createElement('div');
    rightBtns.className = 'inline-actions';
    if (mod.has_update) {
      const updBtn = document.createElement('button');
      updBtn.type = 'button';
      updBtn.className = 'btn btn-primary btn-sm';
      updBtn.textContent = '업데이트';
      updBtn.addEventListener('click', async () => {
        if (!currentStatus?.vodka_dir) return;
        updBtn.disabled = true;
        updBtn.textContent = '적용 중...';
        try {
          const updated = await invoke<ManagedMod>('update_mod', { vodkaDir: currentStatus.vodka_dir, id: mod.id });
          await refreshMods();
          showToast(`${updated.name} → ${updated.version} 업데이트 완료!`);
        } catch (err) {
          showToast(`업데이트 실패: ${String(err)}`);
          updBtn.disabled = false;
          updBtn.textContent = '업데이트';
        }
      });
      rightBtns.appendChild(updBtn);
    }
    const delBtn = document.createElement('button');
    delBtn.type = 'button';
    delBtn.className = 'btn btn-danger-soft btn-sm';
    delBtn.textContent = '제거';
    delBtn.addEventListener('click', async () => {
      if (!currentStatus?.vodka_dir) return;
      const ok = await askConfirm(`${mod.name} 모드를 제거할까요?`, `설치 기록된 파일 ${mod.installed_files.length}개를 삭제해요.`, '제거하기');
      if (!ok) return;
      try {
        await invoke<string>('remove_mod', { vodkaDir: currentStatus.vodka_dir, id: mod.id });
        await refreshMods();
        showToast(`${mod.name} 모드를 제거했어요.`);
      } catch (err) {
        showToast(`제거 실패: ${String(err)}`);
      }
    });
    rightBtns.appendChild(delBtn);

    actions.appendChild(leftBtns);
    actions.appendChild(rightBtns);
    card.appendChild(top);
    card.appendChild(descInput);
    card.appendChild(actions);
    container.appendChild(card);
  }
}

function renderDetectedMods(): void {
  const container = $('detected-mod-list');
  if (detectedMods.length === 0) {
    container.innerHTML = '<div class="empty-state">기본 내장 스크립트를 제외하면 추가로 감지된 기존 모드가 없어요.</div>';
    return;
  }
  const groups = new Map<string, DetectedMod[]>();
  for (const dm of detectedMods) {
    const arr = groups.get(dm.kind) || [];
    arr.push(dm);
    groups.set(dm.kind, arr);
  }
  container.innerHTML = '';
  for (const [kind, items] of groups.entries()) {
    const details = document.createElement('details');
    details.className = 'detected-group';
    details.open = items.length <= 3;
    const summary = document.createElement('summary');
    summary.className = 'detected-summary';
    const label = document.createElement('span');
    label.textContent = kind;
    const badge = document.createElement('span');
    badge.className = 'status-pill num';
    badge.textContent = `${items.length}개`;
    summary.appendChild(label);
    summary.appendChild(badge);
    details.appendChild(summary);
    const wrap = document.createElement('div');
    wrap.className = 'detected-group-items';
    for (const dm of items) {
      const row = document.createElement('div');
      row.className = 'detected-row';
      const info = document.createElement('div');
      const title = document.createElement('div');
      title.className = 'mod-card-title';
      title.textContent = dm.name.replace(/\.disabled$/i, '');
      const meta = document.createElement('div');
      meta.className = 'mod-card-repo';
      meta.textContent = `${dm.rel_path} · ${formatBytes(dm.size_bytes)}`;
      info.appendChild(title);
      info.appendChild(meta);
      const actions = document.createElement('div');
      actions.className = 'inline-actions';
      const pill = document.createElement('span');
      pill.className = `status-pill ${dm.enabled ? 'ok' : 'warn'}`;
      pill.textContent = dm.enabled ? '활성' : '꺼짐';
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'btn btn-soft btn-sm';
      btn.textContent = dm.enabled ? '끄기' : '켜기';
      btn.addEventListener('click', async () => {
        if (!currentStatus?.vodka_dir) return;
        try {
          await invoke<string>('toggle_detected_mod', { vodkaDir: currentStatus.vodka_dir, relPath: dm.rel_path, enable: !dm.enabled });
          await refreshDetectedMods();
        } catch (err) {
          showToast(String(err));
        }
      });
      actions.appendChild(pill);
      actions.appendChild(btn);
      row.appendChild(info);
      row.appendChild(actions);
      wrap.appendChild(row);
    }
    details.appendChild(wrap);
    container.appendChild(details);
  }
}

async function refreshStatus(vodkaDir?: string | null): Promise<void> {
  try {
    const g = await invoke<string>('get_game_dir').catch(() => '');
    if (g) cachedGameDir = g;
    const status = await invoke<AppStatus>('get_status', { vodkaDir: vodkaDir ?? null });
    renderStatus(status);
    if (status.vodka_dir) {
      void vodkaSuite?.loadHomeControls();
    }
  } catch (err) {
    showToast(`상태를 불러오지 못했어요: ${String(err)}`);
  }
}

async function refreshMods(): Promise<void> {
  try {
    managedMods = await invoke<ManagedMod[]>('list_mods');
    renderMods();
  } catch (err) {
    showToast(String(err));
  }
}

async function refreshDetectedMods(): Promise<void> {
  if (!currentStatus?.vodka_dir) return;
  try {
    detectedMods = await invoke<DetectedMod[]>('scan_existing_mods', { vodkaDir: currentStatus.vodka_dir });
    renderDetectedMods();
  } catch (err) {
    showToast(String(err));
  }
}

function askConfirm(title: string, body: string, okText = '확인'): Promise<boolean> {
  return new Promise((resolve) => {
    const sheet = $('confirm-sheet');
    $('confirm-title').textContent = title;
    $('confirm-body').textContent = body;
    $('confirm-ok').textContent = okText;
    sheet.classList.remove('hidden');
    const cleanup = (res: boolean) => {
      sheet.classList.add('hidden');
      $('confirm-cancel').removeEventListener('click', onCancel);
      $('confirm-ok').removeEventListener('click', onOk);
      resolve(res);
    };
    const onCancel = () => cleanup(false);
    const onOk = () => cleanup(true);
    $('confirm-cancel').addEventListener('click', onCancel);
    $('confirm-ok').addEventListener('click', onOk);
  });
}

async function handleToggleComp(id: 'menyoo' | 'optiscaler' | 'mfg', enabled: boolean): Promise<void> {
  if (!currentStatus?.vodka_dir) return;
  try {
    const msg = await invoke<string>('toggle_component', { id, vodkaDir: currentStatus.vodka_dir, enabled });
    await refreshStatus(currentStatus.vodka_dir);
    showToast(msg);
  } catch (err) {
    showToast(String(err));
  }
}

async function handleRemoveComp(id: 'menyoo' | 'optiscaler' | 'mfg', label: string): Promise<void> {
  if (!currentStatus?.vodka_dir) return;
  const ok = await askConfirm(`${label}을(를) 제거할까요?`, '언제든 설치 탭에서 다시 설치할 수 있어요.', '제거하기');
  if (!ok) return;
  try {
    const msg = await invoke<string>('remove_component', { id, vodkaDir: currentStatus.vodka_dir });
    await refreshStatus(currentStatus.vodka_dir);
    showToast(msg);
  } catch (err) {
    showToast(String(err));
  }
}

async function handleInstallSingle(id: 'menyoo' | 'optiscaler' | 'mfg', btn: HTMLButtonElement): Promise<void> {
  if (!currentStatus?.vodka_dir) return;
  const prev = btn.textContent;
  btn.disabled = true;
  btn.textContent = '설치 중...';
  try {
    const res = await invoke<InstallResult>('install_component', { id, vodkaDir: currentStatus.vodka_dir });
    await refreshStatus(currentStatus.vodka_dir);
    showToast(res.message);
  } catch (err) {
    showToast(String(err));
  } finally {
    btn.disabled = false;
    btn.textContent = prev || '개별 설치';
  }
}

async function handleOpenFolder(path: string | null): Promise<void> {
  if (!path) return;
  try {
    await invoke('open_folder', { path });
  } catch (err) {
    showToast(`폴더를 열지 못했어요: ${String(err)}`);
  }
}

function setupSidebarCollapse(): void {
  const sidebar = $('sidebar');
  const collapsed = localStorage.getItem(SIDEBAR_KEY) === '1';
  sidebar.classList.toggle('collapsed', collapsed);
  $('btn-toggle-sidebar').addEventListener('click', () => {
    const next = !sidebar.classList.contains('collapsed');
    sidebar.classList.toggle('collapsed', next);
    localStorage.setItem(SIDEBAR_KEY, next ? '1' : '0');
  });
}

const LEGACY_TAB_ROUTES: Record<string, { tab: string; subtab?: string }> = {
  install: { tab: 'mods', subtab: 'core' },
  runtimes: { tab: 'mods', subtab: 'runtimes' },
  pccheck: { tab: 'diag', subtab: 'pccheck' },
};

const activeSubtabs: Record<string, string> = {
  mods: 'core',
  diag: 'overview',
};

let onboardingDismissed = false;
let currentHealthAction: (() => void) | null = null;

function setPfPill(id: string, state: 'ok' | 'warn' | 'error', val: string): void {
  const pill = document.getElementById(id);
  if (!pill) return;
  pill.classList.remove('is-ok', 'is-warn', 'is-error');
  pill.classList.add(`is-${state}`);
  const valEl = pill.querySelector('.pf-val');
  if (valEl) valEl.textContent = val;
}

function refreshPreflightStrip(vramOverride?: VramStatusSummary): void {
  const overall = document.getElementById('preflight-overall');
  if (!overall) return;
  const vram = vramOverride ?? graphicsCtrl?.getVramSummary() ?? { state: 'ok', label: '확인 중', detail: '' };
  const pf = slvkOverhaul?.getPreflightInfo?.();

  const vState: 'ok' | 'warn' | 'error' = vram.state;
  setPfPill('pf-vram', vState, vram.label.replace(/^[✓▲⛔]s*/, ''));

  const inputState: 'ok' | 'warn' | 'error' = !pf
    ? 'ok'
    : pf.tkProblems > 0
      ? 'error'
      : pf.tkEnabled
        ? 'ok'
        : 'warn';
  setPfPill(
    'pf-input',
    inputState,
    !pf ? '확인 중' : pf.tkProblems > 0 ? `오류 ${pf.tkProblems}건` : pf.tkEnabled ? 'TrueKeys 활성' : '기본 키마'
  );

  const conflictState: 'ok' | 'warn' | 'error' = !pf
    ? 'ok'
    : pf.conflictErrors > 0
      ? 'error'
      : pf.conflicts > 0
        ? 'warn'
        : 'ok';
  setPfPill(
    'pf-conflicts',
    conflictState,
    !pf ? '확인 중' : pf.conflicts > 0 ? `주의 ${pf.conflicts}건` : '없음'
  );

  const appState: 'ok' | 'warn' | 'error' = !pf
    ? 'ok'
    : pf.luciaHasLegacy
      ? 'error'
      : pf.luciaActive || pf.vksEnabled || pf.luciaReady
        ? 'ok'
        : 'warn';
  const appText = !pf
    ? '확인 중'
    : pf.luciaHasLegacy
      ? '구버전 감지'
      : [
          pf.luciaActive ? '외형 활성' : pf.luciaReady ? 'Studio 준비' : '외형 대기',
          pf.vksEnabled ? '한글자막' : '',
        ]
          .filter(Boolean)
          .join(' · ');
  setPfPill('pf-appearance', appState, appText);

  const hasError = !currentStatus?.vodka_exe_exists || [vState, inputState, conflictState, appState].includes('error');
  const hasWarn = !hasError && [vState, inputState, conflictState, appState].includes('warn');
  overall.classList.remove('is-ok', 'is-warn', 'is-error');
  if (hasError) {
    overall.classList.add('is-error');
    overall.textContent = '⛔ 해결 필요';
  } else if (hasWarn) {
    overall.classList.add('is-warn');
    overall.textContent = '▲ 확인 필요';
  } else {
    overall.classList.add('is-ok');
    overall.textContent = '✓ 실행 준비 완료';
  }
}

function dispatchTabRefresh(tab: string, subtab?: string): void {
  if (tab === 'home') {
    void vodkaSuite?.loadHomeControls();
    void refreshOnboardingCard();
    void refreshHealthPill();
    refreshPreflightStrip();
    return;
  }
  if (tab === 'graphics') { void graphicsCtrl?.reload(); return; }
  if (tab === 'kbm') {
    void kbmCtrl?.reload();
    void slvkOverhaul?.refreshTrueKeys();
    void slvkOverhaul?.refreshModHotkeys();
    return;
  }
  if (tab === 'save') { void slvkCtrl?.refreshSnapshots(); return; }
  if (tab === 'mods') {
    const sub = subtab ?? activeSubtabs.mods ?? 'core';
    if (sub === 'core') {
      void slvkOverhaul?.refreshBuiltins();
      void slvkOverhaul?.renderConflicts();
    }
    if (sub === 'kor-sub') void slvkOverhaul?.refreshViceKorSub();
    if (sub === 'lucia') void slvkOverhaul?.refreshLucia();
    if (sub === 'manage') {
      void slvkCtrl?.refreshNativeMods();
      void vodkaSuite?.refreshVise();
    }
    if (sub === 'runtimes') void vodkaSuite?.refreshRuntimes();
    return;
  }
  if (tab === 'diag') {
    const sub = subtab ?? activeSubtabs.diag ?? 'overview';
    if (sub === 'overview') {
      void handleRunDiagnostics();
      void slvkCtrl?.refreshSafeAndCrash();
    } else if (sub === 'pccheck') {
      void vodkaSuite?.runPcCheck();
    }
  }
}

function switchSubtab(group: string, subtab: string, triggerRefresh = true): void {
  activeSubtabs[group] = subtab;
  const bar = document.querySelector<HTMLElement>(`.subtab-bar[data-subtab-group="${group}"]`);
  bar?.querySelectorAll<HTMLElement>('[data-subtab]').forEach((btn) => {
    const active = btn.dataset.subtab === subtab;
    btn.classList.toggle('active', active);
    btn.setAttribute('aria-selected', String(active));
  });
  document.querySelectorAll<HTMLElement>(`.subpanel[data-subtab-group="${group}"]`).forEach((panel) => {
    const active = panel.dataset.subtab === subtab;
    panel.classList.toggle('active', active);
    panel.hidden = !active;
  });
  if (triggerRefresh) dispatchTabRefresh(group, subtab);
}

function navigateTo(rawTab: string, rawSubtab?: string): void {
  const legacy = LEGACY_TAB_ROUTES[rawTab];
  const tab = legacy ? legacy.tab : rawTab;
  const subtab = rawSubtab ?? legacy?.subtab ?? activeSubtabs[tab];

  const buttons = Array.from(document.querySelectorAll<HTMLButtonElement>('.tab-btn'));
  const panels = Array.from(document.querySelectorAll<HTMLElement>('.tab-panel'));
  for (const b of buttons) {
    const active = b.dataset.tab === tab;
    b.classList.toggle('active', active);
    b.setAttribute('aria-selected', String(active));
  }
  for (const p of panels) {
    p.classList.toggle('active', p.id === `panel-${tab}`);
  }
  if (subtab && document.querySelector(`.subtab-bar[data-subtab-group="${tab}"]`)) {
    switchSubtab(tab, subtab, false);
  }
  dispatchTabRefresh(tab, subtab);
}

async function refreshOnboardingCard(): Promise<void> {
  const card = document.getElementById('home-onboarding-card');
  if (!card) return;
  if (onboardingDismissed) {
    card.classList.add('hidden');
    return;
  }
  let gameDir = '';
  try {
    gameDir = ((await invoke<string>('get_game_dir')) || '').trim();
  } catch {
    gameDir = '';
  }
  const hasGame = gameDir.length > 0;
  const hasVodka = Boolean(currentStatus?.vodka_exe_exists);

  const gameEl = document.getElementById('onboard-game-status');
  const vodkaEl = document.getElementById('onboard-vodka-status');
  if (gameEl) {
    gameEl.textContent = hasGame ? `연결됨: ${gameDir}` : '미지정 — game_scarlett_master.exe 폴더를 선택해 주세요.';
    gameEl.className = `onboarding-status ${hasGame ? 'ok' : 'missing'}`;
  }
  if (vodkaEl) {
    vodkaEl.textContent = hasVodka ? `설치 확인됨 (${currentStatus?.vodka_dir || ''})` : '미지정 — vodka.exe가 있는 폴더를 선택해 주세요.';
    vodkaEl.className = `onboarding-status ${hasVodka ? 'ok' : 'missing'}`;
  }
  card.classList.toggle('hidden', hasGame && hasVodka);
}

async function refreshHealthPill(): Promise<void> {
  const pill = document.getElementById('home-health-pill');
  const iconEl = document.getElementById('health-pill-icon');
  const textEl = document.getElementById('health-pill-text');
  const actionEl = document.getElementById('health-pill-action');
  if (!pill || !iconEl || !textEl || !actionEl) return;

  let gameDir = '';
  try {
    gameDir = ((await invoke<string>('get_game_dir')) || '').trim();
  } catch {
    gameDir = '';
  }
  const hasGame = gameDir.length > 0;
  const hasVodka = Boolean(currentStatus?.vodka_exe_exists);

  const apply = (tier: 'critical' | 'warning' | 'suggestion', icon: string, text: string, action: string, fn: () => void) => {
    pill.dataset.tier = tier;
    iconEl.textContent = icon;
    textEl.textContent = text;
    actionEl.textContent = action;
    currentHealthAction = fn;
    pill.classList.remove('hidden');
  };

  if (!hasGame || !hasVodka) {
    apply(
      'critical',
      '⛔',
      !hasGame && !hasVodka ? '게임 원본 및 VODKA 경로가 아직 설정되지 않았어요.' : !hasGame ? '게임 원본 폴더가 아직 지정되지 않았어요.' : 'VODKA 폴더(vodka.exe)를 찾을 수 없어요.',
      '런처 설정 →',
      () => navigateTo('paths')
    );
    return;
  }

  const crashBanner = document.getElementById('crash-banner');
  if (crashBanner && !crashBanner.classList.contains('hidden')) {
    apply('warning', '⚠', '최근 게임 크래시 기록이 감지되었어요. 진단 번들을 확인할 수 있어요.', '진단 확인 →', () => navigateTo('diag', 'overview'));
    return;
  }

  if (currentStatus?.optiscaler.installed && currentStatus.optiscaler.enabled && !currentStatus.optiscaler.load_asi_plugins) {
    apply('warning', '⚠', 'OptiScaler의 ASI 플러그인 로드가 꺼져 있어 MFG Unlocker가 작동하지 않아요.', '코어 설정 →', () => navigateTo('mods', 'core'));
    return;
  }

  if (vodkaSuite?.hasUpdateAvailable?.()) {
    apply('suggestion', '✨', '새 VODKA 업데이트가 있어요. 클릭해 바로 업데이트하거나 버전을 관리해요.', '버전 관리 →', () => vodkaSuite?.openVodkaVersionModal?.());
    return;
  }

  pill.classList.add('hidden');
  pill.removeAttribute('data-tier');
  currentHealthAction = null;
}

function setupOnboardingAndHealth(): void {
  document.getElementById('btn-onboard-pick-game')?.addEventListener('click', () => {
    document.getElementById('btn-pick-game')?.click();
  });
  document.getElementById('btn-onboard-pick-vodka')?.addEventListener('click', () => {
    document.getElementById('btn-pick-vodka')?.click();
  });
  document.getElementById('btn-onboard-dismiss')?.addEventListener('click', () => {
    onboardingDismissed = true;
    document.getElementById('home-onboarding-card')?.classList.add('hidden');
  });
  document.getElementById('home-health-pill')?.addEventListener('click', () => {
    currentHealthAction?.();
  });
}

function setupSplitLaunchMenu(): void {
  const toggleBtn = document.getElementById('btn-launch-menu');
  const menu = document.getElementById('launch-split-menu');
  if (!toggleBtn || !menu) return;

  const setOpen = (open: boolean) => {
    menu.hidden = !open;
    menu.classList.toggle('open', open);
    toggleBtn.setAttribute('aria-expanded', String(open));
  };
  setOpen(false);

  toggleBtn.addEventListener('click', (e) => {
    e.stopPropagation();
    setOpen(toggleBtn.getAttribute('aria-expanded') !== 'true');
  });
  menu.addEventListener('click', (e) => {
    if ((e.target as HTMLElement | null)?.closest('button')) setOpen(false);
  });
  document.addEventListener('click', (e) => {
    const t = e.target as Node | null;
    if (t && !menu.contains(t) && !toggleBtn.contains(t)) setOpen(false);
  });
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && toggleBtn.getAttribute('aria-expanded') === 'true') {
      setOpen(false);
      toggleBtn.focus();
    }
  });
}

function setupTabs(): void {
  const buttons = Array.from(document.querySelectorAll<HTMLButtonElement>('.tab-btn'));
  for (const btn of buttons) {
    btn.addEventListener('click', () => {
      const target = btn.dataset.tab;
      if (target) navigateTo(target);
    });
  }
  document.querySelectorAll<HTMLElement>('.subtab-bar[data-subtab-group]').forEach((bar) => {
    const group = bar.dataset.subtabGroup;
    if (!group) return;
    bar.querySelectorAll<HTMLElement>('[data-subtab]').forEach((btn) => {
      btn.addEventListener('click', () => {
        const sub = btn.dataset.subtab;
        if (sub) switchSubtab(group, sub, true);
      });
    });
  });
}

function init(): void {
  setupTheme();
  setupSidebarCollapse();
  setupWindowControls();
  setupTabs();
  const resolveEffectiveDataDir = (): string | null => {
    if (currentStatus?.data_dir) return currentStatus.data_dir;
    const saveDir = getActiveSaveDir();
    if (!saveDir) return null;
    return saveDir.replace(/[\\/]7952987A(?:[\\/]saves)?[\\/]?$/i, '');
  };
  graphicsCtrl = setupGraphics(showToast, askConfirm, resolveEffectiveDataDir, {
    onVramSummary: (summary) => refreshPreflightStrip(summary),
    showToastWithAction: (msg, actionLabel, onAction) =>
      showToast(msg, 'ok', { actionLabel, onAction, durationMs: 6500 }),
  });
  kbmCtrl = setupKbm({
    getVodkaDir: () => currentStatus?.vodka_dir ?? null,
    showToast,
    askConfirm,
  });
  $('btn-kbm-export').addEventListener('click', async () => {
    if (!currentStatus?.vodka_dir) { showToast('먼저 런처 설정에서 VODKA 폴더를 지정해 주세요.'); return; }
    const destPath = await save({ title: '키마 설정 내보내기', defaultPath: `SLVK-Keybinds-${formatStamp()}.ini`, filters: [{ name: 'INI 설정 파일', extensions: ['ini'] }] });
    if (!destPath) return;
    try {
      const msg = await invoke<string>('export_kbm_bindings', { vodkaDir: currentStatus.vodka_dir, destPath });
      showToast(msg);
    } catch (e) { showToast(String(e)); }
  });
  $('btn-kbm-import').addEventListener('click', async () => {
    if (!currentStatus?.vodka_dir) { showToast('먼저 런처 설정에서 VODKA 폴더를 지정해 주세요.'); return; }
    const srcPath = await open({ title: '키마 설정(INI) 가져오기', multiple: false, filters: [{ name: 'INI 설정 파일', extensions: ['ini'] }] });
    if (typeof srcPath !== 'string') return;
    try {
      await invoke('import_kbm_bindings', { vodkaDir: currentStatus.vodka_dir, srcPath });
      await kbmCtrl?.reload();
      showToast('키마 설정을 가져와 적용했어요!');
    } catch (e) { showToast(String(e)); }
  });
  slvkCtrl = setupSlvkFeatures({
    getVodkaDir: () => currentStatus?.vodka_dir ?? null,
    getSaveDir: () => getActiveSaveDir(),
    getSnapshotDir: () => getEffectiveSnapshotDir(),
    showToast,
    askConfirm,
    refreshStatus: () => refreshStatus(currentStatus?.vodka_dir ?? null),
    refreshDiag: () => handleRunDiagnostics(),
  });
  vodkaSuite = setupVodkaSuite({
    getVodkaDir: () => currentStatus?.vodka_dir ?? null,
    showToast,
    askConfirm,
    refreshStatus: () => refreshStatus(currentStatus?.vodka_dir ?? null),
  });
  void invoke<string | null>('get_game_dir').then((g) => { cachedGameDir = g; }).catch(() => {});
  slvkOverhaul = setupSlvkOverhaul({
    getVodkaDir: () => currentStatus?.vodka_dir ?? null,
    getGameDir: () => cachedGameDir,
    getDataDir: resolveEffectiveDataDir,
    toast: (msg, isError) => showToast(msg, isError ? 'error' : undefined),
    refreshAll: async () => { await refreshStatus(currentStatus?.vodka_dir ?? null); },
  });

  // Install tab
  $('btn-install-all').addEventListener('click', async () => {
    if (!currentStatus?.vodka_dir) return;
    const btn = $('btn-install-all') as HTMLButtonElement;
    const prevLabel = btn.textContent || '코어 일괄 설치';
    btn.disabled = true;
    btn.textContent = '설치하고 있어요...';
    try {
      const res = await invoke<InstallResult>('install_all', { vodkaDir: currentStatus.vodka_dir });
      await refreshStatus(currentStatus.vodka_dir);
      showToast(res.message);
    } catch (err) {
      showToast(String(err), 'error');
    } finally {
      btn.disabled = false;
      btn.textContent = prevLabel;
    }
  });
  document.getElementById('btn-ko-menyoo')?.addEventListener('click', () => {
    $('ko-sheet').classList.remove('hidden');
  });

  $('btn-toggle-menyoo').addEventListener('click', () => { if (currentStatus) void handleToggleComp('menyoo', !currentStatus.menyoo.enabled); });
  $('btn-lang-menyoo').addEventListener('click', async () => {
    if (!currentStatus?.vodka_dir) return;
    const isKo = (currentStatus.menyoo.language || 'ko-KR').toLowerCase() === 'ko-kr';
    try {
      const msg = await invoke<string>('set_menyoo_language', { vodkaDir: currentStatus.vodka_dir, lang: isKo ? 'en-US' : 'ko-KR' });
      await refreshStatus(currentStatus.vodka_dir);
      showToast(msg);
    } catch (err) { showToast(String(err)); }
  });
  $('btn-cfg-menyoo').addEventListener('click', () => { if (currentStatus?.vodka_dir) void invoke('open_config_file', { vodkaDir: currentStatus.vodka_dir, which: 'menyoo' }); });
  $('btn-rm-menyoo').addEventListener('click', () => void handleRemoveComp('menyoo', 'Menyoo DX12'));

  $('btn-toggle-opti').addEventListener('click', () => { if (currentStatus) void handleToggleComp('optiscaler', !currentStatus.optiscaler.enabled); });

  $('btn-opti-overlay').addEventListener('click', async () => {
    if (!currentStatus?.vodka_dir) return;
    try {
      const msg = await invoke<string>('set_optiscaler_option', { vodkaDir: currentStatus.vodka_dir, key: 'OverlayMenu', value: !currentStatus.optiscaler.overlay_menu });
      await refreshStatus(currentStatus.vodka_dir);
      showToast(msg);
    } catch (err) { showToast(String(err)); }
  });
  $('btn-opti-asi').addEventListener('click', async () => {
    if (!currentStatus?.vodka_dir) return;
    try {
      const msg = await invoke<string>('set_optiscaler_option', { vodkaDir: currentStatus.vodka_dir, key: 'LoadAsiPlugins', value: !currentStatus.optiscaler.load_asi_plugins });
      await refreshStatus(currentStatus.vodka_dir);
      showToast(msg);
    } catch (err) { showToast(String(err)); }
  });
  $('btn-cfg-opti').addEventListener('click', () => { if (currentStatus?.vodka_dir) void invoke('open_config_file', { vodkaDir: currentStatus.vodka_dir, which: 'optiscaler' }); });
  $('btn-rm-opti').addEventListener('click', () => void handleRemoveComp('optiscaler', 'OptiScaler'));

  $('btn-toggle-mfg').addEventListener('click', () => { if (currentStatus) void handleToggleComp('mfg', !currentStatus.mfg.enabled); });
  $('btn-open-plugins').addEventListener('click', () => { if (currentStatus?.vodka_dir) void handleOpenFolder(`${currentStatus.vodka_dir}\\OptiScaler\\plugins`); });
  $('btn-rm-mfg').addEventListener('click', () => void handleRemoveComp('mfg', 'MFG Unlocker'));

  // Graphics tab handled by setupGraphics() in src/graphics.ts

  // Mods tab
  $('btn-add-mod').addEventListener('click', async () => {
    if (!currentStatus?.vodka_dir) { showToast('먼저 런처 설정에서 VODKA 폴더를 지정해 주세요.'); return; }
    const urlInput = $('mod-url-input') as HTMLInputElement;
    const nameInput = $('mod-name-input') as HTMLInputElement;
    const descInput = $('mod-desc-input') as HTMLInputElement;
    const url = urlInput.value.trim();
    if (!url) { showToast('GitHub 주소를 입력해 주세요.'); return; }
    const btn = $('btn-add-mod') as HTMLButtonElement;
    btn.disabled = true;
    btn.textContent = '설치 중...';
    try {
      const added = await invoke<ManagedMod>('add_and_install_mod', {
        vodkaDir: currentStatus.vodka_dir,
        url,
        name: nameInput.value.trim() || null,
        description: descInput.value.trim() || null,
      });
      urlInput.value = ''; nameInput.value = ''; descInput.value = '';
      await refreshMods();
      showToast(`${added.name} (${added.version}) 설치 완료!`);
    } catch (err) {
      showToast(`설치 실패: ${String(err)}`);
    } finally {
      btn.disabled = false;
      btn.textContent = '모드 추가하고 설치하기';
    }
  });
  $('btn-check-mods').addEventListener('click', async () => {
    if (managedMods.length === 0) { showToast('확인할 모드가 없어요.'); return; }
    const btn = $('btn-check-mods') as HTMLButtonElement;
    btn.disabled = true;
    try {
      managedMods = await invoke<ManagedMod[]>('check_mod_updates');
      renderMods();
      showToast('모드 업데이트 확인을 마쳤어요.');
    } catch (err) { showToast(String(err)); } finally { btn.disabled = false; }
  });
  $('btn-scan-mods').addEventListener('click', () => void refreshDetectedMods());

  // Diagnostics tab
  $('btn-run-diag').addEventListener('click', () => void handleRunDiagnostics(true));
  $('btn-open-logs').addEventListener('click', () => void handleOpenFolder(currentStatus?.vodka_dir ?? null));

  // Korean Update tab
  $('btn-ko-url').addEventListener('click', async () => {
    if (!currentStatus?.vodka_dir) { showToast('먼저 런처 설정에서 VODKA 폴더를 지정해 주세요.'); return; }
    const url = ($('ko-url-input') as HTMLInputElement).value.trim();
    if (!url) { showToast('Google Drive 공유 링크 또는 직링크를 입력해 주세요.'); return; }
    try {
      const msg = await invoke<string>('update_menyoo_korean_only', { vodkaDir: currentStatus.vodka_dir, sourceUrl: url, localFile: null });
      showToast(msg);
    } catch (err) { showToast(String(err)); }
  });
  $('btn-ko-local').addEventListener('click', async () => {
    if (!currentStatus?.vodka_dir) { showToast('먼저 런처 설정에서 VODKA 폴더를 지정해 주세요.'); return; }
    const file = await open({ title: 'ko-KR.json 선택', multiple: false, filters: [{ name: 'JSON', extensions: ['json'] }] });
    if (typeof file !== 'string') return;
    try {
      const msg = await invoke<string>('update_menyoo_korean_only', { vodkaDir: currentStatus.vodka_dir, sourceUrl: null, localFile: file });
      showToast(msg);
    } catch (err) { showToast(String(err)); }
  });

  // Save tab
  $('btn-export-save').addEventListener('click', async () => {
    const saveDir = getActiveSaveDir();
    if (!saveDir) return;
    const dest = await save({ title: '세이브 백업 저장', defaultPath: `Skka-SaveBackup-${formatStamp()}.zip`, filters: [{ name: 'ZIP', extensions: ['zip'] }] });
    if (!dest) return;
    try {
      const res = await invoke<SaveOpResult>('export_saves', { saveDir, destZip: dest });
      showToast(`${res.message} (${formatBytes(res.total_bytes)})`);
    } catch (err) { showToast(String(err)); }
  });
  $('btn-import-save').addEventListener('click', async () => {
    const saveDir = getActiveSaveDir();
    if (!saveDir) return;
    const src = await open({ title: '세이브 ZIP 선택', multiple: false, filters: [{ name: 'ZIP', extensions: ['zip'] }] });
    if (typeof src !== 'string') return;
    const ok = await askConfirm('세이브를 집어넣을까요?', `기존 세이브는 자동 백업 후 복원해요.\n\n대상: ${saveDir}`, '백업 후 복원하기');
    if (!ok) return;
    try {
      const res = await invoke<SaveOpResult>('import_saves', { saveDir, srcZip: src });
      await refreshStatus(currentStatus?.vodka_dir ?? null);
      showToast(res.backup_path ? '안전 백업 후 세이브 복원을 마쳤어요.' : res.message);
    } catch (err) { showToast(String(err)); }
  });
  $('chk-auto-backup').addEventListener('change', (ev) => {
    const checked = (ev.target as HTMLInputElement).checked;
    void persistPrefs({ auto_backup_on_exit: checked });
    showToast(checked ? 'VODKA 종료 시 자동 백업을 켰어요.' : '자동 백업을 껐어요.');
  });

  // Paths tab
  $('btn-pick-game').addEventListener('click', async () => {
    const selected = await open({ directory: true, multiple: false, title: '게임 원본 파일 폴더 선택' });
    if (typeof selected !== 'string') return;
    try {
      const saved = await invoke<string>('set_game_dir', { path: selected });
      cachedGameDir = saved;
      $('game-path-text').textContent = saved;
      showToast('게임 원본 파일 폴더를 저장했어요!');
      await refreshStatus(currentStatus?.vodka_dir ?? null);
      await refreshOnboardingCard();
      await refreshHealthPill();
      refreshPreflightStrip();
    } catch (e) { showToast(String(e)); }
  });
  $('btn-open-game').addEventListener('click', async () => {
    const g = await invoke<string>('get_game_dir');
    if (g) void handleOpenFolder(g);
    else showToast('먼저 게임 원본 파일 폴더를 지정해 주세요.');
  });
  document.getElementById('btn-install-vodka-online')?.addEventListener('click', async () => {
    const destDir = await open({ directory: true, multiple: false, title: 'VODKA를 온라인 설치할 폴더 선택' });
    if (typeof destDir !== 'string') return;
    const btn = document.getElementById('btn-install-vodka-online') as HTMLButtonElement | null;
    if (btn) {
      btn.disabled = true;
      btn.textContent = '다운로드·설치 중...';
    }
    try {
      const st = await invoke<AppStatus>('install_vodka_online', { destDir });
      renderStatus(st);
      await refreshDetectedMods();
      showToast('VODKA 최신판을 온라인으로 설치하고 경로를 자동 연결했어요!');
    } catch (err) {
      showToast(`VODKA 온라인 설치 실패: ${String(err)}`);
    } finally {
      if (btn) {
        btn.disabled = false;
        btn.textContent = 'VODKA 최신판 온라인 설치';
      }
    }
  });
  $('btn-install-vodka').addEventListener('click', async () => {
    const destDir = await open({ directory: true, multiple: false, title: 'VODKA를 설치할 폴더 선택' });
    if (typeof destDir !== 'string') return;
    const zipPath = await open({ title: 'VODKA 배포 ZIP 선택', multiple: false, filters: [{ name: 'ZIP', extensions: ['zip'] }] });
    if (typeof zipPath !== 'string') return;
    try {
      const st = await invoke<AppStatus>('install_vodka_from_zip', { destDir, zipPath });
      renderStatus(st);
      await refreshDetectedMods();
      showToast('VODKA 설치를 마치고 경로를 연결했어요!');
    } catch (err) { showToast(String(err)); }
  });
  $('btn-pick-vodka').addEventListener('click', async () => {
    const selected = await open({ directory: true, multiple: false, title: 'VODKA 폴더 선택' });
    if (typeof selected !== 'string') return;
    try {
      const st = await invoke<AppStatus>('set_vodka_dir', { path: selected });
      renderStatus(st);
      await refreshDetectedMods();
      showToast('VODKA 폴더를 저장했어요.');
    } catch (err) { showToast(String(err)); }
  });
  $('btn-open-vodka').addEventListener('click', () => void handleOpenFolder(currentStatus?.vodka_dir ?? null));
  $('btn-pick-save').addEventListener('click', async () => {
    const selected = await open({ directory: true, multiple: false, title: 'VODKA 데이터 · 세이브 폴더 선택' });
    if (typeof selected !== 'string') return;
    try {
      const res = await invoke<{ data_dir: string; saves_dir: string }>('set_data_dir', { path: selected });
      launcherPrefs.save_dir_override = null;
      await refreshStatus(currentStatus?.vodka_dir ?? null);
      await graphicsCtrl?.reload();
      window.dispatchEvent(new CustomEvent('slvk-settings-changed', { detail: { source: 'paths' } }));
      showToast(`게임 데이터·세이브 폴더를 변경했어요! (${res.saves_dir})`);
    } catch (err) {
      showToast(`세이브 폴더 변경 실패: ${String(err)}`);
    }
  });
  $('btn-reset-save').addEventListener('click', async () => {
    try {
      const res = await invoke<{ data_dir: string; saves_dir: string }>('reset_data_dir');
      launcherPrefs.save_dir_override = null;
      await refreshStatus(currentStatus?.vodka_dir ?? null);
      await graphicsCtrl?.reload();
      window.dispatchEvent(new CustomEvent('slvk-settings-changed', { detail: { source: 'paths' } }));
      showToast(`기본 세이브 경로로 복원했어요. (${res.saves_dir})`);
    } catch (err) {
      showToast(`기본값 복원 실패: ${String(err)}`);
    }
  });
  $('btn-open-save').addEventListener('click', () => void handleOpenFolder(getActiveSaveDir()));
  $('btn-pick-snap').addEventListener('click', async () => {
    const selected = await open({ directory: true, multiple: false, title: '스냅샷 백업 저장 폴더 선택' });
    if (typeof selected !== 'string') return;
    await persistPrefs({ snapshot_dir: selected });
    $('snap-path-text').textContent = selected;
    showToast('스냅샷 백업 폴더를 저장했어요.');
  });
  $('btn-open-snap').addEventListener('click', () => void handleOpenFolder(getEffectiveSnapshotDir()));
  $('btn-pick-cache').addEventListener('click', async () => {
    const selected = await open({ directory: true, multiple: false, title: '셰이더 캐시 폴더 선택' });
    if (typeof selected !== 'string') return;
    await persistPrefs({ cache_dir_override: selected });
    $('cache-path-text').textContent = selected;
    showToast('셰이더 캐시 폴더를 저장했어요.');
  });
  $('btn-open-cache').addEventListener('click', async () => {
    const d = await invoke<string>('get_default_cache_dir');
    void handleOpenFolder(d);
  });
  $('sel-close-behavior').addEventListener('change', (ev) => {
    const val = (ev.target as HTMLSelectElement).value as 'ask' | 'tray' | 'exit';
    void persistPrefs({ close_behavior: val });
    showToast('닫기 버튼 동작을 변경했어요.');
  });

  // Tab shortcut buttons & P1 Quick Settings deep-links
  document.addEventListener('click', (e) => {
    const target = e.target as HTMLElement | null;
    if (!target) return;

    const goTabEl = target.closest<HTMLElement>('[data-go-tab]');
    if (goTabEl?.dataset.goTab) {
      e.preventDefault();
      navigateTo(goTabEl.dataset.goTab, goTabEl.dataset.goSubtab);
      return;
    }

    const gfxJumpEl = target.closest<HTMLElement>('[data-gfx-jump]');
    if (gfxJumpEl?.dataset.gfxJump) {
      e.preventDefault();
      const [subtab, targetKey] = gfxJumpEl.dataset.gfxJump.split(':');
      if (subtab) {
        navigateTo('graphics');
        window.setTimeout(() => {
          graphicsCtrl?.focusSetting(subtab, targetKey || '');
        }, 60);
      }
    }
  });

  setupOnboardingAndHealth();
  setupSplitLaunchMenu();
  window.addEventListener('slvk-vodka-update-state', () => { void refreshHealthPill(); });

  // Korean modal close
  $('btn-ko-close').addEventListener('click', () => $('ko-sheet').classList.add('hidden'));

  // Play / Stop toggle button (게임 시작 ↔ 게임 종료)
  $('btn-launch-official').addEventListener('click', () => {
    if (!currentStatus?.vodka_dir) { showToast('먼저 런처 설정에서 VODKA 폴더를 지정해 주세요.'); return; }
    void invoke('launch_official_vodka_launcher', { vodkaDir: currentStatus.vodka_dir })
      .then(() => showToast('공식 VODKA 런처를 실행했어요.'))
      .catch((e) => showToast(`실행 실패: ${String(e)}`));
  });
  // Pre-Flight pill jump buttons & live refresh listeners
  document.querySelectorAll<HTMLButtonElement>('[data-pf-jump]').forEach((btn) => {
    btn.addEventListener('click', () => {
      const raw = btn.dataset.pfJump || '';
      const [tab, sub] = raw.split(':');
      if (tab) navigateTo(tab, sub || undefined);
    });
  });
  window.addEventListener('slvk-preflight-refresh', () => refreshPreflightStrip());
  window.addEventListener('slvk-settings-changed', () => refreshPreflightStrip());

  // Close <details class="slvk-overflow-menu"> on outside click or menu button pick
  document.addEventListener('click', (ev) => {
    const target = ev.target as HTMLElement | null;
    const pickedItem = target?.closest('.slvk-overflow-panel button');
    document.querySelectorAll<HTMLDetailsElement>('details.slvk-overflow-menu[open]').forEach((menu) => {
      if (pickedItem && menu.contains(pickedItem)) {
        menu.open = false;
      } else if (!target || !menu.contains(target)) {
        menu.open = false;
      }
    });
  });

  // Command Palette (Ctrl+K, Ctrl+1..7, Ctrl+F, /, Ctrl+S)
  setupCommandPalette({
    navigateTo,
    focusGfxSetting: (sub, key) => graphicsCtrl?.focusSetting(sub, key),
    runAction: (actionId) => {
      if (actionId === 'launch') $('btn-launch').click();
      else if (actionId === 'prepare-shaders') document.getElementById('btn-prepare-shaders')?.click();
      else if (actionId === 'check-conflicts') {
        navigateTo('mods', 'core');
        document.getElementById('btn-slvk-check-conflicts')?.click();
      } else if (actionId === 'launch-whitehorse') {
        navigateTo('mods', 'lucia');
        document.getElementById('btn-lucia-apply')?.click();
      } else if (actionId === 'preset-rtx8-dlss5') {
        navigateTo('graphics');
        void graphicsCtrl?.applyPresetById('rtx8-dlss5');
      } else if (actionId === 'cycle-theme') {
        const order: ThemePref[] = ['system', 'light', 'dark'];
        const cur = (localStorage.getItem(THEME_KEY) as ThemePref | null) || 'system';
        const next = order[(order.indexOf(cur) + 1) % order.length];
        localStorage.setItem(THEME_KEY, next);
        applyTheme(next);
        showToast(`테마를 '${next === 'system' ? '시스템' : next === 'light' ? '주간' : '야간'}'(으)로 전환했어요.`);
      } else if (actionId === 'run-diag') {
        navigateTo('diag', 'overview');
      }
    },
    onSaveShortcut: () => {
      if (document.getElementById('panel-graphics')?.classList.contains('active')) {
        document.getElementById('btn-save-graphics')?.click();
      } else if (document.getElementById('panel-kbm')?.classList.contains('active')) {
        const tkActive = document.querySelector('.subpanel[data-subtab-group="kbm"][data-subtab="truekeys"].active');
        if (tkActive) document.getElementById('btn-tk-save')?.click();
        else document.getElementById('btn-kbm-save')?.click();
      }
    },
  });

  // [H9] Launch in-flight lock + autoMinimize support
  let launchInFlight = false;
  $('btn-launch').addEventListener('click', async () => {
    if (vodkaSuite?.isRunning()) {
      const ok = await askConfirm('게임을 종료할까요?', '실행 중인 vodka.exe 프로세스를 종료해요.', '게임 종료');
      if (!ok) return;
      try {
        await invoke('stop_vodka');
        await vodkaSuite.pollTelemetry();
        showToast('게임을 종료했어요.');
      } catch (e) { showToast(String(e), 'error'); }
      return;
    }
    if (!currentStatus?.vodka_dir) {
      showToast('먼저 런처 설정에서 VODKA 폴더를 지정해 주세요.', 'warn');
      return;
    }
    if (launchInFlight) return;
    launchInFlight = true;
    const btn = $('btn-launch') as HTMLButtonElement;
    btn.disabled = true;
    try {
      const pid = await invoke<number>('launch_vodka_direct', { vodkaDir: currentStatus.vodka_dir });
      showToast(`게임을 시작했어요! (PID ${pid})`, 'ok');
      void vodkaSuite?.pollTelemetry();
      try {
        const launchCfg = await invoke<Record<string, unknown>>('get_vodka_graphics');
        if (launchCfg?.autoMinimize !== false) {
          void getCurrentWindow().minimize();
        }
      } catch { /* ignore minimize read failure */ }
    } catch (e) {
      showToast(`실행 실패: ${String(e)}`, 'error');
    } finally {
      launchInFlight = false;
      btn.disabled = false;
    }
  });

  // Bootstrap
  void (async () => {
    await loadPrefs();
    await refreshStatus(null);
    await refreshDetectedMods();
    await slvkCtrl?.refreshNativeMods();
    await slvkCtrl?.refreshSafeAndCrash();
    await refreshMods();
    invoke<string>('get_ko_source_url').then((u) => {
      if (u) ($('ko-url-input') as HTMLInputElement).value = u;
    }).catch(() => {});
  })();
}

window.addEventListener('DOMContentLoaded', init);
