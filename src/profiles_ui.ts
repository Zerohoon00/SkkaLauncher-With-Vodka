// src/profiles_ui.ts
// VODKA v0.8.1 shareable settings profiles bar (launcher-config.json activeProfile/profiles)
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";

interface ProfilesState {
  active_profile: string;
  profiles: string[];
}

export interface ProfilesBarOptions {
  getDataDir: () => string | null;
  showToast: (msg: string) => void;
  askConfirm?: (title: string, body: string, okText?: string) => Promise<boolean>;
  beforeMutate?: () => Promise<void>;
  onProfileChanged: () => Promise<void>;
}

export interface ProfilesBarController {
  reload: () => Promise<void>;
}

type EditorMode = "create" | "rename" | null;

function formatErr(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

export function setupProfilesBar(opts: ProfilesBarOptions): ProfilesBarController {
  const select = document.getElementById("gfx-profile-select") as HTMLSelectElement | null;
  const newBtn = document.getElementById("btn-profile-new") as HTMLButtonElement | null;
  const renameBtn = document.getElementById("btn-profile-rename") as HTMLButtonElement | null;
  const deleteBtn = document.getElementById("btn-profile-delete") as HTMLButtonElement | null;
  const exportBtn = document.getElementById("btn-profile-export") as HTMLButtonElement | null;
  const importBtn = document.getElementById("btn-profile-import") as HTMLButtonElement | null;
  const editor = document.getElementById("gfx-profile-editor") as HTMLElement | null;
  const nameInput = document.getElementById("gfx-profile-name-input") as HTMLInputElement | null;
  const okBtn = document.getElementById("btn-profile-editor-ok") as HTMLButtonElement | null;
  const cancelBtn = document.getElementById("btn-profile-editor-cancel") as HTMLButtonElement | null;

  let activeProfile = "Default";
  let editorMode: EditorMode = null;
  let busy = false;

  const dataDirArg = (): string => opts.getDataDir()?.trim() ?? "";

  const setBusy = (next: boolean): void => {
    busy = next;
    const isDefault = activeProfile.toLowerCase() === "default";
    if (select) select.disabled = next;
    if (newBtn) newBtn.disabled = next;
    if (renameBtn) renameBtn.disabled = next || isDefault;
    if (deleteBtn) deleteBtn.disabled = next || isDefault;
    if (exportBtn) exportBtn.disabled = next;
    if (importBtn) importBtn.disabled = next;
    if (okBtn) okBtn.disabled = next;
  };

  const render = (state: ProfilesState): void => {
    activeProfile = state.active_profile || "Default";
    if (select) {
      select.innerHTML = "";
      const names = state.profiles?.length ? state.profiles : ["Default"];
      for (const name of names) {
        const option = document.createElement("option");
        option.value = name;
        option.textContent = name === "Default" ? "Default (기본값)" : name;
        select.appendChild(option);
      }
      select.value = activeProfile;
    }
    setBusy(busy);
  };

  const closeEditor = (): void => {
    editorMode = null;
    if (editor) editor.classList.add("hidden");
    if (nameInput) nameInput.value = "";
  };

  const openEditor = (mode: "create" | "rename"): void => {
    editorMode = mode;
    if (editor) editor.classList.remove("hidden");
    if (nameInput) {
      nameInput.value = mode === "rename" ? activeProfile : "";
      nameInput.placeholder =
        mode === "rename"
          ? "새 프로파일 이름 입력"
          : "프로파일 이름 (예: 화질 우선, 60프레임)";
      nameInput.focus();
      nameInput.select();
    }
  };

  const reload = async (): Promise<void> => {
    try {
      const state = await invoke<ProfilesState>("list_vodka_profiles");
      render(state);
    } catch {
      render({ active_profile: "Default", profiles: ["Default"] });
    }
  };

  const runAction = async (fn: () => Promise<void>): Promise<void> => {
    if (busy) return;
    setBusy(true);
    try {
      await fn();
    } catch (err) {
      opts.showToast(formatErr(err));
      await reload();
    } finally {
      setBusy(false);
    }
  };

  select?.addEventListener("change", () => {
    const next = select.value;
    if (!next || next === activeProfile) return;
    void runAction(async () => {
      await opts.beforeMutate?.();
      const state = await invoke<ProfilesState>("switch_vodka_profile", {
        name: next,
        dataDir: dataDirArg(),
      });
      render(state);
      await opts.onProfileChanged();
      opts.showToast(`'${state.active_profile}' 프로파일로 전환했어요.`);
    });
  });

  newBtn?.addEventListener("click", () => {
    if (editorMode === "create") closeEditor();
    else openEditor("create");
  });

  renameBtn?.addEventListener("click", () => {
    if (activeProfile.toLowerCase() === "default") return;
    if (editorMode === "rename") closeEditor();
    else openEditor("rename");
  });

  cancelBtn?.addEventListener("click", closeEditor);

  const submitEditor = (): void => {
    const name = nameInput?.value.trim() ?? "";
    if (!name) {
      opts.showToast("프로파일 이름을 입력해 주세요.");
      return;
    }
    const mode = editorMode;
    if (!mode) return;
    void runAction(async () => {
      await opts.beforeMutate?.();
      if (mode === "create") {
        const state = await invoke<ProfilesState>("save_vodka_profile", {
          name,
          dataDir: dataDirArg(),
        });
        render(state);
        closeEditor();
        opts.showToast(`현재 설정을 '${state.active_profile}' 프로파일로 저장했어요.`);
      } else {
        const state = await invoke<ProfilesState>("rename_vodka_profile", {
          oldName: activeProfile,
          newName: name,
        });
        render(state);
        closeEditor();
        opts.showToast(`프로파일 이름을 '${state.active_profile}'(으)로 바꿨어요.`);
      }
    });
  };

  okBtn?.addEventListener("click", submitEditor);
  nameInput?.addEventListener("keydown", (ev) => {
    if (ev.key === "Enter") {
      ev.preventDefault();
      submitEditor();
    } else if (ev.key === "Escape") {
      ev.preventDefault();
      closeEditor();
    }
  });

  deleteBtn?.addEventListener("click", () => {
    if (activeProfile.toLowerCase() === "default") return;
    const target = activeProfile;
    void runAction(async () => {
      const ok = opts.askConfirm
        ? await opts.askConfirm(
            `'${target}' 프로파일을 삭제할까요?`,
            "삭제하면 기본값(Default)으로 전환되며 로컬 옵션(언어·DLC·경로)은 유지돼요.",
            "삭제하기"
          )
        : true;
      if (!ok) return;
      const state = await invoke<ProfilesState>("delete_vodka_profile", {
        name: target,
        dataDir: dataDirArg(),
      });
      render(state);
      closeEditor();
      await opts.onProfileChanged();
      opts.showToast(`'${target}' 프로파일을 삭제했어요.`);
    });
  });

  exportBtn?.addEventListener("click", () => {
    void runAction(async () => {
      await opts.beforeMutate?.();
      const safeName = activeProfile.replace(/[\\/:*?"<>|]/g, "_");
      const destPath = await save({
        defaultPath: `${safeName}.json`,
        filters: [{ name: "VODKA Profile", extensions: ["json"] }],
      });
      if (!destPath) return;
      const msg = await invoke<string>("export_vodka_profile", {
        name: activeProfile,
        destPath,
        dataDir: dataDirArg(),
      });
      opts.showToast(msg);
    });
  });

  importBtn?.addEventListener("click", () => {
    void runAction(async () => {
      const selected = await open({
        multiple: false,
        filters: [{ name: "VODKA Profile", extensions: ["json"] }],
      });
      const srcPath = Array.isArray(selected) ? selected[0] : selected;
      if (!srcPath) return;
      await opts.beforeMutate?.();
      const state = await invoke<ProfilesState>("import_vodka_profile", {
        srcPath,
        dataDir: dataDirArg(),
      });
      render(state);
      await opts.onProfileChanged();
      opts.showToast(`'${state.active_profile}' 프로파일을 가져와 적용했어요.`);
    });
  });

  void reload();
  return { reload };
}
