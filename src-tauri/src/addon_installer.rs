// src-tauri/src/addon_installer.rs
// 로컬 packages 폴더 없이도 GitHub 공식 릴리스에서 Menyoo DX12 / OptiScaler / MFG Unlocker 자동 다운로드 및 설치
use anyhow::{anyhow, Context, Result};
use reqwest::blocking::Client;
use serde::Deserialize;
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufReader, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use tempfile::{Builder as TempBuilder, TempDir, TempPath};
use zip::ZipArchive;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const USER_AGENT: &str = "SkkaLauncherWithVodka/1.0.0";
const REQUEST_TIMEOUT_SECS: u64 = 120;

pub struct AddonInstallOutcome {
    pub copied_files: usize,
    pub preserved: Vec<String>,
    pub source: String,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    #[serde(default)]
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

pub fn install_addon_online(vodka_dir: &Path, id: &str) -> Result<AddonInstallOutcome> {
    if crate::mod_updater::is_game_or_vodka_running() {
        return Err(anyhow!("게임 또는 VODKA 실행 중에는 애드온을 설치/업데이트할 수 없어요. 먼저 종료해 주세요."));
    }
    fs::create_dir_all(vodka_dir)
        .with_context(|| format!("대상 폴더 생성 실패: {}", vodka_dir.display()))?;

    let client = build_client()?;

    match id.trim().to_ascii_lowercase().as_str() {
        "menyoo" => install_menyoo(&client, vodka_dir),
        "optiscaler" => install_optiscaler(&client, vodka_dir),
        "mfg" => install_mfg(&client, vodka_dir),
        other => Err(anyhow!("지원하지 않는 온라인 애드온 ID: {other}")),
    }
}

fn build_client() -> Result<Client> {
    Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(REQUEST_TIMEOUT_SECS))
        .build()
        .context("HTTP 클라이언트 초기화 실패")
}

fn fetch_release(client: &Client, url: &str) -> Result<GithubRelease> {
    let resp = client
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .with_context(|| format!("GitHub API 요청 실패: {url}"))?
        .error_for_status()
        .with_context(|| format!("GitHub API HTTP 오류: {url}"))?;

    let text = resp
        .text()
        .with_context(|| format!("릴리스 응답 본문 읽기 실패: {url}"))?;
    serde_json::from_str::<GithubRelease>(&text)
        .with_context(|| format!("릴리스 JSON 파싱 실패: {url}"))
}

fn fetch_releases(client: &Client, url: &str) -> Result<Vec<GithubRelease>> {
    let resp = client
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .with_context(|| format!("GitHub API 요청 실패: {url}"))?
        .error_for_status()
        .with_context(|| format!("GitHub API HTTP 오류: {url}"))?;

    let text = resp
        .text()
        .with_context(|| format!("릴리스 목록 응답 읽기 실패: {url}"))?;
    serde_json::from_str::<Vec<GithubRelease>>(&text)
        .with_context(|| format!("릴리스 목록 JSON 파싱 실패: {url}"))
}

fn download_to_temp(client: &Client, url: &str) -> Result<TempPath> {
    download_to_temp_with_suffix(client, url, ".zip")
}

fn download_to_temp_with_suffix(client: &Client, url: &str, suffix: &str) -> Result<TempPath> {
    let mut resp = client
        .get(url)
        .send()
        .with_context(|| format!("다운로드 실패: {url}"))?
        .error_for_status()
        .with_context(|| format!("다운로드 HTTP 오류: {url}"))?;

    let mut tmp = TempBuilder::new()
        .prefix("slvk_")
        .suffix(suffix)
        .tempfile()
        .context("임시 다운로드 파일 생성 실패")?;
    io::copy(&mut resp, &mut tmp).with_context(|| format!("다운로드 저장 실패: {url}"))?;
    tmp.flush().context("임시 파일 플러시 실패")?;

    // 외부 압축 해제 도구(7z.exe, bz.exe, tar.exe)가 파일 잠금 없이 읽을 수 있도록 핸들을 닫음
    Ok(tmp.into_temp_path())
}

