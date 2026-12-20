// src-tauri/src/lucia.rs
// Built-in 루시아 외형모드 — WhiteHorse MOD STUDIO v1.1.0 manager.
// Downloads the 9 standalone studio files (~171 MB) on demand from preview77.tistory.com/33
// (with HTTP Range resume, cancellation, PE header verification & Zone.Identifier strip),
// supports local folder import fallback, launches Whitehorse Studio.exe elevated,
// guards against incompatible legacy Lucia 회춘모드, and tracks original/active game folders.
use anyhow::{bail, Context, Result};
use reqwest::blocking::Client;
use reqwest::header::{RANGE, REFERER, USER_AGENT};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::Emitter;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use crate::mod_registry::{
    ensure_bindings_file_enabled, ensure_truekeys_vodka_on, is_truekeys_hooked_in_game_dir,
    record_mod_install, resolve_game_dir, sync_vodka_bindings_for_truekeys,
    update_launcher_game_dir,
};
use crate::mod_updater::{is_game_or_vodka_running, strip_zone_identifiers};

pub const WHITEHORSE_VERSION: &str = "v1.1.0";
pub const WHITEHORSE_TISTORY_URL: &str = "https://preview77.tistory.com/33";
pub const STUDIO_DIR_NAME: &str = "WhitehorseStudio";
pub const STUDIO_EXE_NAME: &str = "Whitehorse Studio.exe";
pub const REQUIRED_STUDIO_FILES: [&str; 9] = [
    "Whitehorse Studio.exe",
    "Whitehorse Studio.01.pak",
    "Whitehorse Studio.02.pak",
    "Whitehorse Studio.03.pak",
    "Whitehorse Studio.04.pak",
    "Whitehorse Studio.05.pak",
    "Whitehorse Studio.06.pak",
    "Whitehorse Studio.07.pak",
    "Whitehorse Studio.08.pak",
];

const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const MIN_STUDIO_FILE_BYTES: u64 = 1024 * 1024; // sanity floor (actual files are ~18.7-19.0 MB)

static DOWNLOAD_CANCEL: AtomicBool = AtomicBool::new(false);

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
    // v1.1.0 Studio fields
    pub studio_dir: Option<String>,
    pub studio_ready: bool,
    pub present_files: Vec<String>,
    pub missing_files: Vec<String>,
    pub studio_url: String,
    pub legacy_v1019_dir: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LuciaPreviewImages {
    pub front_data_url: String,
    pub side_data_url: String,
}

pub fn cancel_whitehorse_download() {
    DOWNLOAD_CANCEL.store(true, Ordering::SeqCst);
}

pub fn studio_dir(vodka_dir: &Path) -> PathBuf {
    vodka_dir.join("tools").join(STUDIO_DIR_NAME)
}

pub fn orig_game_dir_file(vodka_dir: &Path) -> PathBuf {
    vodka_dir.join("tools").join("orig_game_dir.txt")
}

pub fn is_legacy_lucia_folder_name(name: &str) -> bool {
    name.to_ascii_lowercase().starts_with("lucia_")
}

pub fn is_whitehorse_dir(dir: &Path) -> bool {
    let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    if is_legacy_lucia_folder_name(name) {
        return false;
    }
    if lower.starts_with("whitehorse") {
        return true;
    }
    let marker = dir.join("R30-verified.txt");
    if fs::read_to_string(marker)
        .ok()
        .is_some_and(|s| s.to_ascii_lowercase().contains("whitehorse"))
    {
        return true;
    }
    // v1.1.0 Studio can create custom-named folders under `<orig>/Mods/<name>/`
    if let Some(parent_name) = dir
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
    {
        if parent_name.eq_ignore_ascii_case("mods") && dir.join("game_scarlett_master.exe").is_file()
        {
            return true;
        }
    }
    false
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

fn is_valid_studio_file(path: &Path, is_exe: bool) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() < MIN_STUDIO_FILE_BYTES {
        return false;
    }
    if is_exe {
        let Ok(mut f) = File::open(path) else {
            return false;
        };
        let mut magic = [0u8; 2];
        if f.read_exact(&mut magic).is_err() || magic != [b'M', b'Z'] {
            return false;
        }
    }
    true
}

