// src-tauri/src/mod_updater.rs
// GitHub remote auto-updater + Local ZIP auto-detection & official-spec installer for 8 built-in mods
use anyhow::{bail, Context, Result};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use zip::ZipArchive;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use crate::mod_registry::{
    detect_vodka_version, find_lucia_exe, is_truekeys_hooked_in_game_dir, load_registry,
    now_unix, quarantine_duplicate_hook_copies, record_mod_install, resolve_game_dir,
    sync_vodka_bindings_for_truekeys,
};
use crate::vice_kor_sub;

const USER_AGENT: &str = "SkkaLauncherWithVodka/1.0.0";
const EMBEDDED_KEROSENE_KO_INI: &str = include_str!("../assets/kerosene_ko.ini");
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuiltinUpdateInfo {
    pub id: String,
    pub name: String,
    pub repo: String,
    pub current_version: Option<String>,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub release_url: Option<String>,
    pub asset_url: Option<String>,
    pub asset_name: Option<String>,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZipInspectResult {
    pub detected_id: String, // "vice_kor_sub" | "kerosene" | "truekeys" | "evail_speedometer" | "vise" | "menyoo" | "optiscaler" | "mfg" | "lucia" | "custom_asi" | "unknown"
    pub detected_name: String,
    pub version_hint: Option<String>,
    pub entry_count: usize,
    pub summary: String,
    pub warning: Option<String>,
    pub can_install: bool,
}

fn http_client() -> Result<Client> {
    Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(90))
        .build()
        .context("HTTP 클라이언트 생성 실패")
}

fn repo_for_mod(id: &str) -> Option<(&'static str, &'static str)> {
    match id {
        "menyoo" => Some(("Menyoo DX12", "joeplenty/menyoo-dx12")),
        "optiscaler" => Some(("OptiScaler", "optiscaler/OptiScaler-nightly")),
        "mfg" => Some(("MFG Unlocker", "dashdogy/MFG-Unlocker")),
        "kerosene" => Some(("Kerosene", "ACDevkit/Kerosene")),
        "truekeys" => Some(("TrueKeys", "FiveNine/truekeys")),
        "evail_speedometer" => Some(("Evail Speedometer", "evaildev/vodka-evail")),
        "vise" => Some(("VISE 런타임", "letilav0/VISE")),
        _ => None,
    }
}

fn match_asset_for_mod(id: &str, name: &str, vodka_ver: Option<&str>) -> bool {
    let l = name.to_ascii_lowercase();
    if id == "optiscaler" {
        return l.ends_with(".zip") || l.ends_with(".7z");
    }
    if !l.ends_with(".zip") {
        return false;
    }
    match id {
        "kerosene" => l.contains("larp") && !l.contains("victory") && !l.contains("darner"),
        "truekeys" => l.contains("windows"),
        "evail_speedometer" => {
            if let Some(vv) = vodka_ver {
                l.contains(&format!("vodka-v{vv}")) || l.contains(vv)
            } else {
                l.contains("vodka")
            }
        }
        "vise" => l.contains("runner-bundle") && l.contains("windows"),
        "mfg" => l.contains("mfg"),
        "menyoo" => true,
        _ => true,
    }
}

/// Check latest GitHub release for a single built-in mod.
pub fn check_builtin_mod_update(vodka_dir: &Path, id: &str) -> Result<BuiltinUpdateInfo> {
    let Some((name, repo)) = repo_for_mod(id) else {
        bail!("원격 저장소가 등록되지 않은 모드입니다: {id}");
    };
    let reg = load_registry(vodka_dir);
    let current = reg.mods.get(id).map(|r| r.version.clone());
    let vodka_ver = detect_vodka_version(vodka_dir);

    let client = http_client()?;
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send();

    let json: serde_json::Value = match resp {
        Ok(r) if r.status().is_success() => r
            .text()
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default(),
        _ => {
            // Fallback to /releases?per_page=1 for pre-release repos (e.g. OptiScaler-nightly / alpha)
            let list_url = format!("https://api.github.com/repos/{repo}/releases?per_page=1");
            let r2 = client
                .get(&list_url)
                .header("Accept", "application/vnd.github+json")
                .send()
                .with_context(|| format!("{repo} 릴리스 조회 실패"))?;
            let arr: Vec<serde_json::Value> = r2
                .text()
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default();
            arr.into_iter().next().unwrap_or_default()
        }
    };

    let latest_tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string());
    let release_url = json
        .get("html_url")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let mut matched_asset: Option<(String, String)> = None;
    if let Some(assets) = json.get("assets").and_then(|v| v.as_array()) {
        for a in assets {
            if let (Some(aname), Some(aurl)) = (
                a.get("name").and_then(|v| v.as_str()),
                a.get("browser_download_url").and_then(|v| v.as_str()),
            ) {
                if match_asset_for_mod(id, aname, vodka_ver.as_deref()) {
                    matched_asset = Some((aname.to_string(), aurl.to_string()));
                    break;
                }
            }
        }
    }

    let warning = if id == "evail_speedometer" && matched_asset.is_none() {
        Some(format!(
            "현재 VODKA v{}와 일치하는 Evail 릴리스 에셋이 아직 없습니다.",
            vodka_ver.as_deref().unwrap_or("?")
        ))
    } else {
        None
    };

    let update_available = match (&current, &latest_tag) {
        (Some(cur), Some(lat)) => {
            cur.trim_start_matches('v') != lat.trim_start_matches('v')
        }
        (None, Some(_)) => true,
        _ => false,
    };

    Ok(BuiltinUpdateInfo {
        id: id.to_string(),
        name: name.to_string(),
        repo: repo.to_string(),
        current_version: current,
        latest_version: latest_tag,
        update_available,
        release_url,
        asset_name: matched_asset.as_ref().map(|(n, _)| n.clone()),
        asset_url: matched_asset.map(|(_, u)| u),
        warning,
    })
}

/// Check updates for all built-in mods that have remote GitHub repositories.
pub fn check_all_builtin_updates(vodka_dir: &Path) -> Vec<BuiltinUpdateInfo> {
    let ids = [
        "menyoo",
        "optiscaler",
        "mfg",
        "kerosene",
        "truekeys",
        "evail_speedometer",
        "vise",
    ];
    let mut results = Vec::new();
    for id in ids {
        if let Ok(info) = check_builtin_mod_update(vodka_dir, id) {
            results.push(info);
        }
    }
    results
}

