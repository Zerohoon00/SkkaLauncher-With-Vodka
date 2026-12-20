// src-tauri/src/vice_kor_sub.rs
// Native Korean subtitle installer & config manager for Vice-Kor-Sub 3.3.0 (+ VISE 0.7.1+)
// Mirrors official Vice-Kor-Sub-3.3.0/files/install.ps1 behavior natively in Rust.
use anyhow::{bail, Context, Result};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::time::Duration;
use zip::ZipArchive;

use crate::mod_registry::{now_unix, record_mod_install};

const USER_AGENT: &str = "SkkaLauncherWithVodka/1.0.0";
const VISE_RELEASE_API: &str = "https://api.github.com/repos/letilav0/VISE/releases/latest";
const VISE_FALLBACK_URL: &str =
    "https://github.com/letilav0/VISE/releases/download/v0.7.1/VISE-Runner-Bundle-0.7.1-windows-x64.zip";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ViceKorSubStatus {
    pub vise_installed: bool,
    pub vise_version: Option<String>,
    pub sub_installed: bool,
    pub sub_enabled: bool,
    pub sub_version: Option<String>,
    pub has_lyrics: bool,
    pub has_settings: bool,
    pub has_backup: bool,
    pub plugins_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ViceSubSettings {
    pub enabled: bool,
    pub dual_voices: bool,
    pub dialogue_hold_ms: i32,
    pub outline: i32,
    pub backdrop: bool,
    pub ambient: bool,
    pub officers: bool,
    pub central: bool,
    pub air: bool,
    pub dialogue_x: i32,
    pub dialogue_y: i32,
    pub dialogue_size: i32,
    pub dialogue_opacity: i32,
    pub dialogue_language: i32,
    pub radio_enabled: bool,
    pub lyrics_enabled: bool,
    pub dispatch_enabled: bool,
}

impl Default for ViceSubSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            dual_voices: true,
            dialogue_hold_ms: 3000,
            outline: 60,
            backdrop: false,
            ambient: true,
            officers: true,
            central: true,
            air: true,
            dialogue_x: 50,
            dialogue_y: 92,
            dialogue_size: 26,
            dialogue_opacity: 100,
            dialogue_language: 1,
            radio_enabled: true,
            lyrics_enabled: true,
            dispatch_enabled: true,
        }
    }
}

fn http_client() -> Result<Client> {
    Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(90))
        .build()
        .context("HTTP 클라이언트 생성 실패")
}

