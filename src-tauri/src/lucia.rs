// src-tauri/src/lucia.rs
// Built-in 루시아 외형모드 — Whitehorse (v1.0.19) studio engine: embeds archive,
// guards against incompatible legacy Lucia 회춘모드, runs Run.ps1 elevated, and updates gameDir.
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Cursor};
use std::path::{Path, PathBuf};
use std::process::Command;
use zip::ZipArchive;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use crate::mod_registry::{
    ensure_bindings_file_enabled, ensure_truekeys_vodka_on, is_truekeys_hooked_in_game_dir,
    record_mod_install, resolve_game_dir, sync_vodka_bindings_for_truekeys,
    update_launcher_game_dir,
};
use crate::mod_updater::{is_game_or_vodka_running, strip_zone_identifiers};

const EMBEDDED_WHITEHORSE_ZIP: &[u8] = include_bytes!("../assets/whitehorse_v1.0.19.zip");
pub const WHITEHORSE_VERSION: &str = "v1.0.19";
pub const WHITEHORSE_FOLDER_NAME: &str = "Whitehorse_v1_0_19_100_Full";

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LuciaComboInfo {
    pub folder_name: String,
    pub path: String,
    pub style: String,
    pub texture: String,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LuciaStatus {
    pub extracted: bool,
    pub mod_version: String,
    pub whitehorse_installed: bool,
    pub whitehorse_active: bool,
    pub legacy_lucia_combos: Vec<String>,
    pub legacy_lucia_active: bool,
    pub orig_game_dir: Option<String>,
    pub active_game_dir: Option<String>,
    pub active_style: Option<String>,
    pub active_texture: Option<String>,
    pub installed_combos: Vec<LuciaComboInfo>,
    pub last_log_tail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LuciaPreviewImages {
    pub front_data_url: String,
    pub side_data_url: String,
}

pub fn is_whitehorse_dir(dir: &Path) -> bool {
    if dir
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.to_ascii_lowercase().starts_with("whitehorse_"))
    {
        return true;
    }
    let marker = dir.join("R30-verified.txt");
    fs::read_to_string(marker)
        .ok()
        .is_some_and(|s| s.to_ascii_lowercase().contains("whitehorse"))
}

pub fn is_legacy_lucia_folder_name(name: &str) -> bool {
    name.to_ascii_lowercase().starts_with("lucia_")
}

pub fn list_legacy_lucia_folders(orig_gd: &Path) -> Vec<PathBuf> {
    let mods_dir = orig_gd.join("Mods");
    let Ok(entries) = fs::read_dir(&mods_dir) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if is_legacy_lucia_folder_name(&name) {
            found.push(p);
        }
    }
    found.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    found
}

fn find_lucia_root_with_run_ps1(dir: &Path) -> Option<PathBuf> {
    if !dir.is_dir() {
        return None;
    }
    if dir.join("files").join("Run.ps1").is_file() {
        return Some(dir.to_path_buf());
    }
    let entries = fs::read_dir(dir).ok()?;
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Some(found) = find_lucia_root_with_run_ps1(&p) {
                return Some(found);
            }
        }
    }
    None
}

pub fn ensure_lucia_extracted(vodka_dir: &Path) -> Result<PathBuf> {
    let target_dir = vodka_dir.join("tools").join("Whitehorse");
    if let Some(root) = find_lucia_root_with_run_ps1(&target_dir) {
        return Ok(root);
    }

    fs::create_dir_all(&target_dir).context("tools/Whitehorse 폴더 생성 실패")?;
    let mut archive = ZipArchive::new(Cursor::new(EMBEDDED_WHITEHORSE_ZIP))
        .context("내장 Whitehorse_v1.0.19.zip 열기 실패")?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let Some(rel) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let dst = target_dir.join(rel);
        if let Some(p) = dst.parent() {
            fs::create_dir_all(p)?;
        }
        let mut out = fs::File::create(&dst)?;
        io::copy(&mut entry, &mut out)?;
    }

    strip_zone_identifiers(&target_dir);
    find_lucia_root_with_run_ps1(&target_dir)
        .context("내장 Whitehorse 압축 해제 후 files/Run.ps1을 찾지 못했습니다.")
}

