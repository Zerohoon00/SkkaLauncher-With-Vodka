import { invoke } from "@tauri-apps/api/core";
import { save } from "@tauri-apps/plugin-dialog";

interface NativeModInfo {
  name: string;
  rel_path: string;
  kind: string;
  size_bytes: number;
  enabled: boolean;
  is_host: boolean;
  left_to_host: boolean;
}

interface CacheEntry {
  id: string;
  label: string;
  path: string;
  size_bytes: number;
  file_count: number;
}

interface SnapshotItem {
  file_name: string;
  full_path: string;
  size_bytes: number;
  modified_secs: number;
  pinned: boolean;
  memo: string;
}

interface CrashSummary {
  has_crash: boolean;
  dump_count: number;
  recent_lines: string[];
}

export interface SlvkFeaturesCtx {
  getVodkaDir: () => string | null;
  getSaveDir: () => string | null;
  getSnapshotDir: () => string | null;
  showToast: (msg: string) => void;
  askConfirm: (title: string, body: string, okText?: string) => Promise<boolean>;
  refreshStatus: () => Promise<void>;
  refreshDiag: () => Promise<void>;
}

function fmtBytes(bytes: number): string {
  if (bytes <= 0) return "0 KB";
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

function fmtStamp(): string {
  const d = new Date();
  return `${d.getFullYear()}${String(d.getMonth() + 1).padStart(2, "0")}${String(d.getDate()).padStart(2, "0")}-${String(d.getHours()).padStart(2, "0")}${String(d.getMinutes()).padStart(2, "0")}`;
}

function fmtEpoch(secs: number): string {
  if (!secs) return "-";
  const d = new Date(secs * 1000);
  return `${d.getFullYear()}.${String(d.getMonth() + 1).padStart(2, "0")}.${String(d.getDate()).padStart(2, "0")} ${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

export function setupSlvkFeatures(ctx: SlvkFeaturesCtx) {
  const el = (id: string) => document.getElementById(id);

  // 1. Native Mods (vodka-0.7.0 mods\ + ViceHook host detection)
  const refreshNativeMods = async () => {
    const dir = ctx.getVodkaDir();
    const wrap = el("native-mod-list");
    if (!dir || !wrap) return;
    try {
      const list = await invoke<NativeModInfo[]>("scan_native_mods", { vodkaDir: dir });
      if (list.length === 0) {
        wrap.innerHTML = '<div class="empty-state">mods 폴더에서 감지된 네이티브 모드(.dll/.asi)가 없어요.</div>';
        return;
      }
      wrap.innerHTML = "";
      for (const m of list) {
        const row = document.createElement("div");
        row.className = "detected-row";
        const info = document.createElement("div");
        const title = document.createElement("div");
        title.className = "mod-card-title";
        title.textContent = m.name.replace(/\.disabled$/i, "");
        if (m.is_host) {
          const b = document.createElement("span");
          b.className = "host-badge";
          b.style.marginLeft = "6px";
          b.textContent = "플러그인 호스트";
          title.appendChild(b);
        } else if (m.left_to_host) {
          const b = document.createElement("span");
          b.className = "host-badge";
          b.style.marginLeft = "6px";
          b.textContent = "ViceHook 로드";
          title.appendChild(b);
        }
        const meta = document.createElement("div");
        meta.className = "mod-card-repo";
        meta.textContent = `${m.kind} · ${m.rel_path} · ${fmtBytes(m.size_bytes)}`;
        info.append(title, meta);

        const right = document.createElement("div");
        right.className = "inline-actions";
        const pill = document.createElement("span");
        pill.className = `status-pill ${m.enabled ? "ok" : "warn"}`;
        pill.textContent = m.enabled ? "활성" : "꺼짐";
        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = "btn btn-soft btn-sm";
        btn.textContent = m.enabled ? "끄기" : "켜기";
        btn.addEventListener("click", async () => {
          try {
            await invoke<string>("toggle_detected_mod", { vodkaDir: dir, relPath: m.rel_path, enable: !m.enabled });
            await refreshNativeMods();
          } catch (e) { ctx.showToast(String(e)); }
        });
        right.append(pill, btn);
        row.append(info, right);
        wrap.appendChild(row);
      }
    } catch (e) {
      ctx.showToast(`네이티브 모드 스캔 실패: ${String(e)}`);
    }
  };

  // 2. Cache Management
  const refreshCache = async () => {
    const grid = el("cache-grid");
    if (!grid) return;
    try {
      const entries = await invoke<CacheEntry[]>("get_cache_status");
      grid.innerHTML = "";
      for (const c of entries) {
        const label = document.createElement("label");
        label.className = "cache-item";
        const chk = document.createElement("input");
        chk.type = "checkbox";
        chk.value = c.id;
        chk.checked = c.id === "shaders" || c.id === "pipelines";
        const info = document.createElement("div");
        info.className = "cache-item-info";
        const t = document.createElement("div");
        t.className = "cache-item-label";
        t.textContent = c.label;
        const m = document.createElement("div");
        m.className = "cache-item-meta";
        m.textContent = `${fmtBytes(c.size_bytes)} · ${c.file_count}개 파일`;
        info.append(t, m);
        label.append(chk, info);
        grid.appendChild(label);
      }
    } catch (e) {
      ctx.showToast(String(e));
    }
  };

  // 3. Safe Mode & Crash Banner
  const refreshSafeAndCrash = async () => {
    const dir = ctx.getVodkaDir();
    if (!dir) return;
    try {
      const safeOn = await invoke<boolean>("is_safe_mode_active", { vodkaDir: dir });
      el("btn-restore-safe")?.classList.toggle("hidden", !safeOn);
      el("btn-safe-mode")?.classList.toggle("hidden", safeOn);
    } catch { /* ignore */ }

    let lastCrashSig = "";
    try {
      const cs = await invoke<CrashSummary>("detect_crashes", { vodkaDir: dir });
      const banner = el("crash-banner");
      lastCrashSig = cs.has_crash
        ? `${cs.dump_count}:${cs.recent_lines.length}:${cs.recent_lines[cs.recent_lines.length - 1] ?? ""}`
        : "";
      const dismissedSig = localStorage.getItem("slvk-crash-dismissed") || "";
      const shouldShow = cs.has_crash && lastCrashSig !== dismissedSig;
      banner?.classList.toggle("hidden", !shouldShow);
      const desc = el("crash-banner-desc");
      if (desc && shouldShow) {
        desc.textContent = `크래시 덤프 ${cs.dump_count}개 · 로그 기록이 감지되었어요. 익명 진단 번들을 생성하거나 닫을 수 있어요.`;
      }
      const dismissBtn = el("btn-dismiss-crash");
      if (dismissBtn) {
        dismissBtn.onclick = () => {
          localStorage.setItem("slvk-crash-dismissed", lastCrashSig);
          banner?.classList.add("hidden");
          ctx.showToast("새 크래시가 발생하기 전까지 알림을 숨겨요.");
        };
      }
    } catch { /* ignore */ }
  };

  // 4. Snapshot Manager
  const refreshSnapshots = async () => {
    const snapDir = ctx.getSnapshotDir();
    const wrap = el("snap-list");
    if (!wrap) return;
    if (!snapDir) {
      wrap.innerHTML = '<div class="empty-state">런처 설정에서 세이브/스냅샷 폴더를 확인해 주세요.</div>';
      return;
    }
    try {
      const items = await invoke<SnapshotItem[]>("list_snapshots", { snapDir });
      if (items.length === 0) {
        wrap.innerHTML = '<div class="empty-state">아직 저장된 자동 스냅샷이 없어요.</div>';
        return;
      }
      wrap.innerHTML = "";
      for (const item of items) {
        const card = document.createElement("div");
        card.className = `snap-item${item.pinned ? " pinned" : ""}`;
        const head = document.createElement("div");
        head.className = "snap-item-head";
        const info = document.createElement("div");
        const name = document.createElement("div");
        name.className = "mod-card-title";
        name.textContent = `${item.pinned ? "📌 " : ""}${item.file_name}`;
        const meta = document.createElement("div");
        meta.className = "mod-card-repo num";
        meta.textContent = `${fmtEpoch(item.modified_secs)} · ${fmtBytes(item.size_bytes)}`;
        info.append(name, meta);

        const actions = document.createElement("div");
        actions.className = "inline-actions";
        const pinBtn = document.createElement("button");
        pinBtn.type = "button";
        pinBtn.className = `btn btn-soft btn-sm${item.pinned ? " btn-active-on" : ""}`;
        pinBtn.textContent = item.pinned ? "고정 해제" : "핀 고정";
        pinBtn.addEventListener("click", async () => {
          try {
            await invoke("update_snapshot_meta", { snapDir, fileName: item.file_name, pinned: !item.pinned, memo: memoInput.value });
            await refreshSnapshots();
          } catch (e) { ctx.showToast(String(e)); }
        });

        const restoreBtn = document.createElement("button");
        restoreBtn.type = "button";
        restoreBtn.className = "btn btn-primary btn-sm";
        restoreBtn.textContent = "복원";
        restoreBtn.addEventListener("click", async () => {
          const saveDir = ctx.getSaveDir();
          if (!saveDir) return;
          const ok = await ctx.askConfirm("이 스냅샷으로 복원할까요?", `${item.file_name}\n현재 세이브는 먼저 자동 백업돼요.`, "복원하기");
          if (!ok) return;
          try {
            await invoke("import_saves", { saveDir, srcZip: item.full_path });
            await ctx.refreshStatus();
            ctx.showToast("스냅샷을 복원했어요!");
          } catch (e) { ctx.showToast(String(e)); }
        });

        const delBtn = document.createElement("button");
        delBtn.type = "button";
        delBtn.className = "btn btn-danger-soft btn-sm";
        delBtn.textContent = "삭제";
        delBtn.disabled = item.pinned;
        delBtn.addEventListener("click", async () => {
          try {
            await invoke("delete_snapshot", { snapDir, fileName: item.file_name });
            await refreshSnapshots();
            ctx.showToast("스냅샷을 삭제했어요.");
          } catch (e) { ctx.showToast(String(e)); }
        });

        actions.append(pinBtn, restoreBtn, delBtn);
        head.append(info, actions);

        const memoInput = document.createElement("input");
        memoInput.type = "text";
        memoInput.className = "snap-memo-input";
        memoInput.placeholder = "스냅샷 메모 입력 후 Enter";
        memoInput.value = item.memo || "";
        memoInput.addEventListener("keydown", async (ev) => {
          if (ev.key !== "Enter") return;
          try {
            await invoke("update_snapshot_meta", { snapDir, fileName: item.file_name, pinned: item.pinned, memo: memoInput.value });
            ctx.showToast("메모를 저장했어요.");
          } catch (e) { ctx.showToast(String(e)); }
        });

        card.append(head, memoInput);
        wrap.appendChild(card);
      }
    } catch (e) {
      ctx.showToast(String(e));
    }
  };

  // Bundle helper
  const makeBundle = async () => {
    const dir = ctx.getVodkaDir();
    if (!dir) return;
    const b1 = el("btn-diag-bundle") as HTMLButtonElement | null;
    const b2 = el("btn-diag-bundle-banner") as HTMLButtonElement | null;
    if (b1) b1.disabled = true;
    if (b2) b2.disabled = true;
    try {
      const destZip = await save({
        title: "익명화 진단 번들 저장",
        defaultPath: `SLVK-DiagBundle-${fmtStamp()}.zip`,
        filters: [{ name: "ZIP", extensions: ["zip"] }],
      });
      if (!destZip) return;
      ctx.showToast("진단 번들을 생성하고 있어요...");
      const msg = await invoke<string>("create_diag_bundle", { vodkaDir: dir, destZip });
      ctx.showToast(msg);
    } catch (e) {
      ctx.showToast(String(e));
    } finally {
      if (b1) b1.disabled = false;
      if (b2) b2.disabled = false;
    }
  };

  // Wire buttons
  el("btn-scan-cache")?.addEventListener("click", () => {
    const grid = el("cache-grid");
    if (grid) grid.innerHTML = '<div class="empty-state" style="grid-column: 1 / -1">백그라운드에서 캐시 용량을 계산 중이에요...</div>';
    void refreshCache();
  });
  el("btn-scan-native")?.addEventListener("click", () => void refreshNativeMods());
  el("btn-refresh-snaps")?.addEventListener("click", () => void refreshSnapshots());
  el("btn-diag-bundle")?.addEventListener("click", () => void makeBundle());
  el("btn-diag-bundle-banner")?.addEventListener("click", () => void makeBundle());

  el("btn-auto-fix")?.addEventListener("click", async () => {
    const dir = ctx.getVodkaDir();
    if (!dir) return;
    try {
      const actions = await invoke<string[]>("auto_fix_diagnostics", { vodkaDir: dir });
      await ctx.refreshStatus();
      await ctx.refreshDiag();
      ctx.showToast(actions.length > 0 ? `자동 복구 완료: ${actions.join(", ")}` : "복구가 필요한 항목이 없었어요.");
    } catch (e) { ctx.showToast(String(e)); }
  });

  el("btn-safe-mode")?.addEventListener("click", async () => {
    const dir = ctx.getVodkaDir();
    if (!dir) return;
    const ok = await ctx.askConfirm(
      "순정 안전 모드로 실행할까요?",
      "dxgi.dll과 d3d12.dll을 임시로 .safe-bak으로 옮기고 VODKA를 실행해요.\n종료 후 [원래대로 복원] 버튼으로 되돌릴 수 있어요.",
      "안전 모드로 실행"
    );
    if (!ok) return;
    try {
      await invoke("launch_safe_mode", { vodkaDir: dir });
      await refreshSafeAndCrash();
      await ctx.refreshStatus();
      ctx.showToast("순정 안전 모드로 실행했어요!");
    } catch (e) { ctx.showToast(String(e)); }
  });

  el("btn-restore-safe")?.addEventListener("click", async () => {
    const dir = ctx.getVodkaDir();
    if (!dir) return;
    try {
      await invoke("restore_safe_mode", { vodkaDir: dir });
      await refreshSafeAndCrash();
      await ctx.refreshStatus();
      ctx.showToast("모드 DLL을 원래대로 복원했어요!");
    } catch (e) { ctx.showToast(String(e)); }
  });

  el("btn-backup-cache")?.addEventListener("click", async () => {
    const destZip = await save({
      title: "셰이더·파이프라인 캐시 백업",
      defaultPath: `SLVK-CacheBackup-${fmtStamp()}.zip`,
      filters: [{ name: "ZIP", extensions: ["zip"] }],
    });
    if (!destZip) return;
    try {
      const msg = await invoke<string>("backup_cache", { destZip });
      ctx.showToast(msg);
    } catch (e) { ctx.showToast(String(e)); }
  });

  el("btn-clear-cache")?.addEventListener("click", async () => {
    const ids = Array.from(document.querySelectorAll<HTMLInputElement>("#cache-grid input[type='checkbox']:checked")).map((i) => i.value);
    if (ids.length === 0) { ctx.showToast("비울 캐시 항목을 선택해 주세요."); return; }
    const ok = await ctx.askConfirm("선택한 캐시를 비울까요?", `선택: ${ids.join(", ")}\n다음 실행 시 다시 컴파일될 수 있어요.`, "비우기");
    if (!ok) return;
    try {
      const freed = await invoke<number>("clear_cache", { ids });
      await refreshCache();
      ctx.showToast(`캐시 정리 완료! (${fmtBytes(freed)} 확보)`);
    } catch (e) { ctx.showToast(String(e)); }
  });

  return { refreshNativeMods, refreshCache, refreshSafeAndCrash, refreshSnapshots };
}