pub fn inspect_studio_files(dir: &Path) -> (Vec<String>, Vec<String>) {
    let mut present = Vec::new();
    let mut missing = Vec::new();
    for name in REQUIRED_STUDIO_FILES {
        let p = dir.join(name);
        let is_exe = name.eq_ignore_ascii_case(STUDIO_EXE_NAME);
        if is_valid_studio_file(&p, is_exe) {
            present.push(name.to_string());
        } else {
            missing.push(name.to_string());
        }
    }
    (present, missing)
}

pub fn is_studio_ready(vodka_dir: &Path) -> bool {
    let dir = studio_dir(vodka_dir);
    let (_, missing) = inspect_studio_files(&dir);
    missing.is_empty()
}

fn is_lucia_patched_dir(dir: &Path) -> bool {
    if dir.join("R30-verified.txt").is_file() || dir.join("R29-verified.txt").is_file() {
        return true;
    }
    // Check if directory lives directly under `<orig>/Mods/<combo>` with `game_scarlett_master.exe`
    if let (Some(mods_dir), Some(orig_dir)) = (dir.parent(), dir.parent().and_then(|p| p.parent())) {
        if mods_dir
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("mods"))
            && orig_dir.join("game_scarlett_master.exe").is_file()
            && dir.join("game_scarlett_master.exe").is_file()
        {
            return true;
        }
    }
    false
}

pub fn resolve_original_game_dir(
    vodka_dir: &Path,
    explicit_game_dir: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(cur) = resolve_game_dir(vodka_dir, explicit_game_dir) {
        if !is_lucia_patched_dir(&cur) {
            return Some(cur);
        }
        // Walk up `<orig>/Mods/<combo>` -> `<orig>`
        if let Some(orig) = cur.parent().and_then(|p| p.parent()) {
            if orig.join("game_scarlett_master.exe").is_file() && !is_lucia_patched_dir(orig) {
                return Some(orig.to_path_buf());
            }
        }
    }
    let primary_saved = orig_game_dir_file(vodka_dir);
    for saved in [
        primary_saved.clone(),
        vodka_dir.join("tools").join("Whitehorse").join("orig_game_dir.txt"),
        vodka_dir.join("tools").join("Lucia").join("orig_game_dir.txt"),
    ] {
        if let Ok(raw) = fs::read_to_string(&saved) {
            let trimmed = raw.trim_start_matches('\u{feff}').trim();
            if trimmed.is_empty() {
                continue;
            }
            let p = PathBuf::from(trimmed);
            if p.is_dir()
                && p.join("game_scarlett_master.exe").is_file()
                && !is_lucia_patched_dir(&p)
            {
                // Auto-migrate legacy orig_game_dir.txt to tools/orig_game_dir.txt
                if saved != primary_saved && !primary_saved.is_file() {
                    if let Some(parent) = primary_saved.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    let _ = fs::write(&primary_saved, trimmed.as_bytes());
                }
                return Some(p);
            }
        }
    }
    None
}

fn parse_combo_name(folder_name: &str) -> (String, String) {
    let lower = folder_name.to_ascii_lowercase();
    if lower.starts_with("whitehorse_v1_0_19") {
        return ("v1.0.19".to_string(), "통합 외형".to_string());
    }
    if let Some(rest) = lower.strip_prefix("whitehorse_") {
        let label = rest
            .strip_suffix("_100_full")
            .unwrap_or(rest)
            .replace('_', ".");
        return (format!("Studio ({label})"), "커스텀 외형".to_string());
    }
    if lower.contains("whitehorse") {
        return (WHITEHORSE_VERSION.to_string(), "커스텀 외형".to_string());
    }
    if let Some(rest) = folder_name.strip_prefix("Lucia_R308_") {
        if let Some((style, texture)) = rest.split_once('_') {
            return (style.to_string(), texture.to_string());
        }
    }
    if is_legacy_lucia_folder_name(folder_name) {
        return ("구버전 회춘모드".to_string(), folder_name.to_string());
    }
    (WHITEHORSE_VERSION.to_string(), folder_name.to_string())
}