/// Inspect a local ZIP or 7z file and identify which built-in mod it belongs to.
pub fn inspect_mod_zip(vodka_dir: &Path, zip_path: &Path) -> Result<ZipInspectResult> {
    let zip_fname = zip_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string();
    let zip_fname_l = zip_fname.to_ascii_lowercase();
    let version_hint = extract_version_from_filename(&zip_fname);

    // Support .7z archives directly for OptiScaler & Lucia 회춘모드
    if zip_fname_l.ends_with(".7z") {
        if zip_fname_l.contains("optiscaler") {
            return Ok(ZipInspectResult {
                detected_id: "optiscaler".into(),
                detected_name: "OptiScaler (.7z)".into(),
                version_hint,
                entry_count: 1,
                summary: "OptiScaler 공식 아카이브 설치/업데이트 (OptiScaler.dll → d3d12.dll, 기존 OptiScaler.ini 보존)".into(),
                warning: None,
                can_install: true,
            });
        }
        if zip_fname_l.contains("whitehorse") || zip_fname_l.contains("lucia") || zip_fname.contains("회춘") {
            return Ok(ZipInspectResult {
                detected_id: "lucia".into(),
                detected_name: "루시아 외형모드 — Whitehorse (.7z)".into(),
                version_hint,
                entry_count: 1,
                summary: "tools/Whitehorse 폴더에 압축 해제 후 관리자 권한으로 전용 설치기 실행 연동".into(),
                warning: Some("루시아 회춘모드(구버전)와 호환되지 않으므로 먼저 삭제하세요. 원본 백업·관리자 권한·NTFS 8GB 여유 공간이 필요합니다.".into()),
                can_install: true,
            });
        }
        return Ok(ZipInspectResult {
            detected_id: "unknown".into(),
            detected_name: zip_fname,
            version_hint,
            entry_count: 0,
            summary: ".7z 아카이브는 현재 OptiScaler와 Lucia 회춘모드만 직접 설치를 지원합니다.".into(),
            warning: Some("다른 모드는 .zip 파일로 선택해 주세요.".into()),
            can_install: false,
        });
    }

    let file = fs::File::open(zip_path)
        .with_context(|| format!("ZIP 파일 열기 실패: {}", zip_path.display()))?;
    let mut archive = ZipArchive::new(file).context("유효한 ZIP 파일이 아닙니다.")?;

    let mut names = Vec::with_capacity(archive.len());
    for i in 0..archive.len() {
        if let Ok(e) = archive.by_index(i) {
            names.push(e.name().replace('\\', "/"));
        }
    }
    let lower_names: Vec<String> = names.iter().map(|n| n.to_ascii_lowercase()).collect();

    if vice_kor_sub::zip_contains_vice_kor_sub(&names) {
        return Ok(ZipInspectResult {
            detected_id: "vice_kor_sub".into(),
            detected_name: "Vice-Kor-Sub (한국어 자막)".into(),
            version_hint,
            entry_count: names.len(),
            summary: "공식 install.ps1 규격으로 plugins/ViceSubNative 설치 (기존 settings.ini·가사 보존, VISE 자동 확인)".into(),
            warning: None,
            can_install: true,
        });
    }

    if lower_names.iter().any(|n| n.ends_with("kerosene.asi")) {
        return Ok(ZipInspectResult {
            detected_id: "kerosene".into(),
            detected_name: "Kerosene (스토리 모드 메뉴)".into(),
            version_hint,
            entry_count: names.len(),
            summary: "공식 install.bat 규격으로 xinput1_4.dll + 공유 ViceHook.dll + mods/Kerosene 설치 (중복 사본 자동 격리)".into(),
            warning: None,
            can_install: true,
        });
    }

    if lower_names
        .iter()
        .any(|n| n.ends_with("truekeys.dll") || n.ends_with("truekeys.exe"))
    {
        return Ok(ZipInspectResult {
            detected_id: "truekeys".into(),
            detected_name: "TrueKeys (네이티브 키보드·마우스)".into(),
            version_hint,
            entry_count: names.len(),
            summary: "truekeys.exe/dll 설치 (기존 truekeys.ini 보존 + VODKA bindings.ini Enabled=0 자동 연동)".into(),
            warning: None,
            can_install: true,
        });
    }

    if lower_names.iter().any(|n| n.ends_with("evail-pack.exe")) {
        let vodka_ver = detect_vodka_version(vodka_dir);
        let mut warn = None;
        let mut can_install = true;
        if let Some(vv) = &vodka_ver {
            if !zip_fname_l.contains(&format!("vodka-v{vv}")) && !zip_fname_l.contains(vv.as_str()) {
                warn = Some(format!(
                    "버전 불일치 차단: 현재 VODKA v{vv}이지만 이 ZIP({zip_fname})은 다른 VODKA 버전용 패치 vodka.exe를 포함합니다."
                ));
                can_install = false;
            }
        } else {
            warn = Some("현재 VODKA 버전을 자동 확인할 수 없습니다. 설치 전 vodka.exe가 백업(vodka.exe.original)됩니다.".into());
        }
        return Ok(ZipInspectResult {
            detected_id: "evail_speedometer".into(),
            detected_name: "Evail Speedometer (차량 속도계)".into(),
            version_hint,
            entry_count: names.len(),
            summary: "evail-pack.exe로 evail.bin 생성 후 vodka.exe 안전 교체 (원본 vodka.exe.original 백업)".into(),
            warning: warn,
            can_install,
        });
    }

    if lower_names.iter().any(|n| n.ends_with("vise_core.dll")) {
        return Ok(ZipInspectResult {
            detected_id: "vise".into(),
            detected_name: "VISE 런타임".into(),
            version_hint,
            entry_count: names.len(),
            summary: "VISE 코어 런타임(vise_core.dll) 업데이트 (기존 ViceSubNative 설정 보존)".into(),
            warning: None,
            can_install: true,
        });
    }

    if lower_names
        .iter()
        .any(|n| n.ends_with("menyoo.asi") || n.contains("menyoostuff/"))
    {
        return Ok(ZipInspectResult {
            detected_id: "menyoo".into(),
            detected_name: "Menyoo DX12".into(),
            version_hint,
            entry_count: names.len(),
            summary: "Menyoo 설치/업데이트 (ko-KR.json 및 한국어 설정 보존)".into(),
            warning: None,
            can_install: true,
        });
    }

    if lower_names
        .iter()
        .any(|n| n.ends_with("optiscaler.dll") || n.ends_with("opti.dll") || n.ends_with("optiscaler.ini"))
    {
        return Ok(ZipInspectResult {
            detected_id: "optiscaler".into(),
            detected_name: "OptiScaler".into(),
            version_hint,
            entry_count: names.len(),
            summary: "OptiScaler 설치/업데이트 (OptiScaler.dll → d3d12.dll, 기존 OptiScaler.ini 보존)".into(),
            warning: None,
            can_install: true,
        });
    }

    if lower_names
        .iter()
        .any(|n| n.ends_with("mfgunlocker.asi") || n.ends_with("mfgunlocker.dll"))
    {
        return Ok(ZipInspectResult {
            detected_id: "mfg".into(),
            detected_name: "MFG Unlocker".into(),
            version_hint,
            entry_count: names.len(),
            summary: "OptiScaler/plugins/MFGUnlocker.asi 및 mfg/MFGUnlocker.dll 설치/업데이트".into(),
            warning: None,
            can_install: true,
        });
    }

    if lower_names
        .iter()
        .any(|n| n.ends_with(".delta") || ((n.contains("whitehorse") || n.contains("lucia")) && n.ends_with(".exe")))
    {
        return Ok(ZipInspectResult {
            detected_id: "lucia".into(),
            detected_name: "루시아 외형모드 — Whitehorse (전용 설치기)".into(),
            version_hint,
            entry_count: names.len(),
            summary: "tools/Whitehorse 폴더에 압축 해제 후 전용 설치기 실행 연동".into(),
            warning: Some("루시아 회춘모드(구버전)와 호환되지 않으므로 먼저 삭제하세요. 원본 백업·관리자 권한·NTFS 8GB 여유 공간이 필요합니다.".into()),
            can_install: true,
        });
    }

    if lower_names.iter().any(|n| n.ends_with(".asi")) {
        return Ok(ZipInspectResult {
            detected_id: "custom_asi".into(),
            detected_name: format!("커스텀 네이티브 모드 ({zip_fname})"),
            version_hint,
            entry_count: names.len(),
            summary: "mods/ 폴더에 .asi 및 동봉 파일 안전 설치 (중복 ViceHook 자동 제외)".into(),
            warning: None,
            can_install: true,
        });
    }

    Ok(ZipInspectResult {
        detected_id: "unknown".into(),
        detected_name: zip_fname,
        version_hint,
        entry_count: names.len(),
        summary: "지원되는 모드 구조를 자동 인식하지 못했습니다.".into(),
        warning: Some("지원 형식: Vice-Kor-Sub, Kerosene, TrueKeys, Evail, VISE, Menyoo, OptiScaler, MFG, Lucia, 일반 .asi 모드".into()),
        can_install: false,
    })
}

