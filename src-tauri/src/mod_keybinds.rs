// src-tauri/src/mod_keybinds.rs
// TrueKeys (truekeys.ini + Gall binding preset) & full per-mod hotkey editor + conflict detector
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use crate::mod_registry::{
    collect_bindings_ini_paths, ensure_truekeys_vodka_on, is_truekeys_hooked_in_game_dir,
    parse_bindings_enabled, parse_truekeys_status_problems, resolve_game_dir,
    sync_vodka_bindings_for_truekeys, truekeys_has_vodka_on,
};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const GALL_TRUEKEYS_PRESET: &str = include_str!("../assets/truekeys_gall.ini");
const DEFAULT_TRUEKEYS_PRESET: &str = include_str!("../assets/truekeys_default.ini");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrueKeysBindingRow {
    pub line_index: usize,
    pub section: String,
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrueKeysConfigPayload {
    pub installed: bool,
    pub enabled: bool,
    pub ini_exists: bool,
    pub ini_path: String,
    pub game_dir: Option<String>,
    pub hooked_in_game_dir: bool,
    pub amd_loader_present: bool,
    pub status_txt: Option<String>,
    pub status_problems: u32,
    pub vodka_kbm_enabled: Option<bool>,
    pub active_preset: String, // "default" | "gall" | "custom"
    pub raw_text: String,
    pub sections: BTreeMap<String, BTreeMap<String, String>>,
    pub bindings: Vec<TrueKeysBindingRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModHotkeyEntry {
    pub mod_id: String,
    pub mod_name: String,
    pub key_id: String,
    pub section: String,
    pub action: String,
    pub description: String,
    pub key_name: String,
    pub config_path: String,
    pub editable: bool,
    pub conflict_with: Vec<String>,
}

fn parse_ini(raw: &str) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut map: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut sec = "General".to_string();
    for line in raw.trim_start_matches('\u{feff}').lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with([';', '#']) {
            continue;
        }
        if t.starts_with('[') && t.ends_with(']') {
            sec = t[1..t.len() - 1].trim().to_string();
            map.entry(sec.clone()).or_default();
        } else if let Some((k, v)) = t.split_once('=') {
            let val = v.split([';', '#']).next().unwrap_or("").trim();
            map.entry(sec.clone())
                .or_default()
                .insert(k.trim().to_string(), val.to_string());
        }
    }
    map
}

fn parse_truekeys_bindings(raw: &str) -> Vec<TrueKeysBindingRow> {
    let mut rows = Vec::new();
    let mut sec = "General".to_string();
    for (idx, line) in raw.trim_start_matches('\u{feff}').lines().enumerate() {
        let t = line.trim();
        if t.is_empty() || t.starts_with([';', '#']) {
            continue;
        }
        if t.starts_with('[') && t.ends_with(']') {
            sec = t[1..t.len() - 1].trim().to_string();
            continue;
        }
        let sec_l = sec.to_ascii_lowercase();
        if sec_l == "options" || sec_l == "mouse" || sec_l == "groups" {
            continue;
        }
        if let Some((k, v)) = t.split_once('=') {
            let key = k.trim().to_string();
            let val = v.split('#').next().unwrap_or("").trim().to_string();
            if !key.is_empty() {
                rows.push(TrueKeysBindingRow {
                    line_index: idx,
                    section: sec.clone(),
                    key,
                    value: val,
                });
            }
        }
    }
    rows
}

fn detect_vodka_kbm_enabled(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    data_dir: Option<&Path>,
) -> Option<bool> {
    let mut saw_false = false;
    for p in collect_bindings_ini_paths(vodka_dir, game_dir, data_dir) {
        if let Ok(raw) = fs::read_to_string(&p) {
            match parse_bindings_enabled(&raw) {
                Some(true) => return Some(true),
                Some(false) => saw_false = true,
                None => {}
            }
        }
    }
    if saw_false {
        Some(false)
    } else {
        None
    }
}

fn normalize_preset_cmp(s: &str) -> String {
    s.trim_start_matches('\u{feff}').replace("\r\n", "\n").trim().to_string()
}

fn resolve_truekeys_ini_path(vodka_dir: &Path, game_dir: Option<&Path>) -> (PathBuf, Option<PathBuf>) {
    let resolved_gd = resolve_game_dir(vodka_dir, game_dir);
    if let Some(gd) = resolved_gd {
        (gd.join("truekeys.ini"), Some(gd))
    } else {
        (vodka_dir.join("truekeys.ini"), None)
    }
}

fn read_truekeys_source_text(vodka_dir: &Path, game_dir: Option<&Path>) -> (String, bool) {
    if let Some(gd) = game_dir {
        let p = gd.join("truekeys.ini");
        if p.is_file() {
            if let Ok(s) = fs::read_to_string(&p) {
                return (s, true);
            }
        }
    }
    let bak = vodka_dir.join("truekeys.ini.slvk_backup");
    if bak.is_file() {
        if let Ok(s) = fs::read_to_string(&bak) {
            return (s, false);
        }
    }
    let legacy = vodka_dir.join("truekeys.ini");
    if legacy.is_file() {
        if let Ok(s) = fs::read_to_string(&legacy) {
            return (s, false);
        }
    }
    (DEFAULT_TRUEKEYS_PRESET.to_string(), false)
}

fn sync_orig_game_truekeys_ini(vodka_dir: &Path, game_dir: &Path, content: &str) {
    if let Some(orig_gd) = crate::lucia::resolve_original_game_dir(vodka_dir, Some(game_dir)) {
        let ca = orig_gd.canonicalize().unwrap_or_else(|_| orig_gd.clone());
        let cb = game_dir.canonicalize().unwrap_or_else(|_| game_dir.to_path_buf());
        if !ca.to_string_lossy().eq_ignore_ascii_case(&cb.to_string_lossy()) {
            let orig_ini = orig_gd.join("truekeys.ini");
            if orig_ini.is_file() {
                let _ = fs::write(orig_ini, content);
            }
        }
    }
}

fn save_truekeys_to_targets(vodka_dir: &Path, game_dir: &Path, content: &str) -> Result<PathBuf> {
    let ini_path = game_dir.join("truekeys.ini");
    if ini_path.is_file() {
        let _ = fs::copy(&ini_path, game_dir.join("truekeys.ini.skka.bak"));
    }
    fs::write(&ini_path, content)
        .with_context(|| format!("truekeys.ini 저장 실패: {}", ini_path.display()))?;
    let _ = fs::write(vodka_dir.join("truekeys.ini.slvk_backup"), content);
    sync_orig_game_truekeys_ini(vodka_dir, game_dir, content);
    Ok(ini_path)
}

fn require_game_dir_for_truekeys(vodka_dir: &Path, game_dir: Option<&Path>) -> Result<PathBuf> {
    resolve_game_dir(vodka_dir, game_dir).context(
        "게임 원본 폴더가 지정되지 않았습니다. 런처 설정에서 game_scarlett_master.exe가 있는 게임 원본 폴더를 먼저 지정해 주세요.",
    )
}