fn read_log_tail(vodka_dir: &Path, max_lines: usize) -> Option<String> {
    for candidate in [
        studio_dir(vodka_dir).join("studio.log"),
        vodka_dir.join("tools").join("Whitehorse").join("files").join("R30.log"),
    ] {
        let Ok(raw) = fs::read_to_string(&candidate) else {
            continue;
        };
        let lines: Vec<&str> = raw
            .trim_start_matches('\u{feff}')
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if !lines.is_empty() {
            let start = lines.len().saturating_sub(max_lines);
            return Some(lines[start..].join("\n"));
        }
    }
    None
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
    let sdir = studio_dir(vodka_dir);
    let (present_files, missing_files) = inspect_studio_files(&sdir);
    let studio_ready = missing_files.is_empty();
    let legacy_v1019_dir = vodka_dir.join("tools").join("Whitehorse").is_dir();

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
        .map(parse_combo_name)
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
                let is_legacy = is_legacy_lucia_folder_name(&fname);
                if is_legacy {
                    legacy_lucia_combos.push(fname.clone());
                }
                let has_game = p.join("game_scarlett_master.exe").is_file();
                let has_marker = p.join("R30-verified.txt").is_file() || p.join("R29-verified.txt").is_file();
                if !has_game && !has_marker {
                    continue;
                }
                if !is_legacy && (is_whitehorse_dir(&p) || has_marker) {
                    whitehorse_installed = true;
                }
                let (style, texture) = parse_combo_name(&fname);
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

    LuciaStatus {
        extracted: studio_ready,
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
        last_log_tail: read_log_tail(vodka_dir, 8),
        studio_dir: sdir.is_dir().then(|| sdir.to_string_lossy().to_string()),
        studio_ready,
        present_files,
        missing_files,
        studio_url: WHITEHORSE_TISTORY_URL.to_string(),
        legacy_v1019_dir,
    }
}

pub fn get_lucia_preview(
    _vodka_dir: &Path,
    _style: &str,
    _texture: &str,
) -> Result<LuciaPreviewImages> {
    bail!("WhiteHorse MOD STUDIO {WHITEHORSE_VERSION}는 전용 GUI 스튜디오 안에서 실시간 얼굴·전신 미리보기를 제공합니다.")
}

fn ps_quote(s: &str) -> String {
    s.replace('\'', "''")
}

fn decode_html_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

/// Extract exact signed download URLs for all 9 WhiteHorse Studio v1.1.0 files from the Tistory HTML.
fn extract_studio_urls(html: &str) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    let mut pos = 0usize;
    let bytes = html.as_bytes();
    while pos < bytes.len() {
        let Some(rel_idx) = html[pos..].find("http") else {
            break;
        };
        let start = pos + rel_idx;
        let tail = &html[start..];
        if !tail.starts_with("https://") && !tail.starts_with("http://") {
            pos = start + 4;
            continue;
        }
        let end_rel = tail
            .find(|c: char| matches!(c, '"' | '\'' | '<' | '>' | ' ' | '\n' | '\r' | '\t'))
            .unwrap_or(tail.len());
        let raw_url = &tail[..end_rel];
        pos = start + end_rel.max(4);

        let url = decode_html_entities(raw_url);
        let lower = url.to_ascii_lowercase();
        if !lower.contains("kakaocdn.net") && !lower.contains("tistory.com") {
            continue;
        }
        for name in REQUIRED_STUDIO_FILES {
            if found.contains_key(name) {
                continue;
            }
            let lower_name = name.to_ascii_lowercase();
            let enc_space = lower_name.replace(' ', "%20");
            let enc_plus = lower_name.replace(' ', "+");
            if lower.contains(&enc_space) || lower.contains(&enc_plus) || lower.contains(&lower_name) {
                found.insert(name.to_string(), url.clone());
                break;
            }
        }
    }
    found
}

fn emit_progress(
    app: &tauri::AppHandle,
    stage: &str,
    file_index: usize,
    file_name: &str,
    file_downloaded: u64,
    file_total: u64,
    overall_downloaded: u64,
    overall_total: u64,
) {
    let percent = if overall_total > 0 {
        ((overall_downloaded as f64 / overall_total as f64) * 100.0).clamp(0.0, 100.0)
    } else {
        ((file_index as f64 / REQUIRED_STUDIO_FILES.len() as f64) * 100.0).clamp(0.0, 100.0)
    };
    let _ = app.emit(
        "whitehorse-progress",
        json!({
            "stage": stage,
            "file_index": file_index,
            "total_files": REQUIRED_STUDIO_FILES.len(),
            "file_name": file_name,
            "file_downloaded": file_downloaded,
            "file_total": file_total,
            "overall_downloaded": overall_downloaded,
            "overall_total": overall_total,
            "percent": (percent * 10.0).round() / 10.0,
        }),
    );
}