fn is_lucia_patched_dir(dir: &Path) -> bool {
    dir.join("R30-verified.txt").is_file() || dir.join("R29-verified.txt").is_file()
}

pub fn resolve_original_game_dir(
    vodka_dir: &Path,
    explicit_game_dir: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(cur) = resolve_game_dir(vodka_dir, explicit_game_dir) {
        if !is_lucia_patched_dir(&cur) {
            return Some(cur);
        }
        // Walk up `<orig>/Mods/<Whitehorse_* | Lucia_*>` -> `<orig>`
        if let Some(orig) = cur.parent().and_then(|p| p.parent()) {
            if orig.join("game_scarlett_master.exe").is_file() && !is_lucia_patched_dir(orig) {
                return Some(orig.to_path_buf());
            }
        }
    }
    for saved in [
        vodka_dir.join("tools").join("Whitehorse").join("orig_game_dir.txt"),
        vodka_dir.join("tools").join("Lucia").join("orig_game_dir.txt"),
    ] {
        if let Ok(raw) = fs::read_to_string(&saved) {
            let p = PathBuf::from(raw.trim());
            if p.is_dir()
                && p.join("game_scarlett_master.exe").is_file()
                && !is_lucia_patched_dir(&p)
            {
                return Some(p);
            }
        }
    }
    None
}

fn parse_combo_name(folder_name: &str) -> Option<(String, String)> {
    if folder_name.eq_ignore_ascii_case(WHITEHORSE_FOLDER_NAME) {
        return Some((WHITEHORSE_VERSION.to_string(), "통합 외형".to_string()));
    }
    let lower = folder_name.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("whitehorse_") {
        let ver_label = rest
            .strip_suffix("_100_full")
            .unwrap_or(rest)
            .replace('_', ".");
        return Some((ver_label, "통합 외형".to_string()));
    }
    if let Some(rest) = folder_name.strip_prefix("Lucia_R308_") {
        let (style, texture) = rest.split_once('_')?;
        return Some((style.to_string(), texture.to_string()));
    }
    if is_legacy_lucia_folder_name(folder_name) {
        return Some(("구버전 회춘모드".to_string(), folder_name.to_string()));
    }
    None
}