fn read_status_txt_snippet(game_dir: &Path) -> Option<String> {
    let p = game_dir.join("truekeys-status.txt");
    let raw = fs::read_to_string(p).ok()?;
    let trimmed = raw.trim().replace(['\r', '\n'], " ");
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.chars().take(300).collect())
    }
}

/// Install/hook TrueKeys into `game_dir` using `truekeys.exe --install <game_dir> --vodka`,
/// preserving existing user/Gall `truekeys.ini` and enforcing `vodka = on` + `bindings.ini Enabled = 0`.
pub fn run_truekeys_cli_install(
    vodka_dir: &Path,
    game_dir: &Path,
    data_dir: Option<&Path>,
) -> Result<String> {
    if crate::mod_updater::is_game_or_vodka_running() {
        bail!("게임 또는 VODKA가 실행 중입니다. 완전히 종료한 뒤 TrueKeys를 설치·업데이트해 주세요.");
    }

    let amd_loader = game_dir.join("amd_fidelityfx_loader_xbox.dll");
    let amd_orig = game_dir.join("amd_fidelityfx_loader_xbox_original.dll");
    if !amd_loader.is_file() && !amd_orig.is_file() {
        bail!(
            "선택한 게임 폴더({})에 amd_fidelityfx_loader_xbox.dll이 없습니다. VODKA 폴더가 아닌 game_scarlett_master.exe가 있는 게임 원본 폴더를 지정해 주세요.",
            game_dir.display()
        );
    }

    let tk_dll = vodka_dir.join("truekeys.dll");
    let tk_dis = vodka_dir.join("truekeys.dll.disabled");
    if !tk_dll.is_file() && tk_dis.is_file() {
        fs::rename(&tk_dis, &tk_dll).context("truekeys.dll 복구 실패")?;
    }
    let tk_exe = vodka_dir.join("truekeys.exe");
    if !tk_exe.is_file() || !tk_dll.is_file() {
        bail!("VODKA 폴더에 truekeys.exe 및 truekeys.dll이 없습니다. 모드 탭에서 TrueKeys를 먼저 설치해 주세요.");
    }

    crate::mod_updater::strip_zone_identifier_file(&tk_exe);
    crate::mod_updater::strip_zone_identifier_file(&tk_dll);

    // Seed game_dir/truekeys.ini ONLY if missing so truekeys.exe::ini::upgrade can migrate it cleanly
    let game_ini = game_dir.join("truekeys.ini");
    let backup_ini = vodka_dir.join("truekeys.ini.slvk_backup");
    let legacy_ini = vodka_dir.join("truekeys.ini");
    if !game_ini.is_file() {
        let seed: Option<String> = [backup_ini.as_path(), legacy_ini.as_path()]
            .into_iter()
            .find_map(|p| p.is_file().then(|| fs::read_to_string(p).ok()).flatten())
            .filter(|s| !s.trim().is_empty());
        if let Some(prev) = seed {
            let _ = fs::write(&game_ini, prev);
        }
    }

    let mut cmd = Command::new(&tk_exe);
    cmd.arg("--install")
        .arg(game_dir)
        .arg("--vodka")
        .current_dir(vodka_dir);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let output = cmd.output().context("truekeys.exe --install 실행 실패")?;

    let hooked = is_truekeys_hooked_in_game_dir(game_dir);
    if !output.status.success() || !hooked {
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let combined = format!("{stdout} {stderr}").to_ascii_lowercase();
        let hint = if combined.contains("sha-256") || combined.contains("truekeys.dll") {
            " · 힌트: truekeys.exe와 truekeys.dll 버전이 다릅니다. 온라인 업데이트로 재설치해 주세요."
        } else if combined.contains("no supported game exe") {
            " · 힌트: 지원되지 않는 game_scarlett_master.exe 빌드입니다."
        } else {
            ""
        };
        bail!(
            "TrueKeys 게임 폴더 설치 실패 (exit {:?}): {} {}{}",
            output.status.code(),
            stdout,
            stderr,
            hint
        );
    }

    // Keep official upgraded truekeys.ini untouched except enforcing vodka = on if missing/off
    let resulting_ini = fs::read_to_string(&game_ini)
        .unwrap_or_else(|_| DEFAULT_TRUEKEYS_PRESET.to_string());
    let final_ini = if truekeys_has_vodka_on(&resulting_ini) {
        resulting_ini
    } else {
        let fixed = ensure_truekeys_vodka_on(&resulting_ini);
        save_truekeys_to_targets(vodka_dir, game_dir, &fixed)?;
        fixed
    };
    let _ = fs::write(&backup_ini, &final_ini);
    sync_orig_game_truekeys_ini(vodka_dir, game_dir, &final_ini);

    let sync = sync_vodka_bindings_for_truekeys(vodka_dir, Some(game_dir), data_dir, true)?;
    Ok(format!(
        "TrueKeys 게임 폴더 설치 완료 (공식 INI 업그레이드 · vodka = on · {}) · {sync}",
        game_dir.display()
    ))
}

/// Uninstall TrueKeys hook from `game_dir` while backing up `truekeys.ini` so user bindings are never lost.
pub fn run_truekeys_cli_uninstall(
    vodka_dir: &Path,
    game_dir: &Path,
    data_dir: Option<&Path>,
) -> Result<String> {
    let game_ini = game_dir.join("truekeys.ini");
    if game_ini.is_file() {
        if let Ok(raw) = fs::read_to_string(&game_ini) {
            if !raw.trim().is_empty() {
                let _ = fs::write(vodka_dir.join("truekeys.ini.slvk_backup"), raw);
            }
        }
    }

    if is_truekeys_hooked_in_game_dir(game_dir) {
        let tk_exe = vodka_dir.join("truekeys.exe");
        let mut cli_ok = false;
        if tk_exe.is_file() {
            let mut cmd = Command::new(&tk_exe);
            cmd.arg("--uninstall")
                .arg(game_dir)
                .current_dir(vodka_dir);
            #[cfg(windows)]
            cmd.creation_flags(CREATE_NO_WINDOW);
            if let Ok(out) = cmd.output() {
                cli_ok = out.status.success() && !is_truekeys_hooked_in_game_dir(game_dir);
            }
        }
        if !cli_ok && is_truekeys_hooked_in_game_dir(game_dir) {
            let orig = game_dir.join("amd_fidelityfx_loader_xbox_original.dll");
            let active = game_dir.join("amd_fidelityfx_loader_xbox.dll");
            let icons = game_dir.join("input_icons_truekeys.gfx");
            if orig.is_file() {
                let _ = fs::remove_file(&active);
                fs::rename(&orig, &active)
                    .context("원본 amd_fidelityfx_loader_xbox.dll 복원 실패")?;
            }
            if icons.is_file() {
                let _ = fs::remove_file(&icons);
            }
        }
    }

    let sync = sync_vodka_bindings_for_truekeys(vodka_dir, Some(game_dir), data_dir, false)?;
    Ok(format!("TrueKeys 비활성화 및 원본 DLL 복원 완료 (설정 백업 유지) · {sync}"))
}