pub fn download_whitehorse_studio(app: &tauri::AppHandle, vodka_dir: &Path) -> Result<String> {
    DOWNLOAD_CANCEL.store(false, Ordering::SeqCst);
    let target_dir = studio_dir(vodka_dir);
    fs::create_dir_all(&target_dir).context("tools/WhitehorseStudio 폴더 생성 실패")?;

    let client = Client::builder()
        .timeout(Duration::from_secs(180))
        .connect_timeout(Duration::from_secs(20))
        .build()
        .context("HTTP 클라이언트 초기화 실패")?;

    emit_progress(app, "fetching", 0, "배포 페이지 확인 중...", 0, 0, 0, 0);
    let html = client
        .get(WHITEHORSE_TISTORY_URL)
        .header(USER_AGENT, BROWSER_UA)
        .header(REFERER, WHITEHORSE_TISTORY_URL)
        .send()
        .context("WhiteHorse 배포 페이지 접속 실패")?
        .error_for_status()
        .context("WhiteHorse 배포 페이지 응답 오류")?
        .text()
        .context("WhiteHorse 배포 페이지 읽기 실패")?;

    let urls = extract_studio_urls(&html);
    if urls.len() < REQUIRED_STUDIO_FILES.len() {
        let missing: Vec<&str> = REQUIRED_STUDIO_FILES
            .iter()
            .copied()
            .filter(|n| !urls.contains_key(*n))
            .collect();
        bail!(
            "배포 페이지에서 필요한 9개 파일 중 {}개만 찾았습니다 (누락: {}). '배포 페이지 열기'로 직접 받은 뒤 '로컬 폴더 가져오기'를 이용해 주세요.",
            urls.len(),
            missing.join(", ")
        );
    }

    let est_file_bytes: u64 = 19 * 1024 * 1024;
    let total_files = REQUIRED_STUDIO_FILES.len() as u64;
    let est_overall_total = est_file_bytes * total_files;
    let mut overall_done: u64 = 0;
    let mut downloaded_count = 0usize;

    for (idx, name) in REQUIRED_STUDIO_FILES.iter().enumerate() {
        if DOWNLOAD_CANCEL.load(Ordering::SeqCst) {
            emit_progress(app, "cancelled", idx, name, 0, 0, overall_done, est_overall_total);
            bail!("WhiteHorse MOD STUDIO 다운로드를 취소했습니다. (부분 파일은 다음에 이어받기 가능)");
        }

        let final_path = target_dir.join(name);
        let is_exe = name.eq_ignore_ascii_case(STUDIO_EXE_NAME);
        if is_valid_studio_file(&final_path, is_exe) {
            let sz = fs::metadata(&final_path).map(|m| m.len()).unwrap_or(est_file_bytes);
            overall_done += sz;
            emit_progress(app, "skipped", idx + 1, name, sz, sz, overall_done, est_overall_total);
            continue;
        }

        let url = urls
            .get(*name)
            .with_context(|| format!("다운로드 URL 누락: {name}"))?;
        let part_path = target_dir.join(format!("{name}.part"));
        let existing_len = fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);

        let mut req = client
            .get(url)
            .header(USER_AGENT, BROWSER_UA)
            .header(REFERER, WHITEHORSE_TISTORY_URL);
        if existing_len > 0 {
            req = req.header(RANGE, format!("bytes={existing_len}-"));
        }

        let mut resp = req
            .send()
            .with_context(|| format!("{name} 다운로드 요청 실패"))?;
        let status = resp.status();
        let resumed = status == reqwest::StatusCode::PARTIAL_CONTENT && existing_len > 0;
        if !status.is_success() {
            bail!("{name} 다운로드 실패 (HTTP {status})");
        }

        let content_len = resp.content_length().unwrap_or(est_file_bytes);
        let (mut file, mut file_done, file_total) = if resumed {
            let f = OpenOptions::new().append(true).open(&part_path)?;
            (f, existing_len, existing_len + content_len)
        } else {
            let f = File::create(&part_path)?;
            (f, 0u64, content_len)
        };

        let mut buf = [0u8; 64 * 1024];
        let mut last_emit = std::time::Instant::now();
        loop {
            if DOWNLOAD_CANCEL.load(Ordering::SeqCst) {
                let _ = file.flush();
                emit_progress(
                    app,
                    "cancelled",
                    idx + 1,
                    name,
                    file_done,
                    file_total,
                    overall_done + file_done,
                    est_overall_total,
                );
                bail!("WhiteHorse MOD STUDIO 다운로드를 취소했습니다.");
            }
            let n = resp.read(&mut buf).with_context(|| format!("{name} 수신 오류"))?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])?;
            file_done += n as u64;
            if last_emit.elapsed() >= Duration::from_millis(120) {
                last_emit = std::time::Instant::now();
                emit_progress(
                    app,
                    "downloading",
                    idx + 1,
                    name,
                    file_done,
                    file_total,
                    overall_done + file_done,
                    est_overall_total,
                );
            }
        }
        file.flush()?;
        drop(file);

        if !is_valid_studio_file(&part_path, is_exe) {
            let _ = fs::remove_file(&part_path);
            bail!("{name} 파일 검증 실패 (크기 부족 또는 실행 파일 시그니처 손상). 다시 시도해 주세요.");
        }
        if final_path.exists() {
            let _ = fs::remove_file(&final_path);
        }
        fs::rename(&part_path, &final_path)
            .with_context(|| format!("{name} 저장 완료 처리 실패"))?;
        overall_done += file_done;
        downloaded_count += 1;
        emit_progress(
            app,
            "file_done",
            idx + 1,
            name,
            file_done,
            file_total,
            overall_done,
            est_overall_total,
        );
    }

    strip_zone_identifiers(&target_dir);
    let _ = record_mod_install(
        vodka_dir,
        "lucia",
        "루시아 외형모드 (WhiteHorse MOD STUDIO)",
        WHITEHORSE_VERSION,
        "tistory",
        Some(WHITEHORSE_TISTORY_URL),
        vec![format!("tools/{STUDIO_DIR_NAME}")],
    );
    emit_progress(
        app,
        "done",
        REQUIRED_STUDIO_FILES.len(),
        "설치 준비 완료",
        overall_done,
        overall_done,
        overall_done,
        overall_done,
    );
    Ok(format!(
        "WhiteHorse MOD STUDIO {WHITEHORSE_VERSION} 9개 파일 준비 완료! (신규 다운로드 {downloaded_count}개 · SmartScreen 차단 해제됨)"
    ))
}