fn extract_version_from_filename(fname: &str) -> Option<String> {
    let stem = fname
        .strip_suffix(".zip")
        .or_else(|| fname.strip_suffix(".7z"))
        .unwrap_or(fname);
    for token in stem.split(['-', '_']) {
        let clean = token.trim_start_matches(['v', 'V', 'r', 'R']);
        if clean.contains('.') && clean.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return Some(token.to_string());
        }
    }
    None
}

/// Download latest release from GitHub and install/update via unified pipeline.
pub fn install_builtin_mod_online(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    data_dir: Option<&Path>,
    id: &str,
) -> Result<String> {
    if id == "vise" || id == "vice_kor_sub" {
        return vice_kor_sub::ensure_vise_online(vodka_dir, true);
    }
    if matches!(id, "menyoo" | "optiscaler" | "mfg") {
        let outcome = crate::addon_installer::install_addon_online(vodka_dir, id)?;
        let latest_ver = check_builtin_mod_update(vodka_dir, id)
            .ok()
            .and_then(|u| u.latest_version)
            .unwrap_or_else(|| outcome.source.clone());
        let (name, repo, owned) = match id {
            "menyoo" => (
                "Menyoo DX12",
                "joeplenty/menyoo-dx12",
                vec!["dxgi.dll".to_string()],
            ),
            "optiscaler" => (
                "OptiScaler",
                "optiscaler/OptiScaler-nightly",
                vec!["d3d12.dll".to_string()],
            ),
            _ => (
                "MFG Unlocker",
                "dashdogy/MFG-Unlocker",
                vec![
                    "OptiScaler/plugins/MFGUnlocker.asi".to_string(),
                    "mfg/MFGUnlocker.dll".to_string(),
                ],
            ),
        };
        if id == "menyoo" {
            let _ = crate::mods::ensure_menyoo_korean(vodka_dir, None);
        }
        let _ = record_mod_install(vodka_dir, id, name, &latest_ver, "github", Some(repo), owned);
        return Ok(format!(
            "{name}({latest_ver}) 원격 설치/업데이트 완료 ({}개 파일)",
            outcome.copied_files
        ));
    }
    let info = check_builtin_mod_update(vodka_dir, id)?;
    if let Some(warn) = info.warning {
        bail!("{warn}");
    }
    let Some(asset_url) = info.asset_url else {
        bail!("{}의 최신 릴리스에서 다운로드 가능한 에셋을 찾지 못했습니다.", info.name);
    };
    let client = http_client()?;
    let bytes = client
        .get(&asset_url)
        .send()
        .context("모드 ZIP 다운로드 실패")?
        .error_for_status()
        .context("모드 ZIP HTTP 오류")?
        .bytes()
        .context("모드 ZIP 데이터 읽기 실패")?;

    let tmp_dir = tempfile::tempdir()?;
    let fname = info.asset_name.unwrap_or_else(|| format!("{id}.zip"));
    let zip_path = tmp_dir.path().join(&fname);
    fs::write(&zip_path, &bytes)?;

    install_mod_from_zip(vodka_dir, game_dir, data_dir, &zip_path, false)
}

/// Install or update any recognized mod ZIP following each mod's official install rules.
pub fn install_mod_from_zip(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    data_dir: Option<&Path>,
    zip_path: &Path,
    force_evail_version: bool,
) -> Result<String> {
    let info = inspect_mod_zip(vodka_dir, zip_path)?;
    match info.detected_id.as_str() {
        "vice_kor_sub" => vice_kor_sub::install_from_zip(vodka_dir, zip_path, true),
        "vise" => vice_kor_sub::install_vise_from_zip(
            vodka_dir,
            zip_path,
            info.version_hint.as_deref(),
        ),
        "kerosene" => install_kerosene_from_zip(vodka_dir, zip_path, info.version_hint.as_deref()),
        "truekeys" => install_truekeys_from_zip(
            vodka_dir,
            game_dir,
            data_dir,
            zip_path,
            info.version_hint.as_deref(),
        ),
        "evail_speedometer" => install_evail_from_zip(
            vodka_dir,
            game_dir,
            zip_path,
            info.version_hint.as_deref(),
            force_evail_version,
        ),
        "menyoo" => install_menyoo_from_zip(vodka_dir, zip_path, info.version_hint.as_deref()),
        "optiscaler" => {
            install_optiscaler_from_zip(vodka_dir, zip_path, info.version_hint.as_deref())
        }
        "mfg" => install_mfg_from_zip(vodka_dir, zip_path, info.version_hint.as_deref()),
        "lucia" => install_lucia_from_zip(vodka_dir, zip_path, info.version_hint.as_deref()),
        "custom_asi" => install_custom_asi_from_zip(vodka_dir, zip_path),
        _ => bail!(
            "지원하지 않는 ZIP 구조입니다: {}",
            info.warning.unwrap_or(info.summary)
        ),
    }
}