fn extract_zip_to_dir(archive_path: &Path, dest_dir: &Path) -> Result<()> {
    let file = File::open(archive_path)
        .with_context(|| format!("ZIP 파일 열기 실패: {}", archive_path.display()))?;
    let mut archive = ZipArchive::new(BufReader::new(file))
        .with_context(|| format!("유효하지 않은 ZIP 파일: {}", archive_path.display()))?;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .with_context(|| format!("ZIP 항목 #{i} 읽기 실패"))?;

        let Some(enclosed) = entry.enclosed_name() else {
            continue;
        };
        if enclosed.as_os_str().is_empty() {
            continue;
        }

        let out_path = dest_dir.join(&enclosed);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut outfile = File::create(&out_path)
                .with_context(|| format!("압축 해제 파일 생성 실패: {}", out_path.display()))?;
            io::copy(&mut entry, &mut outfile)?;
        }
    }

    Ok(())
}

#[cfg(target_os = "windows")]
fn query_7zip_registry_paths() -> Vec<PathBuf> {
    const REG_KEYS: &[&str] = &[
        r"HKLM\SOFTWARE\7-Zip",
        r"HKLM\SOFTWARE\WOW6432Node\7-Zip",
        r"HKCU\SOFTWARE\7-Zip",
    ];
    const REG_VALUES: &[&str] = &["Path", "Path64"];

    let mut found = Vec::new();
    for key in REG_KEYS {
        for val in REG_VALUES {
            let Ok(output) = Command::new("reg.exe")
                .args(["query", key, "/v", val])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
            else {
                continue;
            };
            if !output.status.success() {
                continue;
            }
            let stdout = String::from_utf8_lossy(&output.stdout);
            for line in stdout.lines() {
                if let Some((_, rest)) = line.trim().split_once("REG_SZ") {
                    let dir = rest.trim().trim_end_matches(['\\', '/']);
                    if !dir.is_empty() {
                        let base = PathBuf::from(dir);
                        found.push(base.join("7z.exe"));
                        found.push(base.join("7za.exe"));
                    }
                }
            }
        }
    }
    found
}

fn push_unique_bin(candidates: &mut Vec<PathBuf>, path: PathBuf, check_exists: bool) {
    if check_exists && !path.is_file() {
        return;
    }
    if !candidates.iter().any(|existing| existing == &path) {
        candidates.push(path);
    }
}

