// src-tauri/src/lucia.rs
// Built-in Lucia 회춘모드 (v0.9 R30.8) studio engine: embeds archive, renders previews,
// runs Run.ps1 elevated with zero external GUI, and updates launcher gameDir atomically.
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
    ensure_truekeys_vodka_on, is_truekeys_hooked_in_game_dir, record_mod_install,
    resolve_game_dir, sync_vodka_bindings_for_truekeys, update_launcher_game_dir,
};
use crate::mod_updater::{is_game_or_vodka_running, strip_zone_identifiers};

const EMBEDDED_LUCIA_ZIP: &[u8] = include_bytes!("../assets/lucia_r308.zip");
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

fn validate_style_texture(style: &str, texture: &str) -> Result<(&'static str, &'static str)> {
    let s = match style.trim() {
        "100" => "100",
        "75" => "75",
        "50" => "50",
        other => bail!("지원하지 않는 얼굴형 비율입니다: {other} (100 / 75 / 50)"),
    };
    let t = match texture.trim() {
        "Full" | "full" => "Full",
        "Lip" | "lip" => "Lip",
        "Stock" | "stock" => "Stock",
        other => bail!("지원하지 않는 텍스처 옵션입니다: {other} (Full / Lip / Stock)"),
    };
    Ok((s, t))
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
    let target_dir = vodka_dir.join("tools").join("Lucia");
    if let Some(root) = find_lucia_root_with_run_ps1(&target_dir) {
        return Ok(root);
    }

    fs::create_dir_all(&target_dir).context("tools/Lucia 폴더 생성 실패")?;
    let mut archive = ZipArchive::new(Cursor::new(EMBEDDED_LUCIA_ZIP))
        .context("내장 Lucia_v0.9_R30.8.zip 열기 실패")?;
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
        .context("내장 Lucia 압축 해제 후 files/Run.ps1을 찾지 못했습니다.")
}

fn is_lucia_patched_dir(dir: &Path) -> bool {
    dir.join("R30-verified.txt").is_file() || dir.join("R29-verified.txt").is_file()
}

pub fn resolve_original_game_dir(vodka_dir: &Path, explicit_game_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(cur) = resolve_game_dir(vodka_dir, explicit_game_dir) {
        if !is_lucia_patched_dir(&cur) {
            return Some(cur);
        }
        // Walk up `<orig>/Mods/Lucia_R308_*` -> `<orig>`
        if let Some(orig) = cur.parent().and_then(|p| p.parent()) {
            if orig.join("game_scarlett_master.exe").is_file() && !is_lucia_patched_dir(orig) {
                return Some(orig.to_path_buf());
            }
        }
    }
    let saved = vodka_dir.join("tools").join("Lucia").join("orig_game_dir.txt");
    if let Ok(raw) = fs::read_to_string(&saved) {
        let p = PathBuf::from(raw.trim());
        if p.is_dir() && p.join("game_scarlett_master.exe").is_file() && !is_lucia_patched_dir(&p) {
            return Some(p);
        }
    }
    None
}

fn parse_combo_name(folder_name: &str) -> Option<(String, String)> {
    let rest = folder_name.strip_prefix("Lucia_R308_")?;
    let (style, texture) = rest.split_once('_')?;
    Some((style.to_string(), texture.to_string()))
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
    ca.to_string_lossy().eq_ignore_ascii_case(&cb.to_string_lossy())
}