pub fn import_whitehorse_studio_folder(vodka_dir: &Path, src_dir: &Path) -> Result<String> {
    if !src_dir.is_dir() {
        bail!("선택한 폴더를 찾을 수 없습니다: {}", src_dir.display());
    }
    let (_, missing) = inspect_studio_files(src_dir);
    if !missing.is_empty() {
        bail!(
            "선택한 폴더에 WhiteHorse MOD STUDIO 파일이 누락되었거나 손상되었습니다: {}",
            missing.join(", ")
        );
    }

    let dst_dir = studio_dir(vodka_dir);
    fs::create_dir_all(&dst_dir).context("tools/WhitehorseStudio 폴더 생성 실패")?;

    let same_dir = paths_match(src_dir, &dst_dir);
    if !same_dir {
        for name in REQUIRED_STUDIO_FILES {
            let src = src_dir.join(name);
            let dst = dst_dir.join(name);
            fs::copy(&src, &dst)
                .with_context(|| format!("{name} 복사 실패: {}", src.display()))?;
        }
    }

    strip_zone_identifiers(&dst_dir);
    let _ = record_mod_install(
        vodka_dir,
        "lucia",
        "루시아 외형모드 (WhiteHorse MOD STUDIO)",
        WHITEHORSE_VERSION,
        "local",
        Some(WHITEHORSE_TISTORY_URL),
        vec![format!("tools/{STUDIO_DIR_NAME}")],
    );
    Ok(format!(
        "로컬 폴더에서 WhiteHorse MOD STUDIO {WHITEHORSE_VERSION} 9개 파일을 모두 가져왔어요!"
    ))
}