/// Official Kerosene `install.bat` rules for VODKA:
/// - `bin/xinput1_4.dll` -> beside `vodka.exe`
/// - Never overwrite VODKA's own `SDL3.dll`
/// - `mods/Kerosene.asi`, `mods/ViceHook.dll`, `mods/Kerosene/*` -> `<vodka_dir>/mods/`
/// - Quarantine duplicate ViceHook/Kerosene copies into `Kerosene-backup/`
fn install_kerosene_from_zip(
    vodka_dir: &Path,
    zip_path: &Path,
    version_hint: Option<&str>,
) -> Result<String> {
    let moved = quarantine_duplicate_hook_copies(vodka_dir)?;
    let mods_dir = vodka_dir.join("mods");
    let kero_dir = mods_dir.join("Kerosene");
    let kero_locales = kero_dir.join("locales");
    fs::create_dir_all(&mods_dir)?;

    // Preserve user's Korean locale (ko-KR.ini / ko-KR.json) and settings.ini across updates
    let saved_ko_ini = fs::read(kero_locales.join("ko-KR.ini")).ok();
    let saved_ko_json = fs::read(kero_locales.join("ko-KR.json")).ok();
    let saved_settings = fs::read(kero_dir.join("settings.ini")).ok();

    let file = fs::File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;
    let mut owned = Vec::new();
    let mut count = 0usize;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let norm = entry.name().replace('\\', "/");
        let lower = norm.to_ascii_lowercase();

        let dest = if lower.ends_with("bin/xinput1_4.dll") || lower == "xinput1_4.dll" {
            owned.push("xinput1_4.dll".into());
            vodka_dir.join("xinput1_4.dll")
        } else if let Some(rel) = norm
            .strip_prefix("mods/")
            .or_else(|| norm.split_once("/mods/").map(|(_, r)| r))
        {
            if rel.is_empty() {
                continue;
            }
            owned.push(format!("mods/{rel}"));
            mods_dir.join(rel)
        } else {
            continue;
        };

        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = fs::File::create(&dest)?;
        io::copy(&mut entry, &mut out)?;
        count += 1;
    }

    let _ = fs::remove_file(mods_dir.join("Kerosene.asi.disabled"));
    if let Some(bytes) = saved_settings {
        let _ = fs::create_dir_all(&kero_dir);
        let _ = fs::write(kero_dir.join("settings.ini"), bytes);
    }
    let ko_bytes = saved_ko_ini.unwrap_or_else(|| EMBEDDED_KEROSENE_KO_INI.as_bytes().to_vec());
    let _ = apply_kerosene_korean_bytes(vodka_dir, &ko_bytes, saved_ko_json.as_deref());
    let ver = version_hint.unwrap_or("latest");
    let _ = record_mod_install(
        vodka_dir,
        "kerosene",
        "Kerosene",
        ver,
        "zip",
        Some("ACDevkit/Kerosene"),
        owned,
    );

    let dedup_note = if moved.is_empty() {
        String::new()
    } else {
        format!(" · 중복 파일 격리: {}", moved.join(", "))
    };
    Ok(format!(
        "Kerosene({ver}) 공식 규격 설치 완료 ({count}개 파일, VODKA SDL3.dll 보존){dedup_note}"
    ))
}

/// Official TrueKeys install rules:
/// - Copy `truekeys.exe`, `truekeys.dll` beside `vodka.exe`
/// - When `game_dir` (containing `amd_fidelityfx_loader_xbox.dll`) is configured,
///   automatically run `truekeys.exe --install <game_dir> --vodka` preserving existing `truekeys.ini`
///   and setting `Enabled = 0` in all VODKA `bindings.ini` files.
fn install_truekeys_from_zip(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    data_dir: Option<&Path>,
    zip_path: &Path,
    version_hint: Option<&str>,
) -> Result<String> {
    if is_game_or_vodka_running() {
        bail!("게임 또는 VODKA가 실행 중입니다. 완전히 종료한 뒤 TrueKeys를 설치·업데이트해 주세요.");
    }
    let file = fs::File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;
    let mut owned = Vec::new();
    let mut count = 0usize;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let norm = entry.name().replace('\\', "/");
        let fname = Path::new(&norm)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        if fname.eq_ignore_ascii_case("truekeys.exe") || fname.eq_ignore_ascii_case("truekeys.dll") {
            let dst = vodka_dir.join(fname);
            let mut out = fs::File::create(&dst)?;
            io::copy(&mut entry, &mut out)?;
            strip_zone_identifier_file(&dst);
            owned.push(fname.to_string());
            count += 1;
        }
    }
    if count == 0 {
        bail!("ZIP 내부에서 truekeys.exe / truekeys.dll을 찾지 못했습니다.");
    }
    let _ = fs::remove_file(vodka_dir.join("truekeys.dll.disabled"));

    let ver = version_hint.unwrap_or("latest");
    let _ = record_mod_install(
        vodka_dir,
        "truekeys",
        "TrueKeys",
        ver,
        "zip",
        Some("FiveNine/truekeys"),
        owned,
    );

    let resolved_gd = resolve_game_dir(vodka_dir, game_dir);
    if let Some(gd) = resolved_gd.as_deref() {
        if gd.join("amd_fidelityfx_loader_xbox.dll").is_file()
            || gd.join("amd_fidelityfx_loader_xbox_original.dll").is_file()
        {
            let cli_msg = crate::mod_keybinds::run_truekeys_cli_install(vodka_dir, gd, data_dir)?;
            return Ok(format!("TrueKeys({ver}) 자동 설치 완료 · {cli_msg}"));
        }
    }

    let sync_msg = sync_vodka_bindings_for_truekeys(vodka_dir, resolved_gd.as_deref(), data_dir, true)
        .unwrap_or_default();
    Ok(format!(
        "TrueKeys({ver}) 파일 추출 완료 · 게임 원본 폴더(game_scarlett_master.exe + amd_fidelityfx_loader_xbox.dll)를 지정한 뒤 'TrueKeys 켜기'를 눌러 주세요. {sync_msg}"
    ))
}

/// Official Evail Speedometer install rules with VODKA version mismatch guard:
/// - Check VODKA version matches zip filename unless forced
/// - Run `evail-pack.exe` against `game_scarlett_master.exe` to generate `evail.bin`
/// - Backup `vodka.exe` -> `vodka.exe.original` (if not already backed up)
/// - Copy patched `vodka.exe` and `evail.bin` into `vodka_dir`
fn install_evail_from_zip(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    zip_path: &Path,
    version_hint: Option<&str>,
    force: bool,
) -> Result<String> {
    let zip_fname = zip_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    if !force {
        if let Some(vv) = detect_vodka_version(vodka_dir) {
            let fl = zip_fname.to_ascii_lowercase();
            if !fl.contains(&format!("vodka-v{vv}")) && !fl.contains(&vv) {
                bail!(
                    "VODKA 버전 불일치로 설치를 차단했습니다: 현재 VODKA v{vv}, ZIP 파일({zip_fname}). 호환되는 Evail 릴리스를 사용해 주세요."
                );
            }
        }
    }

    let Some(gd) = game_dir else {
        bail!("Evail Speedometer는 evail.bin 생성을 위해 게임 폴더(game_scarlett_master.exe) 지정이 필요합니다.");
    };
    let game_exe = gd.join("game_scarlett_master.exe");
    if !game_exe.is_file() {
        bail!("게임 폴더에서 game_scarlett_master.exe를 찾을 수 없습니다: {}", gd.display());
    }

    let stage = tempfile::tempdir()?;
    let file = fs::File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;
    let mut pack_exe: Option<PathBuf> = None;
    let mut patched_vodka: Option<PathBuf> = None;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let norm = entry.name().replace('\\', "/");
        let fname = Path::new(&norm)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        if fname.eq_ignore_ascii_case("evail-pack.exe") || fname.eq_ignore_ascii_case("vodka.exe") {
            let dst = stage.path().join(fname);
            let mut out = fs::File::create(&dst)?;
            io::copy(&mut entry, &mut out)?;
            if fname.eq_ignore_ascii_case("evail-pack.exe") {
                pack_exe = Some(dst);
            } else {
                patched_vodka = Some(dst);
            }
        }
    }

    let pack_exe = pack_exe.context("ZIP 내부에 evail-pack.exe가 없습니다.")?;
    let patched_vodka = patched_vodka.context("ZIP 내부에 패치된 vodka.exe가 없습니다.")?;

    let evail_bin_out = vodka_dir.join("evail.bin");
    let mut cmd = Command::new(&pack_exe);
    cmd.arg(&game_exe).arg(&evail_bin_out);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let output = cmd.output().context("evail-pack.exe 실행 실패")?;
    if !output.status.success() || !evail_bin_out.is_file() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("evail.bin 생성 실패: {stderr}");
    }

    let vodka_exe = vodka_dir.join("vodka.exe");
    let vodka_orig = vodka_dir.join("vodka.exe.original");
    if vodka_exe.is_file() && !vodka_orig.is_file() {
        fs::rename(&vodka_exe, &vodka_orig).context("vodka.exe.original 백업 실패")?;
    }
    fs::copy(&patched_vodka, &vodka_exe).context("패치된 vodka.exe 복사 실패")?;

    let ver = version_hint.unwrap_or(zip_fname);
    let _ = record_mod_install(
        vodka_dir,
        "evail_speedometer",
        "Evail Speedometer",
        ver,
        "zip",
        Some("evaildev/vodka-evail"),
        vec!["evail.bin".into(), "vodka.exe".into()],
    );
    Ok(format!(
        "Evail Speedometer({ver}) 설치 완료 (evail.bin 생성 + 원본 vodka.exe.original 백업)"
    ))
}