pub fn get_lucia_status(vodka_dir: &Path, game_dir: Option<&Path>) -> LuciaStatus {
    let root = find_lucia_root_with_run_ps1(&vodka_dir.join("tools").join("Lucia"));
    let active_gd = resolve_game_dir(vodka_dir, game_dir);
    let orig_gd = resolve_original_game_dir(vodka_dir, game_dir);

    let (active_style, active_texture) = active_gd
        .as_deref()
        .filter(|d| is_lucia_patched_dir(d))
        .and_then(|d| d.file_name().and_then(|n| n.to_str()))
        .and_then(parse_combo_name)
        .map(|(s, t)| (Some(s), Some(t)))
        .unwrap_or((None, None));

    let mut installed_combos = Vec::new();
    if let Some(orig) = orig_gd.as_deref() {
        let mods_dir = orig.join("Mods");
        if let Ok(entries) = fs::read_dir(&mods_dir) {
            for e in entries.flatten() {
                let p = e.path();
                if !p.is_dir() || !p.join("R30-verified.txt").is_file() {
                    continue;
                }
                let fname = e.file_name().to_string_lossy().to_string();
                let Some((style, texture)) = parse_combo_name(&fname) else {
                    continue;
                };
                let active = active_gd
                    .as_deref()
                    .is_some_and(|agd| paths_match(agd, &p));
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

    let last_log_tail = root.as_deref().and_then(|r| read_log_tail(r, 6));

    LuciaStatus {
        extracted: root.is_some(),
        orig_game_dir: orig_gd.map(|p| p.to_string_lossy().to_string()),
        active_game_dir: active_gd.map(|p| p.to_string_lossy().to_string()),
        active_style,
        active_texture,
        installed_combos,
        last_log_tail,
    }
}

pub fn get_lucia_preview(vodka_dir: &Path, style: &str, texture: &str) -> Result<LuciaPreviewImages> {
    let (s, t) = validate_style_texture(style, texture)?;
    let root = ensure_lucia_extracted(vodka_dir)?;
    let files_dir = root.join("files");
    let front_bytes = fs::read(files_dir.join(format!("face{s}_{t}.jpg")))
        .with_context(|| format!("정면 미리보기 이미지 없음: face{s}_{t}.jpg"))?;
    let side_bytes = fs::read(files_dir.join(format!("side{s}_{t}.jpg")))
        .with_context(|| format!("측면 미리보기 이미지 없음: side{s}_{t}.jpg"))?;
    Ok(LuciaPreviewImages {
        front_data_url: format!("data:image/jpeg;base64,{}", base64_encode(&front_bytes)),
        side_data_url: format!("data:image/jpeg;base64,{}", base64_encode(&side_bytes)),
    })
}

fn ps_quote(s: &str) -> String {
    s.replace('\'', "''")
}

pub fn install_lucia_combo(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    data_dir: Option<&Path>,
    style: &str,
    texture: &str,
) -> Result<String> {
    let (s, t) = validate_style_texture(style, texture)?;
    if is_game_or_vodka_running() {
        bail!("게임(vodka.exe / vodka-launcher.exe / game_scarlett_master.exe)이 실행 중이면 회춘모드 설치가 차단됩니다. 게임을 완전히 종료한 뒤 다시 시도해 주세요.");
    }

    let lucia_root = ensure_lucia_extracted(vodka_dir)?;
    let run_ps1 = lucia_root.join("files").join("Run.ps1");
    let orig_gd = resolve_original_game_dir(vodka_dir, game_dir).context(
        "게임 원본 폴더를 찾을 수 없습니다. 먼저 게임 원본 폴더(game_scarlett_master.exe 위치)를 지정해 주세요.",
    )?;
    if !orig_gd.join("game_scarlett_master.exe").is_file() {
        bail!(
            "게임 원본 폴더에서 game_scarlett_master.exe를 찾지 못했습니다: {}",
            orig_gd.display()
        );
    }

    // Persist original game root so restoring stock always works even across restarts
    let tools_lucia = vodka_dir.join("tools").join("Lucia");
    let _ = fs::create_dir_all(&tools_lucia);
    let _ = fs::write(
        tools_lucia.join("orig_game_dir.txt"),
        orig_gd.to_string_lossy().as_bytes(),
    );

    // Pre-sync TrueKeys consistency so Run.ps1::Check-InputSet never aborts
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
    }

    // Run official Run.ps1 elevated via a UTF-8 BOM wrapper script (avoids quoting issues)
    let tmp = tempfile::tempdir()?;
    let wrapper_path = tmp.path().join("slvk_lucia_run.ps1");
    let vodka_cfg = crate::extras::skuza_config_path()
        .ok()
        .filter(|p| p.is_file());
    let vodka_cfg_arg = vodka_cfg
        .as_ref()
        .map(|p| format!(" -VodkaSettings '{}'", ps_quote(&p.to_string_lossy())))
        .unwrap_or_default();

    let script = format!(
        "\u{feff}$ErrorActionPreference = 'Stop'\r\n\
         & '{}' -Action Install -GameRoot '{}' -LauncherRoot '{}' -Style '{}' -Texture '{}'{}\r\n\
         exit $LASTEXITCODE\r\n",
        ps_quote(&run_ps1.to_string_lossy()),
        ps_quote(&orig_gd.to_string_lossy()),
        ps_quote(&vodka_dir.to_string_lossy()),
        s,
        t,
        vodka_cfg_arg,
    );
    fs::write(&wrapper_path, script.as_bytes()).context("임시 Lucia 실행 스크립트 생성 실패")?;

    #[cfg(windows)]
    {
        let ps_cmd = format!(
            "$p = Start-Process -FilePath 'powershell.exe' -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-WindowStyle','Hidden','-File','{}') -WorkingDirectory '{}' -Verb RunAs -Wait -PassThru; exit $p.ExitCode",
            ps_quote(&wrapper_path.to_string_lossy()),
            ps_quote(&lucia_root.to_string_lossy()),
        );
        let mut cmd = Command::new("powershell");
        cmd.args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps_cmd]);
        cmd.creation_flags(CREATE_NO_WINDOW);
        let out = cmd.output().context("회춘모드 관리자 권한 실행 실패")?;
        if !out.status.success() {
            let log_err = read_log_tail(&lucia_root, 12)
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
                format!("exit {:?} (관리자 권한 승인 취소 또는 NTFS 여유 공간 8GB 확인 필요)", out.status.code())
            };
            bail!("회춘모드 설치 실패: {detail}");
        }
    }
    #[cfg(not(windows))]
    {
        bail!("Lucia 회춘모드 심볼릭 링크 설치는 Windows 환경에서만 지원됩니다.");
    }

    let target_combo_dir = orig_gd.join("Mods").join(format!("Lucia_R308_{s}_{t}"));
    if !target_combo_dir.join("R30-verified.txt").is_file() {
        let log_tail = read_log_tail(&lucia_root, 6).unwrap_or_default();
        bail!(
            "회춘모드 조합 검증 파일(R30-verified.txt)이 생성되지 않았습니다. 로그: {log_tail}"
        );
    }

    update_launcher_game_dir(vodka_dir, &target_combo_dir)?;
    let _ = record_mod_install(
        vodka_dir,
        "lucia",
        "Lucia 회춘모드",
        "v0.9 R30.8",
        "bundled",
        None,
        vec!["tools/Lucia".into()],
    );

    let tex_label = match t {
        "Full" => "전체 보정",
        "Lip" => "입술 조금 수정",
        _ => "전체 원본",
    };
    Ok(format!(
        "Lucia 회춘모드({s}% · {tex_label}) 설치 및 런처 자동 연결 완료! ({})",
        target_combo_dir.display()
    ))
}