fn read_log_tail(root: &Path, max_lines: usize) -> Option<String> {
    let log_path = root.join("files").join("R30.log");
    let raw = fs::read_to_string(log_path).ok()?;
    let lines: Vec<&str> = raw
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return None;
    }
    let start = lines.len().saturating_sub(max_lines);
    Some(lines[start..].join("\n"))
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((input.len() + 2) / 3 * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn paths_match(a: &Path, b: &Path) -> bool {
    let ca = a.canonicalize().unwrap_or_else(|_| a.to_path_buf());
    let cb = b.canonicalize().unwrap_or_else(|_| b.to_path_buf());
    ca.to_string_lossy()
        .eq_ignore_ascii_case(&cb.to_string_lossy())
}

fn read_launcher_bindings_override(cfg_path: &Path, vodka_dir: &Path) -> Option<PathBuf> {
    let raw = fs::read_to_string(cfg_path).ok()?;
    let val: serde_json::Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
    let bind = val
        .get("paths")?
        .get("bindings")?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let p = PathBuf::from(bind);
    if p.is_absolute() {
        Some(p)
    } else {
        Some(vodka_dir.join(p))
    }
}

pub fn get_lucia_status(vodka_dir: &Path, game_dir: Option<&Path>) -> LuciaStatus {
    let root = find_lucia_root_with_run_ps1(&vodka_dir.join("tools").join("Whitehorse"));
    let active_gd = resolve_game_dir(vodka_dir, game_dir);
    let orig_gd = resolve_original_game_dir(vodka_dir, game_dir);

    let whitehorse_active = active_gd.as_deref().is_some_and(is_whitehorse_dir);
    let legacy_lucia_active = active_gd
        .as_deref()
        .and_then(|d| d.file_name().and_then(|n| n.to_str()))
        .is_some_and(is_legacy_lucia_folder_name);

    let (active_style, active_texture) = active_gd
        .as_deref()
        .filter(|d| is_lucia_patched_dir(d))
        .and_then(|d| d.file_name().and_then(|n| n.to_str()))
        .and_then(parse_combo_name)
        .map(|(s, t)| (Some(s), Some(t)))
        .unwrap_or((None, None));

    let mut installed_combos = Vec::new();
    let mut whitehorse_installed = false;
    let mut legacy_lucia_combos = Vec::new();

    if let Some(orig) = orig_gd.as_deref() {
        let mods_dir = orig.join("Mods");
        if let Ok(entries) = fs::read_dir(&mods_dir) {
            for e in entries.flatten() {
                let p = e.path();
                if !p.is_dir() {
                    continue;
                }
                let fname = e.file_name().to_string_lossy().to_string();
                let is_wh_folder = fname.to_ascii_lowercase().starts_with("whitehorse_");
                let is_legacy = is_legacy_lucia_folder_name(&fname);
                if is_legacy {
                    legacy_lucia_combos.push(fname.clone());
                }
                if !p.join("R30-verified.txt").is_file() {
                    continue;
                }
                if is_wh_folder || is_whitehorse_dir(&p) {
                    whitehorse_installed = true;
                }
                let Some((style, texture)) = parse_combo_name(&fname) else {
                    continue;
                };
                let active = active_gd.as_deref().is_some_and(|agd| paths_match(agd, &p));
                installed_combos.push(LuciaComboInfo {
                    folder_name: fname,
                    path: p.to_string_lossy().to_string(),
                    style,
                    texture,
                    active,
                });
            }
        }
        installed_combos.sort_by(|a, b| a.folder_name.cmp(&b.folder_name));
    }

    if vodka_dir.join("tools").join("Lucia").is_dir() {
        legacy_lucia_combos.push("tools/Lucia".to_string());
    }
    legacy_lucia_combos.sort();
    legacy_lucia_combos.dedup();

    let last_log_tail = root.as_deref().and_then(|r| read_log_tail(r, 6));

    LuciaStatus {
        extracted: root.is_some(),
        mod_version: WHITEHORSE_VERSION.to_string(),
        whitehorse_installed,
        whitehorse_active,
        legacy_lucia_combos,
        legacy_lucia_active,
        orig_game_dir: orig_gd.map(|p| p.to_string_lossy().to_string()),
        active_game_dir: active_gd.map(|p| p.to_string_lossy().to_string()),
        active_style,
        active_texture,
        installed_combos,
        last_log_tail,
    }
}

pub fn get_lucia_preview(
    vodka_dir: &Path,
    style: &str,
    texture: &str,
) -> Result<LuciaPreviewImages> {
    let root = ensure_lucia_extracted(vodka_dir)?;
    let files_dir = root.join("files");
    let front_bytes = fs::read(files_dir.join(format!("face{style}_{texture}.jpg")))
        .with_context(|| {
            format!("Whitehorse {WHITEHORSE_VERSION} 패키지에는 미리보기 이미지가 포함되지 않습니다.")
        })?;
    let side_bytes = fs::read(files_dir.join(format!("side{style}_{texture}.jpg")))
        .with_context(|| {
            format!("Whitehorse {WHITEHORSE_VERSION} 패키지에는 측면 미리보기 이미지가 포함되지 않습니다.")
        })?;
    Ok(LuciaPreviewImages {
        front_data_url: format!("data:image/jpeg;base64,{}", base64_encode(&front_bytes)),
        side_data_url: format!("data:image/jpeg;base64,{}", base64_encode(&side_bytes)),
    })
}

fn ps_quote(s: &str) -> String {
    s.replace('\'', "''")
}

fn find_installed_whitehorse_target(orig_gd: &Path) -> Option<PathBuf> {
    let preferred = orig_gd.join("Mods").join(WHITEHORSE_FOLDER_NAME);
    if preferred.join("R30-verified.txt").is_file() {
        return Some(preferred);
    }
    let mods_dir = orig_gd.join("Mods");
    let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in fs::read_dir(&mods_dir).ok()?.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        let marker = p.join("R30-verified.txt");
        if (name.starts_with("whitehorse_") || is_whitehorse_dir(&p)) && marker.is_file() {
            let mtime = fs::metadata(&marker)
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            candidates.push((mtime, p));
        }
    }
    candidates.sort_by_key(|(t, _)| *t);
    candidates.pop().map(|(_, p)| p)
}