/// Restore original `vodka.exe` and remove `evail.bin`.
pub fn remove_evail_speedometer(vodka_dir: &Path) -> Result<String> {
    let vodka_exe = vodka_dir.join("vodka.exe");
    let vodka_orig = vodka_dir.join("vodka.exe.original");
    let evail_bin = vodka_dir.join("evail.bin");
    if vodka_orig.is_file() {
        let _ = fs::remove_file(&vodka_exe);
        fs::rename(&vodka_orig, &vodka_exe)?;
    }
    if evail_bin.is_file() {
        let _ = fs::remove_file(&evail_bin);
    }
    Ok("Evail Speedometer를 제거하고 원본 vodka.exe를 복원했습니다.".into())
}

fn install_menyoo_from_zip(
    vodka_dir: &Path,
    zip_path: &Path,
    version_hint: Option<&str>,
) -> Result<String> {
    // Preserve existing languages/ko-KR.json and menyooConfig.ini
    let ko_path = vodka_dir.join("menyooStuff").join("languages").join("ko-KR.json");
    let saved_ko = fs::read(&ko_path).ok();
    let cfg_path = vodka_dir.join("menyooStuff").join("menyooConfig.ini");
    let saved_cfg = fs::read(&cfg_path).ok();

    let file = fs::File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;
    let mut count = 0usize;
    let mods_dir = vodka_dir.join("mods");
    fs::create_dir_all(&mods_dir)?;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let norm = entry.name().replace('\\', "/");
        let lower = norm.to_ascii_lowercase();
        let dest = if lower.ends_with("menyoo.asi") {
            mods_dir.join("Menyoo.asi")
        } else if let Some((_, rel)) = norm
            .split_once("menyooStuff/")
            .or_else(|| norm.split_once("menyoostuff/"))
        {
            if rel.is_empty() {
                continue;
            }
            vodka_dir.join("menyooStuff").join(rel)
        } else {
            continue;
        };
        if let Some(p) = dest.parent() {
            fs::create_dir_all(p)?;
        }
        let mut out = fs::File::create(&dest)?;
        io::copy(&mut entry, &mut out)?;
        count += 1;
    }

    if let Some(bytes) = saved_ko {
        if let Some(p) = ko_path.parent() {
            let _ = fs::create_dir_all(p);
        }
        let _ = fs::write(&ko_path, bytes);
    }
    if let Some(bytes) = saved_cfg {
        let _ = fs::write(&cfg_path, bytes);
    }
    let _ = crate::mods::ensure_menyoo_korean(vodka_dir, None);

    let ver = version_hint.unwrap_or("latest");
    let _ = record_mod_install(
        vodka_dir,
        "menyoo",
        "Menyoo DX12",
        ver,
        "zip",
        Some("joeplenty/menyoo-dx12"),
        vec!["mods/Menyoo.asi".into()],
    );
    Ok(format!(
        "Menyoo DX12({ver}) 설치/업데이트 완료 ({count}개 파일, ko-KR.json·설정 보존)"
    ))
}

fn copy_dir_preserving_opti_ini(src_root: &Path, dst_root: &Path) -> Result<usize> {
    let mut copied = 0usize;
    let mut stack = vec![src_root.to_path_buf()];
    while let Some(cur) = stack.pop() {
        for entry in fs::read_dir(&cur)? {
            let entry = entry?;
            let path = entry.path();
            let rel = path.strip_prefix(src_root)?;
            if entry.file_type()?.is_dir() {
                fs::create_dir_all(dst_root.join(rel))?;
                stack.push(path);
            } else if entry.file_type()?.is_file() {
                let dst = dst_root.join(rel);
                if rel
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case("OptiScaler.ini"))
                    && dst.exists()
                {
                    continue;
                }
                if let Some(p) = dst.parent() {
                    fs::create_dir_all(p)?;
                }
                fs::copy(&path, &dst)?;
                copied += 1;
            }
        }
    }
    Ok(copied)
}

fn install_optiscaler_from_zip(
    vodka_dir: &Path,
    zip_path: &Path,
    version_hint: Option<&str>,
) -> Result<String> {
    let stage = tempfile::tempdir()?;
    let lower_path = zip_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if lower_path.ends_with(".7z") {
        crate::addon_installer::extract_7z_to_dir(zip_path, stage.path())?;
    } else {
        let file = fs::File::open(zip_path)?;
        let mut archive = ZipArchive::new(file)?;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            let Some(rel) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
                continue;
            };
            let out_path = stage.path().join(rel);
            if entry.is_dir() {
                fs::create_dir_all(&out_path)?;
            } else {
                if let Some(p) = out_path.parent() {
                    fs::create_dir_all(p)?;
                }
                let mut out = fs::File::create(&out_path)?;
                io::copy(&mut entry, &mut out)?;
            }
        }
    }

    // Unwrap single top-level directory if present
    let mut top_entries: Vec<PathBuf> = fs::read_dir(stage.path())?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().and_then(|x| x.to_str()).unwrap_or("");
            n != "__MACOSX" && n != ".DS_Store"
        })
        .collect();
    let content_root = if top_entries.len() == 1 && top_entries[0].is_dir() {
        top_entries.remove(0)
    } else {
        stage.path().to_path_buf()
    };

    let count = copy_dir_preserving_opti_ini(&content_root, vodka_dir)?;

    // Rename OptiScaler.dll / Opti.dll -> d3d12.dll (never touch Menyoo's dxgi.dll)
    let d3d12_path = vodka_dir.join("d3d12.dll");
    for cand in ["OptiScaler.dll", "Opti.dll"] {
        let p = vodka_dir.join(cand);
        if p.is_file() {
            fs::copy(&p, &d3d12_path).context("OptiScaler.dll -> d3d12.dll 복사 실패")?;
            let _ = fs::remove_file(&p);
            break;
        }
    }
    let _ = fs::remove_file(vodka_dir.join("d3d12.dll.disabled"));
    fs::create_dir_all(vodka_dir.join("OptiScaler").join("plugins"))?;

    let ver = version_hint.unwrap_or("latest");
    let _ = record_mod_install(
        vodka_dir,
        "optiscaler",
        "OptiScaler",
        ver,
        "zip",
        Some("optiscaler/OptiScaler-nightly"),
        vec!["d3d12.dll".into()],
    );
    Ok(format!(
        "OptiScaler({ver}) 설치/업데이트 완료 ({count}개 파일, d3d12.dll 적용 · OptiScaler.ini 보존)"
    ))
}