pub fn get_truekeys_config(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    data_dir: Option<&Path>,
) -> Result<TrueKeysConfigPayload> {
    let (ini_path, resolved_gd) = resolve_truekeys_ini_path(vodka_dir, game_dir);
    let installed = vodka_dir.join("truekeys.dll").is_file()
        || vodka_dir.join("truekeys.dll.disabled").is_file()
        || vodka_dir.join("truekeys.exe").is_file()
        || resolved_gd
            .as_deref()
            .is_some_and(is_truekeys_hooked_in_game_dir);
    let hooked_in_game_dir = resolved_gd
        .as_deref()
        .is_some_and(is_truekeys_hooked_in_game_dir);
    let amd_loader_present = resolved_gd.as_deref().is_some_and(|gd| {
        gd.join("amd_fidelityfx_loader_xbox.dll").is_file()
            || gd.join("amd_fidelityfx_loader_xbox_original.dll").is_file()
    });
    let status_txt = resolved_gd.as_deref().and_then(read_status_txt_snippet);
    let status_problems = status_txt
        .as_deref()
        .map(parse_truekeys_status_problems)
        .unwrap_or(0);

    let (raw_text, ini_exists) = read_truekeys_source_text(vodka_dir, resolved_gd.as_deref());
    let norm_cur = normalize_preset_cmp(&raw_text);
    let norm_def = normalize_preset_cmp(&ensure_truekeys_vodka_on(DEFAULT_TRUEKEYS_PRESET));
    let norm_gall = normalize_preset_cmp(&ensure_truekeys_vodka_on(GALL_TRUEKEYS_PRESET));
    let active_preset = if !ini_exists
        || norm_cur == normalize_preset_cmp(DEFAULT_TRUEKEYS_PRESET)
        || norm_cur == norm_def
    {
        "default".to_string()
    } else if norm_cur == normalize_preset_cmp(GALL_TRUEKEYS_PRESET) || norm_cur == norm_gall {
        "gall".to_string()
    } else {
        "custom".to_string()
    };
    let sections = parse_ini(&raw_text);
    let bindings = parse_truekeys_bindings(&raw_text);
    let vodka_kbm_enabled = detect_vodka_kbm_enabled(vodka_dir, resolved_gd.as_deref(), data_dir);

    Ok(TrueKeysConfigPayload {
        installed,
        enabled: hooked_in_game_dir,
        ini_exists,
        ini_path: ini_path.to_string_lossy().to_string(),
        game_dir: resolved_gd.map(|p| p.to_string_lossy().to_string()),
        hooked_in_game_dir,
        amd_loader_present,
        status_txt,
        status_problems,
        vodka_kbm_enabled,
        active_preset,
        raw_text,
        sections,
        bindings,
    })
}

pub fn save_truekeys_raw(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    raw_text: &str,
) -> Result<String> {
    let gd = require_game_dir_for_truekeys(vodka_dir, game_dir)?;
    let ini_path = save_truekeys_to_targets(vodka_dir, &gd, raw_text)?;
    Ok(format!("게임 폴더 truekeys.ini 설정을 저장했습니다: {}", ini_path.display()))
}

fn ensure_truekeys_binaries(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    data_dir: Option<&Path>,
) -> Result<bool> {
    let has_bin = vodka_dir.join("truekeys.exe").is_file()
        && (vodka_dir.join("truekeys.dll").is_file()
            || vodka_dir.join("truekeys.dll.disabled").is_file());
    if has_bin {
        return Ok(false);
    }
    crate::mod_updater::install_builtin_mod_online(vodka_dir, game_dir, data_dir, "truekeys")?;
    Ok(true)
}

fn apply_truekeys_preset_inner(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    data_dir: Option<&Path>,
    label: &str,
    preset_raw: &str,
) -> Result<String> {
    let gd = require_game_dir_for_truekeys(vodka_dir, game_dir)?;
    let has_amd = gd.join("amd_fidelityfx_loader_xbox.dll").is_file()
        || gd.join("amd_fidelityfx_loader_xbox_original.dll").is_file();

    let downloaded = if has_amd && !(vodka_dir.join("truekeys.exe").is_file() && (vodka_dir.join("truekeys.dll").is_file() || vodka_dir.join("truekeys.dll.disabled").is_file())) {
        ensure_truekeys_binaries(vodka_dir, Some(&gd), data_dir)?
    } else {
        false
    };

    let has_bin = vodka_dir.join("truekeys.exe").is_file()
        && (vodka_dir.join("truekeys.dll").is_file()
            || vodka_dir.join("truekeys.dll.disabled").is_file());
    let already_hooked = is_truekeys_hooked_in_game_dir(&gd);

    let dl_note = if downloaded {
        " · 최신 TrueKeys 자동 다운로드 완료"
    } else {
        ""
    };

    // If not hooked yet or binaries were just downloaded, run official CLI install FIRST
    // so DLL + icon library + bindings.ini sync are updated, THEN write the chosen v0.6.2 preset.
    let hook_note = if has_bin && has_amd && (!already_hooked || downloaded) {
        let msg = run_truekeys_cli_install(vodka_dir, &gd, data_dir)?;
        format!(" · {msg}")
    } else if already_hooked {
        format!(
            " · {}",
            sync_vodka_bindings_for_truekeys(vodka_dir, Some(&gd), data_dir, true)?
        )
    } else {
        String::new()
    };

    let content = ensure_truekeys_vodka_on(preset_raw);
    save_truekeys_to_targets(vodka_dir, &gd, &content)?;

    Ok(format!(
        "{label} 프리셋을 게임 폴더 truekeys.ini에 적용했습니다 (vodka = on).{dl_note}{hook_note}"
    ))
}

pub fn apply_truekeys_default_preset(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    data_dir: Option<&Path>,
) -> Result<String> {
    apply_truekeys_preset_inner(
        vodka_dir,
        game_dir,
        data_dir,
        "TrueKeys (기본)",
        DEFAULT_TRUEKEYS_PRESET,
    )
}

pub fn apply_truekeys_gall_preset(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    data_dir: Option<&Path>,
) -> Result<String> {
    apply_truekeys_preset_inner(
        vodka_dir,
        game_dir,
        data_dir,
        "TrueKeys (갤산)",
        GALL_TRUEKEYS_PRESET,
    )
}

