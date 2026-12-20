use anyhow::{anyhow, bail, Context, Result};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tempfile::NamedTempFile;
use zip::ZipArchive;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

const USER_AGENT: &str = "SkkaLauncherWithVodka/1.0.0";
const APP_DIR_NAME: &str = "SkkaLauncher With Vodka";
const MODS_FILE_NAME: &str = "mods.json";
const PRESERVED_ROOT_DIRS: &[&str] = &["menyoostuff", "scripts", "optiscaler", "mfg", "mods"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManagedMod {
    pub id: String,
    pub name: String,
    pub repo: String,
    pub url: String,
    pub description: String,
    pub version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub asset_name: String,
    pub download_url: String,
    pub installed_files: Vec<String>,
    pub installed_at: String,
    pub error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Debug, Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
}

pub fn parse_github_repo(url: &str) -> Result<(String, String)> {
    let mut s = url.trim();
    if s.is_empty() {
        bail!("GitHub URL이 비어 있습니다.");
    }

    for prefix in [
        "https://github.com/",
        "http://github.com/",
        "https://www.github.com/",
        "http://www.github.com/",
        "github.com/",
        "www.github.com/",
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest;
            break;
        }
    }

    if let Some((before_query, _)) = s.split_once('?') {
        s = before_query;
    }
    if let Some((before_hash, _)) = s.split_once('#') {
        s = before_hash;
    }

    let parts: Vec<&str> = s.trim_matches('/').split('/').collect();
    if parts.len() < 2 {
        bail!("올바른 GitHub 저장소 주소가 아닙니다: {url}");
    }

    let owner = parts[0].trim();
    let repo = parts[1].trim().trim_end_matches(".git");

    if owner.is_empty() || repo.is_empty() || !is_valid_segment(owner) || !is_valid_segment(repo) {
        bail!("올바른 GitHub owner/repo 형식이 아닙니다: {url}");
    }

    Ok((owner.to_string(), repo.to_string()))
}

fn is_valid_segment(seg: &str) -> bool {
    seg.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn mods_json_path() -> Result<PathBuf> {
    let appdata = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!("APPDATA 환경 변수를 찾을 수 없습니다."))?;
    Ok(appdata.join(APP_DIR_NAME).join(MODS_FILE_NAME))
}

fn load_mods() -> Result<Vec<ManagedMod>> {
    let path = mods_json_path()?;
    if !path.exists() {
        return Ok(Vec::new());
    }
    let content = fs::read_to_string(&path)
        .with_context(|| format!("모드 목록을 읽지 못했습니다: {}", path.display()))?;
    if content.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mods: Vec<ManagedMod> = serde_json::from_str(content.trim_start_matches('\u{feff}'))
        .with_context(|| format!("mods.json 파싱 실패: {}", path.display()))?;
    Ok(mods)
}

fn save_mods(mods: &[ManagedMod]) -> Result<()> {
    let path = mods_json_path()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("설정 폴더 생성 실패: {}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(mods).context("mods.json 직렬화 실패")?;
    fs::write(&path, json)
        .with_context(|| format!("mods.json 저장 실패: {}", path.display()))?;
    Ok(())
}

fn build_client() -> Result<Client> {
    Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(60))
        .build()
        .context("HTTP 클라이언트 생성 실패")
}