fn install_mfg_from_zip(
    vodka_dir: &Path,
    zip_path: &Path,
    version_hint: Option<&str>,
) -> Result<String> {
    let mfg_dir = vodka_dir.join("mfg");
    let plugins_dir = vodka_dir.join("OptiScaler").join("plugins");
    fs::create_dir_all(&mfg_dir)?;
    fs::create_dir_all(&plugins_dir)?;

    let file = fs::File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;
    let mut count = 0usize;
    let mut has_asi = false;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let norm = entry.name().replace('\\', "/");
        let fname = Path::new(&norm)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        if fname.eq_ignore_ascii_case("MFGUnlocker.asi") {
            let mut out = fs::File::create(plugins_dir.join("MFGUnlocker.asi"))?;
            io::copy(&mut entry, &mut out)?;
            count += 1;
            has_asi = true;
        } else if fname.eq_ignore_ascii_case("MFGUnlocker.dll") {
            let dst_dll = mfg_dir.join("MFGUnlocker.dll");
            let mut out = fs::File::create(&dst_dll)?;
            io::copy(&mut entry, &mut out)?;
            count += 1;
        }
    }

    let mfg_dll = mfg_dir.join("MFGUnlocker.dll");
    let mfg_asi = plugins_dir.join("MFGUnlocker.asi");
    if !has_asi && mfg_dll.is_file() {
        fs::copy(&mfg_dll, &mfg_asi).context("MFGUnlocker.dll -> MFGUnlocker.asi 복사 실패")?;
        count += 1;
    }

    if count == 0 {
        bail!("ZIP 내부에서 MFGUnlocker.dll 또는 MFGUnlocker.asi를 찾지 못했습니다.");
    }
    let _ = fs::remove_file(plugins_dir.join("MFGUnlocker.asi.disabled"));

    let ver = version_hint.unwrap_or("latest");
    let _ = record_mod_install(
        vodka_dir,
        "mfg",
        "MFG Unlocker",
        ver,
        "zip",
        Some("dashdogy/MFG-Unlocker"),
        vec![
            "OptiScaler/plugins/MFGUnlocker.asi".into(),
            "mfg/MFGUnlocker.dll".into(),
        ],
    );
    Ok(format!("MFG Unlocker({ver}) 설치/업데이트 완료"))
}

/// Enable or disable Kerosene (`mods/Kerosene.asi` <-> `mods/Kerosene.asi.disabled`).
pub fn toggle_kerosene(vodka_dir: &Path, enable: bool) -> Result<String> {
    let mods_dir = vodka_dir.join("mods");
    let on = mods_dir.join("Kerosene.asi");
    let off = mods_dir.join("Kerosene.asi.disabled");
    if enable {
        if off.is_file() {
            if on.is_file() {
                let _ = fs::remove_file(&on);
            }
            fs::rename(&off, &on).context("Kerosene 활성화 실패")?;
        }
        Ok("Kerosene을 활성화했습니다.".into())
    } else {
        if on.is_file() {
            if off.is_file() {
                let _ = fs::remove_file(&off);
            }
            fs::rename(&on, &off).context("Kerosene 비활성화 실패")?;
        }
        Ok("Kerosene을 비활성화했습니다.".into())
    }
}

/// Enable or disable Evail Speedometer (`evail.bin` <-> `evail.bin.disabled`).
pub fn toggle_evail_speedometer(vodka_dir: &Path, enable: bool) -> Result<String> {
    let on = vodka_dir.join("evail.bin");
    let off = vodka_dir.join("evail.bin.disabled");
    if enable {
        if off.is_file() {
            if on.is_file() {
                let _ = fs::remove_file(&on);
            }
            fs::rename(&off, &on).context("Evail Speedometer 활성화 실패")?;
        }
        Ok("Evail Speedometer를 활성화했습니다.".into())
    } else {
        if on.is_file() {
            if off.is_file() {
                let _ = fs::remove_file(&off);
            }
            fs::rename(&on, &off).context("Evail Speedometer 비활성화 실패")?;
        }
        Ok("Evail Speedometer를 비활성화했습니다.".into())
    }
}

/// Remove a built-in mod cleanly and update `.slvk_mod_registry.json`.
pub fn remove_builtin_mod(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    data_dir: Option<&Path>,
    id: &str,
) -> Result<String> {
    let msg = match id {
        "kerosene" => {
            let mods_dir = vodka_dir.join("mods");
            let _ = fs::remove_file(mods_dir.join("Kerosene.asi"));
            let _ = fs::remove_file(mods_dir.join("Kerosene.asi.disabled"));
            let kero_dir = mods_dir.join("Kerosene");
            if kero_dir.is_dir() {
                let _ = fs::remove_dir_all(&kero_dir);
            }
            "Kerosene을 제거했습니다. (공유 ViceHook.dll은 다른 모드를 위해 유지됨)".to_string()
        }
        "truekeys" => {
            let resolved_gd = resolve_game_dir(vodka_dir, game_dir);
            let mut note = String::new();
            if let Some(gd) = resolved_gd.as_deref() {
                if is_truekeys_hooked_in_game_dir(gd) {
                    if let Ok(m) = crate::mod_keybinds::run_truekeys_cli_uninstall(vodka_dir, gd, data_dir) {
                        note = m;
                    }
                }
                let _ = fs::remove_file(gd.join("truekeys.ini"));
            }
            for f in [
                "truekeys.exe",
                "truekeys.dll",
                "truekeys.dll.disabled",
                "truekeys.ini",
                "truekeys.ini.slvk_backup",
            ] {
                let _ = fs::remove_file(vodka_dir.join(f));
            }
            let sync = if note.is_empty() {
                sync_vodka_bindings_for_truekeys(vodka_dir, resolved_gd.as_deref(), data_dir, false)
                    .unwrap_or_default()
            } else {
                note
            };
            format!("TrueKeys를 제거했습니다. {sync}")
        }
        "vice_kor_sub" => vice_kor_sub::restore_or_remove(vodka_dir)?,
        "evail_speedometer" => {
            let _ = fs::remove_file(vodka_dir.join("evail.bin.disabled"));
            remove_evail_speedometer(vodka_dir)?
        }
        "lucia" => {
            let _ = crate::lucia::restore_lucia_stock(vodka_dir, game_dir);
            let wh_dir = vodka_dir.join("tools").join("Whitehorse");
            if wh_dir.is_dir() {
                fs::remove_dir_all(&wh_dir).context("Whitehorse 폴더 제거 실패")?;
            }
            let lucia_dir = vodka_dir.join("tools").join("Lucia");
            if lucia_dir.is_dir() {
                fs::remove_dir_all(&lucia_dir).context("Lucia 폴더 제거 실패")?;
            }
            "루시아 외형모드(Whitehorse) 설치기 폴더를 제거하고 원본 경로를 복구했습니다.".to_string()
        }
        other => bail!("지원하지 않는 제거 대상 모드입니다: {other}"),
    };
    let mut reg = load_registry(vodka_dir);
    reg.mods.remove(id);
    let _ = crate::mod_registry::save_registry(vodka_dir, &reg);
    Ok(msg)
}