/// Update a single `[options]` or `[mouse]` key in `game_dir/truekeys.ini` in-place.
pub fn update_truekeys_option(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    section: &str,
    key: &str,
    value: &str,
) -> Result<String> {
    let gd = require_game_dir_for_truekeys(vodka_dir, game_dir)?;
    let (raw, _) = read_truekeys_source_text(vodka_dir, Some(&gd));
    let newline = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = raw.trim_start_matches('\u{feff}').lines().map(|l| l.to_string()).collect();
    let mut cur_sec = String::new();
    let mut replaced = false;
    let mut sec_line_idx: Option<usize> = None;

    for (i, line) in lines.iter_mut().enumerate() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            cur_sec = t[1..t.len() - 1].trim().to_string();
            if cur_sec.eq_ignore_ascii_case(section) {
                sec_line_idx = Some(i);
            }
            continue;
        }
        if cur_sec.eq_ignore_ascii_case(section) && !t.is_empty() && !t.starts_with([';', '#']) {
            if let Some((k, _)) = t.split_once('=') {
                if k.trim().eq_ignore_ascii_case(key) {
                    *line = format!("{} = {}", k.trim(), value.trim());
                    replaced = true;
                    break;
                }
            }
        }
    }

    if !replaced {
        if let Some(pos) = sec_line_idx {
            lines.insert(pos + 1, format!("{} = {}", key.trim(), value.trim()));
        } else {
            lines.push(String::new());
            lines.push(format!("[{section}]"));
            lines.push(format!("{} = {}", key.trim(), value.trim()));
        }
    }

    save_truekeys_to_targets(vodka_dir, &gd, &(lines.join(newline) + newline))?;
    Ok(format!("TrueKeys [{section}] {key} = {value} 저장됨"))
}

/// Validate and normalize a key name to the exact set accepted by FiveNine/truekeys config.rs.
pub fn normalize_truekeys_key_name(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("새 키 이름이 비어 있습니다.");
    }
    if trimmed.len() == 1 && trimmed.as_bytes()[0].is_ascii_alphanumeric() {
        return Ok(trimmed.to_ascii_uppercase());
    }
    let up = trimmed.to_ascii_uppercase();
    if let Some(rest) = up.strip_prefix('F') {
        if let Ok(n) = rest.parse::<u32>() {
            if (1..=24).contains(&n) {
                return Ok(format!("F{n}"));
            }
        }
    }
    let mapped = match up.as_str() {
        "CTRL" | "CONTROL" | "LCTRL" => Some("LCtrl"),
        "RCTRL" => Some("RCtrl"),
        "SHIFT" | "LSHIFT" => Some("LShift"),
        "RSHIFT" => Some("RShift"),
        "ALT" | "LALT" => Some("LAlt"),
        "RALT" => Some("RAlt"),
        "MOUSE1" => Some("Mouse1"),
        "MOUSE2" => Some("Mouse2"),
        "MOUSE3" => Some("Mouse3"),
        "MOUSE4" => Some("Mouse4"),
        "MOUSE5" => Some("Mouse5"),
        "WHEELUP" => Some("WheelUp"),
        "WHEELDOWN" => Some("WheelDown"),
        "BACKSPACE" => Some("Backspace"),
        "TAB" => Some("Tab"),
        "ENTER" | "RETURN" => Some("Enter"),
        "PAUSE" => Some("Pause"),
        "CAPSLOCK" => Some("CapsLock"),
        "ESC" => Some("Esc"),
        "ESCAPE" => Some("Escape"),
        "SPACE" | "SPACEBAR" => Some("Space"),
        "PAGEUP" => Some("PageUp"),
        "PAGEDOWN" => Some("PageDown"),
        "END" => Some("End"),
        "HOME" => Some("Home"),
        "LEFT" | "ARROWLEFT" => Some("Left"),
        "UP" | "ARROWUP" => Some("Up"),
        "RIGHT" | "ARROWRIGHT" => Some("Right"),
        "DOWN" | "ARROWDOWN" => Some("Down"),
        "INSERT" => Some("Insert"),
        "DELETE" => Some("Delete"),
        "NUM0" | "NUMPAD0" => Some("Num0"),
        "NUM1" | "NUMPAD1" => Some("Num1"),
        "NUM2" | "NUMPAD2" => Some("Num2"),
        "NUM3" | "NUMPAD3" => Some("Num3"),
        "NUM4" | "NUMPAD4" => Some("Num4"),
        "NUM5" | "NUMPAD5" => Some("Num5"),
        "NUM6" | "NUMPAD6" => Some("Num6"),
        "NUM7" | "NUMPAD7" => Some("Num7"),
        "NUM8" | "NUMPAD8" => Some("Num8"),
        "NUM9" | "NUMPAD9" => Some("Num9"),
        "NUMMUL" | "NUMPADMULTIPLY" | "MULTIPLY" => Some("NumMul"),
        "NUMADD" | "NUMPADADD" | "ADD" => Some("NumAdd"),
        "NUMSUB" | "NUMPADSUBTRACT" | "SUBTRACT" => Some("NumSub"),
        "NUMDEC" | "NUMPADDECIMAL" | "DECIMAL" | "NUMDECIMAL" => Some("NumDecimal"),
        "NUMDIV" | "NUMPADDIVIDE" | "DIVIDE" => Some("NumDiv"),
        ";" | "SEMICOLON" => Some("Semicolon"),
        "=" | "EQUAL" | "EQUALS" => Some("Equals"),
        "," | "COMMA" => Some("Comma"),
        "-" | "MINUS" => Some("Minus"),
        "." | "PERIOD" => Some("Period"),
        "/" | "SLASH" => Some("Slash"),
        "`" | "BACKQUOTE" | "GRAVE" | "TILDE" => Some("Grave"),
        "[" | "BRACKETLEFT" | "LBRACKET" => Some("LBracket"),
        "\\" | "BACKSLASH" => Some("Backslash"),
        "]" | "BRACKETRIGHT" | "RBRACKET" => Some("RBracket"),
        "'" | "QUOTE" => Some("Quote"),
        _ => None,
    };
    if let Some(canonical) = mapped {
        return Ok(canonical.to_string());
    }
    bail!(
        "TrueKeys에서 지원하지 않는 키 이름입니다: '{trimmed}'. 지원 예: LCtrl/RCtrl, LShift/RShift, LAlt/RAlt, Mouse1~5, WheelUp/Down, A~Z, 0~9, F1~F24, Num0~9, NumDecimal, Comma, Period, Minus, Equals"
    )
}