fn pre_sync_truekeys_if_active(vodka_dir: &Path, orig_gd: &Path, data_dir: Option<&Path>) {
    if !is_truekeys_hooked_in_game_dir(orig_gd) {
        return;
    }
    let tk_ini = orig_gd.join("truekeys.ini");
    if tk_ini.is_file() {
        if let Ok(raw) = fs::read_to_string(&tk_ini) {
            let fixed = ensure_truekeys_vodka_on(&raw);
            let _ = fs::write(&tk_ini, &fixed);
            let _ = fs::write(vodka_dir.join("truekeys.ini.slvk_backup"), &fixed);
        }
    }
    let _ = sync_vodka_bindings_for_truekeys(vodka_dir, Some(orig_gd), data_dir, true);

    let vodka_cfg = crate::extras::skuza_config_path()
        .ok()
        .filter(|p| p.is_file());
    let cfg_for_bind = vodka_cfg.unwrap_or_else(|| vodka_dir.join("launcher-config.json"));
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

pub fn launch_whitehorse_studio(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    data_dir: Option<&Path>,
) -> Result<String> {
    if is_game_or_vodka_running() {
        bail!("게임 또는 런처가 실행 중에는 WhiteHorse Studio를 열 수 없어요. 먼저 종료해 주세요.");
    }

    let sdir = studio_dir(vodka_dir);
    let (_, missing) = inspect_studio_files(&sdir);
    if !missing.is_empty() {
        bail!(
            "WhiteHorse MOD STUDIO 파일이 아직 준비되지 않았어요 (누락: {}). 먼저 '9파일 자동 다운로드' 또는 '로컬 폴더 가져오기'를 눌러 주세요.",
            missing.join(", ")
        );
    }

    if let Some(orig_gd) = resolve_original_game_dir(vodka_dir, game_dir) {
        let legacy = list_legacy_lucia_folders(&orig_gd);
        if !legacy.is_empty() {
            let names: Vec<String> = legacy
                .iter()
                .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string))
                .collect();
            bail!(
                "구버전 루시아 회춘모드({})와 충돌해요. 먼저 '구버전 회춘모드 삭제' 버튼으로 제거한 뒤 Studio를 실행해 주세요.",
                names.join(", ")
            );
        }
        let orig_file = orig_game_dir_file(vodka_dir);
        if let Some(parent) = orig_file.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(&orig_file, orig_gd.to_string_lossy().as_bytes());
        pre_sync_truekeys_if_active(vodka_dir, &orig_gd, data_dir);
    }

    strip_zone_identifiers(&sdir);
    let exe = sdir.join(STUDIO_EXE_NAME);

    #[cfg(windows)]
    {
        let ps_cmd = format!(
            "Start-Process -FilePath '{}' -WorkingDirectory '{}' -Verb RunAs",
            ps_quote(&exe.to_string_lossy()),
            ps_quote(&sdir.to_string_lossy()),
        );
        let mut cmd = Command::new("powershell");
        cmd.args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps_cmd]);
        cmd.creation_flags(CREATE_NO_WINDOW);
        let out = cmd
            .output()
            .with_context(|| format!("WhiteHorse Studio 관리자 실행 실패: {}", exe.display()))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            bail!(
                "WhiteHorse Studio 실행이 취소되었거나 실패했어요: {}",
                if err.is_empty() {
                    format!("exit {:?}", out.status.code())
                } else {
                    err
                }
            );
        }
    }
    #[cfg(not(windows))]
    {
        Command::new(&exe)
            .current_dir(&sdir)
            .spawn()
            .with_context(|| format!("WhiteHorse Studio 실행 실패: {}", exe.display()))?;
    }

    Ok("WhiteHorse MOD STUDIO v1.1.0을 실행했어요! 스튜디오에서 외형을 꾸민 뒤 ① 게임 원본 폴더 · ② VODKA 폴더를 지정하고 [패치 내용 확인 → 설치 및 적용]을 눌러 완료해 주세요.".into())
}

pub fn install_lucia_combo(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    data_dir: Option<&Path>,
    _style: &str,
    _texture: &str,
) -> Result<String> {
    launch_whitehorse_studio(vodka_dir, game_dir, data_dir)
}

