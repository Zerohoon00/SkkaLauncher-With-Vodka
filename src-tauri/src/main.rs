#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod addon_installer;
mod extras;
mod kbm;
mod lucia;
mod mfg_config;
mod mod_keybinds;
mod mod_registry;
mod mod_updater;
mod mods;
mod pc_check;
mod profiles;
mod settings_ini;
mod slvk_tools;
mod veyra_sub;
mod vice_kor_sub;
mod vodka_direct;
mod vodka_extras;
mod vodka_runtimes;
mod vodka_updater;

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager};

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Context, Result};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const USER_AGENT: &str = "SkkaLauncherWithVodka/1.0.0";
const DEFAULT_TITLE_ID: &str = "7952987A";
const DEFAULT_MFG_VERSION: &str = "1.7.3";

#[derive(Debug, Default, Serialize, Deserialize)]
struct LauncherConfig {
    vodka_dir: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct SkuzaConfig {
    paths: Option<SkuzaPaths>,
}

#[derive(Debug, Default, Deserialize)]
struct SkuzaPaths {
    #[serde(rename = "larpExe")]
    larp_exe: Option<String>,
    #[serde(rename = "dataDir")]
    data_dir: Option<String>,
    #[serde(rename = "gameDir")]
    game_dir: Option<String>,
    #[serde(rename = "bindings")]
    bindings: Option<String>,
    #[serde(rename = "cacheDir")]
    cache_dir: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct PackageManifest {
    #[serde(alias = "menyoo")]
    menyoo_ver: Option<String>,
    #[serde(alias = "optiscaler")]
    optiscaler_ver: Option<String>,
    #[serde(alias = "mfg")]
    mfg_ver: Option<String>,
}

#[derive(Debug, Serialize)]
struct AppStatus {
    vodka_dir: Option<String>,
    vodka_exe_exists: bool,
    vodka_version: Option<String>,
    data_dir: Option<String>,
    menyoo: MenyooStatus,
    optiscaler: OptiScalerStatus,
    mfg: MfgStatus,
    packages: PackagesStatus,
    saves: SavesStatus,
}

#[derive(Debug, Serialize)]
struct MenyooStatus {
    installed: bool,
    enabled: bool,
    dxgi_exists: bool,
    version: Option<String>,
    language: Option<String>,
}

#[derive(Debug, Serialize)]
struct OptiScalerStatus {
    installed: bool,
    enabled: bool,
    d3d12_exists: bool,
    ini_exists: bool,
    load_asi_plugins: bool,
    overlay_menu: bool,
}

#[derive(Debug, Serialize)]
struct MfgStatus {
    installed: bool,
    enabled: bool,
    asi_exists: bool,
    sha256_prefix: Option<String>,
}

#[derive(Debug, Serialize)]
struct PackagesStatus {
    found: bool,
    path: Option<String>,
    menyoo_ver: Option<String>,
    optiscaler_ver: Option<String>,
    mfg_ver: Option<String>,
}

#[derive(Debug, Serialize)]
struct SavesStatus {
    path: String,
    exists: bool,
    file_count: usize,
    total_bytes: u64,
    last_modified: Option<String>,
}

#[derive(Debug, Serialize)]
struct InstallResult {
    success: bool,
    message: String,
    copied_files: usize,
    backed_up: Vec<String>,
    preserved: Vec<String>,
}

#[derive(Debug, Serialize)]
struct UpdateItem {
    id: String,
    name: String,
    installed_version: Option<String>,
    latest_version: Option<String>,
    has_update: bool,
    can_update: bool,
    download_url: Option<String>,
    asset_name: Option<String>,
    notes: Option<String>,
    error: Option<String>,
}

#[derive(Debug, Serialize)]
struct SaveOpResult {
    path: String,
    file_count: usize,
    total_bytes: u64,
    backup_path: Option<String>,
    message: String,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    body: Option<String>,
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

fn appdata_dir() -> Result<PathBuf> {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!("APPDATA 환경 변수를 찾을 수 없습니다."))
}

fn own_config_path() -> Result<PathBuf> {
    Ok(appdata_dir()?.join("SkkaLauncher With Vodka").join("config.json"))
}

fn load_own_config() -> LauncherConfig {
    own_config_path()
        .ok()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

fn save_own_config(cfg: &LauncherConfig) -> Result<()> {
    let mut prefs = extras::load_prefs();
    prefs.vodka_dir = cfg.vodka_dir.clone();
    extras::save_prefs(&prefs)
}

fn load_skuza_config() -> SkuzaConfig {
    appdata_dir()
        .ok()
        .map(|d| d.join("app.skuza.vodka").join("launcher-config.json"))
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

fn detect_vodka_dir(skuza: &SkuzaConfig) -> Option<PathBuf> {
    let larp_exe = skuza.paths.as_ref()?.larp_exe.as_ref()?;
    let parent = Path::new(larp_exe).parent()?;
    if parent.join("vodka.exe").is_file() {
        Some(parent.to_path_buf())
    } else {
        None
    }
}

fn resolve_data_dir(skuza: &SkuzaConfig) -> PathBuf {
    if let Some(dir) = skuza
        .paths
        .as_ref()
        .and_then(|p| p.data_dir.as_ref())
        .filter(|s| !s.trim().is_empty())
    {
        return PathBuf::from(dir);
    }
    appdata_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("app.skuza.vodka")
        .join("data")
}

fn resolve_saves_dir(data_dir: &Path) -> PathBuf {
    let preferred = data_dir.join(DEFAULT_TITLE_ID).join("saves");
    if preferred.is_dir() {
        return preferred;
    }
    if let Ok(entries) = fs::read_dir(data_dir) {
        let mut candidates: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path().join("saves"))
            .filter(|p| p.is_dir())
            .collect();
        candidates.sort();
        if let Some(first) = candidates.into_iter().next() {
            return first;
        }
    }
    preferred
}

fn find_packages_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut cur = exe.parent();
    for _ in 0..5 {
        let Some(dir) = cur else { break };
        let candidate = dir.join("packages");
        if candidate.is_dir() {
            return Some(candidate);
        }
        cur = dir.parent();
    }
    let cwd_candidate = std::env::current_dir().ok()?.join("packages");
    if cwd_candidate.is_dir() {
        return Some(cwd_candidate);
    }
    None
}

fn load_package_manifest(packages_dir: &Path) -> PackageManifest {
    fs::read_to_string(packages_dir.join("manifest.json"))
        .ok()
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

fn read_trimmed_file(path: &Path) -> Option<String> {
    let s = fs::read_to_string(path).ok()?;
    let t = settings_ini::strip_bom(&s).trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

fn sha256_prefix_12(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut hasher = Sha256::new();
    io::copy(&mut file, &mut hasher).ok()?;
    let digest = hasher.finalize();
    let hex: String = digest.iter().take(6).map(|b| format!("{:02x}", b)).collect();
    Some(hex)
}

fn ini_key_value(path: &Path, key: &str) -> Option<String> {
    let content = fs::read_to_string(path).ok()?;
    let target = key.to_ascii_lowercase();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with(';')
            || trimmed.starts_with('#')
            || trimmed.starts_with('[')
        {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            if k.trim().to_ascii_lowercase() == target {
                let val = v.split([';', '#']).next().unwrap_or("").trim();
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}

fn ini_key_is_true(path: &Path, key: &str) -> bool {
    ini_key_value(path, key)
        .map(|v| {
            let l = v.to_ascii_lowercase();
            l == "true" || l == "1"
        })
        .unwrap_or(false)
}

fn ensure_ini_key(lines: &mut Vec<String>, section: &str, key: &str, value: &str) {
    let key_lower = key.to_ascii_lowercase();
    for line in lines.iter_mut() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with(';')
            || trimmed.starts_with('#')
            || trimmed.starts_with('[')
        {
            continue;
        }
        if let Some((k, _)) = trimmed.split_once('=') {
            if k.trim().to_ascii_lowercase() == key_lower {
                *line = format!("{key} = {value}");
                return;
            }
        }
    }

    let section_header = format!("[{}]", section.to_ascii_lowercase());
    if let Some(idx) = lines
        .iter()
        .position(|l| l.trim().to_ascii_lowercase() == section_header)
    {
        lines.insert(idx + 1, format!("{key} = {value}"));
        return;
    }

    if lines.last().is_some_and(|l| !l.trim().is_empty()) {
        lines.push(String::new());
    }
    lines.push(format!("[{section}]"));
    lines.push(format!("{key} = {value}"));
}

fn enforce_optiscaler_ini(vodka_dir: &Path) -> Result<()> {
    let ini_path = vodka_dir.join("OptiScaler.ini");
    let content = if ini_path.is_file() {
        fs::read_to_string(&ini_path).unwrap_or_default()
    } else {
        String::new()
    };
    let mut lines: Vec<String> = content.lines().map(|l| l.to_string()).collect();
    ensure_ini_key(&mut lines, "Plugins", "LoadAsiPlugins", "true");
    ensure_ini_key(&mut lines, "Menu", "OverlayMenu", "true");
    let output = format!("{}\r\n", lines.join("\r\n"));
    fs::write(&ini_path, output).context("OptiScaler.ini 저장 실패")?;
    Ok(())
}

fn backup_core_files(vodka_dir: &Path) -> Result<Vec<String>> {
    let mut backed_up = Vec::new();
    for name in ["dxgi.dll", "d3d12.dll", "OptiScaler.ini"] {
        let src = vodka_dir.join(name);
        let bak = vodka_dir.join(format!("{name}.slvk.bak"));
        if src.is_file() && !bak.exists() {
            fs::copy(&src, &bak)
                .with_context(|| format!("{name} 백업 실패"))?;
            backed_up.push(format!("{name}.slvk.bak"));
        }
    }
    Ok(backed_up)
}

fn should_preserve_file(rel: &Path, dst: &Path) -> bool {
    if !dst.is_file() {
        return false;
    }
    let file_name = rel
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if file_name == "menyooconfig.ini" {
        return true;
    }
    let norm = rel.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
    norm == "menyoostuff/languages/ko-kr.json"
        || norm.ends_with("/menyoostuff/languages/ko-kr.json")
}

fn copy_dir_recursive(
    src_root: &Path,
    cur_src: &Path,
    dst_root: &Path,
    copied: &mut usize,
    preserved: &mut Vec<String>,
) -> Result<()> {
    for entry in fs::read_dir(cur_src)
        .with_context(|| format!("폴더 읽기 실패: {}", cur_src.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        let rel = path.strip_prefix(src_root)?;
        let dst = dst_root.join(rel);
        if path.is_dir() {
            fs::create_dir_all(&dst)?;
            copy_dir_recursive(src_root, &path, dst_root, copied, preserved)?;
        } else if path.is_file() {
            if should_preserve_file(rel, &dst) {
                preserved.push(rel.to_string_lossy().replace('\\', "/"));
                continue;
            }
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(&path, &dst)
                .with_context(|| format!("파일 복사 실패: {}", rel.display()))?;
            *copied += 1;
        }
    }
    Ok(())
}

fn walk_files(root: &Path, cur: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(cur)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            walk_files(root, &path, out)?;
        } else if path.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

fn system_time_to_ymd_hms(t: SystemTime) -> (i64, u32, u32, u32, u32, u32) {
    let secs = t
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = (rem / 3600) as u32;
    let minute = ((rem % 3600) / 60) as u32;
    let second = (rem % 60) as u32;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m as u32, d as u32, hour, minute, second)
}

fn format_iso_utc(t: SystemTime) -> String {
    let (y, m, d, hh, mm, ss) = system_time_to_ymd_hms(t);
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

fn format_backup_stamp(t: SystemTime) -> String {
    let (y, m, d, hh, mm, ss) = system_time_to_ymd_hms(t);
    format!("{y:04}{m:02}{d:02}-{hh:02}{mm:02}{ss:02}")
}

fn inspect_saves(saves_dir: &Path) -> SavesStatus {
    let path_str = saves_dir.to_string_lossy().to_string();
    if !saves_dir.is_dir() {
        return SavesStatus {
            path: path_str,
            exists: false,
            file_count: 0,
            total_bytes: 0,
            last_modified: None,
        };
    }

    let mut files = Vec::new();
    let _ = walk_files(saves_dir, saves_dir, &mut files);
    let mut total_bytes = 0u64;
    let mut latest: Option<SystemTime> = fs::metadata(saves_dir).ok().and_then(|m| m.modified().ok());

    for file in &files {
        if let Ok(meta) = fs::metadata(file) {
            total_bytes += meta.len();
            if let Ok(m) = meta.modified() {
                latest = Some(match latest {
                    Some(prev) if prev >= m => prev,
                    _ => m,
                });
            }
        }
    }

    SavesStatus {
        path: path_str,
        exists: true,
        file_count: files.len(),
        total_bytes,
        last_modified: latest.map(format_iso_utc),
    }
}

fn normalize_version(v: &str) -> String {
    settings_ini::strip_bom(v)
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string()
}

fn is_newer_version(installed: Option<&str>, latest: &str) -> bool {
    match installed {
        Some(cur) => normalize_version(cur) != normalize_version(latest),
        None => true,
    }
}

fn build_http_client(timeout_secs: u64) -> Result<Client> {
    Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(timeout_secs))
        .build()
        .context("HTTP 클라이언트 초기화 실패")
}

fn fetch_github_latest(
    client: &Client,
    id: &str,
    name: &str,
    url: &str,
    installed: Option<String>,
) -> UpdateItem {
    let resp = match client.get(url).send() {
        Ok(r) => r,
        Err(e) => {
            return UpdateItem {
                id: id.into(),
                name: name.into(),
                installed_version: installed,
                latest_version: None,
                has_update: false,
                can_update: false,
                download_url: None,
                asset_name: None,
                notes: None,
                error: Some(format!("네트워크 연결 실패: {e}")),
            };
        }
    };

    let status = resp.status();
    if !status.is_success() {
        return UpdateItem {
            id: id.into(),
            name: name.into(),
            installed_version: installed,
            latest_version: None,
            has_update: false,
            can_update: false,
            download_url: None,
            asset_name: None,
            notes: None,
            error: Some(format!("GitHub API 응답 오류 (HTTP {})", status.as_u16())),
        };
    }

    let text = match resp.text() {
        Ok(t) => t,
        Err(e) => {
            return UpdateItem {
                id: id.into(),
                name: name.into(),
                installed_version: installed,
                latest_version: None,
                has_update: false,
                can_update: false,
                download_url: None,
                asset_name: None,
                notes: None,
                error: Some(format!("응답 읽기 실패: {e}")),
            };
        }
    };

    let release: GithubRelease = match serde_json::from_str(&text) {
        Ok(r) => r,
        Err(e) => {
            return UpdateItem {
                id: id.into(),
                name: name.into(),
                installed_version: installed,
                latest_version: None,
                has_update: false,
                can_update: false,
                download_url: None,
                asset_name: None,
                notes: None,
                error: Some(format!("릴리즈 정보 파싱 실패: {e}")),
            };
        }
    };

    let zip_asset = release
        .assets
        .iter()
        .find(|a| a.name.to_ascii_lowercase().ends_with(".zip"));

    let has_update = is_newer_version(installed.as_deref(), &release.tag_name);
    let download_url = zip_asset.map(|a| a.browser_download_url.clone());
    let asset_name = zip_asset.map(|a| a.name.clone());
    let can_update = download_url.is_some();

    UpdateItem {
        id: id.into(),
        name: name.into(),
        installed_version: installed,
        latest_version: Some(release.tag_name),
        has_update,
        can_update,
        download_url,
        asset_name,
        notes: release.body,
        error: if can_update {
            None
        } else {
            Some("ZIP 형식의 배포 파일을 찾지 못했습니다.".into())
        },
    }
}

fn extract_tag_from_github_url(url: &str) -> Option<String> {
    let marker = "/releases/download/";
    let idx = url.find(marker)?;
    let rest = &url[idx + marker.len()..];
    let tag = rest.split('/').next()?.trim();
    if tag.is_empty() {
        None
    } else {
        Some(tag.to_string())
    }
}

fn zip_directory(src_dir: &Path, dest_zip: &Path) -> Result<(usize, u64)> {
    if let Some(parent) = dest_zip.parent() {
        fs::create_dir_all(parent)?;
    }
    let file = File::create(dest_zip)
        .with_context(|| format!("ZIP 파일 생성 실패: {}", dest_zip.display()))?;
    let mut writer = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    let mut files = Vec::new();
    walk_files(src_dir, src_dir, &mut files)?;

    let mut total_bytes = 0u64;
    let mut buf = Vec::new();
    for path in &files {
        let rel = path.strip_prefix(src_dir)?;
        let name = rel.to_string_lossy().replace('\\', "/");
        writer.start_file(name, options)?;
        buf.clear();
        let mut f = File::open(path)?;
        let n = f.read_to_end(&mut buf)?;
        total_bytes += n as u64;
        writer.write_all(&buf)?;
    }
    writer.finish()?;
    Ok((files.len(), total_bytes))
}

fn strip_leading_dir(path: &Path) -> Option<PathBuf> {
    let mut comps = path.components();
    comps.next()?;
    let rest: PathBuf = comps.collect();
    if rest.as_os_str().is_empty() {
        None
    } else {
        Some(rest)
    }
}

fn detect_single_wrapper_dir(archive: &mut ZipArchive<File>, forbidden: &[&str]) -> Option<String> {
    let mut first_root: Option<String> = None;
    for i in 0..archive.len() {
        let Ok(entry) = archive.by_index(i) else {
            continue;
        };
        let Some(rel) = entry.enclosed_name() else {
            continue;
        };
        let mut comps = rel.components();
        let Some(Component::Normal(first)) = comps.next() else {
            return None;
        };
        if comps.next().is_none() && !entry.is_dir() {
            return None;
        }
        let name = first.to_string_lossy().to_string();
        if forbidden.iter().any(|f| f.eq_ignore_ascii_case(&name)) {
            return None;
        }
        match &first_root {
            None => first_root = Some(name),
            Some(existing) if existing.eq_ignore_ascii_case(&name) => {}
            Some(_) => return None,
        }
    }
    first_root
}

fn detect_saves_wrapper(archive: &mut ZipArchive<File>) -> bool {
    let mut saw_any = false;
    for i in 0..archive.len() {
        let Ok(entry) = archive.by_index(i) else {
            continue;
        };
        let Some(rel) = entry.enclosed_name() else {
            continue;
        };
        let Some(Component::Normal(first)) = rel.components().next() else {
            return false;
        };
        if !first.to_string_lossy().eq_ignore_ascii_case("saves") {
            return false;
        }
        saw_any = true;
    }
    saw_any
}

fn build_status(vodka_dir_override: Option<String>) -> Result<AppStatus> {
    let skuza = load_skuza_config();
    let mut own_cfg = load_own_config();

    let resolved_vodka: Option<PathBuf> = if let Some(dir) = vodka_dir_override
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        own_cfg.vodka_dir = Some(dir.clone());
        let _ = save_own_config(&own_cfg);
        Some(PathBuf::from(dir))
    } else if let Some(saved) = own_cfg.vodka_dir.as_ref().filter(|s| !s.trim().is_empty()) {
        Some(PathBuf::from(saved))
    } else {
        detect_vodka_dir(&skuza)
    };

    let vodka_exe_exists = resolved_vodka
        .as_ref()
        .is_some_and(|d| d.join("vodka.exe").is_file());

    let (menyoo, optiscaler, mfg) = if let Some(dir) = resolved_vodka.as_ref() {
        let dxgi_on = dir.join("dxgi.dll").is_file();
        let dxgi_off = dir.join("dxgi.dll.disabled").is_file();
        let menyoo_ver = read_trimmed_file(&dir.join("menyooStuff").join("version.txt"));
        let raw_menyoo_lang = mods::read_menyoo_ini_language(&dir.join("menyooStuff").join("menyooConfig.ini"));
        let has_menyoo_ko = dir.join("menyooStuff").join("languages").join("ko-KR.json").is_file();
        let menyoo_lang = match raw_menyoo_lang.as_deref() {
            Some(l) if l.eq_ignore_ascii_case("ko-KR") && !has_menyoo_ko => Some("en-US".to_string()),
            _ => raw_menyoo_lang,
        };

        let d3d12_on = dir.join("d3d12.dll").is_file();
        let d3d12_off = dir.join("d3d12.dll.disabled").is_file();
        let ini_path = dir.join("OptiScaler.ini");
        let ini_exists = ini_path.is_file();
        let load_asi_plugins = ini_exists && ini_key_is_true(&ini_path, "LoadAsiPlugins");
        let overlay_menu = ini_exists && ini_key_is_true(&ini_path, "OverlayMenu");

        let asi_on_path = dir.join("OptiScaler").join("plugins").join("MFGUnlocker.asi");
        let asi_off_path = dir.join("OptiScaler").join("plugins").join("MFGUnlocker.asi.disabled");
        let asi_on = asi_on_path.is_file();
        let asi_off = asi_off_path.is_file();
        let sha256_prefix = if asi_on {
            sha256_prefix_12(&asi_on_path)
        } else if asi_off {
            sha256_prefix_12(&asi_off_path)
        } else {
            None
        };

        (
            MenyooStatus {
                installed: dxgi_on || dxgi_off,
                enabled: dxgi_on,
                dxgi_exists: dxgi_on,
                version: menyoo_ver,
                language: menyoo_lang,
            },
            OptiScalerStatus {
                installed: (d3d12_on || d3d12_off) && ini_exists,
                enabled: d3d12_on,
                d3d12_exists: d3d12_on,
                ini_exists,
                load_asi_plugins,
                overlay_menu,
            },
            MfgStatus {
                installed: asi_on || asi_off,
                enabled: asi_on,
                asi_exists: asi_on,
                sha256_prefix,
            },
        )
    } else {
        (
            MenyooStatus {
                installed: false,
                enabled: false,
                dxgi_exists: false,
                version: None,
                language: None,
            },
            OptiScalerStatus {
                installed: false,
                enabled: false,
                d3d12_exists: false,
                ini_exists: false,
                load_asi_plugins: false,
                overlay_menu: false,
            },
            MfgStatus {
                installed: false,
                enabled: false,
                asi_exists: false,
                sha256_prefix: None,
            },
        )
    };

    let packages = if let Some(pkg_dir) = find_packages_dir() {
        let manifest = load_package_manifest(&pkg_dir);
        let menyoo_ver = manifest.menyoo_ver.or_else(|| {
            read_trimmed_file(
                &pkg_dir
                    .join("menyoo")
                    .join("menyooStuff")
                    .join("version.txt"),
            )
        });
        PackagesStatus {
            found: true,
            path: Some(pkg_dir.to_string_lossy().to_string()),
            menyoo_ver,
            optiscaler_ver: manifest.optiscaler_ver,
            mfg_ver: manifest.mfg_ver.or_else(|| Some(DEFAULT_MFG_VERSION.into())),
        }
    } else {
        PackagesStatus {
            found: false,
            path: None,
            menyoo_ver: None,
            optiscaler_ver: None,
            mfg_ver: None,
        }
    };

    let data_dir = resolve_data_dir(&skuza);
    let prefs = extras::load_prefs();
    let saves_dir = prefs
        .save_dir_override
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| resolve_saves_dir(&data_dir));
    let saves = inspect_saves(&saves_dir);

    let vodka_version = if vodka_exe_exists {
        resolved_vodka
            .as_deref()
            .and_then(extras::detect_vodka_version)
    } else {
        None
    };

    Ok(AppStatus {
        vodka_dir: resolved_vodka.map(|p| p.to_string_lossy().to_string()),
        vodka_exe_exists,
        vodka_version,
        data_dir: Some(data_dir.to_string_lossy().to_string()),
        menyoo,
        optiscaler,
        mfg,
        packages,
        saves,
    })
}

#[tauri::command]
fn get_status(vodka_dir: Option<String>) -> Result<AppStatus, String> {
    build_status(vodka_dir).map_err(|e| e.to_string())
}

#[tauri::command]
fn set_vodka_dir(path: String) -> Result<AppStatus, String> {
    let dir = PathBuf::from(path.trim());
    if !dir.join("vodka.exe").is_file() {
        return Err("선택한 폴더에서 vodka.exe를 찾을 수 없습니다.".into());
    }
    save_own_config(&LauncherConfig {
        vodka_dir: Some(dir.to_string_lossy().to_string()),
    })
    .map_err(|e| format!("설정 저장 실패: {e}"))?;
    build_status(Some(dir.to_string_lossy().to_string())).map_err(|e| e.to_string())
}

#[tauri::command]
async fn install_all(vodka_dir: String) -> Result<InstallResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let target = PathBuf::from(vodka_dir.trim());
        if !target.is_dir() {
            return Err("대상 vodka 폴더가 존재하지 않습니다.".into());
        }

        let pkg_dir = find_packages_dir();
        let backed_up = backup_core_files(&target).map_err(|e| e.to_string())?;
        let mut copied_files = 0usize;
        let mut preserved = Vec::new();
        let mut sources = Vec::new();

        // 1. Menyoo DX12 (로컬 packages/menyoo 우선, 없으면 GitHub 자동 다운로드)
        if let Some(ref pd) = pkg_dir {
            let menyoo_src = pd.join("menyoo");
            if menyoo_src.is_dir() {
                copy_dir_recursive(&menyoo_src, &menyoo_src, &target, &mut copied_files, &mut preserved)
                    .map_err(|e| e.to_string())?;
                sources.push("Menyoo(로컬)".to_string());
            } else {
                let res = addon_installer::install_addon_online(&target, "menyoo").map_err(|e| format!("Menyoo 자동 다운로드 실패: {e}"))?;
                copied_files += res.copied_files;
                preserved.extend(res.preserved);
                sources.push(format!("Menyoo({})", res.source));
            }
        } else {
            let res = addon_installer::install_addon_online(&target, "menyoo").map_err(|e| format!("Menyoo 자동 다운로드 실패: {e}"))?;
            copied_files += res.copied_files;
            preserved.extend(res.preserved);
            sources.push(format!("Menyoo({})", res.source));
        }

        // 2. OptiScaler + MFG Unlocker (로컬 packages/optiscaler_mfg 우선, 없으면 GitHub 자동 다운로드)
        let local_opti = pkg_dir.as_ref().map(|d| d.join("optiscaler_mfg")).filter(|p| p.is_dir());
        if let Some(opti_src) = local_opti {
            copy_dir_recursive(&opti_src, &opti_src, &target, &mut copied_files, &mut preserved)
                .map_err(|e| e.to_string())?;
            sources.push("OptiScaler+MFG(로컬)".to_string());
        } else {
            let r_opti = addon_installer::install_addon_online(&target, "optiscaler")
                .map_err(|e| format!("OptiScaler 자동 다운로드 실패: {e}"))?;
            copied_files += r_opti.copied_files;
            preserved.extend(r_opti.preserved);
            sources.push(format!("OptiScaler({})", r_opti.source));

            let r_mfg = addon_installer::install_addon_online(&target, "mfg")
                .map_err(|e| format!("MFG Unlocker 자동 다운로드 실패: {e}"))?;
            copied_files += r_mfg.copied_files;
            preserved.extend(r_mfg.preserved);
            sources.push(format!("MFG({})", r_mfg.source));
        }

        let _ = enforce_optiscaler_ini(&target);
        let _ = mods::ensure_menyoo_korean(&target, pkg_dir.as_deref());

        Ok(InstallResult {
            success: true,
            message: format!("원클릭 설치 완료 ({copied_files}개 파일 · {})", sources.join(", ")),
            copied_files,
            backed_up,
            preserved,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn check_updates(vodka_dir: String) -> Result<Vec<UpdateItem>, String> {
    tauri::async_runtime::spawn_blocking(move || check_updates_sync(vodka_dir))
        .await
        .map_err(|e| e.to_string())?
}

fn check_updates_sync(vodka_dir: String) -> Result<Vec<UpdateItem>, String> {
    let dir = PathBuf::from(vodka_dir.trim());
    let manifest = find_packages_dir()
        .map(|p| load_package_manifest(&p))
        .unwrap_or_default();

    let menyoo_installed = read_trimmed_file(&dir.join("menyooStuff").join("version.txt"));

    let client = build_http_client(10).map_err(|e| e.to_string())?;

    let menyoo_item = fetch_github_latest(
        &client,
        "menyoo",
        "Menyoo DX12 (한글 유지)",
        "https://api.github.com/repos/joeplenty/menyoo-dx12/releases/latest",
        menyoo_installed,
    );

    let mfg_exists = dir
        .join("OptiScaler")
        .join("plugins")
        .join("MFGUnlocker.asi")
        .is_file();
    let local_mfg_ver = manifest
        .mfg_ver
        .unwrap_or_else(|| DEFAULT_MFG_VERSION.to_string());
    let mfg_item = UpdateItem {
        id: "mfg".into(),
        name: "MFG Unlocker".into(),
        installed_version: if mfg_exists {
            Some(local_mfg_ver.clone())
        } else {
            None
        },
        latest_version: Some(local_mfg_ver),
        has_update: !mfg_exists,
        can_update: false,
        download_url: None,
        asset_name: None,
        notes: Some("로컬 번들 패키지 기준으로 관리돼요.".into()),
        error: None,
    };

    Ok(vec![menyoo_item, mfg_item])
}

#[tauri::command]
async fn update_component(
    id: String,
    vodka_dir: String,
    download_url: Option<String>,
) -> Result<InstallResult, String> {
    tauri::async_runtime::spawn_blocking(move || update_component_sync(id, vodka_dir, download_url))
        .await
        .map_err(|e| e.to_string())?
}

fn update_component_sync(
    id: String,
    vodka_dir: String,
    download_url: Option<String>,
) -> Result<InstallResult, String> {
    let target = PathBuf::from(vodka_dir.trim());
    if !target.is_dir() {
        return Err("대상 vodka 폴더가 존재하지 않습니다.".into());
    }

    let backed_up = backup_core_files(&target).map_err(|e| e.to_string())?;
    let mut copied_files = 0usize;
    let mut preserved = Vec::new();

    if let Some(url) = download_url
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        let client = build_http_client(60).map_err(|e| e.to_string())?;
        let mut resp = client
            .get(&url)
            .send()
            .map_err(|e| format!("다운로드 실패: {e}"))?
            .error_for_status()
            .map_err(|e| format!("다운로드 응답 오류: {e}"))?;

        let mut tmp = NamedTempFile::new().map_err(|e| format!("임시 파일 생성 실패: {e}"))?;
        resp.copy_to(tmp.as_file_mut())
            .map_err(|e| format!("임시 파일 저장 실패: {e}"))?;

        let file = tmp
            .reopen()
            .map_err(|e| format!("임시 파일 열기 실패: {e}"))?;
        let mut archive = ZipArchive::new(file).map_err(|e| format!("ZIP 열기 실패: {e}"))?;

        let strip_wrapper = detect_single_wrapper_dir(
            &mut archive,
            &["menyooStuff", "scripts", "OptiScaler", "mfg"],
        )
        .is_some();

        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|e| format!("ZIP 항목 읽기 실패: {e}"))?;
            let Some(enclosed) = entry.enclosed_name() else {
                continue;
            };
            let rel = if strip_wrapper {
                let Some(stripped) = strip_leading_dir(&enclosed) else {
                    continue;
                };
                stripped
            } else {
                enclosed
            };
            let dst = target.join(&rel);
            if entry.is_dir() {
                fs::create_dir_all(&dst).map_err(|e| e.to_string())?;
                continue;
            }
            if should_preserve_file(&rel, &dst) {
                preserved.push(rel.to_string_lossy().replace('\\', "/"));
                continue;
            }
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let mut out = File::create(&dst)
                .map_err(|e| format!("파일 쓰기 실패 ({}): {e}", rel.display()))?;
            io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
            copied_files += 1;
        }

        if let Some(tag) = extract_tag_from_github_url(&url) {
            if id.eq_ignore_ascii_case("menyoo") {
                let ver_path = target.join("menyooStuff").join("version.txt");
                if let Some(parent) = ver_path.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let _ = fs::write(&ver_path, &tag);
            } else if id.eq_ignore_ascii_case("optiscaler") {
                let ver_path = target.join("OptiScaler").join("version.txt");
                if let Some(parent) = ver_path.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let _ = fs::write(&ver_path, &tag);
            }
        }
    } else {
        let pkg_dir = find_packages_dir().ok_or_else(|| {
            "packages 폴더를 찾을 수 없어 로컬 재설치를 진행할 수 없습니다.".to_string()
        })?;
        let src = match id.to_ascii_lowercase().as_str() {
            "menyoo" => pkg_dir.join("menyoo"),
            "optiscaler" | "mfg" | "optiscaler_mfg" => pkg_dir.join("optiscaler_mfg"),
            other => return Err(format!("알 수 없는 구성요소 ID입니다: {other}")),
        };
        if !src.is_dir() {
            return Err(format!("로컬 패키지 폴더가 없습니다: {}", src.display()));
        }
        copy_dir_recursive(&src, &src, &target, &mut copied_files, &mut preserved)
            .map_err(|e| e.to_string())?;
    }

    if id.eq_ignore_ascii_case("menyoo") {
        let pkg_dir = find_packages_dir();
        let _ = mods::ensure_menyoo_korean(&target, pkg_dir.as_deref());
    }

    if target.join("OptiScaler.ini").is_file()
        || matches!(
            id.to_ascii_lowercase().as_str(),
            "optiscaler" | "mfg" | "optiscaler_mfg"
        )
    {
        enforce_optiscaler_ini(&target).map_err(|e| e.to_string())?;
    }

    Ok(InstallResult {
        success: true,
        message: format!("{id} 업데이트가 완료되었습니다 ({copied_files}개 파일 적용)."),
        copied_files,
        backed_up,
        preserved,
    })
}

#[tauri::command]
async fn export_saves(save_dir: String, dest_zip: String) -> Result<SaveOpResult, String> {
    tauri::async_runtime::spawn_blocking(move || export_saves_sync(save_dir, dest_zip))
        .await
        .map_err(|e| e.to_string())?
}

fn export_saves_sync(save_dir: String, dest_zip: String) -> Result<SaveOpResult, String> {
    let src = PathBuf::from(save_dir.trim());
    if !src.is_dir() {
        return Err("세이브 폴더가 존재하지 않습니다.".into());
    }
    let dest = PathBuf::from(dest_zip.trim());
    let (file_count, total_bytes) = zip_directory(&src, &dest).map_err(|e| e.to_string())?;

    Ok(SaveOpResult {
        path: dest.to_string_lossy().to_string(),
        file_count,
        total_bytes,
        backup_path: None,
        message: format!("세이브 백업 완료 ({file_count}개 파일)."),
    })
}

#[tauri::command]
async fn import_saves(save_dir: String, src_zip: String) -> Result<SaveOpResult, String> {
    tauri::async_runtime::spawn_blocking(move || import_saves_sync(save_dir, src_zip))
        .await
        .map_err(|e| e.to_string())?
}

fn import_saves_sync(save_dir: String, src_zip: String) -> Result<SaveOpResult, String> {
    if mod_updater::is_game_or_vodka_running() {
        return Err("게임 또는 VODKA 실행 중에는 세이브를 덮어쓸 수 없어요. 먼저 종료해 주세요.".into());
    }
    let dst_dir = PathBuf::from(save_dir.trim());
    let zip_path = PathBuf::from(src_zip.trim());
    if !zip_path.is_file() {
        return Err("가져올 ZIP 파일이 존재하지 않습니다.".into());
    }

    let mut backup_path: Option<String> = None;
    if dst_dir.is_dir() {
        let mut existing = Vec::new();
        let _ = walk_files(&dst_dir, &dst_dir, &mut existing);
        if !existing.is_empty() {
            let parent = dst_dir
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| dst_dir.clone());
            let stamp = format_backup_stamp(SystemTime::now());
            let bak_zip = parent.join(format!("saves-backup-{stamp}.zip"));
            zip_directory(&dst_dir, &bak_zip)
                .map_err(|e| format!("복원 전 자동 백업 실패: {e}"))?;
            backup_path = Some(bak_zip.to_string_lossy().to_string());
        }
    }