pub fn restore_lucia_stock(vodka_dir: &Path, game_dir: Option<&Path>) -> Result<String> {
    let orig_gd = resolve_original_game_dir(vodka_dir, game_dir).context(
        "게임 원본 폴더를 찾을 수 없습니다. 경로 설정에서 원본 game_scarlett_master.exe 폴더를 지정해 주세요.",
    )?;
    update_launcher_game_dir(vodka_dir, &orig_gd)?;
    Ok(format!(
        "원본 얼굴(게임 원본 폴더)로 복구했습니다! ({})",
        orig_gd.display()
    ))
}

pub fn cleanup_unused_lucia_combos(vodka_dir: &Path, game_dir: Option<&Path>) -> Result<String> {
    if is_game_or_vodka_running() {
        bail!("게임 실행 중에는 회춘모드 조합을 정리할 수 없습니다. 게임을 종료한 뒤 다시 시도해 주세요.");
    }
    let orig_gd = resolve_original_game_dir(vodka_dir, game_dir)
        .context("게임 원본 폴더를 찾을 수 없습니다.")?;
    let active_gd = resolve_game_dir(vodka_dir, game_dir);
    let mods_dir = orig_gd.join("Mods");
    if !mods_dir.is_dir() {
        return Ok("정리할 미사용 회춘모드 조합이 없습니다.".into());
    }

    let mut removed = Vec::new();
    for entry in fs::read_dir(&mods_dir)? {
        let entry = entry?;
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("Lucia_R308_") {
            continue;
        }
        if active_gd.as_deref().is_some_and(|agd| paths_match(agd, &p)) {
            continue;
        }
        fs::remove_dir_all(&p)
            .with_context(|| format!("미사용 조합 삭제 실패: {}", p.display()))?;
        removed.push(name);
    }

    if removed.is_empty() {
        Ok("정리할 미사용 회춘모드 조합이 없습니다.".into())
    } else {
        Ok(format!(
            "미사용 회춘모드 조합 {}개를 정리했습니다: {}",
            removed.len(),
            removed.join(", ")
        ))
    }
}
