// src-tauri/src/vodka_updater.rs
use anyhow::{anyhow, bail, Context, Result};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::{fs::{self, File}, io, path::{Component, Path, PathBuf}, time::Duration};
use tempfile::NamedTempFile;
use zip::ZipArchive;

const UA: &str = "SkkaLauncherWithVodka/1.0.0";
const APIS: &[(&str, &str)] = &[
    ("github", "https://api.github.com/repos/skuza-oss/vodka/releases"),
    ("gtahub", "https://git.gtahub.st/api/v1/repos/skuza/vodka/releases"),
];
const SKIP_TOP: &[&str] = &["dxgi.dll", "d3d12.dll", "optiscaler.ini", "optiscaler", "menyoostuff", "mods", "mfg"];

#[derive(Serialize, Default)]
pub struct VodkaUpdateInfo {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub release_name: String,
    pub download_url: Option<String>,
    pub asset_name: Option<String>,
    pub asset_size: Option<u64>,
    pub notes: String,
    pub can_rollback: bool,
    pub source: String,
    pub error: Option<String>,
}

#[derive(Deserialize)]
struct Release {
    #[serde(default)] tag_name: String,
    #[serde(default)] name: Option<String>,
    #[serde(default)] body: Option<String>,
    #[serde(default)] draft: bool,
    #[serde(default)] assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    #[serde(default)] name: String,
    #[serde(default)] browser_download_url: String,
    #[serde(default)] size: Option<u64>,
}

fn pick_windows_zip(assets: Vec<Asset>) -> Option<Asset> {
    let mut fallback = None;
    for a in assets {
        let low = a.name.to_ascii_lowercase();
        if low == "vodka-win64.zip" {
            return Some(a);
        }
        if fallback.is_none() && low.ends_with(".zip") {
            fallback = Some(a);
        }
    }
    fallback
}

fn http_client(secs: u64) -> Result<Client> {
    Ok(Client::builder().user_agent(UA).timeout(Duration::from_secs(secs)).build()?)
}

fn is_newer(current: &str, latest: &str) -> bool {
    let cur = current.trim().trim_start_matches(['v', 'V']);
    let lat = latest.trim().trim_start_matches(['v', 'V']);
    if cur.is_empty() || cur.eq_ignore_ascii_case("unknown") { return !lat.is_empty(); }
    let nums = |s: &str| -> Vec<u32> { s.split(|c: char| !c.is_ascii_digit()).filter_map(|p| p.parse().ok()).collect() };
    let (cv, lv) = (nums(cur), nums(lat));
    if !cv.is_empty() && !lv.is_empty() && cv != lv { lv > cv } else { !cur.eq_ignore_ascii_case(lat) }
}

pub fn check_vodka_update(vodka_dir: &Path, current_version: Option<&str>) -> VodkaUpdateInfo {
    let current = current_version.unwrap_or("").trim().to_string();
    let can_rollback = vodka_dir.join("vodka.exe.prev.bak").is_file();
    let mut errs = Vec::new();
    for &(src, url) in APIS {
        let res = http_client(20).and_then(|c| {
            let text = c.get(url).send()?.error_for_status()?.text()?;
            Ok(serde_json::from_str::<Vec<Release>>(&text)?)
        });
        match res {
            Ok(rels) => if let Some(rel) = rels.into_iter().find(|r| !r.draft) {
                let asset = pick_windows_zip(rel.assets);
                let latest = (!rel.tag_name.is_empty()).then_some(rel.tag_name.clone());
                let update_available = latest.as_deref().is_some_and(|l| is_newer(&current, l));
                let release_name = rel.name.filter(|s| !s.is_empty()).unwrap_or(rel.tag_name);
                return VodkaUpdateInfo {
                    current_version: current, latest_version: latest, update_available, release_name,
                    download_url: asset.as_ref().map(|a| a.browser_download_url.clone()),
                    asset_name: asset.as_ref().map(|a| a.name.clone()),
                    asset_size: asset.and_then(|a| a.size),
                    notes: rel.body.unwrap_or_default(), can_rollback, source: src.into(), error: None,
                };
            } else { errs.push(format!("{src}: no releases")); },
            Err(e) => errs.push(format!("{src}: {e}")),
        }
    }
    VodkaUpdateInfo { current_version: current, can_rollback, error: Some(errs.join(" | ")), ..Default::default() }
}

fn single_wrapper(archive: &mut ZipArchive<File>) -> Option<PathBuf> {
    let mut top: Option<PathBuf> = None;
    for i in 0..archive.len() {
        let e = archive.by_index(i).ok()?;
        let rel = e.enclosed_name()?;
        let mut comps = rel.components().filter_map(|c| match c { Component::Normal(s) => Some(s), _ => None });
        let first = PathBuf::from(comps.next()?);
        if comps.next().is_none() && !e.is_dir() { return None; }
        match &top {
            None => top = Some(first),
            Some(prev) if prev != &first => return None,
            _ => {}
        }
    }
    top
}