pub fn install_lucia_combo(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    data_dir: Option<&Path>,
    _style: &str,
    _texture: &str,
) -> Result<String> {
    if is_game_or_vodka_running() {
        bail!("게임 또는 런처(vodka.exe / vodka-launcher.exe / larp.exe / game_scarlett_master.exe)가 실행 중이면 설치가 차단됩니다. 완전히 종료한 뒤 다시 시도해 주세요.");
    }

    let wh_root = ensure_lucia_extracted(vodka_dir)?;
    let run_ps1 = wh_root.join("files").join("Run.ps1");
    let orig_gd = resolve_original_game_dir(vodka_dir, game_dir).context(
        "게임 원본 폴더를 찾을 수 없습니다. 먼저 게임 원본 폴더(game_scarlett_master.exe 위치)를 지정해 주세요.",
    )?;
    if !orig_gd.join("game_scarlett_master.exe").is_file() {
        bail!(
            "게임 원본 폴더에서 game_scarlett_master.exe를 찾지 못했습니다: {}",
            orig_gd.display()
        );
    }

    // Legacy incompatibility guard: block Whitehorse install if old Lucia 회춘모드 exists
    let mut legacy_names: Vec<String> = list_legacy_lucia_folders(&orig_gd)
        .into_iter()
        .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string))
        .collect();
    if let Some(cur) = resolve_game_dir(vodka_dir, game_dir) {
        if let Some(name) = cur.file_name().and_then(|n| n.to_str()) {
            if is_legacy_lucia_folder_name(name) && !legacy_names.iter().any(|x| x == name) {
                legacy_names.push(name.to_string());
            }
        }
    }
    if !legacy_names.is_empty() {
        bail!(
            "루시아 회춘모드(구버전: {})와 호환되지 않습니다. 먼저 '구버전 회춘모드 삭제' 버튼으로 회춘모드를 제거한 뒤 설치해 주세요.",
            legacy_names.join(", ")
        );
    }

    // Persist original game root so restoring stock always works even across restarts
    let tools_wh = vodka_dir.join("tools").join("Whitehorse");
    let _ = fs::create_dir_all(&tools_wh);
    let _ = fs::write(
        tools_wh.join("orig_game_dir.txt"),
        orig_gd.to_string_lossy().as_bytes(),
    );

    let vodka_cfg = crate::extras::skuza_config_path()
        .ok()
        .filter(|p| p.is_file());

    // Pre-sync TrueKeys & VODKA bindings.ini so Run.ps1::Check-InputSet never aborts
    if is_truekeys_hooked_in_game_dir(&orig_gd) {
        let tk_ini = orig_gd.join("truekeys.ini");
        if tk_ini.is_file() {
            if let Ok(raw) = fs::read_to_string(&tk_ini) {
                let fixed = ensure_truekeys_vodka_on(&raw);
                let _ = fs::write(&tk_ini, &fixed);
                let _ = fs::write(vodka_dir.join("truekeys.ini.slvk_backup"), &fixed);
            }
        }
        let _ = sync_vodka_bindings_for_truekeys(vodka_dir, Some(&orig_gd), data_dir, true);

        // Also ensure the exact bindings file Check-InputSet inspects exists with a single Enabled = 0 line
        let cfg_for_bind = vodka_cfg
            .clone()
            .unwrap_or_else(|| vodka_dir.join("launcher-config.json"));
        let check_bind = read_launcher_bindings_override(&cfg_for_bind, vodka_dir)
            .filter(|p| {
                !p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case("truekeys.ini"))
            })
            .unwrap_or_else(|| vodka_dir.join("bindings.ini"));
        if vodka_dir.join("vodka-launcher.exe").is_file() || check_bind.is_file() {
            let _ = ensure_bindings_file_enabled(&check_bind, "0");
        }
    }

    // Run official Run.ps1 elevated via UTF-8 BOM wrapper script (Whitehorse uses fixed 100 / Full)
    let tmp = tempfile::tempdir()?;
    let wrapper_path = tmp.path().join("slvk_whitehorse_run.ps1");
    let vodka_cfg_arg = vodka_cfg
        .as_ref()
        .map(|p| format!(" -VodkaSettings '{}'", ps_quote(&p.to_string_lossy())))
        .unwrap_or_default();

    let script = format!(
        "\u{feff}$ErrorActionPreference = 'Stop'\r\n\
         & '{}' -Action Install -GameRoot '{}' -LauncherRoot '{}' -Style '100' -Texture 'Full'{}\r\n\
         exit $LASTEXITCODE\r\n",
        ps_quote(&run_ps1.to_string_lossy()),
        ps_quote(&orig_gd.to_string_lossy()),
        ps_quote(&vodka_dir.to_string_lossy()),
        vodka_cfg_arg,
    );
    fs::write(&wrapper_path, script.as_bytes())
        .context("임시 Whitehorse 실행 스크립트 생성 실패")?;

    #[cfg(windows)]
    {
        let ps_cmd = format!(
            "$p = Start-Process -FilePath 'powershell.exe' -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-WindowStyle','Hidden','-File','{}') -WorkingDirectory '{}' -Verb RunAs -Wait -PassThru; exit $p.ExitCode",
            ps_quote(&wrapper_path.to_string_lossy()),
            ps_quote(&wh_root.to_string_lossy()),
        );
        let mut cmd = Command::new("powershell");
        cmd.args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps_cmd]);
        cmd.creation_flags(CREATE_NO_WINDOW);
        let out = cmd.output().context("Whitehorse 관리자 권한 실행 실패")?;
        if !out.status.success() {
            let log_err = read_log_tail(&wh_root, 12)
                .and_then(|tail| {
                    tail.lines()
                        .rev()
                        .find(|l| l.contains("오류 |"))
                        .map(str::to_string)
                })
                .unwrap_or_default();
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let detail = if !log_err.is_empty() {
                log_err
            } else if !stderr.is_empty() {
                stderr
            } else {
                format!(
                    "exit {:?} (관리자 권한 승인 취소 또는 NTFS 여유 공간 8GB 확인 필요)",
                    out.status.code()
                )
            };
            bail!("Whitehorse 설치 실패: {detail}");
        }
    }
    #[cfg(not(windows))]
    {
        bail!("Whitehorse 심볼릭 링크 설치는 Windows 환경에서만 지원됩니다.");
    }

    let Some(target_combo_dir) = find_installed_whitehorse_target(&orig_gd) else {
        let log_tail = read_log_tail(&wh_root, 6).unwrap_or_default();
        bail!("Whitehorse 검증 파일(R30-verified.txt)이 생성되지 않았습니다. 로그: {log_tail}");
    };

    update_launcher_game_dir(vodka_dir, &target_combo_dir)?;
    let _ = record_mod_install(
        vodka_dir,
        "lucia",
        "루시아 외형모드 (Whitehorse)",
        WHITEHORSE_VERSION,
        "bundled",
        None,
        vec!["tools/Whitehorse".into()],
    );

    Ok(format!(
        "루시아 외형모드 Whitehorse {WHITEHORSE_VERSION} 설치 및 런처 자동 연결 완료! ({})",
        target_combo_dir.display()
    ))
}