fn fetch_latest_release(client: &Client, owner: &str, repo: &str) -> Result<GitHubRelease> {
    let api_url = format!("https://api.github.com/repos/{owner}/{repo}/releases/latest");
    let resp = client
        .get(&api_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .with_context(|| format!("GitHub API 요청 실패: {api_url}"))?;

    if !resp.status().is_success() {
        bail!(
            "GitHub API 오류 ({}): {owner}/{repo}",
            resp.status().as_u16()
        );
    }

    let text = resp
        .text()
        .with_context(|| format!("GitHub 릴리스 응답 읽기 실패: {owner}/{repo}"))?;
    serde_json::from_str::<GitHubRelease>(&text)
        .with_context(|| format!("GitHub 릴리스 응답 파싱 실패: {owner}/{repo}"))
}

fn select_asset(assets: &[GitHubAsset]) -> Result<&GitHubAsset> {
    const PRIORITIES: &[&str] = &[".zip", ".asi", ".dll", ".ms"];
    for ext in PRIORITIES {
        if let Some(asset) = assets
            .iter()
            .find(|a| a.name.to_ascii_lowercase().ends_with(ext))
        {
            return Ok(asset);
        }
    }
    bail!("지원하는 릴리스 에셋(.zip, .asi, .dll, .ms)을 찾을 수 없습니다.")
}

fn normalize_rel_path(path: &Path) -> String {
    path.components()
        .filter_map(|c| match c {
            Component::Normal(os) => Some(os.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn is_protected_rel_path(rel: &Path) -> bool {
    let file_name = rel
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let norm = normalize_rel_path(rel).to_ascii_lowercase();
    file_name == "menyooconfig.ini"
        || file_name == "ko-kr.json"
        || norm == "menyoostuff/languages/ko-kr.json"
}

fn detect_strip_prefix(archive: &mut ZipArchive<File>) -> Option<String> {
    let mut candidate: Option<String> = None;
    let mut has_nested = false;

    for i in 0..archive.len() {
        let Ok(entry) = archive.by_index(i) else {
            continue;
        };
        let Some(enclosed) = entry.enclosed_name() else {
            continue;
        };
        let normals: Vec<String> = enclosed
            .components()
            .filter_map(|c| match c {
                Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect();

        if normals.is_empty() {
            continue;
        }
        if normals.len() > 1 {
            has_nested = true;
        }

        match &candidate {
            None => candidate = Some(normals[0].clone()),
            Some(first) if first != &normals[0] => return None,
            _ => {}
        }
    }

    let top = candidate?;
    if !has_nested {
        return None;
    }
    if PRESERVED_ROOT_DIRS.contains(&top.to_ascii_lowercase().as_str()) {
        return None;
    }
    Some(top)
}

fn download_to_tempfile(client: &Client, url: &str) -> Result<NamedTempFile> {
    let mut resp = client
        .get(url)
        .send()
        .with_context(|| format!("다운로드 요청 실패: {url}"))?;
    if !resp.status().is_success() {
        bail!("다운로드 실패 ({}): {url}", resp.status().as_u16());
    }
    let mut tmp = NamedTempFile::new().context("임시 파일 생성 실패")?;
    resp.copy_to(&mut tmp).context("파일 다운로드 중 오류")?;
    Ok(tmp)
}

fn install_asset(
    client: &Client,
    vodka_dir: &Path,
    asset: &GitHubAsset,
) -> Result<Vec<String>> {
    if !vodka_dir.exists() {
        bail!("대상 디렉터리가 존재하지 않습니다: {}", vodka_dir.display());
    }

    let lower = asset.name.to_ascii_lowercase();
    let mut installed_files = Vec::new();

    if lower.ends_with(".zip") {
        let tmp = download_to_tempfile(client, &asset.browser_download_url)?;
        let file = tmp.reopen().context("임시 ZIP 파일 열기 실패")?;
        let mut archive = ZipArchive::new(file).context("ZIP 아카이브 열기 실패")?;
        let strip_prefix = detect_strip_prefix(&mut archive);

        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).context("ZIP 엔트리 읽기 실패")?;
            let Some(enclosed) = entry.enclosed_name() else {
                continue;
            };

            let rel_path: PathBuf = if let Some(ref prefix) = strip_prefix {
                match enclosed.strip_prefix(prefix) {
                    Ok(p) => p.to_path_buf(),
                    Err(_) => enclosed,
                }
            } else {
                enclosed
            };

            if rel_path.as_os_str().is_empty() {
                continue;
            }

            let dest = vodka_dir.join(&rel_path);
            if entry.is_dir() {
                fs::create_dir_all(&dest)?;
                continue;
            }

            if is_protected_rel_path(&rel_path) && dest.exists() {
                continue;
            }

            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&dest)
                .with_context(|| format!("파일 생성 실패: {}", dest.display()))?;
            io::copy(&mut entry, &mut out)
                .with_context(|| format!("압축 해제 실패: {}", dest.display()))?;

            installed_files.push(normalize_rel_path(&rel_path));
        }
    } else {
        let safe_name = Path::new(&asset.name)
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| anyhow!("잘못된 에셋 파일명: {}", asset.name))?;

        let rel_path = if lower.ends_with(".asi") {
            PathBuf::from("OptiScaler").join("plugins").join(safe_name)
        } else if lower.ends_with(".ms") {
            PathBuf::from("menyooStuff").join("scripts").join(safe_name)
        } else if lower.ends_with(".dll") {
            PathBuf::from(safe_name)
        } else {
            bail!("지원하지 않는 파일 형식입니다: {}", asset.name);
        };

        let dest = vodka_dir.join(&rel_path);
        if !(is_protected_rel_path(&rel_path) && dest.exists()) {
            let mut resp = client
                .get(&asset.browser_download_url)
                .send()
                .with_context(|| format!("다운로드 실패: {}", asset.browser_download_url))?;
            if !resp.status().is_success() {
                bail!(
                    "다운로드 오류 ({}): {}",
                    resp.status().as_u16(),
                    asset.browser_download_url
                );
            }
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&dest)
                .with_context(|| format!("파일 저장 실패: {}", dest.display()))?;
            resp.copy_to(&mut out)?;
            installed_files.push(normalize_rel_path(&rel_path));
        }
    }

    installed_files.sort();
    installed_files.dedup();
    Ok(installed_files)
}

fn prune_empty_parents(mut dir: &Path, stop_at: &Path) {
    while dir != stop_at && dir.starts_with(stop_at) {
        let is_empty = fs::read_dir(dir)
            .map(|mut it| it.next().is_none())
            .unwrap_or(false);
        if !is_empty {
            break;
        }
        if fs::remove_dir(dir).is_err() {
            break;
        }
        match dir.parent() {
            Some(parent) => dir = parent,
            None => break,
        }
    }
}

fn remove_files_safely(vodka_dir: &Path, files: &[String]) {
    for rel in files {
        let rel_path = Path::new(rel);
        if is_protected_rel_path(rel_path) {
            continue;
        }
        let full = vodka_dir.join(rel_path);
        if full.is_file() {
            let _ = fs::remove_file(&full);
        }
        if let Some(parent) = full.parent() {
            prune_empty_parents(parent, vodka_dir);
        }
    }
}

fn now_iso8601_utc() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let min = (rem % 3_600) / 60;
    let sec = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };

    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}