pub fn get_status(vodka_dir: &Path) -> ViceKorSubStatus {
    let plugins_dir = vodka_dir.join("plugins");
    let data_dir = plugins_dir.join("ViceSubNative");
    let asi = plugins_dir.join("ViceSubNative.asi");
    let asi_dis = plugins_dir.join("ViceSubNative.asi.disabled");
    let vise_core = vodka_dir.join("vise_core.dll");
    let has_profiles = vodka_dir.join("profiles").join("1.0.2.1.json").is_file()
        || fs::read_dir(vodka_dir.join("profiles"))
            .ok()
            .map(|mut d| d.next().is_some())
            .unwrap_or(false);
    let vise_ready = vise_core.is_file() && has_profiles;

    let sub_ver = fs::read_to_string(data_dir.join("korean-version.txt"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let vise_ver = fs::read_to_string(vodka_dir.join("vise-version.txt"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let has_backup = data_dir.join("before-korean").is_dir()
        || vodka_dir.join("VISE-backup-before-korean").is_dir();

    ViceKorSubStatus {
        vise_installed: vise_ready,
        vise_version: vise_ver,
        sub_installed: asi.is_file() || asi_dis.is_file(),
        sub_enabled: asi.is_file() && vise_ready,
        sub_version: sub_ver,
        has_lyrics: data_dir.join("lyrics.tsv").is_file(),
        has_settings: data_dir.join("settings.ini").is_file(),
        has_backup,
        plugins_dir: plugins_dir.to_string_lossy().to_string(),
    }
}

/// Download and install latest VISE Runner Bundle (0.7.1+) from GitHub `letilav0/VISE`.
pub fn ensure_vise_online(vodka_dir: &Path, force_update: bool) -> Result<String> {
    let has_profiles = vodka_dir.join("profiles").join("1.0.2.1.json").is_file();
    if !force_update && vodka_dir.join("vise_core.dll").is_file() && has_profiles {
        return Ok("VISE 런타임 및 게임 프로파일이 이미 설치되어 있습니다.".into());
    }
    let client = http_client()?;
    let (tag, dl_url) = match client
        .get(VISE_RELEASE_API)
        .header("Accept", "application/vnd.github+json")
        .send()
    {
        Ok(resp) if resp.status().is_success() => {
            let json: serde_json::Value = resp
                .text()
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default();
            let tag = json
                .get("tag_name")
                .and_then(|v| v.as_str())
                .unwrap_or("v0.7.1")
                .to_string();
            let asset_url = json
                .get("assets")
                .and_then(|v| v.as_array())
                .and_then(|arr| {
                    arr.iter().find_map(|a| {
                        let name = a.get("name")?.as_str()?;
                        let url = a.get("browser_download_url")?.as_str()?;
                        let l = name.to_ascii_lowercase();
                        if l.contains("runner-bundle") && l.contains("windows") && l.ends_with(".zip") {
                            Some(url.to_string())
                        } else {
                            None
                        }
                    })
                })
                .unwrap_or_else(|| VISE_FALLBACK_URL.to_string());
            (tag, asset_url)
        }
        _ => ("v0.7.1".to_string(), VISE_FALLBACK_URL.to_string()),
    };

    let bytes = client
        .get(&dl_url)
        .send()
        .context("VISE 다운로드 요청 실패")?
        .error_for_status()
        .context("VISE 다운로드 HTTP 오류")?
        .bytes()
        .context("VISE ZIP 읽기 실패")?;

    let tmp = tempfile::NamedTempFile::new()?;
    fs::write(tmp.path(), &bytes)?;
    install_vise_from_zip(vodka_dir, tmp.path(), Some(&tag))
}

/// Install VISE Runner Bundle from a local ZIP, backing up existing VISE files first.
pub fn install_vise_from_zip(
    vodka_dir: &Path,
    zip_path: &Path,
    version_hint: Option<&str>,
) -> Result<String> {
    if vodka_dir.join("vise_core.dll").is_file() {
        let bak_dir = vodka_dir.join("VISE-backup-before-korean");
        fs::create_dir_all(&bak_dir)?;
        for f in ["vise_core.dll", "version.dll", "vise.ini"] {
            let src = vodka_dir.join(f);
            if src.is_file() {
                let _ = fs::copy(&src, bak_dir.join(f));
            }
        }
    }

    let file = fs::File::open(zip_path)
        .with_context(|| format!("VISE ZIP 열기 실패: {}", zip_path.display()))?;
    let mut archive = ZipArchive::new(file).context("VISE ZIP 파싱 실패")?;

    let mut extracted = 0usize;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let Some(safe_rel) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let raw_name = safe_rel.to_string_lossy().replace('\\', "/");
        // Skip ViceSubNative payload if bundled inside VISE so we don't clobber Korean sub
        if raw_name.to_ascii_lowercase().contains("vicesubnative") {
            continue;
        }
        let fname = Path::new(&raw_name)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        if fname.is_empty() {
            continue;
        }
        let lower = raw_name.to_ascii_lowercase();
        let dest = if lower.contains("/plugins/") || lower.starts_with("plugins/") {
            let orig_rel = raw_name
                .split_once("plugins/")
                .or_else(|| raw_name.split_once("Plugins/"))
                .map(|(_, r)| r)
                .unwrap_or(fname);
            // Place vise-menu.asi & vise-mnk.asi into plugins/.disabled/ by default
            // to prevent F4 conflict with Evail Speedometer and KBM conflict with TrueKeys.
            if fname.eq_ignore_ascii_case("vise-menu.asi")
                || fname.eq_ignore_ascii_case("vise-mnk.asi")
            {
                vodka_dir.join("plugins").join(".disabled").join(fname)
            } else {
                vodka_dir.join("plugins").join(orig_rel)
            }
        } else if lower.contains("/profiles/") || lower.starts_with("profiles/") {
            let orig_rel = raw_name
                .split_once("profiles/")
                .or_else(|| raw_name.split_once("Profiles/"))
                .map(|(_, r)| r)
                .unwrap_or(fname);
            vodka_dir.join("profiles").join(orig_rel)
        } else if fname.eq_ignore_ascii_case("vise_core.dll")
            || fname.eq_ignore_ascii_case("version.dll")
            || fname.eq_ignore_ascii_case("vise.ini")
            || fname.eq_ignore_ascii_case("vise-bundle.json")
            || lower.ends_with(".dll")
        {
            vodka_dir.join(fname)
        } else {
            continue;
        };

        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = fs::File::create(&dest)?;
        io::copy(&mut entry, &mut out)?;
        extracted += 1;
    }

    fs::create_dir_all(vodka_dir.join("plugins"))?;
    let ver = version_hint.unwrap_or("0.7.1").trim_start_matches('v');
    let _ = fs::write(vodka_dir.join("vise-version.txt"), ver);
    Ok(format!("VISE v{ver} 설치 완료 ({extracted}개 파일)"))
}

/// Install or update Vice-Kor-Sub 3.3.0 from its official ZIP package.
/// Preserves existing `plugins/ViceSubNative/settings.ini` and `lyrics.tsv`.
pub fn install_from_zip(
    vodka_dir: &Path,
    zip_path: &Path,
    auto_install_vise: bool,
) -> Result<String> {
    let mut notes = Vec::new();
    let vise_ready = vodka_dir.join("vise_core.dll").is_file()
        && vodka_dir.join("profiles").join("1.0.2.1.json").is_file();
    if !vise_ready {
        if auto_install_vise {
            let vise_msg = ensure_vise_online(vodka_dir, true)?;
            notes.push(vise_msg);
        } else {
            notes.push("경고: vise_core.dll 또는 profiles/1.0.2.1.json이 없어 자막이 표시되지 않을 수 있습니다.".into());
        }
    }

    let plugins_dir = vodka_dir.join("plugins");
    let data_dir = plugins_dir.join("ViceSubNative");
    let asi_dst = plugins_dir.join("ViceSubNative.asi");
    fs::create_dir_all(&data_dir)?;

    // Backup existing ViceSubNative files once into before-korean (matches install.ps1)
    let backup_dir = data_dir.join("before-korean");
    if asi_dst.is_file() && !backup_dir.is_dir() {
        fs::create_dir_all(&backup_dir)?;
        let _ = fs::copy(&asi_dst, backup_dir.join("ViceSubNative.asi"));
        for fname in [
            "catalog.vsc",
            "catalog.json",
            "speakers.tsv",
            "tracks.tsv",
            "settings.ini",
        ] {
            let p = data_dir.join(fname);
            if p.is_file() {
                let _ = fs::copy(&p, backup_dir.join(fname));
            }
        }
    }

    // Remove disabled marker if updating
    let _ = fs::remove_file(plugins_dir.join("ViceSubNative.asi.disabled"));

    let file = fs::File::open(zip_path)
        .with_context(|| format!("Vice-Kor-Sub ZIP 열기 실패: {}", zip_path.display()))?;
    let mut archive = ZipArchive::new(file).context("Vice-Kor-Sub ZIP 파싱 실패")?;

    let mut version = String::from("3.3.0");
    let mut owned = Vec::new();
    let mut copied = 0usize;

    // Extract version from zip filename if present (e.g. Vice-Kor-Sub-3.3.0.zip)
    if let Some(stem) = zip_path.file_stem().and_then(|s| s.to_str()) {
        if let Some(pos) = stem.rfind('-') {
            let tail = &stem[pos + 1..];
            if tail.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                version = tail.to_string();
            }
        }
    }

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let Some(safe_rel) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let norm = safe_rel.to_string_lossy().replace('\\', "/");
        let lower = norm.to_ascii_lowercase();

        // Case-insensitive match under `plugin/` (ViceSubNative.asi and ViceSubNative/*)
        let after_plugin = if let Some(idx) = lower.find("/plugin/") {
            &norm[idx + "/plugin/".len()..]
        } else if lower.starts_with("plugin/") {
            &norm["plugin/".len()..]
        } else {
            continue;
        };

        if after_plugin.eq_ignore_ascii_case("ViceSubNative.asi") {
            let mut out = fs::File::create(&asi_dst)?;
            io::copy(&mut entry, &mut out)?;
            owned.push("plugins/ViceSubNative.asi".into());
            copied += 1;
        } else if let Some(sub_rel) = after_plugin
            .strip_prefix("ViceSubNative/")
            .or_else(|| {
                if lower.contains("/plugin/vicesubnative/") {
                    after_plugin.split_once('/').map(|(_, r)| r)
                } else {
                    None
                }
            })
        {
            if sub_rel.is_empty() {
                continue;
            }
            let dst = data_dir.join(sub_rel);
            let is_user_data = sub_rel.eq_ignore_ascii_case("settings.ini")
                || sub_rel.eq_ignore_ascii_case("lyrics.tsv");
            if is_user_data && dst.is_file() {
                continue;
            }
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = fs::File::create(&dst)?;
            io::copy(&mut entry, &mut out)?;
            owned.push(format!("plugins/ViceSubNative/{sub_rel}"));
            copied += 1;
        }
    }

    if copied == 0 {
        bail!("ZIP 내부에서 ViceSubNative.asi / plugin 폴더를 찾을 수 없습니다.");
    }

    // Preserve user's settings.ini; initialize from settings.default.ini only if absent
    let user_settings = data_dir.join("settings.ini");
    let default_settings = data_dir.join("settings.default.ini");
    if !user_settings.is_file() && default_settings.is_file() {
        fs::copy(&default_settings, &user_settings)?;
    }

    let _ = fs::write(data_dir.join("korean-version.txt"), &version);
    let _ = record_mod_install(
        vodka_dir,
        "vice_kor_sub",
        "Vice-Kor-Sub",
        &version,
        "zip",
        Some("letilav0/VISE"),
        owned,
    );

    notes.push(format!(
        "Vice-Kor-Sub v{version} 설치 완료 ({copied}개 파일, 기존 settings.ini·가사 보존)"
    ));
    Ok(notes.join(" · "))
}

pub fn toggle_enabled(vodka_dir: &Path, enable: bool) -> Result<String> {
    let plugins = vodka_dir.join("plugins");
    let active = plugins.join("ViceSubNative.asi");
    let disabled = plugins.join("ViceSubNative.asi.disabled");
    if enable {
        if disabled.is_file() {
            fs::rename(&disabled, &active)?;
        }
        Ok("Vice-Kor-Sub 한국어 자막을 활성화했습니다.".into())
    } else {
        if active.is_file() {
            fs::rename(&active, &disabled)?;
        }
        Ok("Vice-Kor-Sub 한국어 자막을 비활성화했습니다.".into())
    }
}

pub fn restore_or_remove(vodka_dir: &Path) -> Result<String> {
    let plugins = vodka_dir.join("plugins");
    let data_dir = plugins.join("ViceSubNative");
    let backup = data_dir.join("before-korean");
    if backup.is_dir() {
        for entry in fs::read_dir(&backup)? {
            let e = entry?;
            let p = e.path();
            let name = e.file_name();
            if name == "ViceSubNative.asi" {
                let _ = fs::copy(&p, plugins.join("ViceSubNative.asi"));
            } else {
                let _ = fs::copy(&p, data_dir.join(&name));
            }
        }
        let _ = fs::remove_file(data_dir.join("korean-version.txt"));
        Ok("한국어 자막 설치 이전 상태로 복원했습니다.".into())
    } else {
        let keep = vodka_dir.join(format!("ViceSubNative-removed-{}", now_unix()));
        fs::create_dir_all(&keep)?;
        let asi = plugins.join("ViceSubNative.asi");
        if asi.is_file() {
            let _ = fs::rename(&asi, keep.join("ViceSubNative.asi"));
        }
        let asi_dis = plugins.join("ViceSubNative.asi.disabled");
        if asi_dis.is_file() {
            let _ = fs::rename(&asi_dis, keep.join("ViceSubNative.asi.disabled"));
        }
        if data_dir.is_dir() {
            let _ = fs::rename(&data_dir, keep.join("ViceSubNative"));
        }
        Ok(format!(
            "Vice-Kor-Sub을 제거했습니다. (백업: {})",
            keep.display()
        ))
    }
}

pub fn import_lyrics_file(vodka_dir: &Path, src_path: &Path) -> Result<String> {
    if !src_path.is_file() {
        bail!("선택한 가사 파일이 존재하지 않습니다.");
    }
    let data_dir = vodka_dir.join("plugins").join("ViceSubNative");
    fs::create_dir_all(&data_dir)?;
    let ext = src_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext != "tsv" {
        bail!("Vice-Kor-Sub 3.3.0은 변환된 lyrics.tsv 파일을 직접 지원합니다. (.tsv 파일을 선택해 주세요)");
    }
    let dst = data_dir.join("lyrics.tsv");
    fs::copy(src_path, &dst)?;
    Ok(format!("노래 가사 파일을 적용했습니다: {}", dst.display()))
}

fn parse_ini_sections(raw: &str) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut map: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut sec = String::new();
    for line in raw.trim_start_matches('\u{feff}').lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with([';', '#']) {
            continue;
        }
        if t.starts_with('[') && t.ends_with(']') {
            sec = t[1..t.len() - 1].trim().to_string();
            map.entry(sec.clone()).or_default();
        } else if let Some((k, v)) = t.split_once('=') {
            let clean_v = v.split([';', '#']).next().unwrap_or("").trim();
            map.entry(sec.clone())
                .or_default()
                .insert(k.trim().to_string(), clean_v.to_string());
        }
    }
    map
}