    fs::create_dir_all(&dst_dir).map_err(|e| format!("세이브 폴더 생성 실패: {e}"))?;

    let file = File::open(&zip_path).map_err(|e| format!("ZIP 파일 열기 실패: {e}"))?;
    let mut archive = ZipArchive::new(file).map_err(|e| format!("유효한 ZIP 파일이 아닙니다: {e}"))?;

    let strip_saves = detect_saves_wrapper(&mut archive);
    let mut file_count = 0usize;
    let mut total_bytes = 0u64;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("ZIP 항목 읽기 실패: {e}"))?;
        let Some(enclosed) = entry.enclosed_name() else {
            continue;
        };
        let rel = if strip_saves {
            let Some(stripped) = strip_leading_dir(&enclosed) else {
                continue;
            };
            stripped
        } else {
            enclosed
        };
        let out_path = dst_dir.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut out = File::create(&out_path)
            .map_err(|e| format!("세이브 복원 실패 ({}): {e}", rel.display()))?;
        let written = io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
        file_count += 1;
        total_bytes += written;
    }

    Ok(SaveOpResult {
        path: dst_dir.to_string_lossy().to_string(),
        file_count,
        total_bytes,
        backup_path,
        message: format!("세이브 복원 완료 ({file_count}개 파일)."),
    })
}