fn validate_download_url(url: &str) -> Result<()> {
    let trimmed = url.trim();
    let Some(rest) = trimmed.strip_prefix("https://") else {
        bail!("허용되지 않는 업데이트 URL 형식입니다 (HTTPS 필요): {trimmed}");
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase();
    let allowed = [
        "github.com",
        "api.github.com",
        "objects.githubusercontent.com",
        "release-assets.githubusercontent.com",
        "codeload.github.com",
        "git.gtahub.st",
    ];
    if !allowed.iter().any(|d| host == *d || host.ends_with(&format!(".{d}"))) {
        bail!("신뢰되지 않는 업데이트 도메인입니다: {host}");
    }
    Ok(())
}

pub fn install_vodka_update(vodka_dir: &Path, download_url: &str) -> Result<String> {
    if crate::mod_updater::is_game_or_vodka_running() {
        bail!("게임 또는 VODKA 실행 중에는 업데이트할 수 없습니다. 종료한 뒤 다시 시도해 주세요.");
    }
    validate_download_url(download_url)?;
    fs::create_dir_all(vodka_dir).context("vodka_dir 생성 실패")?;
    let mut resp = http_client(120)?.get(download_url).send()?.error_for_status()?;
    let mut tmp = NamedTempFile::new().context("임시 파일 생성 실패")?;
    io::copy(&mut resp, &mut tmp).context("업데이트 패키지 다운로드 실패")?;
    let mut archive = ZipArchive::new(tmp.reopen()?).context("ZIP 열기 실패")?;
    let exe = vodka_dir.join("vodka.exe");
    if exe.is_file() { fs::copy(&exe, vodka_dir.join("vodka.exe.prev.bak")).context("vodka.exe 백업 실패")?; }
    let wrapper = single_wrapper(&mut archive);
    let mut count = 0usize;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let Some(raw) = entry.enclosed_name() else { continue };
        let rel = wrapper.as_ref().and_then(|w| raw.strip_prefix(w).ok()).unwrap_or(&raw);
        let Some(first) = rel.components().next().and_then(|c| c.as_os_str().to_str()) else { continue };
        if SKIP_TOP.iter().any(|s| first.eq_ignore_ascii_case(s)) { continue; }
        let dest = vodka_dir.join(rel);
        if entry.is_dir() { fs::create_dir_all(&dest)?; continue; }
        if let Some(p) = dest.parent() { fs::create_dir_all(p)?; }
        let mut out = File::create(&dest).with_context(|| format!("쓰기 실패: {}", dest.display()))?;
        io::copy(&mut entry, &mut out)?;
        count += 1;
    }
    if count == 0 { bail!("적용할 파일이 아카이브에 없습니다."); }
    // Evail의 구버전 백업(vodka.exe.original)이 남아 있으면 추후 제거 시 구버전으로 롤백되는 문제 방지
    let stale_orig = vodka_dir.join("vodka.exe.original");
    if stale_orig.is_file() {
        let _ = fs::remove_file(&stale_orig);
    }
    Ok(format!("VODKA 업데이트 완료 ({count}개 파일 적용)"))
}

pub fn rollback_vodka(vodka_dir: &Path) -> Result<String> {
    if crate::mod_updater::is_game_or_vodka_running() {
        bail!("게임 또는 VODKA 실행 중에는 롤백할 수 없습니다. 종료한 뒤 다시 시도해 주세요.");
    }
    let bak = vodka_dir.join("vodka.exe.prev.bak");
    if !bak.is_file() { return Err(anyhow!("롤백 백업(vodka.exe.prev.bak)이 없습니다.")); }
    fs::copy(&bak, vodka_dir.join("vodka.exe")).context("vodka.exe 롤백 실패")?;
    Ok("vodka.exe 롤백 완료".into())
}

#[derive(Debug, Clone, Serialize)]
pub struct VodkaReleaseItem {
    pub tag: String,
    pub name: String,
    pub published_at: String,
    pub download_url: String,
    pub asset_name: String,
    pub asset_size: Option<u64>,
    pub is_current: bool,
}

#[derive(Deserialize)]
struct ReleaseListEntry {
    #[serde(default)]
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<Asset>,
}

pub fn list_vodka_releases(current_version: Option<&str>) -> Result<Vec<VodkaReleaseItem>> {
    let client = http_client(25)?;
    let norm_cur = current_version
        .map(|v| v.trim().trim_start_matches(['v', 'V']).to_ascii_lowercase())
        .filter(|v| !v.is_empty());

    let mut errs = Vec::new();
    for &(src, api_url) in APIS {
        let url = format!("{api_url}?per_page=30");
        let resp = match client
            .get(&url)
            .header("Accept", "application/vnd.github+json")
            .send()
            .and_then(|r| r.error_for_status())
        {
            Ok(r) => r,
            Err(e) => {
                errs.push(format!("{src}: {e}"));
                continue;
            }
        };
        let text = match resp.text() {
            Ok(t) => t,
            Err(e) => {
                errs.push(format!("{src}: {e}"));
                continue;
            }
        };
        let list: Vec<ReleaseListEntry> = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(e) => {
                errs.push(format!("{src}: {e}"));
                continue;
            }
        };

        let mut items = Vec::new();
        for rel in list.into_iter().filter(|r| !r.draft) {
            let Some(zip_asset) = pick_windows_zip(rel.assets)
            else {
                continue;
            };
            let tag = rel.tag_name.trim().to_string();
            let norm_tag = tag.trim_start_matches(['v', 'V']).to_ascii_lowercase();
            let is_current = norm_cur.as_deref().is_some_and(|c| c == norm_tag);
            let name = rel
                .name
                .map(|n| n.trim().to_string())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| tag.clone());

            items.push(VodkaReleaseItem {
                tag,
                name,
                published_at: rel.published_at.unwrap_or_default(),
                download_url: zip_asset.browser_download_url,
                asset_name: zip_asset.name,
                asset_size: zip_asset.size,
                is_current,
            });
            if items.len() >= 12 {
                break;
            }
        }
        return Ok(items);
    }

    bail!("VODKA 릴리스 목록 조회 실패: {}", errs.join(" | "))
}