/// Rebind the left-hand key of a specific line in `game_dir/truekeys.ini` preserving right-hand actions & comments.
pub fn rebind_truekeys_line(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    line_index: usize,
    new_key: &str,
) -> Result<String> {
    let clean_key = normalize_truekeys_key_name(new_key)?;
    let gd = require_game_dir_for_truekeys(vodka_dir, game_dir)?;
    let (raw, _) = read_truekeys_source_text(vodka_dir, Some(&gd));
    let newline = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = raw.trim_start_matches('\u{feff}').lines().map(|l| l.to_string()).collect();
    let Some(target) = lines.get_mut(line_index) else {
        bail!("유효하지 않은 바인딩 라인 번호입니다: {line_index}");
    };
    let Some((_, rhs)) = target.split_once('=') else {
        bail!("해당 라인은 키 바인딩 형식이 아닙니다.");
    };
    let rhs_owned = rhs.to_string();
    *target = format!("{clean_key} ={rhs_owned}");
    save_truekeys_to_targets(vodka_dir, &gd, &(lines.join(newline) + newline))?;
    Ok(format!("TrueKeys 키 변경 저장됨 → {clean_key}"))
}

pub fn import_truekeys_ini(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    src_path: &Path,
) -> Result<String> {
    if !src_path.is_file() {
        bail!("선택한 truekeys.ini 파일이 존재하지 않습니다.");
    }
    let gd = require_game_dir_for_truekeys(vodka_dir, game_dir)?;
    let raw = fs::read_to_string(src_path)
        .with_context(|| format!("파일 읽기 실패: {}", src_path.display()))?;
    let content = ensure_truekeys_vodka_on(&raw);
    save_truekeys_to_targets(vodka_dir, &gd, &content)?;
    Ok(format!(
        "외부 truekeys.ini 파일을 게임 폴더에 적용했습니다 (vodka = on): {}",
        src_path.display()
    ))
}

pub fn toggle_truekeys(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    data_dir: Option<&Path>,
    enable: bool,
) -> Result<String> {
    let gd = require_game_dir_for_truekeys(vodka_dir, game_dir)?;
    if enable {
        if crate::mod_updater::is_game_or_vodka_running() {
            bail!("게임 또는 VODKA가 실행 중입니다. 완전히 종료한 뒤 TrueKeys를 켜 주세요.");
        }
        let amd_ok = gd.join("amd_fidelityfx_loader_xbox.dll").is_file()
            || gd.join("amd_fidelityfx_loader_xbox_original.dll").is_file();
        if !amd_ok {
            bail!(
                "선택한 게임 폴더({})에 amd_fidelityfx_loader_xbox.dll이 없습니다. VODKA 폴더가 아닌 game_scarlett_master.exe가 있는 게임 원본 폴더를 지정해 주세요.",
                gd.display()
            );
        }
        let downloaded = ensure_truekeys_binaries(vodka_dir, Some(&gd), data_dir)?;
        let msg = run_truekeys_cli_install(vodka_dir, &gd, data_dir)?;
        if downloaded {
            Ok(format!("TrueKeys 자동 다운로드 및 설치 완료 · {msg}"))
        } else {
            Ok(msg)
        }
    } else {
        if crate::mod_updater::is_game_or_vodka_running() {
            bail!("게임 또는 VODKA가 실행 중입니다. 완전히 종료한 뒤 TrueKeys를 꺼 주세요.");
        }
        run_truekeys_cli_uninstall(vodka_dir, &gd, data_dir)
    }
}

/// Convert Windows Virtual-Key decimal/hex code to human-readable key name.
fn vk_to_name(vk: &str) -> String {
    let trimmed = vk.trim();
    if trimmed.eq_ignore_ascii_case("auto") {
        return "자동".into();
    }
    if trimmed.is_empty()
        || trimmed == "0"
        || trimmed == "-1"
        || trimmed.eq_ignore_ascii_case("none")
    {
        return "없음".into();
    }
    let parsed = if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u32::from_str_radix(hex, 16).ok()
    } else {
        trimmed.parse::<u32>().ok()
    };
    if let Some(code) = parsed {
        return match code {
            0 => "없음".into(),
            0x08 => "Backspace".into(),
            0x09 => "Tab".into(),
            0x0D => "Enter".into(),
            0x10 => "Shift".into(),
            0x11 => "Ctrl".into(),
            0x12 => "Alt".into(),
            0x13 => "Pause".into(),
            0x14 => "CapsLock".into(),
            0x1B => "Esc".into(),
            0x20 => "Space".into(),
            0x21 => "PageUp".into(),
            0x22 => "PageDown".into(),
            0x23 => "End".into(),
            0x24 => "Home".into(),
            0x25 => "Left".into(),
            0x26 => "Up".into(),
            0x27 => "Right".into(),
            0x28 => "Down".into(),
            0x2C => "PrintScreen".into(),
            0x2D => "Insert".into(),
            0x2E => "Delete".into(),
            0x30..=0x39 => ((code as u8) as char).to_string(),
            0x41..=0x5A => ((code as u8) as char).to_string(),
            0x60..=0x69 => format!("Num{}", code - 0x60),
            0x6A => "NumMul".into(),
            0x6B => "NumAdd".into(),
            0x6D => "NumSub".into(),
            0x6E => "NumDec".into(),
            0x6F => "NumDiv".into(),
            0x70..=0x87 => format!("F{}", code - 0x6F),
            0x90 => "NumLock".into(),
            0x91 => "ScrollLock".into(),
            0xBA => ";".into(),
            0xBB => "=".into(),
            0xBC => ",".into(),
            0xBD => "-".into(),
            0xBE => ".".into(),
            0xBF => "/".into(),
            0xC0 => "`".into(),
            0xDB => "[".into(),
            0xDC => "\\".into(),
            0xDD => "]".into(),
            0xDE => "'".into(),
            _ => format!("VK_{code}"),
        };
    }
    trimmed.to_string()
}