pub fn list_mods() -> Result<Vec<ManagedMod>> {
    load_mods()
}

pub fn add_and_install_mod(
    vodka_dir: &str,
    url: &str,
    name: Option<String>,
    description: Option<String>,
) -> Result<ManagedMod> {
    let (owner, repo) = parse_github_repo(url)?;
    let repo_slug = format!("{owner}/{repo}");
    let id = repo_slug.to_ascii_lowercase();
    let canonical_url = format!("https://github.com/{repo_slug}");

    let client = build_client()?;
    let release = fetch_latest_release(&client, &owner, &repo)?;
    let asset = select_asset(&release.assets)?;

    let vodka_path = Path::new(vodka_dir);
    let installed_files = install_asset(&client, vodka_path, asset)?;

    let display_name = name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            release
                .name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        })
        .unwrap_or_else(|| repo.clone());

    let mut mods = load_mods()?;
    let existing_desc = mods
        .iter()
        .find(|m| m.id == id)
        .map(|m| m.description.clone())
        .unwrap_or_default();

    let final_desc = description
        .map(|s| s.trim().to_string())
        .unwrap_or(existing_desc);

    let managed = ManagedMod {
        id: id.clone(),
        name: display_name,
        repo: repo_slug,
        url: canonical_url,
        description: final_desc,
        version: release.tag_name.clone(),
        latest_version: release.tag_name,
        has_update: false,
        asset_name: asset.name.clone(),
        download_url: asset.browser_download_url.clone(),
        installed_files,
        installed_at: now_iso8601_utc(),
        error: None,
    };

    if let Some(pos) = mods.iter().position(|m| m.id == id) {
        mods[pos] = managed.clone();
    } else {
        mods.push(managed.clone());
    }
    save_mods(&mods)?;

    Ok(managed)
}