pub(crate) fn extract_7z_to_dir(archive_path: &Path, dest_dir: &Path) -> Result<()> {
    fs::create_dir_all(dest_dir)
        .with_context(|| format!("압축 해제 폴더 생성 실패: {}", dest_dir.display()))?;

    // 0. Pure-Rust 7z decompression (requires zero external tools like 7-Zip/Bandizip)
    if sevenz_rust::decompress_file(archive_path, dest_dir).is_ok() {
        return Ok(());
    }

    let mut attempted: Vec<String> = Vec::new();
    let mut last_err = String::new();

    // 1. 7-Zip (7z.exe / 7za.exe): 표준 설치 경로 -> 레지스트리(커스텀 경로) -> PATH 순 탐색
    let mut seven_zip_bins: Vec<PathBuf> = Vec::new();
    if let Ok(pf) = std::env::var("ProgramFiles") {
        push_unique_bin(&mut seven_zip_bins, PathBuf::from(&pf).join(r"7-Zip\7z.exe"), true);
        push_unique_bin(&mut seven_zip_bins, PathBuf::from(&pf).join(r"7-Zip\7za.exe"), true);
    }
    if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
        push_unique_bin(&mut seven_zip_bins, PathBuf::from(&pf86).join(r"7-Zip\7z.exe"), true);
        push_unique_bin(&mut seven_zip_bins, PathBuf::from(&pf86).join(r"7-Zip\7za.exe"), true);
    }
    push_unique_bin(&mut seven_zip_bins, PathBuf::from(r"C:\Program Files\7-Zip\7z.exe"), true);
    push_unique_bin(&mut seven_zip_bins, PathBuf::from(r"C:\Program Files (x86)\7-Zip\7z.exe"), true);
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        push_unique_bin(&mut seven_zip_bins, PathBuf::from(local_app).join(r"Programs\7-Zip\7z.exe"), true);
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        push_unique_bin(&mut seven_zip_bins, PathBuf::from(profile).join(r"scoop\apps\7zip\current\7z.exe"), true);
    }
    push_unique_bin(&mut seven_zip_bins, PathBuf::from(r"C:\ProgramData\chocolatey\tools\7z.exe"), true);
    #[cfg(target_os = "windows")]
    for reg_path in query_7zip_registry_paths() {
        push_unique_bin(&mut seven_zip_bins, reg_path, true);
    }
    push_unique_bin(&mut seven_zip_bins, PathBuf::from("7z.exe"), false);
    push_unique_bin(&mut seven_zip_bins, PathBuf::from("7za.exe"), false);

    let mut out_arg_7z = OsString::from("-o");
    out_arg_7z.push(dest_dir.as_os_str());

    for bin in &seven_zip_bins {
        let mut cmd = Command::new(bin);
        cmd.arg("x").arg(archive_path).arg(&out_arg_7z).arg("-y");
        #[cfg(target_os = "windows")]
        cmd.creation_flags(CREATE_NO_WINDOW);
        match cmd.output() {
            Ok(out) if out.status.success() => return Ok(()),
            Ok(out) => {
                attempted.push(bin.display().to_string());
                let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
                if !msg.is_empty() {
                    last_err = msg;
                }
            }
            Err(_) => {}
        }
    }

    // 2. 반디집 CLI (bz.exe) fallback
    let mut bz_bins: Vec<PathBuf> = Vec::new();
    if let Ok(pf) = std::env::var("ProgramFiles") {
        push_unique_bin(&mut bz_bins, PathBuf::from(pf).join(r"Bandizip\bz.exe"), true);
    }
    if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
        push_unique_bin(&mut bz_bins, PathBuf::from(pf86).join(r"Bandizip\bz.exe"), true);
    }
    push_unique_bin(&mut bz_bins, PathBuf::from("bz.exe"), false);

    let mut out_arg_bz = OsString::from("-o:");
    out_arg_bz.push(dest_dir.as_os_str());

    for bin in &bz_bins {
        let mut cmd = Command::new(bin);
        cmd.arg("x").arg("-y").arg(&out_arg_bz).arg(archive_path);
        #[cfg(target_os = "windows")]
        cmd.creation_flags(CREATE_NO_WINDOW);
        match cmd.output() {
            Ok(out) if out.status.success() => return Ok(()),
            Ok(out) => {
                attempted.push(bin.display().to_string());
                let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
                if !msg.is_empty() {
                    last_err = msg;
                }
            }
            Err(_) => {}
        }
    }

    // 3. Windows 내장 tar.exe fallback
    let mut tar_bins: Vec<PathBuf> = Vec::new();
    push_unique_bin(&mut tar_bins, PathBuf::from(r"C:\Windows\System32\tar.exe"), true);
    push_unique_bin(&mut tar_bins, PathBuf::from("tar.exe"), false);

    for bin in &tar_bins {
        let mut cmd = Command::new(bin);
        cmd.arg("-xf").arg(archive_path).arg("-C").arg(dest_dir);
        #[cfg(target_os = "windows")]
        cmd.creation_flags(CREATE_NO_WINDOW);
        match cmd.output() {
            Ok(out) if out.status.success() => return Ok(()),
            Ok(out) => {
                attempted.push(bin.display().to_string());
                let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
                if !msg.is_empty() {
                    last_err = msg;
                }
            }
            Err(_) => {}
        }
    }

    let tried = if attempted.is_empty() {
        "설치된 7-Zip / 반디집 / tar.exe를 찾지 못함".to_string()
    } else {
        attempted.join(", ")
    };
    let detail = if last_err.is_empty() {
        String::new()
    } else {
        format!(" | 상세: {last_err}")
    };
    Err(anyhow!(
        "7z 압축 해제 실패 (시도: {tried}{detail}). 7-Zip 또는 반디집 설치 후 다시 시도해 주세요."
    ))
}

fn resolve_content_root(extracted_dir: &Path) -> Result<PathBuf> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(extracted_dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str == "__MACOSX" || name_str == ".DS_Store" {
            continue;
        }
        entries.push(entry.path());
    }

    if entries.len() == 1 && entries[0].is_dir() {
        Ok(entries.remove(0))
    } else {
        Ok(extracted_dir.to_path_buf())
    }
}