pub fn remove_legacy_lucia_mods(vodka_dir: &Path, game_dir: Option<&Path>) -> Result<String> {
    if is_game_or_vodka_running() {
        bail!("게임 또는 런처가 실행 중에는 구버전 회춘모드를 삭제할 수 없습니다. 완전히 종료한 뒤 다시 시도해 주세요.");
    }

    let orig_gd = resolve_original_game_dir(vodka_dir, game_dir);
    let active_gd = resolve_game_dir(vodka_dir, game_dir);
    let mut removed = Vec::new();

    if let Some(orig) = orig_gd.as_deref() {
        let active_is_legacy = active_gd
            .as_deref()
            .and_then(|d| d.file_name().and_then(|n| n.to_str()))
            .is_some_and(is_legacy_lucia_folder_name);
        if active_is_legacy {
            update_launcher_game_dir(vodka_dir, orig)?;
            removed.push("런처 경로 원본 복원".to_string());
        }
        for folder in list_legacy_lucia_folders(orig) {
            let name = folder
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            fs::remove_dir_all(&folder)
                .with_context(|| format!("구버전 회춘모드 폴더 삭제 실패: {}", folder.display()))?;
            removed.push(name);
        }
    }

    let tools_lucia = vodka_dir.join("tools").join("Lucia");
    if tools_lucia.is_dir() {
        fs::remove_dir_all(&tools_lucia).context("tools/Lucia 폴더 삭제 실패")?;
        removed.push("tools/Lucia".to_string());
    }

    if removed.is_empty() {
        Ok("삭제할 구버전 루시아 회춘모드가 없습니다.".into())
    } else {
        Ok(format!(
            "구버전 루시아 회춘모드 삭제 완료 ({}건): {}",
            removed.len(),
            removed.join(", ")
        ))
    }
}