fn get_i32(
    ini: &BTreeMap<String, BTreeMap<String, String>>,
    sec: &str,
    key: &str,
    default: i32,
) -> i32 {
    ini.get(sec)
        .and_then(|m| m.get(key))
        .and_then(|v| v.parse::<i32>().ok())
        .unwrap_or(default)
}

pub fn load_settings(vodka_dir: &Path) -> Result<ViceSubSettings> {
    let data_dir = vodka_dir.join("plugins").join("ViceSubNative");
    let path = if data_dir.join("settings.ini").is_file() {
        data_dir.join("settings.ini")
    } else if data_dir.join("settings.default.ini").is_file() {
        data_dir.join("settings.default.ini")
    } else {
        return Ok(ViceSubSettings::default());
    };
    let raw = fs::read_to_string(&path)?;
    let ini = parse_ini_sections(&raw);
    let d = ViceSubSettings::default();
    Ok(ViceSubSettings {
        enabled: get_i32(&ini, "Subtitles", "Enabled", if d.enabled { 1 } else { 0 }) != 0,
        dual_voices: get_i32(&ini, "Subtitles", "DualVoices", 1) != 0,
        dialogue_hold_ms: get_i32(&ini, "Subtitles", "DialogueHoldMs", d.dialogue_hold_ms),
        outline: get_i32(&ini, "Subtitles", "Outline", d.outline),
        backdrop: get_i32(&ini, "Subtitles", "Backdrop", 0) != 0,
        ambient: get_i32(&ini, "Subtitles", "Ambient", 1) != 0,
        officers: get_i32(&ini, "Subtitles", "Officers", 1) != 0,
        central: get_i32(&ini, "Subtitles", "Central", 1) != 0,
        air: get_i32(&ini, "Subtitles", "Air", 1) != 0,
        dialogue_x: get_i32(&ini, "Dialogue", "X", d.dialogue_x),
        dialogue_y: get_i32(&ini, "Dialogue", "Y", d.dialogue_y),
        dialogue_size: get_i32(&ini, "Dialogue", "Size", d.dialogue_size),
        dialogue_opacity: get_i32(&ini, "Dialogue", "Opacity", d.dialogue_opacity),
        dialogue_language: get_i32(&ini, "Dialogue", "Language", d.dialogue_language),
        radio_enabled: get_i32(&ini, "Radio", "Enabled", 1) != 0,
        lyrics_enabled: get_i32(&ini, "Lyrics", "Enabled", 1) != 0,
        dispatch_enabled: get_i32(&ini, "Dispatch", "Enabled", 1) != 0,
    })
}