pub fn update_mod_description(id: &str, description: &str) -> Result<ManagedMod> {
    let mut mods = load_mods()?;
    let item = mods
        .iter_mut()
        .find(|m| m.id == id)
        .ok_or_else(|| anyhow!("모드를 찾을 수 없습니다: {id}"))?;
    item.description = description.trim().to_string();
    let updated = item.clone();
    save_mods(&mods)?;
    Ok(updated)
}

pub fn check_mod_updates() -> Result<Vec<ManagedMod>> {
    let mut mods = load_mods()?;
    let client = build_client()?;

    for m in &mut mods {
        match parse_github_repo(&m.repo).and_then(|(owner, repo)| {
            let rel = fetch_latest_release(&client, &owner, &repo)?;
            let asset = select_asset(&rel.assets)?;
            Ok((rel.tag_name, asset.name.clone(), asset.browser_download_url.clone()))
        }) {
            Ok((latest_tag, asset_name, download_url)) => {
                m.has_update = !latest_tag.is_empty() && latest_tag != m.version;
                m.latest_version = latest_tag;
                m.asset_name = asset_name;
                m.download_url = download_url;
                m.error = None;
            }
            Err(err) => {
                m.error = Some(err.to_string());
            }
        }
    }

    save_mods(&mods)?;
    Ok(mods)
}

pub fn update_mod(vodka_dir: &str, id: &str) -> Result<ManagedMod> {
    let mut mods = load_mods()?;
    let pos = mods
        .iter()
        .position(|m| m.id == id)
        .ok_or_else(|| anyhow!("모드를 찾을 수 없습니다: {id}"))?;

    let existing = mods[pos].clone();
    let (owner, repo) = parse_github_repo(&existing.repo)?;
    let client = build_client()?;
    let release = fetch_latest_release(&client, &owner, &repo)?;
    let asset = select_asset(&release.assets)?;

    let vodka_path = Path::new(vodka_dir);
    let new_files = install_asset(&client, vodka_path, asset)?;

    let new_set: HashSet<&str> = new_files.iter().map(String::as_str).collect();
    let obsolete: Vec<String> = existing
        .installed_files
        .iter()
        .filter(|f| !new_set.contains(f.as_str()))
        .cloned()
        .collect();
    remove_files_safely(vodka_path, &obsolete);

    let updated = ManagedMod {
        version: release.tag_name.clone(),
        latest_version: release.tag_name,
        has_update: false,
        asset_name: asset.name.clone(),
        download_url: asset.browser_download_url.clone(),
        installed_files: new_files,
        installed_at: now_iso8601_utc(),
        error: None,
        ..existing
    };

    mods[pos] = updated.clone();
    save_mods(&mods)?;
    Ok(updated)
}

pub fn remove_mod(vodka_dir: &str, id: &str) -> Result<String> {
    let mut mods = load_mods()?;
    let pos = mods
        .iter()
        .position(|m| m.id == id)
        .ok_or_else(|| anyhow!("모드를 찾을 수 없습니다: {id}"))?;

    let removed = mods.remove(pos);
    remove_files_safely(Path::new(vodka_dir), &removed.installed_files);
    save_mods(&mods)?;
    Ok(removed.name)
}

pub const EMBEDDED_MENYOO_KO_JSON: &str = include_str!("../assets/menyoo_ko.json");

/// Read Menyoo DX12 `language` strictly from sections honored by upstream (`[ui]`, `[settings]`, or root).
pub fn read_menyoo_ini_language(ini_path: &Path) -> Option<String> {
    let content = fs::read_to_string(ini_path).ok()?;
    let mut section = String::new();
    let mut from_ui: Option<String> = None;
    let mut from_other: Option<String> = None;
    for line in content.trim_start_matches('\u{feff}').lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with([';', '#']) {
            continue;
        }
        if t.starts_with('[') && t.ends_with(']') {
            section = t[1..t.len() - 1].trim().to_ascii_lowercase();
            continue;
        }
        if let Some((k, v)) = t.split_once('=') {
            if k.trim().eq_ignore_ascii_case("language") {
                let val = v.split([';', '#']).next().unwrap_or("").trim();
                if val.is_empty() {
                    continue;
                }
                if section == "ui" {
                    from_ui = Some(val.to_string());
                } else if section.is_empty() || section == "settings" {
                    from_other = Some(val.to_string());
                }
            }
        }
    }
    from_ui.or(from_other)
}