pub fn restore_lucia_stock(vodka_dir: &Path, game_dir: Option<&Path>) -> Result<String> {
    let orig_gd = resolve_original_game_dir(vodka_dir, game_dir).context(
        "게임 원본 폴더를 찾을 수 없습니다. 경로 설정에서 원본 game_scarlett_master.exe 폴더를 지정해 주세요.",
    )?;
    update_launcher_game_dir(vodka_dir, &orig_gd)?;
    Ok(format!(
        "원본 외형(게임 원본 폴더)으로 복구했습니다! ({})",
        orig_gd.display()
    ))
}

pub fn cleanup_unused_lucia_combos(vodka_dir: &Path, game_dir: Option<&Path>) -> Result<String> {
    if is_game_or_vodka_running() {
        bail!("게임 실행 중에는 외형모드 폴더를 정리할 수 없습니다. 게임을 종료한 뒤 다시 시도해 주세요.");
    }
    let orig_gd = resolve_original_game_dir(vodka_dir, game_dir)
        .context("게임 원본 폴더를 찾을 수 없습니다.")?;
    let active_gd = resolve_game_dir(vodka_dir, game_dir);
    let mods_dir = orig_gd.join("Mods");
    if !mods_dir.is_dir() {
        return Ok("정리할 미사용 외형모드 폴더가 없습니다.".into());
    }

    let mut removed = Vec::new();
    for entry in fs::read_dir(&mods_dir)? {
        let entry = entry?;
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let lower = name.to_ascii_lowercase();
        if !lower.starts_with("lucia_") && !lower.starts_with("whitehorse_") {
            continue;
        }
        if active_gd.as_deref().is_some_and(|agd| paths_match(agd, &p)) {
            continue;
        }
        fs::remove_dir_all(&p)
            .with_context(|| format!("미사용 폴더 삭제 실패: {}", p.display()))?;
        removed.push(name);
    }

    if removed.is_empty() {
        Ok("정리할 미사용 외형모드 폴더가 없습니다.".into())
    } else {
        Ok(format!(
            "미사용 외형모드 폴더 {}개를 정리했습니다: {}",
            removed.len(),
            removed.join(", ")
        ))
    }
}