pub fn save_settings(vodka_dir: &Path, cfg: &ViceSubSettings) -> Result<String> {
    let data_dir = vodka_dir.join("plugins").join("ViceSubNative");
    fs::create_dir_all(&data_dir)?;
    let path = data_dir.join("settings.ini");
    let base_raw = fs::read_to_string(&path)
        .or_else(|_| fs::read_to_string(data_dir.join("settings.default.ini")))
        .unwrap_or_default();
    let mut ini = parse_ini_sections(&base_raw);

    let set = |m: &mut BTreeMap<String, BTreeMap<String, String>>, s: &str, k: &str, v: String| {
        m.entry(s.to_string())
            .or_default()
            .insert(k.to_string(), v);
    };
    let b = |v: bool| if v { "1".to_string() } else { "0".to_string() };

    set(&mut ini, "Subtitles", "Enabled", b(cfg.enabled));
    set(&mut ini, "Subtitles", "DualVoices", b(cfg.dual_voices));
    set(&mut ini, "Subtitles", "DialogueHoldMs", cfg.dialogue_hold_ms.to_string());
    set(&mut ini, "Subtitles", "Outline", cfg.outline.to_string());
    set(&mut ini, "Subtitles", "Backdrop", b(cfg.backdrop));
    set(&mut ini, "Subtitles", "Ambient", b(cfg.ambient));
    set(&mut ini, "Subtitles", "Officers", b(cfg.officers));
    set(&mut ini, "Subtitles", "Central", b(cfg.central));
    set(&mut ini, "Subtitles", "Air", b(cfg.air));

    set(&mut ini, "Dialogue", "X", cfg.dialogue_x.to_string());
    set(&mut ini, "Dialogue", "Y", cfg.dialogue_y.to_string());
    set(&mut ini, "Dialogue", "Size", cfg.dialogue_size.to_string());
    set(&mut ini, "Dialogue", "Opacity", cfg.dialogue_opacity.to_string());
    set(&mut ini, "Dialogue", "Language", cfg.dialogue_language.to_string());

    set(&mut ini, "Radio", "Enabled", b(cfg.radio_enabled));
    set(&mut ini, "Lyrics", "Enabled", b(cfg.lyrics_enabled));
    set(&mut ini, "Dispatch", "Enabled", b(cfg.dispatch_enabled));

    let mut out = String::new();
    for (sec, kv) in &ini {
        if sec.is_empty() {
            continue;
        }
        out.push_str(&format!("[{sec}]\r\n"));
        for (k, v) in kv {
            out.push_str(&format!("{k}={v}\r\n"));
        }
        out.push_str("\r\n");
    }
    fs::write(&path, out).with_context(|| format!("settings.ini 저장 실패: {}", path.display()))?;
    Ok("Vice-Kor-Sub 자막 설정을 저장했습니다.".into())
}

/// Helper for checking if a ZIP contains Vice-Kor-Sub payload without full extraction.
pub fn zip_contains_vice_kor_sub(names: &[String]) -> bool {
    names
        .iter()
        .any(|n| n.to_ascii_lowercase().ends_with("vicesubnative.asi"))
}

/// Helper to read a small text entry inside a zip (unused externally, kept private).
#[allow(dead_code)]
fn read_entry_string<R: Read>(mut r: R) -> String {
    let mut s = String::new();
    let _ = r.read_to_string(&mut s);
    s
}