/// Set `language = <lang>` in a flat or sectioned INI file.
fn set_ini_language(path: &Path, lang: &str, space_around_eq: bool) -> Result<()> {
    let existing = fs::read_to_string(path).unwrap_or_default();
    let newline = if existing.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = existing.lines().map(|l| l.to_string()).collect();
    let assign = if space_around_eq {
        format!("language = {lang}")
    } else {
        format!("language={lang}")
    };
    let mut replaced = false;
    for line in &mut lines {
        let t = line.trim();
        if !t.starts_with([';', '#']) {
            if let Some((k, _)) = t.split_once('=') {
                if k.trim().eq_ignore_ascii_case("language") {
                    *line = assign.clone();
                    replaced = true;
                    break;
                }
            }
        }
    }
    if !replaced {
        lines.push(assign);
    }
    if let Some(p) = path.parent() {
        fs::create_dir_all(p)?;
    }
    fs::write(path, lines.join(newline) + newline)?;
    Ok(())
}

/// Apply Korean locale bytes to Kerosene:
/// - Writes `locales/ko-KR.ini` (and optional `ko-KR.json`)
/// - Also mirrors to `locales/zh-CN.ini` (backing up original to `zh-CN.ini.orig` once)
///   and sets `settings.ini` `language=zh-CN` because Kerosene.asi hardcodes its locale table.
fn apply_kerosene_korean_bytes(
    vodka_dir: &Path,
    ko_ini_bytes: &[u8],
    ko_json_bytes: Option<&[u8]>,
) -> Result<()> {
    let kero_dir = vodka_dir.join("mods").join("Kerosene");
    let locales_dir = kero_dir.join("locales");
    fs::create_dir_all(&locales_dir)?;

    let dst_ko = locales_dir.join("ko-KR.ini");
    let dst_zh = locales_dir.join("zh-CN.ini");
    let dst_zh_orig = locales_dir.join("zh-CN.ini.orig");
    if dst_zh.is_file() && !dst_zh_orig.is_file() {
        let _ = fs::copy(&dst_zh, &dst_zh_orig);
    }
    fs::write(&dst_ko, ko_ini_bytes)?;
    fs::write(&dst_zh, ko_ini_bytes)?;
    if let Some(jb) = ko_json_bytes {
        fs::write(locales_dir.join("ko-KR.json"), jb)?;
    }
    let cfg = kero_dir.join("settings.ini");
    let _ = set_ini_language(&cfg, "zh-CN", false);
    Ok(())
}

/// Install or update Korean translation JSON/INI pack for Menyoo DX12 or Kerosene,
/// and automatically activate Korean in the mod's config file.
pub fn install_mod_korean_pack(vodka_dir: &Path, mod_id: &str, file_path: &Path) -> Result<String> {
    if !file_path.is_file() {
        bail!("선택한 번역 파일이 존재하지 않습니다: {}", file_path.display());
    }
    let raw = fs::read_to_string(file_path)
        .with_context(|| format!("번역 파일 읽기 실패: {}", file_path.display()))?;
    let clean_raw = raw.trim_start_matches('\u{feff}');
    let ext = file_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    match mod_id {
        "menyoo" => {
            let _: serde_json::Value = serde_json::from_str(clean_raw)
                .context("유효한 JSON 형식이 아닙니다. Menyoo 한글팩 .json 파일을 선택해 주세요.")?;
            let lang_dir = vodka_dir.join("menyooStuff").join("languages");
            fs::create_dir_all(&lang_dir)?;
            let dst = lang_dir.join("ko-KR.json");
            if dst.is_file() {
                let _ = fs::copy(&dst, lang_dir.join("ko-KR.json.skka.bak"));
            }
            fs::write(&dst, clean_raw)?;
            let cfg = vodka_dir.join("menyooStuff").join("menyooConfig.ini");
            crate::mods::set_menyoo_ini_language(&cfg, "ko-KR")?;
            Ok("Menyoo DX12 한글 JSON(ko-KR.json) 적용 및 [ui] language = ko-KR 설정 완료! (인게임 Ctrl+F7 즉시 리로드 가능)".into())
        }
        "kerosene" => {
            if ext == "json" || clean_raw.trim_start().starts_with('{') {
                let val: serde_json::Value = serde_json::from_str(clean_raw)
                    .context("유효한 JSON 형식이 아닙니다.")?;
                let Some(obj) = val.as_object() else {
                    bail!("Kerosene JSON 번역 파일은 최상위가 key-value 객체여야 합니다.");
                };
                let mut ini_lines = Vec::with_capacity(obj.len() + 2);
                ini_lines.push("# Kerosene Korean locale (converted from JSON by SLVK)".to_string());
                for (k, v) in obj {
                    if let Some(s) = v.as_str() {
                        let single = s.replace('\r', "").replace('\n', "\\n");
                        ini_lines.push(format!("{k}={single}"));
                    }
                }
                let ini_text = ini_lines.join("\n") + "\n";
                apply_kerosene_korean_bytes(vodka_dir, ini_text.as_bytes(), Some(clean_raw.as_bytes()))?;
            } else {
                apply_kerosene_korean_bytes(vodka_dir, clean_raw.as_bytes(), None)?;
            }
            Ok("Kerosene 한글팩 적용 완료! (ko-KR.ini + zh-CN.ini 자동 연동, 업데이트 시 자동 보존)".into())
        }
        other => bail!("한글팩 업데이트를 지원하지 않는 모드입니다: {other}"),
    }
}

/// One-click application of bundled Korean translation packs for Menyoo DX12 or Kerosene.
pub fn apply_embedded_korean_pack(vodka_dir: &Path, mod_id: &str) -> Result<String> {
    match mod_id {
        "menyoo" => {
            let lang_dir = vodka_dir.join("menyooStuff").join("languages");
            fs::create_dir_all(&lang_dir)?;
            let dst = lang_dir.join("ko-KR.json");
            let bak = lang_dir.join("ko-KR.json.skka.bak");
            if dst.is_file() && !bak.is_file() {
                let _ = fs::copy(&dst, &bak);
            }
            fs::write(&dst, crate::mods::EMBEDDED_MENYOO_KO_JSON.as_bytes())
                .with_context(|| format!("내장 ko-KR.json 저장 실패: {}", dst.display()))?;
            let cfg = vodka_dir.join("menyooStuff").join("menyooConfig.ini");
            crate::mods::set_menyoo_ini_language(&cfg, "ko-KR")?;
            Ok("Menyoo DX12 내장 한글팩(ko-KR.json) 적용 및 [ui] language = ko-KR 설정 완료! (인게임 Ctrl+F7로 즉시 리로드 가능)".into())
        }
        "kerosene" => {
            apply_kerosene_korean_bytes(vodka_dir, EMBEDDED_KEROSENE_KO_INI.as_bytes(), None)?;
            Ok("Kerosene 내장 한글팩 적용 완료! (ko-KR.ini + zh-CN.ini 미러링 및 language=zh-CN 설정됨 · 인게임 Insert 재로딩 또는 재시작 시 반영)".into())
        }
        other => bail!("내장 한글팩 적용을 지원하지 않는 모드입니다: {other}"),
    }
}