#[tauri::command]
fn open_folder(path: String) -> Result<(), String> {
    let target = PathBuf::from(path.trim());
    if !target.exists() {
        return Err("열려는 경로가 존재하지 않습니다.".into());
    }
    Command::new("explorer")
        .arg(&target)
        .spawn()
        .map_err(|e| format!("폴더 열기 실패: {e}"))?;
    Ok(())
}

#[tauri::command]
fn launch_vodka(vodka_dir: String) -> Result<(), String> {
    let dir = PathBuf::from(vodka_dir.trim());
    let launcher_exe = dir.join("vodka-launcher.exe");
    let main_exe = dir.join("vodka.exe");

    let exe = if launcher_exe.is_file() {
        launcher_exe
    } else if main_exe.is_file() {
        main_exe
    } else {
        return Err("실행할 vodka-launcher.exe 또는 vodka.exe를 찾을 수 없습니다.".into());
    };

    Command::new(&exe)
        .current_dir(&dir)
        .spawn()
        .map_err(|e| format!("게임 실행 실패: {e}"))?;
    Ok(())
}

#[tauri::command]
fn list_mods() -> Result<Vec<mods::ManagedMod>, String> {
    mods::list_mods().map_err(|e| e.to_string())
}

#[tauri::command]
async fn add_and_install_mod(
    vodka_dir: String,
    url: String,
    name: Option<String>,
    description: Option<String>,
) -> Result<mods::ManagedMod, String> {
    tauri::async_runtime::spawn_blocking(move || {
        mods::add_and_install_mod(&vodka_dir, &url, name, description).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn update_mod_description(id: String, description: String) -> Result<mods::ManagedMod, String> {
    mods::update_mod_description(&id, &description).map_err(|e| e.to_string())
}

#[tauri::command]
async fn check_mod_updates() -> Result<Vec<mods::ManagedMod>, String> {
    tauri::async_runtime::spawn_blocking(|| mods::check_mod_updates().map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn update_mod(vodka_dir: String, id: String) -> Result<mods::ManagedMod, String> {
    tauri::async_runtime::spawn_blocking(move || {
        mods::update_mod(&vodka_dir, &id).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn remove_mod(vodka_dir: String, id: String) -> Result<String, String> {
    mods::remove_mod(&vodka_dir, &id).map_err(|e| e.to_string())
}

#[tauri::command]
async fn install_component(id: String, vodka_dir: String) -> Result<InstallResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let target = PathBuf::from(vodka_dir.trim());
        if !target.is_dir() {
            return Err("대상 vodka 폴더가 존재하지 않습니다.".into());
        }
        let pkg_dir = find_packages_dir();
        let backed_up = backup_core_files(&target).map_err(|e| e.to_string())?;
        let mut copied_files = 0usize;
        let mut preserved = Vec::new();

        match id.to_ascii_lowercase().as_str() {
            "menyoo" => {
                let local_src = pkg_dir.as_ref().map(|d| d.join("menyoo")).filter(|p| p.is_dir());
                let src_label = if let Some(src) = local_src {
                    copy_dir_recursive(&src, &src, &target, &mut copied_files, &mut preserved)
                        .map_err(|e| e.to_string())?;
                    "로컬 패키지".to_string()
                } else {
                    let res = addon_installer::install_addon_online(&target, "menyoo")
                        .map_err(|e| format!("Menyoo 온라인 다운로드 실패: {e}"))?;
                    copied_files += res.copied_files;
                    preserved.extend(res.preserved);
                    res.source
                };
                let _ = mods::ensure_menyoo_korean(&target, pkg_dir.as_deref());
                let disabled = target.join("dxgi.dll.disabled");
                if disabled.is_file() {
                    let _ = fs::remove_file(disabled);
                }
                Ok(InstallResult {
                    success: true,
                    message: format!("Menyoo DX12 설치 완료 ({copied_files}개 파일 · {src_label})."),
                    copied_files,
                    backed_up,
                    preserved,
                })
            }
            "optiscaler" => {
                let local_src = pkg_dir.as_ref().map(|d| d.join("optiscaler_mfg")).filter(|p| p.is_dir());
                let src_label = if let Some(src) = local_src {
                    for entry in fs::read_dir(&src).map_err(|e| e.to_string())?.flatten() {
                        let path = entry.path();
                        if path.is_file() {
                            let dst = target.join(entry.file_name());
                            fs::copy(&path, &dst).map_err(|e| e.to_string())?;
                            copied_files += 1;
                        }
                    }
                    "로컬 패키지".to_string()
                } else {
                    let res = addon_installer::install_addon_online(&target, "optiscaler")
                        .map_err(|e| format!("OptiScaler 온라인 다운로드 실패: {e}"))?;
                    copied_files += res.copied_files;
                    preserved.extend(res.preserved);
                    res.source
                };
                let _ = enforce_optiscaler_ini(&target);
                Ok(InstallResult {
                    success: true,
                    message: format!("OptiScaler 설치 완료 ({copied_files}개 파일 · {src_label})."),
                    copied_files,
                    backed_up,
                    preserved,
                })
            }
            "mfg" => {
                let local_asi = pkg_dir
                    .as_ref()
                    .map(|d| d.join("optiscaler_mfg").join("OptiScaler").join("plugins").join("MFGUnlocker.asi"))
                    .filter(|p| p.is_file());
                let src_label = if let Some(src_asi) = local_asi {
                    let dst_asi = target.join("OptiScaler").join("plugins").join("MFGUnlocker.asi");
                    if let Some(p) = dst_asi.parent() {
                        fs::create_dir_all(p).map_err(|e| e.to_string())?;
                    }
                    fs::copy(&src_asi, &dst_asi).map_err(|e| e.to_string())?;
                    copied_files += 1;
                    let disabled = target.join("OptiScaler").join("plugins").join("MFGUnlocker.asi.disabled");
                    if disabled.is_file() {
                        let _ = fs::remove_file(disabled);
                    }
                    if let Some(src_dll) = pkg_dir
                        .as_ref()
                        .map(|d| d.join("optiscaler_mfg").join("mfg").join("MFGUnlocker.dll"))
                        .filter(|p| p.is_file())
                    {
                        let dst_dll = target.join("mfg").join("MFGUnlocker.dll");
                        if let Some(p) = dst_dll.parent() {
                            fs::create_dir_all(p).map_err(|e| e.to_string())?;
                        }
                        fs::copy(&src_dll, &dst_dll).map_err(|e| e.to_string())?;
                        copied_files += 1;
                    }
                    "로컬 패키지".to_string()
                } else {
                    let res = addon_installer::install_addon_online(&target, "mfg")
                        .map_err(|e| format!("MFG Unlocker 온라인 다운로드 실패: {e}"))?;
                    copied_files += res.copied_files;
                    preserved.extend(res.preserved);
                    res.source
                };
                if target.join("OptiScaler.ini").is_file() {
                    let _ = enforce_optiscaler_ini(&target);
                }
                Ok(InstallResult {
                    success: true,
                    message: format!("MFG Unlocker 설치 완료 ({copied_files}개 파일 · {src_label})."),
                    copied_files,
                    backed_up,
                    preserved,
                })
            }
            other => Err(format!("알 수 없는 구성요소 ID입니다: {other}")),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn toggle_component(id: String, vodka_dir: String, enabled: bool) -> Result<String, String> {
    let target = PathBuf::from(vodka_dir.trim());
    match id.to_ascii_lowercase().as_str() {
        "menyoo" => {
            let on = target.join("dxgi.dll");
            let off = target.join("dxgi.dll.disabled");
            if enabled {
                if off.is_file() {
                    fs::rename(&off, &on).map_err(|e| format!("Menyoo 활성화 실패: {e}"))?;
                }
                Ok("Menyoo DX12를 켰어요.".into())
            } else {
                if on.is_file() {
                    fs::rename(&on, &off).map_err(|e| format!("Menyoo 비활성화 실패: {e}"))?;
                }
                Ok("Menyoo DX12를 잠시 껐어요.".into())
            }
        }
        "optiscaler" => {
            let on = target.join("d3d12.dll");
            let off = target.join("d3d12.dll.disabled");
            if enabled {
                if off.is_file() {
                    if on.exists() {
                        let _ = fs::remove_file(&on);
                    }
                    fs::rename(&off, &on).map_err(|e| format!("OptiScaler 활성화 실패: {e}"))?;
                } else if !on.is_file() {
                    return Err("OptiScaler 파일(d3d12.dll)을 찾을 수 없어요.".into());
                }
                Ok("OptiScaler를 켰어요.".into())
            } else {
                if on.is_file() {
                    if off.exists() {
                        let _ = fs::remove_file(&off);
                    }
                    fs::rename(&on, &off).map_err(|e| format!("OptiScaler 비활성화 실패: {e}"))?;
                }
                Ok("OptiScaler를 잠시 껐어요.".into())
            }
        }
        "mfg" => {
            let dir = target.join("OptiScaler").join("plugins");
            let on = dir.join("MFGUnlocker.asi");
            let off = dir.join("MFGUnlocker.asi.disabled");
            if enabled {
                if off.is_file() {
                    fs::rename(&off, &on).map_err(|e| format!("MFG Unlocker 활성화 실패: {e}"))?;
                }
                Ok("MFG Unlocker를 켰어요.".into())
            } else {
                if on.is_file() {
                    fs::rename(&on, &off).map_err(|e| format!("MFG Unlocker 비활성화 실패: {e}"))?;
                }
                Ok("MFG Unlocker를 잠시 껐어요.".into())
            }
        }
        other => Err(format!("지원하지 않는 구성요소입니다: {other}")),
    }
}

#[tauri::command]
fn remove_component(id: String, vodka_dir: String) -> Result<String, String> {
    let target = PathBuf::from(vodka_dir.trim());
    match id.to_ascii_lowercase().as_str() {
        "menyoo" => {
            let opti_owns_dxgi = target.join("OptiScaler.ini").is_file()
                && target.join("dxgi.dll").is_file()
                && !target.join("d3d12.dll").is_file();
            for rel in ["mods/Menyoo.asi", "mods/Menyoo.asi.disabled", "Menyoo.asi", "Menyoo.asi.disabled"] {
                let p = target.join(rel);
                if p.is_file() {
                    fs::remove_file(&p).map_err(|e| format!("{rel} 삭제 실패: {e}"))?;
                }
            }
            if !opti_owns_dxgi {
                for f in ["dxgi.dll", "dxgi.dll.disabled"] {
                    let p = target.join(f);
                    if p.is_file() {
                        fs::remove_file(&p).map_err(|e| format!("{f} 삭제 실패: {e}"))?;
                    }
                }
            }
            Ok("Menyoo DX12를 제거했어요. (설정·한글 파일은 유지됨)".into())
        }
        "optiscaler" => {
            for f in ["d3d12.dll", "d3d12.dll.disabled", "OptiScaler.ini"] {
                let p = target.join(f);
                if p.is_file() {
                    fs::remove_file(&p).map_err(|e| format!("{f} 삭제 실패: {e}"))?;
                }
            }
            Ok("OptiScaler 핵심 파일을 제거했어요.".into())
        }
        "mfg" => {
            for rel in [
                "OptiScaler/plugins/MFGUnlocker.asi",
                "OptiScaler/plugins/MFGUnlocker.asi.disabled",
                "mfg/MFGUnlocker.dll",
            ] {
                let p = target.join(rel);
                if p.is_file() {
                    fs::remove_file(&p).map_err(|e| format!("{rel} 삭제 실패: {e}"))?;
                }
            }
            Ok("MFG Unlocker를 제거했어요.".into())
        }
        other => Err(format!("알 수 없는 구성요소입니다: {other}")),
    }
}

#[tauri::command]
fn set_optiscaler_option(vodka_dir: String, key: String, value: bool) -> Result<String, String> {
    let ini_path = PathBuf::from(vodka_dir.trim()).join("OptiScaler.ini");
    if !ini_path.is_file() {
        return Err("OptiScaler.ini 파일이 없습니다.".into());
    }
    let section = match key.as_str() {
        "LoadAsiPlugins" => "Plugins",
        "OverlayMenu" => "Menu",
        _ => return Err("지원하지 않는 옵션입니다.".into()),
    };
    let content = fs::read_to_string(&ini_path).map_err(|e| e.to_string())?;
    let mut lines: Vec<String> = content.lines().map(|l| l.to_string()).collect();
    ensure_ini_key(&mut lines, section, &key, if value { "true" } else { "false" });
    fs::write(&ini_path, format!("{}\r\n", lines.join("\r\n"))).map_err(|e| e.to_string())?;
    Ok(format!("{key} 옵션을 {}으로 변경했어요.", if value { "켬" } else { "끔" }))
}

#[tauri::command]
fn set_menyoo_language(vodka_dir: String, lang: String) -> Result<String, String> {
    let target = PathBuf::from(vodka_dir.trim());
    let ini_path = target.join("menyooStuff").join("menyooConfig.ini");
    if lang.eq_ignore_ascii_case("ko-KR") {
        let pkg_dir = find_packages_dir();
        mods::ensure_menyoo_korean(&target, pkg_dir.as_deref()).map_err(|e| e.to_string())?;
    } else {
        mods::set_menyoo_ini_language(&ini_path, &lang).map_err(|e| e.to_string())?;
    }
    Ok(format!("Menyoo 언어를 [ui] language = {lang}(으)로 바꿨어요. (인게임 Ctrl+F7 리로드 가능)"))
}

#[tauri::command]
fn open_config_file(vodka_dir: String, which: String) -> Result<(), String> {
    let target = PathBuf::from(vodka_dir.trim());
    let path = match which.as_str() {
        "menyoo" => target.join("menyooStuff").join("menyooConfig.ini"),
        "optiscaler" => target.join("OptiScaler.ini"),
        _ => return Err("알 수 없는 설정 파일입니다.".into()),
    };
    if !path.is_file() {
        return Err("설정 파일이 아직 없습니다.".into());
    }
    Command::new("notepad")
        .arg(&path)
        .spawn()
        .map_err(|e| format!("파일 열기 실패: {e}"))?;
    Ok(())
}

#[tauri::command]
fn scan_existing_mods(vodka_dir: String) -> Result<Vec<mods::DetectedMod>, String> {
    mods::scan_existing_mods(&vodka_dir).map_err(|e| e.to_string())
}

#[tauri::command]
fn toggle_detected_mod(vodka_dir: String, rel_path: String, enable: bool) -> Result<String, String> {
    mods::toggle_detected_mod(&vodka_dir, &rel_path, enable).map_err(|e| e.to_string())
}

fn normalize_gdrive_or_direct_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(idx) = trimmed.find("drive.google.com/file/d/") {
        let rest = &trimmed[idx + "drive.google.com/file/d/".len()..];
        let id = rest.split(['/', '?', '#']).next().unwrap_or("").trim();
        if !id.is_empty() {
            return format!("https://drive.google.com/uc?export=download&id={id}");
        }
    }
    if trimmed.contains("drive.google.com/open") {
        if let Some(idx) = trimmed.find("id=") {
            let rest = &trimmed[idx + 3..];
            let id = rest.split(['&', '#']).next().unwrap_or("").trim();
            if !id.is_empty() {
                return format!("https://drive.google.com/uc?export=download&id={id}");
            }
        }
    }
    trimmed.to_string()
}

#[tauri::command]
async fn install_vodka_from_zip(dest_dir: String, zip_path: String) -> Result<AppStatus, String> {
    tauri::async_runtime::spawn_blocking(move || install_vodka_from_zip_sync(dest_dir, zip_path))
        .await
        .map_err(|e| e.to_string())?
}

fn install_vodka_from_zip_sync(dest_dir: String, zip_path: String) -> Result<AppStatus, String> {
    let dst = PathBuf::from(dest_dir.trim());
    let src_zip = PathBuf::from(zip_path.trim());
    if !src_zip.is_file() {
        return Err("선택한 VODKA ZIP 파일을 찾을 수 없어요.".into());
    }
    fs::create_dir_all(&dst).map_err(|e| format!("설치 폴더 생성 실패: {e}"))?;

    let file = File::open(&src_zip).map_err(|e| format!("ZIP 열기 실패: {e}"))?;
    let mut archive = ZipArchive::new(file).map_err(|e| format!("유효한 ZIP 파일이 아니에요: {e}"))?;

    let strip_wrapper = detect_single_wrapper_dir(
        &mut archive,
        &["D3D12", "dlss", "dlss-int8", "fsr", "licenses", "streamline", "xess"],
    )
    .is_some();

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| format!("ZIP 읽기 실패: {e}"))?;
        let Some(enclosed) = entry.enclosed_name() else {
            continue;
        };
        let rel = if strip_wrapper {
            let Some(stripped) = strip_leading_dir(&enclosed) else {
                continue;
            };
            stripped
        } else {
            enclosed
        };
        let out_path = dst.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut out = File::create(&out_path)
            .map_err(|e| format!("파일 쓰기 실패 ({}): {e}", rel.display()))?;
        io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
    }

    if !dst.join("vodka.exe").is_file() {
        return Err("압축 해제 후에도 vodka.exe를 찾지 못했어요. 올바른 VODKA 배포 ZIP인지 확인해 주세요.".into());
    }

    save_own_config(&LauncherConfig {
        vodka_dir: Some(dst.to_string_lossy().to_string()),
    })
    .map_err(|e| format!("설정 저장 실패: {e}"))?;

    build_status(Some(dst.to_string_lossy().to_string())).map_err(|e| e.to_string())
}

#[tauri::command]
async fn install_vodka_online(dest_dir: String) -> Result<AppStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let dst = PathBuf::from(dest_dir.trim());
        fs::create_dir_all(&dst).map_err(|e| format!("설치 폴더 생성 실패: {e}"))?;
        let info = vodka_updater::check_vodka_update(&dst, None);
        let Some(url) = info.download_url else {
            return Err(info
                .error
                .unwrap_or_else(|| "GitHub에서 VODKA 최신 배포 파일을 찾지 못했어요.".into()));
        };
        vodka_updater::install_vodka_update(&dst, &url).map_err(|e| e.to_string())?;
        if !dst.join("vodka.exe").is_file() {
            return Err("다운로드 적용 후에도 vodka.exe를 찾지 못했어요.".into());
        }
        save_own_config(&LauncherConfig {
            vodka_dir: Some(dst.to_string_lossy().to_string()),
        })
        .map_err(|e| format!("설정 저장 실패: {e}"))?;
        let larp_exe = dst.join("vodka.exe");
        if let Ok(skuza_cfg) = extras::skuza_config_path() {
            let mut val: serde_json::Value = fs::read_to_string(&skuza_cfg)
                .ok()
                .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
                .unwrap_or_else(|| serde_json::json!({}));
            if let Some(root) = val.as_object_mut() {
                let paths = root.entry("paths").or_insert_with(|| serde_json::json!({}));
                if let Some(po) = paths.as_object_mut() {
                    po.entry("larpExe")
                        .or_insert_with(|| serde_json::Value::String(larp_exe.to_string_lossy().to_string()));
                }
                if let Some(p) = skuza_cfg.parent() {
                    let _ = fs::create_dir_all(p);
                }
                if let Ok(body) = serde_json::to_string_pretty(&val) {
                    let _ = fs::write(&skuza_cfg, body);
                }
            }
        }
        build_status(Some(dst.to_string_lossy().to_string())).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn get_ko_source_url() -> String {
    if let Ok(app) = appdata_dir() {
        let p = app.join("SkkaLauncher With Vodka").join("ko-source.txt");
        if let Some(s) = read_trimmed_file(&p) {
            return s;
        }
    }
    if let Some(pkg) = find_packages_dir() {
        if let Some(s) = read_trimmed_file(&pkg.join("ko-source.txt")) {
            return s;
        }
    }
    String::new()
}

#[tauri::command]
fn update_menyoo_korean_only(
    vodka_dir: String,
    source_url: Option<String>,
    local_file: Option<String>,
) -> Result<String, String> {
    let target = PathBuf::from(vodka_dir.trim());
    if !target.is_dir() {
        return Err("대상 VODKA 폴더가 존재하지 않아요.".into());
    }

    let raw_bytes: Vec<u8> = if let Some(path_str) = local_file.filter(|s| !s.trim().is_empty()) {
        fs::read(path_str.trim()).map_err(|e| format!("로컬 ko-KR.json 읽기 실패: {e}"))?
    } else if let Some(url_str) = source_url.filter(|s| !s.trim().is_empty()) {
        let normalized = normalize_gdrive_or_direct_url(&url_str);
        if !(normalized.starts_with("http://") || normalized.starts_with("https://")) {
            return Err("http:// 또는 https://로 시작하는 링크를 입력해 주세요.".into());
        }
        let client = build_http_client(20).map_err(|e| e.to_string())?;
        let resp = client
            .get(&normalized)
            .send()
            .map_err(|e| format!("다운로드 실패: {e}"))?
            .error_for_status()
            .map_err(|e| format!("다운로드 응답 오류: {e}"))?;
        let bytes = resp
            .bytes()
            .map_err(|e| format!("응답 본문 읽기 실패: {e}"))?
            .to_vec();

        // Remember URL for next one-click update
        if let Ok(app) = appdata_dir() {
            let dir = app.join("SkkaLauncher With Vodka");
            let _ = fs::create_dir_all(&dir);
            let _ = fs::write(dir.join("ko-source.txt"), url_str.trim());
        }
        bytes
    } else {
        return Err("Google Drive/직링크 주소나 로컬 JSON 파일을 지정해 주세요.".into());
    };

    // Validate JSON before overwriting
    let text = String::from_utf8(raw_bytes)
        .map_err(|_| "UTF-8 JSON 파일이 아니에요. Google Drive 공유 권한이 '링크가 있는 모든 사용자'인지 확인해 주세요.".to_string())?;
    let _: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|_| "올바른 ko-KR.json 형식이 아니에요. 다운로드 페이지(HTML)가 내려받아졌을 수 있어요.".to_string())?;

    let lang_dir = target.join("menyooStuff").join("languages");
    fs::create_dir_all(&lang_dir).map_err(|e| e.to_string())?;
    let dest = lang_dir.join("ko-KR.json");
    if dest.is_file() {
        let _ = fs::copy(&dest, lang_dir.join("ko-KR.json.bak"));
    }
    fs::write(&dest, text.as_bytes()).map_err(|e| format!("ko-KR.json 저장 실패: {e}"))?;

    let pkg_dir = find_packages_dir();
    let _ = mods::ensure_menyoo_korean(&target, pkg_dir.as_deref());

    Ok(format!("Menyoo 한글 번역(ko-KR.json)만 업데이트했어요. ({:.1} KB)", text.len() as f64 / 1024.0))
}

#[tauri::command]
fn get_vodka_graphics() -> Result<serde_json::Value, String> {
    extras::load_vodka_launch_json().map_err(|e| e.to_string())
}

fn resolve_settings_ini_path() -> Result<PathBuf, String> {
    let skuza = load_skuza_config();
    let data_dir = resolve_data_dir(&skuza);
    Ok(data_dir.join(DEFAULT_TITLE_ID).join("settings.ini"))
}

#[tauri::command]
fn get_settings_ini() -> Result<Vec<settings_ini::IniOption>, String> {
    let path = resolve_settings_ini_path()?;
    if !path.is_file() {
        return Ok(Vec::new());
    }
    settings_ini::load_settings_ini(&path).map_err(|e| e.to_string())
}

#[tauri::command]
fn save_settings_ini(values: std::collections::BTreeMap<String, String>) -> Result<String, String> {
    if settings_ini::is_vodka_launcher_running() {
        return Err("vodka-launcher.exe가 실행 중이에요. VODKA 런처를 종료한 뒤 다시 저장해 주세요.".into());
    }
    let path = resolve_settings_ini_path()?;
    settings_ini::save_settings_ini(&path, &values).map_err(|e| e.to_string())?;
    Ok("인게임 그래픽 설정(settings.ini)을 저장했어요.".into())
}

#[tauri::command]
fn get_settings_ini_mtime() -> u64 {
    match resolve_settings_ini_path() {
        Ok(path) => settings_ini::get_settings_ini_mtime(&path),
        Err(_) => 0,
    }
}

#[tauri::command]
fn is_vodka_launcher_running() -> bool {
    settings_ini::is_vodka_launcher_running()
}

#[tauri::command]
fn export_graphics_preset(dest_path: String, launch: serde_json::Value) -> Result<String, String> {
    let ini_path = resolve_settings_ini_path()?;
    settings_ini::export_graphics_preset(Path::new(dest_path.trim()), &launch, &ini_path)
        .map_err(|e| e.to_string())?;
    Ok("그래픽 프리셋을 JSON 파일로 내보냈어요.".into())
}

#[tauri::command]
fn import_graphics_preset(src_path: String) -> Result<settings_ini::GraphicsPreset, String> {
    settings_ini::import_graphics_preset(Path::new(src_path.trim())).map_err(|e| e.to_string())
}

#[tauri::command]
fn save_vodka_graphics(launch: serde_json::Value) -> Result<String, String> {
    if settings_ini::is_vodka_launcher_running() {
        return Err("vodka-launcher.exe가 실행 중이에요. VODKA 런처를 종료한 뒤 다시 저장해 주세요.".into());
    }
    extras::save_vodka_launch_json(launch).map_err(|e| e.to_string())?;
    Ok("VODKA 그래픽 설정을 저장했어요. (기존 파일은 .skka.bak으로 백업됨)".into())
}

#[tauri::command]
fn run_diagnostics(vodka_dir: String) -> extras::DiagnosticsReport {
    extras::run_diagnostics(&vodka_dir)
}

#[tauri::command]
fn get_launcher_prefs() -> extras::LauncherPrefs {
    extras::load_prefs()
}

#[tauri::command]
fn save_launcher_prefs(prefs: extras::LauncherPrefs) -> Result<extras::LauncherPrefs, String> {
    extras::save_prefs(&prefs).map_err(|e| e.to_string())?;
    Ok(prefs)
}

#[tauri::command]
fn check_core_mod_updates(vodka_dir: String) -> Result<Vec<UpdateItem>, String> {
    let dir = PathBuf::from(vodka_dir.trim());
    let manifest = find_packages_dir()
        .map(|p| load_package_manifest(&p))
        .unwrap_or_default();
    let client = build_http_client(10).map_err(|e| e.to_string())?;

    let menyoo_installed = read_trimmed_file(&dir.join("menyooStuff").join("version.txt"));
    let menyoo_item = fetch_github_latest(
        &client,
        "menyoo",
        "Menyoo DX12 (한글 유지)",
        "https://api.github.com/repos/joeplenty/menyoo-dx12/releases/latest",
        menyoo_installed,
    );

    let mfg_exists = dir.join("OptiScaler/plugins/MFGUnlocker.asi").is_file()
        || dir.join("OptiScaler/plugins/MFGUnlocker.asi.disabled").is_file();
    let mfg_installed = if mfg_exists {
        manifest.mfg_ver.clone().or_else(|| Some(DEFAULT_MFG_VERSION.into()))
    } else {
        None
    };
    let mfg_item = fetch_github_latest(
        &client,
        "mfg",
        "MFG Unlocker",
        "https://api.github.com/repos/dashdogy/MFG-Unlocker/releases/latest",
        mfg_installed,
    );

    Ok(vec![menyoo_item, mfg_item])
}

fn resolve_cache_dir() -> PathBuf {
    let skuza = load_skuza_config();
    if let Some(dir) = skuza
        .paths
        .as_ref()
        .and_then(|p| p.cache_dir.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return PathBuf::from(dir);
    }
    let prefs = extras::load_prefs();
    if let Some(dir) = prefs.cache_dir_override.filter(|s| !s.trim().is_empty()) {
        return PathBuf::from(dir);
    }
    appdata_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("app.skuza.vodka")
        .join("cache")
}

#[tauri::command]
fn reset_graphics_settings() -> Result<String, String> {
    if settings_ini::is_vodka_launcher_running() {
        return Err("vodka-launcher.exe가 실행 중이에요. 런처를 종료한 뒤 초기화해 주세요.".into());
    }
    let ini_path = resolve_settings_ini_path()?;
    extras::reset_graphics_settings(&ini_path).map_err(|e| e.to_string())?;
    Ok("인게임 그래픽 설정(settings.ini)을 초기화했어요. (기존 파일은 .skka.bak 백업)".into())
}

#[tauri::command]
fn get_default_cache_dir() -> String {
    resolve_cache_dir().to_string_lossy().to_string()
}

#[tauri::command]
fn scan_native_mods(vodka_dir: String) -> Vec<slvk_tools::NativeModInfo> {
    slvk_tools::scan_native_mods(Path::new(vodka_dir.trim()))
}

#[tauri::command]
async fn auto_fix_diagnostics(vodka_dir: String) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let pkg = find_packages_dir();
        slvk_tools::auto_fix_diagnostics(Path::new(vodka_dir.trim()), pkg.as_deref())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn is_safe_mode_active(vodka_dir: String) -> bool {
    slvk_tools::is_safe_mode_active(Path::new(vodka_dir.trim()))
}

#[tauri::command]
fn launch_safe_mode(app: tauri::AppHandle, vodka_dir: String) -> Result<Vec<String>, String> {
    let dir = Path::new(vodka_dir.trim());
    let moved = slvk_tools::enter_safe_mode(dir).map_err(|e| e.to_string())?;
    let mut cfg = extras::read_skuza_config_value();
    if !cfg.is_object() {
        cfg = serde_json::json!({});
    }
    if !cfg.get("launch").is_some_and(|v| v.is_object()) {
        cfg["launch"] = serde_json::json!({});
    }
    cfg["launch"]["disableNativeMods"] = serde_json::Value::Bool(true);
    vodka_direct::launch_vodka_direct(&app, dir, &cfg).map_err(|e| e.to_string())?;
    Ok(moved)
}

#[tauri::command]
fn restore_safe_mode(vodka_dir: String) -> Result<Vec<String>, String> {
    slvk_tools::restore_safe_mode(Path::new(vodka_dir.trim())).map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_cache_status() -> Vec<slvk_tools::CacheEntry> {
    let dir = resolve_cache_dir();
    tauri::async_runtime::spawn_blocking(move || slvk_tools::get_cache_status(&dir))
        .await
        .unwrap_or_default()
}

#[tauri::command]
async fn clear_cache(ids: Vec<String>) -> Result<u64, String> {
    let dir = resolve_cache_dir();
    tauri::async_runtime::spawn_blocking(move || {
        slvk_tools::clear_cache(&dir, &ids).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn backup_cache(dest_zip: String) -> Result<String, String> {
    let dir = resolve_cache_dir();
    tauri::async_runtime::spawn_blocking(move || {
        let (count, bytes) = slvk_tools::backup_cache(&dir, Path::new(dest_zip.trim()))
            .map_err(|e| e.to_string())?;
        Ok(format!(
            "캐시 백업 완료 ({count}개 파일, {:.1} MB).",
            bytes as f64 / (1024.0 * 1024.0)
        ))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn list_snapshots(snap_dir: String) -> Vec<slvk_tools::SnapshotItem> {
    slvk_tools::list_snapshots(Path::new(snap_dir.trim()))
}

#[tauri::command]
fn update_snapshot_meta(
    snap_dir: String,
    file_name: String,
    pinned: bool,
    memo: String,
) -> Result<(), String> {
    slvk_tools::update_snapshot_meta(Path::new(snap_dir.trim()), &file_name, pinned, memo)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn delete_snapshot(snap_dir: String, file_name: String) -> Result<(), String> {
    slvk_tools::delete_snapshot(Path::new(snap_dir.trim()), &file_name).map_err(|e| e.to_string())
}

#[tauri::command]
async fn detect_crashes(vodka_dir: String) -> slvk_tools::CrashSummary {
    let skuza = load_skuza_config();
    let data_dir = resolve_data_dir(&skuza);
    tauri::async_runtime::spawn_blocking(move || {
        slvk_tools::detect_crashes(Path::new(vodka_dir.trim()), &data_dir)
    })
    .await
    .unwrap_or(slvk_tools::CrashSummary {
        has_crash: false,
        dump_count: 0,
        recent_lines: Vec::new(),
    })
}

#[tauri::command]
async fn create_diag_bundle(vodka_dir: String, dest_zip: String) -> Result<String, String> {
    let skuza = load_skuza_config();
    let data_dir = resolve_data_dir(&skuza);
    tauri::async_runtime::spawn_blocking(move || {
        let count = slvk_tools::create_diag_bundle(
            Path::new(vodka_dir.trim()),
            &data_dir,
            Path::new(dest_zip.trim()),
        )
        .map_err(|e| e.to_string())?;
        Ok(format!("익명화 진단 번들 생성 완료 ({count}개 파일)."))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn hide_to_tray(window: tauri::Window) -> Result<(), String> {
    window.hide().map_err(|e| e.to_string())
}

#[tauri::command]
fn exit_app(app: tauri::AppHandle) {
    app.exit(0);
}

#[tauri::command]
fn launch_vodka_direct(app: tauri::AppHandle, vodka_dir: String) -> Result<u32, String> {
    let config = extras::read_skuza_config_value();
    vodka_direct::launch_vodka_direct(&app, Path::new(vodka_dir.trim()), &config)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_play_telemetry(vodka_dir: Option<String>) -> vodka_direct::PlayTelemetry {
    let dir_buf = vodka_dir.filter(|s| !s.trim().is_empty()).map(PathBuf::from);
    vodka_direct::get_play_telemetry_in(dir_buf.as_deref())
}

#[tauri::command]
fn prepare_shaders(app: tauri::AppHandle, vodka_dir: String, mode: Option<String>) -> Result<u32, String> {
    let config = extras::read_skuza_config_value();
    vodka_direct::prepare_shaders(&app, Path::new(vodka_dir.trim()), &config, mode.as_deref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn stop_prepare_shaders() -> Result<(), String> {
    vodka_direct::stop_prepare_shaders().map_err(|e| e.to_string())
}

#[tauri::command]
fn get_live_logs() -> Vec<String> {
    vodka_direct::get_live_logs()
}

#[tauri::command]
fn clear_live_logs() {
    vodka_direct::clear_live_logs();
}

#[tauri::command]
fn check_cpu_compat(vodka_dir: String) -> vodka_extras::CpuCompatResult {
    vodka_extras::check_cpu_compat(&Path::new(vodka_dir.trim()).join("vodka.exe"))
}

#[tauri::command]
async fn pc_fix(id: String, vodka_dir: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        pc_check::pc_fix(&id, Path::new(vodka_dir.trim())).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn list_vodka_releases(current_version: Option<String>) -> Result<Vec<vodka_updater::VodkaReleaseItem>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        vodka_updater::list_vodka_releases(current_version.as_deref()).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn find_external_saves(extra_dir: Option<String>) -> Vec<vodka_extras::ExternalSaveSource> {
    let skuza = load_skuza_config();
    let current = resolve_data_dir(&skuza);
    let extra = extra_dir.filter(|s| !s.trim().is_empty()).map(PathBuf::from);
    vodka_extras::find_external_saves(&current, extra.as_deref())
}

#[tauri::command]
async fn import_external_save(source_data_dir: String) -> Result<String, String> {
    let skuza = load_skuza_config();
    let target = resolve_data_dir(&skuza);
    tauri::async_runtime::spawn_blocking(move || {
        vodka_extras::import_external_save(Path::new(source_data_dir.trim()), &target)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn list_vise_state(vodka_dir: String) -> vodka_extras::ViseState {
    let skuza = load_skuza_config();
    let game_dir = skuza
        .paths
        .as_ref()
        .and_then(|p| p.game_dir.as_ref())
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    vodka_extras::list_vise_state(Path::new(vodka_dir.trim()), game_dir.as_deref())
}

#[tauri::command]
fn toggle_vise(dir: String, enabled: bool) -> Result<String, String> {
    vodka_extras::toggle_vise(Path::new(dir.trim()), enabled).map_err(|e| e.to_string())
}

#[tauri::command]
fn toggle_vise_item(dir: String, kind: String, name: String, enabled: bool) -> Result<String, String> {
    vodka_extras::toggle_vise_item(Path::new(dir.trim()), &kind, &name, enabled)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_veyra_status(vodka_dir: String) -> veyra_sub::VeyraStatus {
    veyra_sub::get_veyra_status(Path::new(vodka_dir.trim()))
}

#[tauri::command]
async fn install_veyra_online(app: tauri::AppHandle, vodka_dir: String, vendor: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        veyra_sub::install_veyra_online(&app, Path::new(vodka_dir.trim()), &vendor)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn install_veyra_kr_db(
    vodka_dir: String,
    source_path: String,
    channels: Option<veyra_sub::KosubChannels>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        veyra_sub::install_veyra_kr_db(
            Path::new(vodka_dir.trim()),
            Path::new(source_path.trim()),
            channels,
        )
        .map_err(|e| format!("{:#}", e))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn install_veyra_reshade_package(
    vodka_dir: String,
    source_path: String,
    channels: Option<veyra_sub::KosubChannels>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        veyra_sub::install_veyra_reshade_package(
            Path::new(vodka_dir.trim()),
            Path::new(source_path.trim()),
            channels,
        )
        .map_err(|e| format!("{:#}", e))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn toggle_reshade(vodka_dir: String, enabled: bool) -> Result<String, String> {
    veyra_sub::toggle_reshade(Path::new(vodka_dir.trim()), enabled)
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
async fn prepare_veyra_police(app: tauri::AppHandle, vodka_dir: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        veyra_sub::prepare_veyra_police(&app, Path::new(vodka_dir.trim()))
            .map_err(|e| format!("{:#}", e))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn fix_optiscaler_reshade_compat(vodka_dir: String) -> Result<String, String> {
    veyra_sub::fix_optiscaler_reshade_compat(Path::new(vodka_dir.trim())).map_err(|e| e.to_string())
}

#[tauri::command]
fn launch_veyra(vodka_dir: String) -> Result<u32, String> {
    veyra_sub::launch_veyra(Path::new(vodka_dir.trim())).map_err(|e| e.to_string())
}

#[tauri::command]
async fn apply_nvidia_profile(vodka_dir: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        vodka_direct::apply_nvidia_profile(Path::new(vodka_dir.trim())).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

const VALID_VODKA_THEMES: &[&str] = &[
    "ember", "obsidian", "paper", "vice", "ocean", "leonida", "zinc", "chalk",
];

#[tauri::command]
fn get_vodka_theme() -> Result<serde_json::Value, String> {
    let preset = extras::read_skuza_config_value()
        .get("theme")
        .and_then(|t| t.get("preset"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| VALID_VODKA_THEMES.contains(&s.as_str()))
        .unwrap_or_else(|| "ember".to_string());
    Ok(serde_json::json!({ "preset": preset }))
}

#[tauri::command]
fn save_vodka_theme(preset: String) -> Result<(), String> {
    let clean = preset.trim().to_ascii_lowercase();
    if !VALID_VODKA_THEMES.contains(&clean.as_str()) {
        return Err(format!(
            "지원하지 않는 VODKA v0.8.1 테마 프리셋이에요: {clean} (허용: {})",
            VALID_VODKA_THEMES.join(", ")
        ));
    }
    let path = extras::skuza_config_path().map_err(|e| e.to_string())?;
    let mut root = extras::read_skuza_config_value();
    if !root.is_object() {
        root = serde_json::json!({});
    }
    let obj = root.as_object_mut().unwrap();
    let theme = obj.entry("theme").or_insert_with(|| serde_json::json!({}));
    if !theme.is_object() {
        *theme = serde_json::json!({});
    }
    theme
        .as_object_mut()
        .unwrap()
        .insert("preset".to_string(), serde_json::Value::String(clean));
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let body = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
    fs::write(&path, body).map_err(|e| e.to_string())
}

#[tauri::command]
fn open_vodka_folder(folder: String) -> Result<(), String> {
    let config = extras::read_skuza_config_value();
    vodka_direct::open_vodka_subdir(&config, &folder).map_err(|e| e.to_string())
}

#[tauri::command]
fn stop_vodka() -> Result<(), String> {
    vodka_direct::stop_vodka().map_err(|e| e.to_string())
}

#[tauri::command]
fn list_runtimes(vodka_dir: String) -> Vec<vodka_runtimes::RuntimeItem> {
    vodka_runtimes::list_runtimes(Path::new(vodka_dir.trim()))
}

#[tauri::command]
async fn install_runtime(vodka_dir: String, id: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        vodka_runtimes::install_runtime(Path::new(vodka_dir.trim()), &id)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn check_vodka_update(vodka_dir: String) -> vodka_updater::VodkaUpdateInfo {
    tauri::async_runtime::spawn_blocking(move || {
        let dir = Path::new(vodka_dir.trim());
        let ver = extras::detect_vodka_version(dir);
        vodka_updater::check_vodka_update(dir, ver.as_deref())
    })
    .await
    .unwrap_or_else(|_| vodka_updater::VodkaUpdateInfo {
        error: Some("업데이트 확인 작업이 중단되었어요.".into()),
        ..Default::default()
    })
}

#[tauri::command]
async fn install_vodka_update(vodka_dir: String, download_url: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        vodka_updater::install_vodka_update(Path::new(vodka_dir.trim()), &download_url)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn rollback_vodka(vodka_dir: String) -> Result<String, String> {
    vodka_updater::rollback_vodka(Path::new(vodka_dir.trim())).map_err(|e| e.to_string())
}

#[derive(Debug, Serialize)]
struct KbmBindingsPayload {
    path: String,
    exists: bool,
    bindings: kbm::KbmBindings,
}

#[tauri::command]
fn get_kbm_bindings(vodka_dir: String) -> KbmBindingsPayload {
    let skuza = load_skuza_config();
    let b_override = skuza.paths.as_ref().and_then(|p| p.bindings.as_deref());
    let g_dir = skuza.paths.as_ref().and_then(|p| p.game_dir.as_deref());
    let path = kbm::resolve_bindings_path(b_override, g_dir, Path::new(vodka_dir.trim()));
    let exists = path.is_file();
    let bindings = kbm::load_kbm_bindings(&path);
    KbmBindingsPayload {
        path: path.to_string_lossy().to_string(),
        exists,
        bindings,
    }
}

#[tauri::command]
fn save_kbm_bindings(vodka_dir: String, bindings: kbm::KbmBindings) -> Result<String, String> {
    let skuza = load_skuza_config();
    let b_override = skuza.paths.as_ref().and_then(|p| p.bindings.as_deref());
    let g_dir = skuza.paths.as_ref().and_then(|p| p.game_dir.as_deref());
    let path = kbm::resolve_bindings_path(b_override, g_dir, Path::new(vodka_dir.trim()));
    kbm::save_kbm_bindings(&path, &bindings).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
fn reset_kbm_bindings(vodka_dir: String) -> Result<kbm::KbmBindings, String> {
    let skuza = load_skuza_config();
    let b_override = skuza.paths.as_ref().and_then(|p| p.bindings.as_deref());
    let g_dir = skuza.paths.as_ref().and_then(|p| p.game_dir.as_deref());
    let path = kbm::resolve_bindings_path(b_override, g_dir, Path::new(vodka_dir.trim()));
    let defaults = kbm::KbmBindings::default();
    kbm::save_kbm_bindings(&path, &defaults).map_err(|e| e.to_string())?;
    Ok(defaults)
}

#[tauri::command]
fn export_kbm_bindings(vodka_dir: String, dest_path: String) -> Result<String, String> {
    let skuza = load_skuza_config();
    let b_override = skuza.paths.as_ref().and_then(|p| p.bindings.as_deref());
    let g_dir = skuza.paths.as_ref().and_then(|p| p.game_dir.as_deref());
    let src = kbm::resolve_bindings_path(b_override, g_dir, Path::new(vodka_dir.trim()));
    let bindings = kbm::load_kbm_bindings(&src);
    kbm::save_kbm_bindings(Path::new(dest_path.trim()), &bindings).map_err(|e| e.to_string())?;
    Ok("키마 설정을 INI 파일로 내보냈어요.".into())
}

#[tauri::command]
fn import_kbm_bindings(vodka_dir: String, src_path: String) -> Result<kbm::KbmBindings, String> {
    let src = Path::new(src_path.trim());
    if !src.is_file() {
        return Err("선택한 INI 파일을 찾을 수 없어요.".into());
    }
    let bindings = kbm::load_kbm_bindings(src);
    let skuza = load_skuza_config();
    let b_override = skuza.paths.as_ref().and_then(|p| p.bindings.as_deref());
    let g_dir = skuza.paths.as_ref().and_then(|p| p.game_dir.as_deref());
    let dst = kbm::resolve_bindings_path(b_override, g_dir, Path::new(vodka_dir.trim()));
    kbm::save_kbm_bindings(&dst, &bindings).map_err(|e| e.to_string())?;
    Ok(bindings)
}

#[tauri::command]
fn get_game_dir() -> String {
    extras::skuza_config_path()
        .ok()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s.trim_start_matches('\u{feff}')).ok())
        .and_then(|v| v.get("paths")?.get("gameDir")?.as_str().map(str::to_string))
        .unwrap_or_default()
}

#[tauri::command]
fn set_game_dir(path: String) -> Result<String, String> {
    let dir = PathBuf::from(path.trim());
    if !dir.is_dir() {
        return Err("선택한 게임 원본 폴더가 존재하지 않아요.".into());
    }
    if !dir.join("game_scarlett_master.exe").is_file() {
        return Err("선택한 폴더에 game_scarlett_master.exe가 없어요. 올바른 게임 원본 폴더를 선택해 주세요.".into());
    }
    let cfg_path = extras::skuza_config_path().map_err(|e| e.to_string())?;
    let mut root: serde_json::Value = if cfg_path.is_file() {
        let s = fs::read_to_string(&cfg_path).unwrap_or_else(|_| "{}".into());
        serde_json::from_str(s.trim_start_matches('\u{feff}'))
            .unwrap_or_else(|_| serde_json::Value::Object(serde_json::Map::new()))
    } else {
        serde_json::Value::Object(serde_json::Map::new())
    };
    let root_obj = root
        .as_object_mut()
        .ok_or_else(|| "launcher-config.json 형식이 올바르지 않아요.".to_string())?;
    let paths_val = root_obj
        .entry("paths".to_string())
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
    if let Some(paths_obj) = paths_val.as_object_mut() {
        paths_obj.insert("gameDir".into(), serde_json::Value::String(dir.to_string_lossy().to_string()));
    }
    if let Some(parent) = cfg_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(&cfg_path, serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    Ok(dir.to_string_lossy().to_string())
}

fn is_title_id_dir_name(name: &str) -> bool {
    name.eq_ignore_ascii_case(DEFAULT_TITLE_ID)
        || (name.len() == 8 && name.chars().all(|c| c.is_ascii_hexdigit()))
}

fn normalize_vodka_data_dir(selected: &Path) -> PathBuf {
    let file_name = selected
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();

    // a) .../<TITLE_ID>/saves 선택 시 상위 dataDir로 정규화
    if file_name.eq_ignore_ascii_case("saves") {
        if let Some(parent) = selected.parent() {
            let parent_name = parent
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if is_title_id_dir_name(parent_name) {
                if let Some(grandparent) = parent.parent() {
                    if !grandparent.as_os_str().is_empty() {
                        return grandparent.to_path_buf();
                    }
                }
            }
        }
    }

    // b) .../<TITLE_ID> (또는 saves/settings.ini가 바로 들어있는 타이틀 폴더) 선택 시 상위 dataDir로 정규화
    let looks_like_title_dir = is_title_id_dir_name(file_name)
        || selected.join("saves").is_dir()
        || selected.join("settings.ini").is_file();
    if looks_like_title_dir {
        if let Some(parent) = selected.parent() {
            if !parent.as_os_str().is_empty() {
                return parent.to_path_buf();
            }
        }
    }

    // c) 사용자가 직접 지정한 임의 폴더는 그대로 dataDir로 사용 (하위 7952987A\saves 자동 생성)
    selected.to_path_buf()
}

#[tauri::command]
fn get_mfg_runtime_config(vodka_dir: String) -> Result<mfg_config::MfgRuntimeConfig, String> {
    mfg_config::get_config(Path::new(vodka_dir.trim()))
}

#[tauri::command]
fn save_mfg_runtime_config(
    vodka_dir: String,
    config: mfg_config::MfgRuntimeConfig,
) -> Result<mfg_config::MfgRuntimeConfig, String> {
    mfg_config::save_config(Path::new(vodka_dir.trim()), config)
}

#[tauri::command]
async fn prepare_xemfg_standalone(vodka_dir: String) -> Result<String, String> {
    let dir = PathBuf::from(vodka_dir.trim());
    tauri::async_runtime::spawn_blocking(move || mfg_config::prepare_standalone(&dir))
        .await
        .map_err(|e| format!("작업 실행 오류: {e}"))?
}

#[tauri::command]
fn set_data_dir(path: String) -> Result<serde_json::Value, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("폴더 경로가 비어 있어요.".into());
    }
    let selected = PathBuf::from(trimmed);
    if !selected.is_dir() {
        return Err(format!("유효한 폴더가 아니에요: {}", selected.display()));
    }

    let data_dir = normalize_vodka_data_dir(&selected);
    let saves_dir = data_dir.join(DEFAULT_TITLE_ID).join("saves");
    fs::create_dir_all(&saves_dir)
        .map_err(|e| format!("세이브 폴더 생성 실패 ({}): {e}", saves_dir.display()))?;

    let cfg_path = extras::skuza_config_path().map_err(|e| e.to_string())?;
    let mut root: serde_json::Value = if cfg_path.is_file() {
        let raw = fs::read_to_string(&cfg_path)
            .map_err(|e| format!("launcher-config.json 읽기 실패: {e}"))?;
        serde_json::from_str(raw.trim_start_matches('\u{feff}')).unwrap_or_else(|_| serde_json::json!({}))
    } else {
        serde_json::json!({})
    };

    if !root.is_object() {
        root = serde_json::json!({});
    }
    if !root.get("paths").map(|v| v.is_object()).unwrap_or(false) {
        root["paths"] = serde_json::json!({});
    }

    let data_dir_str = data_dir.to_string_lossy().into_owned();
    let saves_dir_str = saves_dir.to_string_lossy().into_owned();
    root["paths"]["dataDir"] = serde_json::Value::String(data_dir_str.clone());

    if let Some(parent) = cfg_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("설정 폴더 생성 실패: {e}"))?;
    }
    let serialized = serde_json::to_string_pretty(&root)
        .map_err(|e| format!("launcher-config.json 직렬화 실패: {e}"))?;
    fs::write(&cfg_path, serialized)
        .map_err(|e| format!("launcher-config.json 저장 실패: {e}"))?;

    let mut prefs = extras::load_prefs();
    if prefs.save_dir_override.is_some() {
        prefs.save_dir_override = None;
        extras::save_prefs(&prefs).map_err(|e| e.to_string())?;
    }

    Ok(serde_json::json!({
        "data_dir": data_dir_str,
        "saves_dir": saves_dir_str,
    }))
}

#[tauri::command]
fn reset_data_dir() -> Result<serde_json::Value, String> {
    let cfg_path = extras::skuza_config_path().map_err(|e| e.to_string())?;
    if cfg_path.is_file() {
        if let Ok(raw) = fs::read_to_string(&cfg_path) {
            if let Ok(mut root) = serde_json::from_str::<serde_json::Value>(raw.trim_start_matches('\u{feff}')) {
                if let Some(paths) = root.get_mut("paths").and_then(|v| v.as_object_mut()) {
                    if paths.remove("dataDir").is_some() {
                        let serialized = serde_json::to_string_pretty(&root)
                            .map_err(|e| format!("launcher-config.json 직렬화 실패: {e}"))?;
                        fs::write(&cfg_path, serialized)
                            .map_err(|e| format!("launcher-config.json 저장 실패: {e}"))?;
                    }
                }
            }
        }
    }

    let mut prefs = extras::load_prefs();
    if prefs.save_dir_override.is_some() {
        prefs.save_dir_override = None;
        extras::save_prefs(&prefs).map_err(|e| e.to_string())?;
    }

    let cfg = load_skuza_config();
    let data_dir = resolve_data_dir(&cfg);
    let saves_dir = resolve_saves_dir(&data_dir);

    Ok(serde_json::json!({
        "data_dir": data_dir.to_string_lossy(),
        "saves_dir": saves_dir.to_string_lossy(),
    }))
}

#[tauri::command]
async fn run_pc_check(vodka_dir: Option<String>) -> Vec<pc_check::PcCheckItem> {
    let vdir = vodka_dir.unwrap_or_default();
    let skuza = load_skuza_config();
    let game_dir = skuza
        .paths
        .as_ref()
        .and_then(|p| p.game_dir.as_ref())
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    let cache_dir = resolve_cache_dir();
    tauri::async_runtime::spawn_blocking(move || {
        pc_check::run_pc_check(
            Path::new(vdir.trim()),
            game_dir.as_deref(),
            &cache_dir,
        )
    })
    .await
    .unwrap_or_default()
}

#[tauri::command]
fn get_vram_observed() -> Option<serde_json::Value> {
    let skuza = load_skuza_config();
    let data_dir = resolve_data_dir(&skuza);
    vodka_direct::read_vram_observed(&data_dir)
}

#[tauri::command]
async fn get_pc_specs() -> pc_check::PcSpecs {
    tauri::async_runtime::spawn_blocking(pc_check::get_pc_specs)
        .await
        .unwrap_or_else(|_| pc_check::PcSpecs::unknown())
}

#[tauri::command]
fn launch_official_vodka_launcher(vodka_dir: String) -> Result<(), String> {
    let dir = PathBuf::from(vodka_dir.trim());
    let exe = dir.join("vodka-launcher.exe");
    if !exe.is_file() {
        return Err("해당 폴더에 vodka-launcher.exe가 없어요.".into());
    }
    Command::new(&exe)
        .current_dir(&dir)
        .spawn()
        .map_err(|e| format!("VODKA 런처 실행 실패: {e}"))?;
    Ok(())
}

#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    mods::open_url(&url).map_err(|e| e.to_string())
}

// --- VODKA v0.7.7 / v0.8.1 Shareable Profiles ---
fn resolve_profile_data_dir(data_dir: &str) -> PathBuf {
    let trimmed = data_dir.trim();
    if !trimmed.is_empty() {
        PathBuf::from(trimmed)
    } else {
        resolve_data_dir(&load_skuza_config())
    }
}

fn ensure_vodka_launcher_closed() -> Result<(), String> {
    if settings_ini::is_vodka_launcher_running() {
        Err("vodka-launcher.exe가 실행 중이에요. VODKA 런처를 종료한 뒤 다시 시도해 주세요.".into())
    } else {
        Ok(())
    }
}

#[tauri::command]
fn list_vodka_profiles() -> Result<profiles::ProfilesState, String> {
    profiles::list_profiles().map_err(|e| e.to_string())
}

#[tauri::command]
fn save_vodka_profile(name: String, data_dir: String) -> Result<profiles::ProfilesState, String> {
    ensure_vodka_launcher_closed()?;
    let dd = resolve_profile_data_dir(&data_dir);
    profiles::save_current_as_profile(&name, &dd).map_err(|e| e.to_string())
}

#[tauri::command]
fn switch_vodka_profile(name: String, data_dir: String) -> Result<profiles::ProfilesState, String> {
    ensure_vodka_launcher_closed()?;
    let dd = resolve_profile_data_dir(&data_dir);
    profiles::switch_profile(&name, &dd).map_err(|e| e.to_string())
}

#[tauri::command]
fn rename_vodka_profile(old_name: String, new_name: String) -> Result<profiles::ProfilesState, String> {
    ensure_vodka_launcher_closed()?;
    profiles::rename_profile(&old_name, &new_name).map_err(|e| e.to_string())
}

#[tauri::command]
fn delete_vodka_profile(name: String, data_dir: String) -> Result<profiles::ProfilesState, String> {
    ensure_vodka_launcher_closed()?;
    let dd = resolve_profile_data_dir(&data_dir);
    profiles::delete_profile(&name, &dd).map_err(|e| e.to_string())
}

#[tauri::command]
fn export_vodka_profile(name: String, dest_path: String, data_dir: String) -> Result<String, String> {
    let dd = resolve_profile_data_dir(&data_dir);
    profiles::export_profile(&name, Path::new(dest_path.trim()), &dd).map_err(|e| e.to_string())
}

#[tauri::command]
fn import_vodka_profile(src_path: String, data_dir: String) -> Result<profiles::ProfilesState, String> {
    ensure_vodka_launcher_closed()?;
    let dd = resolve_profile_data_dir(&data_dir);
    profiles::import_profile(Path::new(src_path.trim()), &dd).map_err(|e| e.to_string())
}

// --- Phase 2 & 3: Unified Built-in Mod Registry, Conflict Guard, GitHub & ZIP Auto-Updater ---
#[tauri::command]
fn list_builtin_mods(
    vodka_dir: String,
    game_dir: Option<String>,
) -> Vec<mod_registry::BuiltinModStatus> {
    let gd = game_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
    mod_registry::list_builtin_mods_status(Path::new(vodka_dir.trim()), gd)
}

#[tauri::command]
fn check_mod_conflicts(
    vodka_dir: String,
    game_dir: Option<String>,
    data_dir: Option<String>,
) -> Vec<mod_registry::ModConflictItem> {
    let gd = game_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
    let dd = data_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
    mod_registry::check_mod_conflicts(Path::new(vodka_dir.trim()), gd, dd)
}

#[tauri::command]
async fn auto_fix_mod_conflicts(
    vodka_dir: String,
    game_dir: Option<String>,
    data_dir: Option<String>,
) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let gd = game_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
        let dd = data_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
        mod_registry::auto_fix_mod_conflicts(Path::new(vodka_dir.trim()), gd, dd)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn check_all_builtin_updates(vodka_dir: String) -> Vec<mod_updater::BuiltinUpdateInfo> {
    tauri::async_runtime::spawn_blocking(move || {
        mod_updater::check_all_builtin_updates(Path::new(vodka_dir.trim()))
    })
    .await
    .unwrap_or_default()
}

#[tauri::command]
async fn install_builtin_mod_online(
    vodka_dir: String,
    game_dir: Option<String>,
    data_dir: Option<String>,
    id: String,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let gd = game_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
        let dd = data_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
        mod_updater::install_builtin_mod_online(Path::new(vodka_dir.trim()), gd, dd, &id)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn inspect_mod_zip(vodka_dir: String, zip_path: String) -> Result<mod_updater::ZipInspectResult, String> {
    mod_updater::inspect_mod_zip(Path::new(vodka_dir.trim()), Path::new(zip_path.trim()))
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn install_mod_from_zip(
    vodka_dir: String,
    game_dir: Option<String>,
    data_dir: Option<String>,
    zip_path: String,
    force_evail_version: Option<bool>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let gd = game_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
        let dd = data_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
        mod_updater::install_mod_from_zip(
            Path::new(vodka_dir.trim()),
            gd,
            dd,
            Path::new(zip_path.trim()),
            force_evail_version.unwrap_or(false),
        )
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn remove_evail_speedometer(vodka_dir: String) -> Result<String, String> {
    mod_updater::remove_evail_speedometer(Path::new(vodka_dir.trim())).map_err(|e| e.to_string())
}

#[tauri::command]
fn toggle_kerosene(vodka_dir: String, enable: bool) -> Result<String, String> {
    mod_updater::toggle_kerosene(Path::new(vodka_dir.trim()), enable).map_err(|e| e.to_string())
}

#[tauri::command]
fn toggle_evail_speedometer(vodka_dir: String, enable: bool) -> Result<String, String> {
    mod_updater::toggle_evail_speedometer(Path::new(vodka_dir.trim()), enable)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn remove_builtin_mod(
    vodka_dir: String,
    game_dir: Option<String>,
    data_dir: Option<String>,
    id: String,
) -> Result<String, String> {
    let gd = game_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
    let dd = data_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
    mod_updater::remove_builtin_mod(Path::new(vodka_dir.trim()), gd, dd, &id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn install_mod_korean_pack(
    vodka_dir: String,
    mod_id: String,
    file_path: String,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        mod_updater::install_mod_korean_pack(
            Path::new(vodka_dir.trim()),
            &mod_id,
            Path::new(file_path.trim()),
        )
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn apply_embedded_korean_pack(vodka_dir: String, mod_id: String) -> Result<String, String> {
    mod_updater::apply_embedded_korean_pack(Path::new(vodka_dir.trim()), &mod_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn launch_lucia_installer(vodka_dir: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        mod_updater::launch_lucia_installer(Path::new(vodka_dir.trim())).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn download_whitehorse_studio(app: tauri::AppHandle, vodka_dir: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        lucia::download_whitehorse_studio(&app, Path::new(vodka_dir.trim())).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn cancel_whitehorse_download() {
    lucia::cancel_whitehorse_download();
}

#[tauri::command]
async fn import_whitehorse_studio_folder(vodka_dir: String, src_dir: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        lucia::import_whitehorse_studio_folder(Path::new(vodka_dir.trim()), Path::new(src_dir.trim()))
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn launch_whitehorse_studio(
    vodka_dir: String,
    game_dir: Option<String>,
    data_dir: Option<String>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let gd = game_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
        let dd = data_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
        lucia::launch_whitehorse_studio(Path::new(vodka_dir.trim()), gd, dd).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn activate_whitehorse_combo(
    vodka_dir: String,
    game_dir: Option<String>,
    folder_name: String,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let gd = game_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
        lucia::activate_whitehorse_combo(Path::new(vodka_dir.trim()), gd, &folder_name)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn get_lucia_status(vodka_dir: String, game_dir: Option<String>) -> lucia::LuciaStatus {
    let gd = game_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
    lucia::get_lucia_status(Path::new(vodka_dir.trim()), gd)
}

#[tauri::command]
fn get_lucia_preview(
    vodka_dir: String,
    style: String,
    texture: String,
) -> Result<lucia::LuciaPreviewImages, String> {
    lucia::get_lucia_preview(Path::new(vodka_dir.trim()), &style, &texture)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn install_lucia_combo(
    vodka_dir: String,
    game_dir: Option<String>,
    data_dir: Option<String>,
    style: String,
    texture: String,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let gd = game_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
        let dd = data_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
        lucia::install_lucia_combo(Path::new(vodka_dir.trim()), gd, dd, &style, &texture)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn restore_lucia_stock(vodka_dir: String, game_dir: Option<String>) -> Result<String, String> {
    let gd = game_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
    lucia::restore_lucia_stock(Path::new(vodka_dir.trim()), gd).map_err(|e| e.to_string())
}

#[tauri::command]
async fn cleanup_unused_lucia_combos(vodka_dir: String, game_dir: Option<String>) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let gd = game_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
        lucia::cleanup_unused_lucia_combos(Path::new(vodka_dir.trim()), gd).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn remove_legacy_lucia_mods(vodka_dir: String, game_dir: Option<String>) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let gd = game_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
        lucia::remove_legacy_lucia_mods(Path::new(vodka_dir.trim()), gd).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

// --- Phase 4: Vice-Kor-Sub 3.3.0 Native Korean Subtitles ---
#[tauri::command]
fn get_vice_kor_sub_status(vodka_dir: String) -> vice_kor_sub::ViceKorSubStatus {
    vice_kor_sub::get_status(Path::new(vodka_dir.trim()))
}

#[tauri::command]
async fn ensure_vise_online(vodka_dir: String, force_update: Option<bool>) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        vice_kor_sub::ensure_vise_online(Path::new(vodka_dir.trim()), force_update.unwrap_or(false))
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn install_vice_kor_sub_zip(
    vodka_dir: String,
    zip_path: String,
    auto_install_vise: Option<bool>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        vice_kor_sub::install_from_zip(
            Path::new(vodka_dir.trim()),
            Path::new(zip_path.trim()),
            auto_install_vise.unwrap_or(true),
        )
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn toggle_vice_kor_sub(vodka_dir: String, enable: bool) -> Result<String, String> {
    vice_kor_sub::toggle_enabled(Path::new(vodka_dir.trim()), enable).map_err(|e| e.to_string())
}

#[tauri::command]
fn restore_vice_kor_sub(vodka_dir: String) -> Result<String, String> {
    vice_kor_sub::restore_or_remove(Path::new(vodka_dir.trim())).map_err(|e| e.to_string())
}

#[tauri::command]
fn import_vice_kor_sub_lyrics(vodka_dir: String, src_path: String) -> Result<String, String> {
    vice_kor_sub::import_lyrics_file(Path::new(vodka_dir.trim()), Path::new(src_path.trim()))
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_vice_kor_sub_settings(vodka_dir: String) -> Result<vice_kor_sub::ViceSubSettings, String> {
    vice_kor_sub::load_settings(Path::new(vodka_dir.trim())).map_err(|e| e.to_string())
}

#[tauri::command]
fn save_vice_kor_sub_settings(
    vodka_dir: String,
    settings: vice_kor_sub::ViceSubSettings,
) -> Result<String, String> {
    vice_kor_sub::save_settings(Path::new(vodka_dir.trim()), &settings).map_err(|e| e.to_string())
}

// --- Phase 5: TrueKeys (Gall preset) & Unified Mod Hotkeys ---
#[tauri::command]
fn get_truekeys_config(
    vodka_dir: String,
    game_dir: Option<String>,
    data_dir: Option<String>,
) -> Result<mod_keybinds::TrueKeysConfigPayload, String> {
    let gd = game_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
    let dd = data_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
    mod_keybinds::get_truekeys_config(Path::new(vodka_dir.trim()), gd, dd)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn save_truekeys_raw(
    vodka_dir: String,
    game_dir: Option<String>,
    raw_text: String,
) -> Result<String, String> {
    let gd = game_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
    mod_keybinds::save_truekeys_raw(Path::new(vodka_dir.trim()), gd, &raw_text)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn apply_truekeys_default_preset(
    vodka_dir: String,
    game_dir: Option<String>,
    data_dir: Option<String>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let gd = game_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
        let dd = data_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
        mod_keybinds::apply_truekeys_default_preset(Path::new(vodka_dir.trim()), gd, dd)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn apply_truekeys_gall_preset(
    vodka_dir: String,
    game_dir: Option<String>,
    data_dir: Option<String>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let gd = game_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
        let dd = data_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
        mod_keybinds::apply_truekeys_gall_preset(Path::new(vodka_dir.trim()), gd, dd)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn update_truekeys_option(
    vodka_dir: String,
    game_dir: Option<String>,
    section: String,
    key: String,
    value: String,
) -> Result<String, String> {
    let gd = game_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
    mod_keybinds::update_truekeys_option(Path::new(vodka_dir.trim()), gd, &section, &key, &value)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn rebind_truekeys_line(
    vodka_dir: String,
    game_dir: Option<String>,
    line_index: usize,
    new_key: String,
) -> Result<String, String> {
    let gd = game_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
    mod_keybinds::rebind_truekeys_line(Path::new(vodka_dir.trim()), gd, line_index, &new_key)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn import_truekeys_ini(
    vodka_dir: String,
    game_dir: Option<String>,
    src_path: String,
) -> Result<String, String> {
    let gd = game_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
    mod_keybinds::import_truekeys_ini(Path::new(vodka_dir.trim()), gd, Path::new(src_path.trim()))
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn toggle_truekeys(
    vodka_dir: String,
    game_dir: Option<String>,
    data_dir: Option<String>,
    enable: bool,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let gd = game_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
        let dd = data_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
        mod_keybinds::toggle_truekeys(Path::new(vodka_dir.trim()), gd, dd, enable)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn get_all_mod_hotkeys(vodka_dir: String) -> Vec<mod_keybinds::ModHotkeyEntry> {
    mod_keybinds::get_all_mod_hotkeys(Path::new(vodka_dir.trim()))
}

#[tauri::command]
fn save_mod_hotkey(
    vodka_dir: String,
    mod_id: String,
    key_id: Option<String>,
    section: Option<String>,
    key_name: String,
) -> Result<String, String> {
    mod_keybinds::save_mod_hotkey(
        Path::new(vodka_dir.trim()),
        &mod_id,
        key_id.as_deref(),
        section.as_deref(),
        &key_name,
    )
    .map_err(|e| e.to_string())
}

fn main() {
    // Keep stray mod proxy DLLs (winmm.dll, dxgi.dll, etc.) next to the launcher out of this process.
    // Process-local: child vodka.exe keeps normal DLL search so mods continue to work (VODKA v0.8.1 parity).
    #[cfg(windows)]
    unsafe {
        let _ = windows::Win32::System::LibraryLoader::SetDefaultDllDirectories(
            windows::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // Start background vodka.exe exit watcher for automatic save snapshot backup
            extras::spawn_save_watcher(|save_dir, snap_dir| {
                let _ = fs::create_dir_all(snap_dir);
                let stamp = format_backup_stamp(SystemTime::now());
                let dest = snap_dir.join(format!("auto-backup-{stamp}.zip"));
                let _ = zip_directory(save_dir, &dest);
            });

            // Build system tray icon & menu
            let show_item = MenuItem::with_id(app, "show", "런처 열기", true, None::<&str>)?;
            let launch_item = MenuItem::with_id(app, "launch", "VODKA 실행", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "런처 완전 종료", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_item, &launch_item, &quit_item])?;

            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("SkkaLauncher With Vodka")
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                    "launch" => {
                        let prefs = extras::load_prefs();
                        let dir = prefs.vodka_dir.or_else(|| {
                            detect_vodka_dir(&load_skuza_config())
                                .map(|p| p.to_string_lossy().to_string())
                        });
                        if let Some(d) = dir {
                            let cfg = extras::read_skuza_config_value();
                            let _ = vodka_direct::launch_vodka_direct(app, Path::new(d.trim()), &cfg);
                        }
                    }
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        if let Some(w) = tray.app_handle().get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                });

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            let _ = tray_builder.build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    let prefs = extras::load_prefs();
                    match prefs.close_behavior.as_str() {
                        "tray" => {
                            api.prevent_close();
                            let _ = window.hide();
                        }
                        "ask" => {
                            api.prevent_close();
                            let _ = window.emit("slvk-close-requested", ());
                        }
                        _ => {}
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_status,
            set_vodka_dir,
            install_all,
            install_component,
            toggle_component,
            remove_component,
            set_optiscaler_option,
            set_menyoo_language,
            open_config_file,
            check_updates,
            check_core_mod_updates,
            update_component,
            export_saves,
            import_saves,
            open_folder,
            launch_vodka,
            list_mods,
            add_and_install_mod,
            update_mod_description,
            check_mod_updates,
            update_mod,
            remove_mod,
            scan_existing_mods,
            toggle_detected_mod,
            install_vodka_from_zip,
            install_vodka_online,
            get_ko_source_url,
            update_menyoo_korean_only,
            get_vodka_graphics,
            save_vodka_graphics,
            get_settings_ini,
            save_settings_ini,
            get_settings_ini_mtime,
            is_vodka_launcher_running,
            export_graphics_preset,
            import_graphics_preset,
            run_diagnostics,
            get_launcher_prefs,
            save_launcher_prefs,
            hide_to_tray,
            exit_app,
            scan_native_mods,
            auto_fix_diagnostics,
            is_safe_mode_active,
            launch_safe_mode,
            restore_safe_mode,
            reset_graphics_settings,
            get_default_cache_dir,
            get_cache_status,
            clear_cache,
            backup_cache,
            list_snapshots,
            update_snapshot_meta,
            delete_snapshot,
            detect_crashes,
            create_diag_bundle,
            launch_vodka_direct,
            prepare_shaders,
            stop_prepare_shaders,
            get_live_logs,
            clear_live_logs,
            check_cpu_compat,
            pc_fix,
            list_vodka_releases,
            find_external_saves,
            import_external_save,
            list_vise_state,
            toggle_vise,
            toggle_vise_item,
            get_veyra_status,
            install_veyra_online,
            install_veyra_kr_db,
            install_veyra_reshade_package,
            toggle_reshade,
            prepare_veyra_police,
            fix_optiscaler_reshade_compat,
            launch_veyra,
            apply_nvidia_profile,
            get_vodka_theme,
            save_vodka_theme,
            open_vodka_folder,
            get_play_telemetry,
            stop_vodka,
            list_runtimes,
            install_runtime,
            check_vodka_update,
            install_vodka_update,
            rollback_vodka,
            get_kbm_bindings,
            save_kbm_bindings,
            reset_kbm_bindings,
            export_kbm_bindings,
            import_kbm_bindings,
            get_game_dir,
            set_game_dir,
            set_data_dir,
            reset_data_dir,
            get_mfg_runtime_config,
            save_mfg_runtime_config,
            prepare_xemfg_standalone,
            run_pc_check,
            get_pc_specs,
            launch_official_vodka_launcher,
            open_url,
            list_vodka_profiles,
            save_vodka_profile,
            switch_vodka_profile,
            rename_vodka_profile,
            delete_vodka_profile,
            export_vodka_profile,
            import_vodka_profile,
            list_builtin_mods,
            check_mod_conflicts,
            auto_fix_mod_conflicts,
            check_all_builtin_updates,
            install_builtin_mod_online,
            inspect_mod_zip,
            install_mod_from_zip,
            remove_evail_speedometer,
            toggle_kerosene,
            toggle_evail_speedometer,
            remove_builtin_mod,
            install_mod_korean_pack,
            apply_embedded_korean_pack,
            launch_lucia_installer,
            get_lucia_status,
            get_lucia_preview,
            install_lucia_combo,
            restore_lucia_stock,
            cleanup_unused_lucia_combos,
            remove_legacy_lucia_mods,
            download_whitehorse_studio,
            cancel_whitehorse_download,
            import_whitehorse_studio_folder,
            launch_whitehorse_studio,
            activate_whitehorse_combo,
            get_vram_observed,
            get_vice_kor_sub_status,
            ensure_vise_online,
            install_vice_kor_sub_zip,
            toggle_vice_kor_sub,
            restore_vice_kor_sub,
            import_vice_kor_sub_lyrics,
            get_vice_kor_sub_settings,
            save_vice_kor_sub_settings,
            get_truekeys_config,
            save_truekeys_raw,
            apply_truekeys_default_preset,
            apply_truekeys_gall_preset,
            update_truekeys_option,
            rebind_truekeys_line,
            import_truekeys_ini,
            toggle_truekeys,
            get_all_mod_hotkeys,
            save_mod_hotkey,
        ])
        .run(tauri::generate_context!())
        .expect("error while running SkkaLauncher With Vodka");
}