fn normalize_rel_key(rel: &Path) -> String {
    rel.components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().to_ascii_lowercase()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn display_rel_path(rel: &Path) -> String {
    rel.components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn copy_tree_preserving(
    src_root: &Path,
    dst_root: &Path,
    preserve_rel_paths: &[&str],
    preserved_out: &mut Vec<String>,
) -> Result<usize> {
    let preserve_keys: HashSet<String> = preserve_rel_paths
        .iter()
        .map(|p| p.replace('\\', "/").to_ascii_lowercase())
        .collect();

    let mut copied = 0usize;
    let mut stack = vec![src_root.to_path_buf()];

    while let Some(current_src) = stack.pop() {
        for entry in fs::read_dir(&current_src)
            .with_context(|| format!("폴더 읽기 실패: {}", current_src.display()))?
        {
            let entry = entry?;
            let src_path = entry.path();
            let rel_path = src_path
                .strip_prefix(src_root)
                .context("상대 경로 계산 실패")?;

            let file_type = entry.file_type()?;
            if file_type.is_dir() {
                fs::create_dir_all(dst_root.join(rel_path))?;
                stack.push(src_path);
            } else if file_type.is_file() {
                let dst_path = dst_root.join(rel_path);
                let norm_key = normalize_rel_key(rel_path);

                if preserve_keys.contains(&norm_key) && dst_path.exists() {
                    let display = display_rel_path(rel_path);
                    if !preserved_out.contains(&display) {
                        preserved_out.push(display);
                    }
                    continue;
                }

                if let Some(parent) = dst_path.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::copy(&src_path, &dst_path).with_context(|| {
                    format!(
                        "파일 복사 실패: {} -> {}",
                        src_path.display(),
                        dst_path.display()
                    )
                })?;
                copied += 1;
            }
        }
    }

    Ok(copied)
}

fn pick_menyoo_asset(release: &GithubRelease) -> Option<&GithubAsset> {
    let zips: Vec<&GithubAsset> = release
        .assets
        .iter()
        .filter(|a| a.name.to_ascii_lowercase().ends_with(".zip"))
        .collect();

    zips.iter()
        .copied()
        .find(|a| {
            let lower = a.name.to_ascii_lowercase();
            lower.contains("windows") || lower.contains("x64")
        })
        .or_else(|| zips.into_iter().next())
}

fn install_menyoo(client: &Client, vodka_dir: &Path) -> Result<AddonInstallOutcome> {
    let latest_url = "https://api.github.com/repos/joeplenty/menyoo-dx12/releases/latest";
    let list_url = "https://api.github.com/repos/joeplenty/menyoo-dx12/releases";

    let mut chosen: Option<(String, GithubAsset)> = None;

    if let Ok(rel) = fetch_release(client, latest_url) {
        if !rel.draft {
            if let Some(asset) = pick_menyoo_asset(&rel) {
                chosen = Some((
                    rel.tag_name.clone(),
                    GithubAsset {
                        name: asset.name.clone(),
                        browser_download_url: asset.browser_download_url.clone(),
                    },
                ));
            }
        }
    }

    if chosen.is_none() {
        let releases = fetch_releases(client, list_url)?;
        for rel in releases.into_iter().filter(|r| !r.draft) {
            if let Some(asset) = pick_menyoo_asset(&rel) {
                chosen = Some((
                    rel.tag_name.clone(),
                    GithubAsset {
                        name: asset.name.clone(),
                        browser_download_url: asset.browser_download_url.clone(),
                    },
                ));
                break;
            }
        }
    }

    let (tag, asset) =
        chosen.ok_or_else(|| anyhow!("GitHub에서 Menyoo DX12 .zip 릴리스를 찾지 못했어요."))?;

    let tmp_zip = download_to_temp(client, &asset.browser_download_url)?;
    let extract_dir = TempDir::new().context("임시 압축 해제 폴더 생성 실패")?;
    extract_zip_to_dir(tmp_zip.as_ref(), extract_dir.path())?;

    let content_root = resolve_content_root(extract_dir.path())?;
    let mut preserved = Vec::new();
    let copied_files = copy_tree_preserving(
        &content_root,
        vodka_dir,
        &[
            "menyooConfig.ini",
            "menyooStuff/menyooConfig.ini",
            "menyooStuff/languages/ko-KR.json",
        ],
        &mut preserved,
    )?;

    let disabled_dxgi = vodka_dir.join("dxgi.dll.disabled");
    if disabled_dxgi.exists() {
        let _ = fs::remove_file(&disabled_dxgi);
    }

    let source = if tag.is_empty() {
        format!("GitHub ({})", asset.name)
    } else {
        format!("GitHub {tag}")
    };

    Ok(AddonInstallOutcome {
        copied_files,
        preserved,
        source,
    })
}

fn pick_optiscaler_asset(release: &GithubRelease) -> Option<(&GithubAsset, bool)> {
    if let Some(zip_asset) = release
        .assets
        .iter()
        .find(|a| a.name.to_ascii_lowercase().ends_with(".zip"))
    {
        return Some((zip_asset, true));
    }

    if let Some(seven_z_asset) = release
        .assets
        .iter()
        .find(|a| a.name.to_ascii_lowercase().ends_with(".7z"))
    {
        return Some((seven_z_asset, false));
    }

    None
}

fn install_optiscaler(client: &Client, vodka_dir: &Path) -> Result<AddonInstallOutcome> {
    // MFG-Unlocker v1.7.3은 OptiScaler 0.9.x(0.9.5 포함)를 지원하지 않으므로
    // 공식 v10 nightly(nightly-20261122 이상) 저장소에서 최신 빌드를 내려받음
    let list_url = "https://api.github.com/repos/optiscaler/OptiScaler-nightly/releases?per_page=10";
    let releases = fetch_releases(client, list_url)?;

    let pick_from = |require_v10: bool| {
        releases
            .iter()
            .filter(|r| !r.draft)
            .find_map(|r| {
                pick_optiscaler_asset(r).and_then(|(a, is_zip)| {
                    let name_lower = a.name.to_ascii_lowercase();
                    let tag_lower = r.tag_name.to_ascii_lowercase();
                    let is_legacy = name_lower.contains("0.9") || tag_lower.contains("0.9");
                    let is_v10 = name_lower.contains("v10") || tag_lower.contains("v10");
                    if !is_legacy && (!require_v10 || is_v10) {
                        Some((
                            r.tag_name.clone(),
                            GithubAsset {
                                name: a.name.clone(),
                                browser_download_url: a.browser_download_url.clone(),
                            },
                            is_zip,
                        ))
                    } else {
                        None
                    }
                })
            })
    };

    let (tag, asset, is_zip) = pick_from(true)
        .or_else(|| pick_from(false))
        .ok_or_else(|| anyhow!("GitHub에서 OptiScaler v10 nightly 릴리스를 찾지 못했어요."))?;

    let tmp_archive = download_to_temp_with_suffix(
        client,
        &asset.browser_download_url,
        if is_zip { ".zip" } else { ".7z" },
    )?;
    let extract_dir = TempDir::new().context("임시 압축 해제 폴더 생성 실패")?;

    if is_zip {
        extract_zip_to_dir(tmp_archive.as_ref(), extract_dir.path())?;
    } else {
        extract_7z_to_dir(tmp_archive.as_ref(), extract_dir.path())?;
    }

    let content_root = resolve_content_root(extract_dir.path())?;
    let mut preserved = Vec::new();
    let copied_files =
        copy_tree_preserving(&content_root, vodka_dir, &["OptiScaler.ini"], &mut preserved)?;

    let d3d12_path = vodka_dir.join("d3d12.dll");
    let optiscaler_dll_path = vodka_dir.join("OptiScaler.dll");
    let opti_dll_path = vodka_dir.join("Opti.dll");
    let extracted_dll_path = if optiscaler_dll_path.exists() {
        Some(optiscaler_dll_path)
    } else if opti_dll_path.exists() {
        Some(opti_dll_path)
    } else {
        None
    };

    if let Some(src_dll) = extracted_dll_path {
        fs::copy(&src_dll, &d3d12_path).with_context(|| {
            format!(
                "{} -> d3d12.dll 덮어쓰기 실패: {}",
                src_dll
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("OptiScaler.dll"),
                d3d12_path.display()
            )
        })?;
        fs::remove_file(&src_dll)
            .with_context(|| format!("원본 DLL 정리 실패: {}", src_dll.display()))?;
    }

    let disabled_d3d12 = vodka_dir.join("d3d12.dll.disabled");
    if disabled_d3d12.exists() {
        let _ = fs::remove_file(&disabled_d3d12);
    }

    fs::create_dir_all(vodka_dir.join("OptiScaler").join("plugins"))
        .context("OptiScaler/plugins 폴더 생성 실패")?;

    let source = if tag.is_empty() {
        format!("GitHub v10 ({})", asset.name)
    } else {
        format!("GitHub v10 ({tag})")
    };

    Ok(AddonInstallOutcome {
        copied_files,
        preserved,
        source,
    })
}

fn collect_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let ft = entry.file_type()?;
        if ft.is_dir() {
            collect_files_recursive(&path, out)?;
        } else if ft.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

fn install_mfg(client: &Client, vodka_dir: &Path) -> Result<AddonInstallOutcome> {
    let latest_url = "https://api.github.com/repos/dashdogy/MFG-Unlocker/releases/latest";
    let fallback_url =
        "https://github.com/dashdogy/MFG-Unlocker/releases/download/v1.7.3/MFGUnlocker-v1.7.3.zip";

    let (download_url, source) = match fetch_release(client, latest_url) {
        Ok(rel) if !rel.draft => {
            if let Some(asset) = rel
                .assets
                .iter()
                .find(|a| a.name.to_ascii_lowercase().ends_with(".zip"))
            {
                let src = if rel.tag_name.is_empty() {
                    format!("GitHub ({})", asset.name)
                } else {
                    format!("GitHub {}", rel.tag_name)
                };
                (asset.browser_download_url.clone(), src)
            } else {
                (fallback_url.to_string(), "GitHub v1.7.3".to_string())
            }
        }
        _ => (fallback_url.to_string(), "GitHub v1.7.3".to_string()),
    };

    let tmp_zip = download_to_temp(client, &download_url)?;
    let extract_dir = TempDir::new().context("임시 압축 해제 폴더 생성 실패")?;
    extract_zip_to_dir(tmp_zip.as_ref(), extract_dir.path())?;

    let mfg_dir = vodka_dir.join("mfg");
    let plugins_dir = vodka_dir.join("OptiScaler").join("plugins");
    fs::create_dir_all(&mfg_dir)?;
    fs::create_dir_all(&plugins_dir)?;

    let mut extracted_files = Vec::new();
    collect_files_recursive(extract_dir.path(), &mut extracted_files)?;

    let mut copied_files = 0usize;
    let mut has_asi = false;

    for file_path in extracted_files {
        let Some(file_name_os) = file_path.file_name() else {
            continue;
        };
        let file_name = file_name_os.to_string_lossy();
        let lower = file_name.to_ascii_lowercase();

        if lower.ends_with(".dll") {
            let dest = mfg_dir.join(file_name_os);
            fs::copy(&file_path, &dest)
                .with_context(|| format!("DLL 복사 실패: {}", dest.display()))?;
            copied_files += 1;
        } else if lower.ends_with(".asi") {
            let dest = plugins_dir.join(file_name_os);
            fs::copy(&file_path, &dest)
                .with_context(|| format!("ASI 복사 실패: {}", dest.display()))?;
            copied_files += 1;
            has_asi = true;
        }
    }

    let mfg_dll_in_mfg = mfg_dir.join("MFGUnlocker.dll");
    let mfg_asi_in_plugins = plugins_dir.join("MFGUnlocker.asi");
    if !has_asi && mfg_dll_in_mfg.exists() {
        fs::copy(&mfg_dll_in_mfg, &mfg_asi_in_plugins).with_context(|| {
            format!(
                "MFGUnlocker.dll -> MFGUnlocker.asi 복사 실패: {}",
                mfg_asi_in_plugins.display()
            )
        })?;
        copied_files += 1;
    }

    let disabled_asi = plugins_dir.join("MFGUnlocker.asi.disabled");
    if disabled_asi.exists() {
        let _ = fs::remove_file(&disabled_asi);
    }

    Ok(AddonInstallOutcome {
        copied_files,
        preserved: Vec::new(),
        source,
    })
}