fn name_to_vk(name: &str) -> Option<u32> {
    let up = name.trim().to_ascii_uppercase();
    if up.is_empty() || up == "NONE" || up == "없음" || up == "0" {
        return Some(0);
    }
    if up.len() == 1 {
        let ch = up.as_bytes()[0];
        if ch.is_ascii_alphanumeric() {
            return Some(ch as u32);
        }
    }
    if let Some(rest) = up.strip_prefix('F') {
        if let Ok(n) = rest.parse::<u32>() {
            if (1..=24).contains(&n) {
                return Some(0x6F + n);
            }
        }
    }
    if let Some(rest) = up.strip_prefix("NUM").or_else(|| up.strip_prefix("NUMPAD")) {
        if let Ok(n) = rest.parse::<u32>() {
            if n <= 9 {
                return Some(0x60 + n);
            }
        }
    }
    match up.as_str() {
        "BACKSPACE" | "BACK" => Some(0x08),
        "TAB" => Some(0x09),
        "ENTER" | "RETURN" => Some(0x0D),
        "SHIFT" | "LSHIFT" | "RSHIFT" => Some(0x10),
        "CTRL" | "CONTROL" | "LCTRL" | "RCTRL" => Some(0x11),
        "ALT" | "LALT" | "RALT" => Some(0x12),
        "PAUSE" => Some(0x13),
        "CAPSLOCK" => Some(0x14),
        "ESC" | "ESCAPE" => Some(0x1B),
        "SPACE" | "SPACEBAR" => Some(0x20),
        "PAGEUP" | "PGUP" => Some(0x21),
        "PAGEDOWN" | "PGDN" => Some(0x22),
        "END" => Some(0x23),
        "HOME" => Some(0x24),
        "LEFT" | "ARROWLEFT" => Some(0x25),
        "UP" | "ARROWUP" => Some(0x26),
        "RIGHT" | "ARROWRIGHT" => Some(0x27),
        "DOWN" | "ARROWDOWN" => Some(0x28),
        "PRINTSCREEN" | "PRTSC" => Some(0x2C),
        "INSERT" | "INS" => Some(0x2D),
        "DELETE" | "DEL" => Some(0x2E),
        "NUMMUL" | "MULTIPLY" => Some(0x6A),
        "NUMADD" | "ADD" => Some(0x6B),
        "NUMSUB" | "SUBTRACT" => Some(0x6D),
        "NUMDEC" | "DECIMAL" => Some(0x6E),
        "NUMDIV" | "DIVIDE" => Some(0x6F),
        "NUMLOCK" => Some(0x90),
        "SCROLLLOCK" => Some(0x91),
        ";" | "SEMICOLON" => Some(0xBA),
        "=" | "EQUAL" => Some(0xBB),
        "," | "COMMA" => Some(0xBC),
        "-" | "MINUS" => Some(0xBD),
        "." | "PERIOD" => Some(0xBE),
        "/" | "SLASH" => Some(0xBF),
        "`" | "BACKQUOTE" | "TILDE" => Some(0xC0),
        "[" | "BRACKETLEFT" => Some(0xDB),
        "\\" | "BACKSLASH" => Some(0xDC),
        "]" | "BRACKETRIGHT" => Some(0xDD),
        "'" | "QUOTE" => Some(0xDE),
        other => other
            .strip_prefix("VK_")
            .and_then(|n| n.parse::<u32>().ok())
            .or_else(|| other.parse::<u32>().ok()),
    }
}

fn read_ini_key(path: &Path, key: &str) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    for line in raw.lines() {
        let t = line.trim();
        if t.starts_with([';', '#']) {
            continue;
        }
        if let Some((k, v)) = t.split_once('=') {
            if k.trim().eq_ignore_ascii_case(key) {
                return Some(v.split([';', '#']).next().unwrap_or("").trim().to_string());
            }
        }
    }
    None
}

fn write_ini_key(path: &Path, section_if_missing: &str, key: &str, new_val: &str) -> Result<()> {
    let existing = fs::read_to_string(path).unwrap_or_default();
    let newline = if existing.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = existing.trim_start_matches('\u{feff}').lines().map(|l| l.to_string()).collect();
    let mut replaced = false;
    let mut cur_sec = String::new();
    let want_sec = section_if_missing.trim();

    for line in &mut lines {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            cur_sec = t[1..t.len() - 1].trim().to_string();
            continue;
        }
        if !t.starts_with([';', '#']) {
            if !want_sec.is_empty() && !cur_sec.eq_ignore_ascii_case(want_sec) {
                continue;
            }
            if let Some((k, _)) = t.split_once('=') {
                if k.trim().eq_ignore_ascii_case(key) {
                    *line = format!("{}={}", k.trim(), new_val);
                    replaced = true;
                    break;
                }
            }
        }
    }

    if !replaced {
        if !section_if_missing.is_empty() {
            let target_header = format!("[{section_if_missing}]");
            if let Some(pos) = lines
                .iter()
                .position(|l| l.trim().eq_ignore_ascii_case(&target_header))
            {
                lines.insert(pos + 1, format!("{key}={new_val}"));
            } else {
                if !lines.is_empty() && !lines.last().unwrap().is_empty() {
                    lines.push(String::new());
                }
                lines.push(target_header);
                lines.push(format!("{key}={new_val}"));
            }
        } else {
            lines.push(format!("{key}={new_val}"));
        }
    }

    if let Some(p) = path.parent() {
        fs::create_dir_all(p)?;
    }
    fs::write(path, lines.join(newline) + newline)?;
    Ok(())
}

/// Helper to discover extra `*key*` / `hotkey*` entries already present in an INI file.
fn collect_extra_ini_keys(
    path: &Path,
    known_keys: &HashSet<String>,
    mod_id: &str,
    mod_name: &str,
    reshade_csv: bool,
    out: &mut Vec<ModHotkeyEntry>,
) {
    let Ok(raw) = fs::read_to_string(path) else {
        return;
    };
    let parsed = parse_ini(&raw);
    for (sec, kvs) in parsed {
        for (k, v) in kvs {
            let kl = k.to_ascii_lowercase();
            if known_keys.contains(&kl) {
                continue;
            }
            let is_hotkey_like = kl.contains("hotkey")
                || kl.ends_with("key")
                || kl.starts_with("key")
                || kl.contains("shortcutkey")
                || kl.contains("addon_hotkey.");
            if !is_hotkey_like {
                continue;
            }
            // Skip boolean/non-key flags like "KeyRepeat", "UseHotkey", "ShortcutKeyRequireCtrl"
            if kl.contains("enable")
                || kl.contains("use")
                || kl.contains("repeat")
                || kl.contains("delay")
                || kl.contains("require")
            {
                continue;
            }
            let raw_val = if reshade_csv {
                v.split(',').next().unwrap_or("").trim().to_string()
            } else {
                v.clone()
            };
            out.push(ModHotkeyEntry {
                mod_id: mod_id.into(),
                mod_name: mod_name.into(),
                key_id: k.clone(),
                section: sec.clone(),
                action: k.clone(),
                description: format!("[{sec}] 사용자/애드온 단축키"),
                key_name: vk_to_name(&raw_val),
                config_path: path.to_string_lossy().to_string(),
                editable: true,
                conflict_with: Vec::new(),
            });
        }
    }
}