pub(crate) fn strip_zone_identifier_file(path: &Path) {
    #[cfg(windows)]
    {
        let ads = format!("{}:Zone.Identifier", path.to_string_lossy());
        let _ = fs::remove_file(&ads);
    }
    #[cfg(not(windows))]
    {
        let _ = path;
    }
}

pub(crate) fn strip_zone_identifiers(root: &Path) {
    #[cfg(windows)]
    {
        let mut stack = vec![root.to_path_buf()];
        while let Some(cur) = stack.pop() {
            let Ok(entries) = fs::read_dir(&cur) else {
                continue;
            };
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    strip_zone_identifier_file(&p);
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = root;
    }
}

fn install_lucia_from_zip(
    vodka_dir: &Path,
    zip_path: &Path,
    version_hint: Option<&str>,
) -> Result<String> {
    let target_dir = vodka_dir.join("tools").join("Whitehorse");
    if target_dir.is_dir() {
        let _ = fs::remove_dir_all(&target_dir);
    }
    fs::create_dir_all(&target_dir)?;

    let lower_path = zip_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let mut count = 0usize;
    if lower_path.ends_with(".7z") {
        crate::addon_installer::extract_7z_to_dir(zip_path, &target_dir)?;
        count = 1;
    } else {
        let file = fs::File::open(zip_path)?;
        let mut archive = ZipArchive::new(file)?;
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
            count += 1;
        }
    }

    strip_zone_identifiers(&target_dir);

    if find_lucia_exe(&target_dir).is_none() {
        bail!("압축 해제 후 tools/Whitehorse 폴더에서 설치기(.exe)를 찾지 못했습니다. 압축 파일 구성을 확인해 주세요.");
    }

    let ver = version_hint.unwrap_or("1.0.19");
    let _ = record_mod_install(
        vodka_dir,
        "lucia",
        "루시아 외형모드 (Whitehorse)",
        ver,
        "zip",
        None,
        vec!["tools/Whitehorse".into()],
    );
    Ok(format!(
        "루시아 외형모드 Whitehorse({ver}) 압축 해제 완료 ({count}개 항목, 차단 해제 완료) — 구버전 회춘모드가 있다면 먼저 삭제한 뒤 '새로 설치 및 적용' 또는 전용 설치기를 실행해 주세요."
    ))
}

pub(crate) fn is_game_or_vodka_running() -> bool {
    if !crate::vodka_direct::find_vodka_pids().is_empty() {
        return true;
    }
    #[cfg(windows)]
    {
        for proc_name in [
            "vodka-launcher.exe",
            "game_scarlett_master.exe",
            "larp.exe",
            "larp-znver5.exe",
            "larp-launcher.exe",
            "Delusion.exe",
        ] {
            let mut cmd = Command::new("tasklist");
            cmd.args(["/FI", &format!("IMAGENAME eq {proc_name}"), "/NH"]);
            cmd.creation_flags(CREATE_NO_WINDOW);
            if let Ok(out) = cmd.output() {
                let s = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
                if s.contains(&proc_name.to_ascii_lowercase()) {
                    return true;
                }
            }
        }
    }
    false
}

pub fn launch_lucia_installer(vodka_dir: &Path) -> Result<String> {
    if is_game_or_vodka_running() {
        bail!("게임 또는 런처(vodka.exe / vodka-launcher.exe / larp.exe / game_scarlett_master.exe)가 실행 중이면 설치기가 차단됩니다. 완전히 종료한 뒤 다시 실행해 주세요.");
    }
    let wh_root = crate::lucia::ensure_lucia_extracted(vodka_dir)?;
    let exe = find_lucia_exe(&wh_root)
        .or_else(|| find_lucia_exe(&vodka_dir.join("tools").join("Whitehorse")))
        .context("Whitehorse 설치기(.exe)를 찾지 못했습니다. ZIP 파일을 확인해 주세요.")?;
    let exe_dir = exe
        .parent()
        .context("Whitehorse 설치기 폴더 경로를 확인할 수 없습니다.")?;

    strip_zone_identifiers(exe_dir);

    #[cfg(windows)]
    {
        let exe_ps = exe.to_string_lossy().replace('\'', "''");
        let dir_ps = exe_dir.to_string_lossy().replace('\'', "''");
        let ps_cmd = format!(
            "Start-Process -FilePath '{exe_ps}' -WorkingDirectory '{dir_ps}' -Verb RunAs"
        );
        let mut cmd = Command::new("powershell");
        cmd.args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps_cmd]);
        cmd.creation_flags(CREATE_NO_WINDOW);
        let out = cmd
            .output()
            .with_context(|| format!("Whitehorse 설치기 관리자 실행 실패: {}", exe.display()))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            bail!(
                "Whitehorse 설치기 관리자 권한 실행이 취소되었거나 실패했습니다: {}",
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
            .current_dir(exe_dir)
            .spawn()
            .with_context(|| format!("Whitehorse 설치기 실행 실패: {}", exe.display()))?;
    }

    Ok("Whitehorse 1.0.19.exe를 관리자 권한으로 실행했습니다. ① 게임 원본 폴더, ② 런처 폴더를 지정하고 [새로 설치 및 적용]을 눌러 완료하세요. (구버전 루시아 회춘모드는 먼저 삭제 필요 · 오류 시 tools/Whitehorse/files/R30.log 확인)".into())
}

fn install_custom_asi_from_zip(vodka_dir: &Path, zip_path: &Path) -> Result<String> {
    let mods_dir = vodka_dir.join("mods");
    fs::create_dir_all(&mods_dir)?;
    let file = fs::File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;
    let mut count = 0usize;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let norm = entry.name().replace('\\', "/");
        let fname = Path::new(&norm)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        // Protect shared ViceHook.dll if already installed
        if fname.eq_ignore_ascii_case("vicehook.dll") && mods_dir.join("ViceHook.dll").is_file() {
            continue;
        }
        let Some(rel) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let dst = mods_dir.join(rel);
        if let Some(p) = dst.parent() {
            fs::create_dir_all(p)?;
        }
        let mut out = fs::File::create(&dst)?;
        io::copy(&mut entry, &mut out)?;
        count += 1;
    }
    let _ = now_unix();
    Ok(format!("커스텀 네이티브 모드 설치 완료 ({count}개 파일 → mods/)"))
}