pub fn activate_whitehorse_combo(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    folder_name: &str,
) -> Result<String> {
    if is_game_or_vodka_running() {
        bail!("게임 또는 런처가 실행 중에는 외형 폴더를 전환할 수 없어요.");
    }
    let clean = folder_name.trim();
    if clean.is_empty()
        || clean.contains(['/', '\\', ':'])
        || clean == "."
        || clean == ".."
    {
        bail!("올바르지 않은 외형 폴더 이름입니다: {clean}");
    }
    let orig_gd = resolve_original_game_dir(vodka_dir, game_dir)
        .context("게임 원본 폴더를 찾을 수 없어요. 먼저 런처 설정에서 게임 폴더를 지정해 주세요.")?;
    let target = orig_gd.join("Mods").join(clean);
    if !target.is_dir() || !target.join("game_scarlett_master.exe").is_file() {
        bail!("선택한 외형 폴더에 game_scarlett_master.exe가 없어요: {}", target.display());
    }
    update_launcher_game_dir(vodka_dir, &target)?;
    if is_truekeys_hooked_in_game_dir(&orig_gd) {
        let tk_ini = orig_gd.join("truekeys.ini");
        if tk_ini.is_file() {
            if let Ok(raw) = fs::read_to_string(&tk_ini) {
                let fixed = ensure_truekeys_vodka_on(&raw);
                let _ = fs::write(&tk_ini, &fixed);
            }
        }
    }
    Ok(format!("'{clean}' 외형 폴더를 런처에 연결했어요!"))
}

pub fn remove_legacy_lucia_mods(vodka_dir: &Path, game_dir: Option<&Path>) -> Result<String> {
    if is_game_or_vodka_running() {
        bail!("게임 또는 런처가 실행 중에는 구버전 회춘모드를 삭제할 수 없어요. 종료한 뒤 다시 시도해 주세요.");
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
        Ok("삭제할 구버전 루시아 회춘모드가 없어요.".into())
    } else {
        Ok(format!(
            "구버전 루시아 회춘모드를 삭제했어요 ({}건): {}",
            removed.len(),
            removed.join(", ")
        ))
    }
}

pub fn restore_lucia_stock(vodka_dir: &Path, game_dir: Option<&Path>) -> Result<String> {
    let orig_gd = resolve_original_game_dir(vodka_dir, game_dir).context(
        "게임 원본 폴더를 찾을 수 없어요. 런처 설정에서 원본 게임 폴더를 지정해 주세요.",
    )?;
    update_launcher_game_dir(vodka_dir, &orig_gd)?;
    Ok(format!("원본 외형(게임 원본 폴더)으로 복구했어요! ({})", orig_gd.display()))
}

pub fn cleanup_unused_lucia_combos(vodka_dir: &Path, game_dir: Option<&Path>) -> Result<String> {
    if is_game_or_vodka_running() {
        bail!("게임 실행 중에는 외형모드 폴더를 정리할 수 없어요. 게임을 종료한 뒤 다시 시도해 주세요.");
    }
    let orig_gd = resolve_original_game_dir(vodka_dir, game_dir)
        .context("게임 원본 폴더를 찾을 수 없어요.")?;
    let active_gd = resolve_game_dir(vodka_dir, game_dir);
    let mods_dir = orig_gd.join("Mods");
    let mut removed = Vec::new();

    if mods_dir.is_dir() {
        for entry in fs::read_dir(&mods_dir)? {
            let entry = entry?;
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let lower = name.to_ascii_lowercase();
            let is_managed = lower.starts_with("lucia_")
                || lower.starts_with("whitehorse")
                || p.join("R30-verified.txt").is_file();
            if !is_managed {
                continue;
            }
            if active_gd.as_deref().is_some_and(|agd| paths_match(agd, &p)) {
                continue;
            }
            fs::remove_dir_all(&p)
                .with_context(|| format!("미사용 폴더 삭제 실패: {}", p.display()))?;
            removed.push(name);
        }
    }

    let old_v1019 = vodka_dir.join("tools").join("Whitehorse");
    if old_v1019.is_dir() {
        fs::remove_dir_all(&old_v1019).context("구버전 tools/Whitehorse 정리 실패")?;
        removed.push("tools/Whitehorse(v1.0.19)".to_string());
    }

    if removed.is_empty() {
        Ok("정리할 미사용 외형모드 폴더가 없어요.".into())
    } else {
        Ok(format!(
            "미사용 외형모드 폴더 {}개를 정리했어요: {}",
            removed.len(),
            removed.join(", ")
        ))
    }
}