/// Collect ALL hotkeys across every installed mod and mark duplicate keys.
pub fn get_all_mod_hotkeys(vodka_dir: &Path) -> Vec<ModHotkeyEntry> {
    let mut entries = Vec::new();

    // 1. Menyoo DX12 (all standard + custom keys in menyooConfig.ini)
    let menyoo_cfg = vodka_dir.join("menyooStuff").join("menyooConfig.ini");
    let menyoo_installed = menyoo_cfg.is_file()
        || vodka_dir.join("dxgi.dll").is_file()
        || vodka_dir.join("mods").join("Menyoo.asi").is_file();
    if menyoo_installed {
        let specs: &[(&str, &str, &str, &str, &str)] = &[
            ("open_key", "settings", "트레이너 메뉴 열기", "인게임에서 Menyoo 메인 메뉴를 열거나 닫습니다.", "119"),
            ("spooner_key", "settings", "오브젝트 스푸너", "맵 오브젝트 배치·편집(Spooner) 모드를 바로 켭니다.", "120"),
            ("hotkey_teleport_waypoint", "settings", "웨이포인트 텔레포트", "지도에 찍은 목적지로 즉시 순간이동합니다.", "0"),
            ("hotkey_vehicle_boost", "settings", "차량 부스트", "탑승 중인 차량을 순간 가속합니다.", "0"),
            ("hotkey_vehicle_stop", "settings", "차량 급정지", "탑승 중인 차량을 즉시 정지시킵니다.", "0"),
            ("hotkey_noclip", "settings", "노클립 / 프리캠", "벽을 통과해 자유롭게 이동하는 노클립을 토글합니다.", "0"),
        ];
        let mut known = HashSet::new();
        for &(key_id, sec, action, desc, def_vk) in specs {
            known.insert(key_id.to_ascii_lowercase());
            let raw = read_ini_key(&menyoo_cfg, key_id).unwrap_or_else(|| def_vk.into());
            entries.push(ModHotkeyEntry {
                mod_id: "menyoo".into(),
                mod_name: "Menyoo DX12".into(),
                key_id: key_id.into(),
                section: sec.into(),
                action: action.into(),
                description: desc.into(),
                key_name: vk_to_name(&raw),
                config_path: menyoo_cfg.to_string_lossy().to_string(),
                editable: true,
                conflict_with: Vec::new(),
            });
        }
        collect_extra_ini_keys(&menyoo_cfg, &known, "menyoo", "Menyoo DX12", false, &mut entries);
    }

    // 2. Kerosene (settings.ini / config.ini — all core + addon hotkeys)
    let kero_settings = vodka_dir.join("mods").join("Kerosene").join("settings.ini");
    let kero_config = vodka_dir.join("mods").join("Kerosene").join("config.ini");
    let kero_cfg = if kero_settings.is_file() {
        kero_settings
    } else if kero_config.is_file() {
        kero_config
    } else {
        vodka_dir.join("mods").join("Kerosene").join("settings.ini")
    };
    let kero_installed = vodka_dir.join("mods").join("Kerosene.asi").is_file()
        || vodka_dir.join("mods").join("Kerosene.asi.disabled").is_file()
        || kero_cfg.is_file();
    if kero_installed {
        let specs: &[(&str, &str, &str, &str, &str)] = &[
            ("menu_key", "Hotkeys", "메뉴 열기", "Kerosene 메인 메뉴를 열거나 닫습니다. (기본 F4)", "F4"),
            ("clean_key", "Hotkeys", "클린 녹화 모드", "HUD·메뉴를 숨겨 깔끔하게 녹화합니다.", "none"),
            ("ghost_key", "Hotkeys", "고스트 옵저버", "자유 카메라 관찰 모드를 토글합니다.", "none"),
            ("noclip_key", "Hotkeys", "노클립 이동", "자유 비행/벽 통과 이동을 토글합니다.", "none"),
            ("first_person_key", "Hotkeys", "1인칭 전환", "Kerosene 1인칭 시점을 전환합니다.", "none"),
            ("spooner_key", "Hotkeys", "스푸너 모드", "오브젝트 스푸너 편집 모드를 켭니다.", "none"),
            ("waypoint_key", "Hotkeys", "웨이포인트 텔레포트", "지도 목적지로 즉시 순간이동합니다.", "none"),
            ("auto_drive_key", "Hotkeys", "자동 운전", "목적지까지 자동 주행을 켜거나 끕니다.", "none"),
            ("vehicle_jump_key", "Hotkeys", "차량 점프", "탑승 차량 점프를 실행합니다.", "none"),
            ("search_key", "Hotkeys", "메뉴 검색", "Kerosene 메뉴 항목을 빠르게 검색합니다.", "none"),
        ];
        let mut known = HashSet::new();
        for &(key_id, sec, action, desc, def_key) in specs {
            known.insert(key_id.to_ascii_lowercase());
            let raw = read_ini_key(&kero_cfg, key_id).unwrap_or_else(|| def_key.into());
            entries.push(ModHotkeyEntry {
                mod_id: "kerosene".into(),
                mod_name: "Kerosene".into(),
                key_id: key_id.into(),
                section: sec.into(),
                action: action.into(),
                description: desc.into(),
                key_name: vk_to_name(&raw),
                config_path: kero_cfg.to_string_lossy().to_string(),
                editable: true,
                conflict_with: Vec::new(),
            });
        }
        collect_extra_ini_keys(&kero_cfg, &known, "kerosene", "Kerosene", false, &mut entries);
    }

    // 3. OptiScaler (all shortcut keys in OptiScaler.ini)
    let opti_cfg = vodka_dir.join("OptiScaler.ini");
    if opti_cfg.is_file() || vodka_dir.join("d3d12.dll").is_file() {
        let specs: &[(&str, &str, &str, &str, &str)] = &[
            ("ShortcutKey", "Menu", "오버레이 메뉴 열기", "OptiScaler 업스케일러·FG 설정 메뉴를 엽니다. (기본 Insert)", "45"),
            ("FpsShortcutKey", "Menu", "FPS 오버레이 토글", "OptiScaler 내장 FPS/프레임타임 표시를 켜거나 끕니다. (기본 PageUp)", "33"),
            ("FpsCycleShortcutKey", "Menu", "FPS 표시 모드 전환", "간략/상세/그래프 FPS 표시 스타일을 순환합니다. (기본 PageDown)", "34"),
            ("ResetKey", "Menu", "설정 초기화 키", "OptiScaler 오버레이 위치·크기를 초기화합니다.", "0"),
        ];
        let mut known = HashSet::new();
        for &(key_id, sec, action, desc, def_vk) in specs {
            known.insert(key_id.to_ascii_lowercase());
            let raw = read_ini_key(&opti_cfg, key_id).unwrap_or_else(|| def_vk.into());
            entries.push(ModHotkeyEntry {
                mod_id: "optiscaler".into(),
                mod_name: "OptiScaler".into(),
                key_id: key_id.into(),
                section: sec.into(),
                action: action.into(),
                description: desc.into(),
                key_name: vk_to_name(&raw),
                config_path: opti_cfg.to_string_lossy().to_string(),
                editable: true,
                conflict_with: Vec::new(),
            });
        }
        collect_extra_ini_keys(&opti_cfg, &known, "optiscaler", "OptiScaler", false, &mut entries);
    }

    // 4. ReShade (all [INPUT] keys in ReShade.ini)
    let reshade_cfg = vodka_dir.join("ReShade.ini");
    if reshade_cfg.is_file() || vodka_dir.join("ReShade64.dll").is_file() {
        let specs: &[(&str, &str, &str, &str, &str)] = &[
            ("KeyOverlay", "INPUT", "오버레이 열기", "ReShade 셰이더 설정 메뉴를 엽니다. (기본 Home)", "36"),
            ("KeyEffects", "INPUT", "효과 전체 켜기/끄기", "적용 중인 ReShade 필터를 한 번에 켜거나 끕니다.", "0"),
            ("KeyScreenshot", "INPUT", "스크린샷 촬영", "ReShade 필터가 적용된 스크린샷을 저장합니다.", "44"),
            ("KeyReload", "INPUT", "셰이더 다시 불러오기", "수정된 셰이더/프리셋을 즉시 재컴파일합니다.", "0"),
            ("KeyPerformanceMode", "INPUT", "퍼포먼스 모드 토글", "편집 UI를 잠그고 렌더링 성능을 최적화합니다.", "0"),
            ("KeyNextPreset", "INPUT", "다음 프리셋", "폴더 내 다음 ReShade 프리셋으로 전환합니다.", "0"),
            ("KeyPreviousPreset", "INPUT", "이전 프리셋", "폴더 내 이전 ReShade 프리셋으로 전환합니다.", "0"),
        ];
        let mut known = HashSet::new();
        for &(key_id, sec, action, desc, def_vk) in specs {
            known.insert(key_id.to_ascii_lowercase());
            let raw = read_ini_key(&reshade_cfg, key_id)
                .and_then(|v| v.split(',').next().map(|s| s.trim().to_string()))
                .unwrap_or_else(|| def_vk.into());
            entries.push(ModHotkeyEntry {
                mod_id: "reshade".into(),
                mod_name: "ReShade".into(),
                key_id: key_id.into(),
                section: sec.into(),
                action: action.into(),
                description: desc.into(),
                key_name: vk_to_name(&raw),
                config_path: reshade_cfg.to_string_lossy().to_string(),
                editable: true,
                conflict_with: Vec::new(),
            });
        }
        collect_extra_ini_keys(&reshade_cfg, &known, "reshade", "ReShade", true, &mut entries);
    }

    // 5. Evail Speedometer (fixed F4 menu + controller combo)
    if vodka_dir.join("evail.bin").is_file() {
        entries.push(ModHotkeyEntry {
            mod_id: "evail_speedometer".into(),
            mod_name: "Evail Speedometer".into(),
            key_id: "menu_key".into(),
            section: "Builtin".into(),
            action: "속도계 메뉴 열기 (고정)".into(),
            description: "차량 탑승 시 속도계 위치·크기 설정 메뉴를 엽니다. (패드: RS + 십자키 아래)".into(),
            key_name: "F4".into(),
            config_path: vodka_dir.join("evail.bin").to_string_lossy().to_string(),
            editable: false,
            conflict_with: Vec::new(),
        });
    }

    // Detect duplicate active keys (ignore unset / auto / none / disabled placeholders)
    let is_ignorable_key = |k: &str| -> bool {
        let u = k.trim().to_ascii_uppercase();
        u.is_empty()
            || matches!(
                u.as_str(),
                "0" | "없음" | "NONE" | "AUTO" | "자동" | "DEFAULT" | "DISABLED" | "UNBOUND" | "OFF" | "FALSE"
            )
    };
    let snapshot: Vec<(String, String, String)> = entries
        .iter()
        .map(|e| {
            (
                e.mod_id.clone(),
                format!("{} ({})", e.mod_name, e.action),
                e.key_name.trim().to_ascii_uppercase(),
            )
        })
        .collect();
    for (idx, entry) in entries.iter_mut().enumerate() {
        let my_key = entry.key_name.trim().to_ascii_uppercase();
        if is_ignorable_key(&my_key) {
            continue;
        }
        for (j, (_, other_label, other_key)) in snapshot.iter().enumerate() {
            if idx != j && !is_ignorable_key(other_key) && my_key == *other_key {
                entry.conflict_with.push(other_label.clone());
            }
        }
    }

    entries
}