/// Write `language = <lang>` cleanly under `[ui]` (removing stale `language = ...` lines in other sections).
pub fn set_menyoo_ini_language(ini_path: &Path, lang: &str) -> Result<()> {
    let existing = fs::read_to_string(ini_path).unwrap_or_default();
    let clean = existing.trim_start_matches('\u{feff}');
    let line_ending = if clean.contains("\r\n") { "\r\n" } else { "\n" };

    let mut lines: Vec<String> = Vec::new();
    for line in clean.lines() {
        let t = line.trim();
        if !t.is_empty() && !t.starts_with([';', '#']) && !t.starts_with('[') {
            if let Some((k, _)) = t.split_once('=') {
                if k.trim().eq_ignore_ascii_case("language") {
                    continue;
                }
            }
        }
        lines.push(line.to_string());
    }

    if let Some(ui_idx) = lines
        .iter()
        .position(|l| l.trim().eq_ignore_ascii_case("[ui]"))
    {
        lines.insert(ui_idx + 1, format!("language = {lang}"));
    } else {
        if !lines.is_empty() && !lines.last().is_none_or(|l| l.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.push("[ui]".to_string());
        lines.push(format!("language = {lang}"));
    }

    if let Some(parent) = ini_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let out = lines.join(line_ending) + line_ending;
    fs::write(ini_path, out)
        .with_context(|| format!("menyooConfig.ini 저장 실패: {}", ini_path.display()))?;
    Ok(())
}

pub fn ensure_menyoo_korean(vodka_dir: &Path, packages_dir: Option<&Path>) -> Result<bool> {
    let mut changed = false;

    let menyoo_dir = vodka_dir.join("menyooStuff");
    let lang_dest = menyoo_dir.join("languages").join("ko-KR.json");
    let needs_lang = !lang_dest.is_file()
        || fs::metadata(&lang_dest).map(|m| m.len() == 0).unwrap_or(true);

    if needs_lang {
        if let Some(parent) = lang_dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let copied_from_pkg = if let Some(pkg) = packages_dir {
            let lang_src = pkg
                .join("menyoo")
                .join("menyooStuff")
                .join("languages")
                .join("ko-KR.json");
            if lang_src.is_file() {
                fs::copy(&lang_src, &lang_dest).with_context(|| {
                    format!(
                        "ko-KR.json 복구 실패: {} -> {}",
                        lang_src.display(),
                        lang_dest.display()
                    )
                })?;
                true
            } else {
                false
            }
        } else {
            false
        };
        if !copied_from_pkg {
            fs::write(&lang_dest, EMBEDDED_MENYOO_KO_JSON.as_bytes()).with_context(|| {
                format!("내장 ko-KR.json 기록 실패: {}", lang_dest.display())
            })?;
        }
        changed = true;
    }

    let ini_path = menyoo_dir.join("menyooConfig.ini");
    let cur_lang = read_menyoo_ini_language(&ini_path);
    if cur_lang.as_deref() != Some("ko-KR") {
        set_menyoo_ini_language(&ini_path, "ko-KR")?;
        changed = true;
    }

    Ok(changed)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedMod {
    pub name: String,
    pub rel_path: String,
    pub kind: String,
    pub size_bytes: u64,
    pub enabled: bool,
}

pub fn scan_existing_mods(vodka_dir: &str) -> Result<Vec<DetectedMod>> {
    let root = Path::new(vodka_dir.trim());
    if !root.is_dir() {
        return Ok(Vec::new());
    }

    let managed = load_mods().unwrap_or_default();
    let mut tracked: HashSet<String> = HashSet::new();
    for m in &managed {
        for f in &m.installed_files {
            tracked.insert(f.replace('\\', "/").to_ascii_lowercase());
        }
    }

    let mut found = Vec::new();
    let scan_targets: &[(&str, &str)] = &[
        ("OptiScaler/plugins", "OptiScaler 플러그인"),
        ("menyooStuff/scripts", "Menyoo 스크립트"),
        ("mods", "mods 폴더"),
    ];

    for (sub, kind) in scan_targets {
        let dir = root.join(sub);
        if !dir.is_dir() {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let file_name = entry.file_name().to_string_lossy().to_string();
            let lower_name = file_name.to_ascii_lowercase();
            // Skip core files, built-in Menyoo sample scripts, readmes, logs
            if lower_name == "mfgunlocker.asi"
                || lower_name == "mfgunlocker.asi.disabled"
                || lower_name == "chaos_party.ms"
                || lower_name == "chaos_party.ms.disabled"
                || lower_name == "demo_stunt_boost.ms"
                || lower_name == "demo_stunt_boost.ms.disabled"
                || lower_name == "god_cruise.ms"
                || lower_name == "god_cruise.ms.disabled"
                || lower_name == "quick_setup.ms"
                || lower_name == "quick_setup.ms.disabled"
                || lower_name == "readme.txt"
                || lower_name.ends_with(".log")
            {
                continue;
            }
            let rel = format!("{sub}/{file_name}");
            let rel_norm = rel.to_ascii_lowercase();
            if tracked.contains(&rel_norm) {
                continue;
            }
            let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
            let enabled = !lower_name.ends_with(".disabled");
            found.push(DetectedMod {
                name: file_name,
                rel_path: rel,
                kind: kind.to_string(),
                size_bytes,
                enabled,
            });
        }
    }

    found.sort_by(|a, b| a.kind.cmp(&b.kind).then(a.name.cmp(&b.name)));
    Ok(found)
}

pub fn toggle_detected_mod(vodka_dir: &str, rel_path: &str, enable: bool) -> Result<String> {
    let rel = Path::new(rel_path.trim());
    if rel.is_absolute()
        || rel.components().any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::Prefix(_)))
    {
        bail!("허용되지 않는 모드 경로입니다: {rel_path}");
    }
    let root = Path::new(vodka_dir.trim());
    let canon_root = root.canonicalize().with_context(|| format!("VODKA 폴더 확인 실패: {}", root.display()))?;
    let src = root.join(rel);
    if !src.is_file() {
        bail!("대상 파일을 찾을 수 없습니다: {rel_path}");
    }
    let canon_src = src.canonicalize().with_context(|| format!("대상 경로 확인 실패: {rel_path}"))?;
    if !canon_src.starts_with(&canon_root) {
        bail!("VODKA 폴더 외부 경로는 변경할 수 없습니다: {rel_path}");
    }
    let rel_str = rel_path.trim();
    let dst = if enable {
        let s = rel_str.trim_end_matches(".disabled");
        root.join(s)
    } else if !rel_str.ends_with(".disabled") {
        root.join(format!("{rel_str}.disabled"))
    } else {
        src.clone()
    };
    if let Some(parent) = dst.parent() {
        if let Ok(canon_parent) = parent.canonicalize() {
            if !canon_parent.starts_with(&canon_root) {
                bail!("대상 경로가 VODKA 폴더 외부입니다: {rel_path}");
            }
        }
    }
    if src != dst {
        fs::rename(&src, &dst).with_context(|| format!("상태 변경 실패: {rel_path}"))?;
    }
    Ok(normalize_rel_path(dst.strip_prefix(root).unwrap_or(&dst)))
}

pub fn open_url(url: &str) -> Result<()> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        bail!("http:// 또는 https:// URL만 열 수 있습니다.");
    }
    if trimmed.chars().any(|c| c.is_control() || c == '"') {
        bail!("허용되지 않는 문자가 URL에 포함되어 있습니다.");
    }

    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        Command::new("cmd")
            .args(["/C", "start", "", trimmed])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .with_context(|| format!("URL 열기 실패: {trimmed}"))?;
    }

    #[cfg(not(target_os = "windows"))]
    {
        #[cfg(target_os = "macos")]
        let opener = "open";
        #[cfg(not(target_os = "macos"))]
        let opener = "xdg-open";

        Command::new(opener)
            .arg(trimmed)
            .spawn()
            .with_context(|| format!("URL 열기 실패: {trimmed}"))?;
    }

    Ok(())
}