/// Save an updated hotkey for any mod + key_id.
pub fn save_mod_hotkey(
    vodka_dir: &Path,
    mod_id: &str,
    key_id: Option<&str>,
    section: Option<&str>,
    key_name: &str,
) -> Result<String> {
    let clean = key_name.trim();
    if clean.is_empty() {
        bail!("단축키가 비어 있습니다. 해제하려면 '없음'을 입력하세요.");
    }
    match mod_id {
        "menyoo" => {
            let vk = name_to_vk(clean)
                .context("지원되는 키 이름(F1~F12, Insert, Home, A~Z, Num0~9, 없음 등)을 입력해 주세요.")?;
            let path = vodka_dir.join("menyooStuff").join("menyooConfig.ini");
            let k = key_id.filter(|s| !s.is_empty()).unwrap_or("open_key");
            let sec = section.filter(|s| !s.is_empty()).unwrap_or("settings");
            write_ini_key(&path, sec, k, &vk.to_string())?;
        }
        "kerosene" => {
            let settings_p = vodka_dir.join("mods").join("Kerosene").join("settings.ini");
            let config_p = vodka_dir.join("mods").join("Kerosene").join("config.ini");
            let path = if settings_p.is_file() {
                settings_p
            } else if config_p.is_file() {
                config_p
            } else {
                settings_p
            };
            let k = key_id.filter(|s| !s.is_empty()).unwrap_or("menu_key");
            let sec = section.filter(|s| !s.is_empty()).unwrap_or("Hotkeys");
            let val = if clean == "없음" || clean.eq_ignore_ascii_case("none") {
                "None"
            } else {
                clean
            };
            write_ini_key(&path, sec, k, val)?;
        }
        "optiscaler" => {
            let path = vodka_dir.join("OptiScaler.ini");
            let k = key_id.filter(|s| !s.is_empty()).unwrap_or("ShortcutKey");
            let sec = section.filter(|s| !s.is_empty()).unwrap_or("Menu");
            let out_val = if clean == "자동" || clean.eq_ignore_ascii_case("auto") {
                "auto".to_string()
            } else if clean == "없음" || clean.eq_ignore_ascii_case("none") {
                "-1".to_string()
            } else {
                let vk = name_to_vk(clean)
                    .context("지원되는 키 이름(Insert, Home, PageUp, F1~F12, 없음 등)을 입력해 주세요.")?;
                vk.to_string()
            };
            write_ini_key(&path, sec, k, &out_val)?;
        }
        "reshade" => {
            let vk = name_to_vk(clean)
                .context("지원되는 키 이름(Home, Insert, F1~F12, PrintScreen, 없음 등)을 입력해 주세요.")?;
            let path = vodka_dir.join("ReShade.ini");
            let k = key_id.filter(|s| !s.is_empty()).unwrap_or("KeyOverlay");
            let sec = section.filter(|s| !s.is_empty()).unwrap_or("INPUT");
            write_ini_key(&path, sec, k, &format!("{vk},0,0,0"))?;
        }
        _ => bail!("이 모드의 단축키는 런처에서 직접 변경할 수 없습니다: {mod_id}"),
    }
    let key_label = key_id.unwrap_or("단축키");
    Ok(format!("{mod_id} · {key_label} → {clean} 저장 완료"))
}
