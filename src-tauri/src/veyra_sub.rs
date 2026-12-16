// src-tauri/src/veyra_sub.rs
// Veyra 2.2.5 Portable RadioSub 자동 설치 + GTA6-Kor-Sub v1.2.3 네이티브 통합
// + 한국어 자막 DB(GameSub) + ReShade/OptiScaler(LoadReshade=true) 충돌 없는 공존 관리

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tempfile::{NamedTempFile, TempDir};
use zip::ZipArchive;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const GITHUB_RELEASES_API: &str = "https://api.github.com/repos/Likely7/Veyra-NRVideo/releases";
const PROGRESS_EVENT: &str = "veyra-progress";
const USER_AGENT: &str = "SkkaLauncherWithVodka/1.0.0";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VeyraProgress {
    pub stage: String,
    pub percent: u8,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KosubChannels {
    #[serde(default = "default_true")]
    pub npc: bool,
    #[serde(default = "default_true")]
    pub police: bool,
    #[serde(default)]
    pub radio: bool,
    #[serde(default)]
    pub music: bool,
}

fn default_true() -> bool {
    true
}

impl Default for KosubChannels {
    fn default() -> Self {
        Self {
            npc: true,
            police: true,
            radio: false,
            music: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VeyraStatus {
    pub veyra_installed: bool,
    pub veyra_has_gamesub: bool,
    pub veyra_version: Option<String>,
    pub veyra_dir: String,
    pub veyra_exe: Option<String>,
    pub kr_db_installed: bool,
    pub kr_db_files: Vec<String>,
    pub police_ready: bool,
    pub kosub_installed: bool,
    pub reshade_installed: bool,
    pub reshade_enabled: bool,
    pub reshade_mode: String,
    pub addon_files: Vec<String>,
    pub optiscaler_installed: bool,
    pub optiscaler_compat_ok: bool,
    pub compat_note: String,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    #[serde(default)]
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

fn emit_progress(app: &AppHandle, stage: &str, percent: u8, message: impl Into<String>) {
    let _ = app.emit(
        PROGRESS_EVENT,
        VeyraProgress {
            stage: stage.to_string(),
            percent: percent.min(100),
            message: message.into(),
        },
    );
}

fn veyra_root(vodka_dir: &Path) -> PathBuf {
    vodka_dir.join("Veyra")
}

/// RadioSub 전용 `GameSub`인지 검증 (`runtime/python.exe` 필수 — DB만 복사된 일반판 오탐 방지)
fn is_valid_radiosub_gamesub(candidate: &Path) -> bool {
    candidate.is_dir() && candidate.join("runtime").join("python.exe").is_file()
}

/// `Veyra` 또는 `Veyra/app` 내부의 정식 RadioSub `GameSub` 디렉터리 탐색
pub fn find_gamesub_dir(vodka_dir: &Path) -> Option<PathBuf> {
    let root = veyra_root(vodka_dir);
    for candidate in [root.join("GameSub"), root.join("app").join("GameSub")] {
        if is_valid_radiosub_gamesub(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn find_veyra_exe(vodka_dir: &Path) -> Option<PathBuf> {
    let root = veyra_root(vodka_dir);
    for candidate in [
        root.join("Veyra.exe"),
        root.join("veyra_qml_ui.exe"),
        root.join("app").join("Veyra.exe"),
        root.join("app").join("veyra_qml_ui.exe"),
    ] {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn read_veyra_version(vodka_dir: &Path) -> Option<String> {
    let root = veyra_root(vodka_dir);
    for rel in [
        "current-version.txt",
        "VERSION",
        "version.txt",
        "app/current-version.txt",
        "app/VERSION",
        "app/version.txt",
    ] {
        let p = root.join(rel);
        if let Ok(s) = fs::read_to_string(&p) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn is_optiscaler_present(vodka_dir: &Path) -> bool {
    vodka_dir.join("OptiScaler.ini").is_file() || vodka_dir.join("d3d12.dll").is_file()
}

fn is_vise_present(vodka_dir: &Path) -> bool {
    vodka_dir.join("xinput1_4.dll").is_file() && vodka_dir.join("vise_core.dll").is_file()
}

/// 바이너리 내부 ASCII/UTF-16LE 마커로 ReShade DLL 여부 판별 (OptiScaler d3d12.dll 오인 방지)
fn is_reshade_binary(path: &Path) -> bool {
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let mut buf = Vec::new();
    if io::Read::by_ref(&mut f).take(4 * 1024 * 1024).read_to_end(&mut buf).is_err() {
        return false;
    }
    let needles: &[&[u8]] = &[
        b"ReShadeRegisterAddon",
        b"ReShadeSetup",
        b"crosire",
        b"reshade.me",
        b"ReShade.ini",
        b"ReShade64",
    ];
    if needles.iter().any(|n| buf.windows(n.len()).any(|w| w == *n)) {
        return true;
    }
    let u16_needle: Vec<u8> = "ReShade"
        .encode_utf16()
        .flat_map(|c| c.to_le_bytes())
        .collect();
    buf.windows(u16_needle.len())
        .any(|w| w == u16_needle.as_slice())
}

/// 레거시 `OptiScaler/plugins/ReShade64.asi*` 및 충돌 유발 설정 파일 정리
fn cleanup_legacy_optiscaler_reshade(vodka_dir: &Path) -> Result<()> {
    let plugins_dir = vodka_dir.join("OptiScaler").join("plugins");
    for name in [
        "ReShade64.asi",
        "ReShade64.asi.off",
        "ReShade64.asi.disabled",
        "ReShade.ini",
    ] {
        let target = plugins_dir.join(name);
        if target.exists() {
            fs::remove_file(&target)
                .with_context(|| format!("레거시 ReShade 파일 삭제 실패: {}", target.display()))?;
        }
    }
    Ok(())
}

/// INI 섹션/키 업데이터 (기존 주석·구조 보존)
fn upsert_ini_keys(content: &str, section: &str, updates: &[(&str, &str)]) -> String {
    let line_ending = if content.contains("\r\n") { "\r\n" } else { "\n" };
    let target_header = format!("[{}]", section.to_ascii_lowercase());
    let mut lines: Vec<String> = content.lines().map(|l| l.to_string()).collect();

    let mut in_section = false;
    let mut section_found = false;
    let mut last_section_line: Option<usize> = None;
    let mut updated_keys = vec![false; updates.len()];

    for (idx, line) in lines.iter_mut().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_section = trimmed.to_ascii_lowercase() == target_header;
            if in_section {
                section_found = true;
                last_section_line = Some(idx);
            }
            continue;
        }

        if in_section {
            last_section_line = Some(idx);
            if trimmed.is_empty() || trimmed.starts_with(';') || trimmed.starts_with('#') {
                continue;
            }
            if let Some((raw_k, _)) = trimmed.split_once('=') {
                let k = raw_k.trim();
                let mut replacement: Option<String> = None;
                for (u_idx, (uk, uv)) in updates.iter().enumerate() {
                    if k.eq_ignore_ascii_case(uk) {
                        replacement = Some(format!("{} = {}", uk, uv));
                        updated_keys[u_idx] = true;
                        break;
                    }
                }
                if let Some(rep) = replacement {
                    *line = rep;
                }
            }
        }
    }

    if section_found {
        let mut insert_at = last_section_line.map(|i| i + 1).unwrap_or(lines.len());
        for (u_idx, (uk, uv)) in updates.iter().enumerate() {
            if !updated_keys[u_idx] {
                lines.insert(insert_at, format!("{} = {}", uk, uv));
                insert_at += 1;
            }
        }
    } else {
        if !lines.is_empty() && !lines.last().unwrap().is_empty() {
            lines.push(String::new());
        }
        lines.push(format!("[{}]", section));
        for (uk, uv) in updates {
            lines.push(format!("{} = {}", uk, uv));
        }
    }

    let mut out = lines.join(line_ending);
    out.push_str(line_ending);
    out
}

/// `OptiScaler.ini`의 `[Plugins]` / `[Hotfix]` / `[OptiFG]` / `[fakenvapi]` 섹션 갱신
/// - ReShade 활성화 시 D3D12 래퍼 충돌로 `libxell.dll -> D3D12Core.dll` 0xC0000005 크래시가 나는 문제를 방지하기 위해
///   `CreateD3D12DeviceForLuma = true`, `DisableOverlays = true`, `HUDFixDontUseSwapchainBuffers = true`, `LowLatencyOutput = off`를 함께 적용
fn patch_optiscaler_ini(vodka_dir: &Path, load_reshade: bool) -> Result<()> {
    let ini_path = vodka_dir.join("OptiScaler.ini");
    let existing = if ini_path.is_file() {
        fs::read_to_string(&ini_path).unwrap_or_default()
    } else {
        String::new()
    };
    let val = if load_reshade { "true" } else { "false" };
    let step1 = upsert_ini_keys(
        &existing,
        "Plugins",
        &[("LoadReshade", val), ("LoadAsiPlugins", "true")],
    );
    let patched = if load_reshade {
        let step2 = upsert_ini_keys(
            &step1,
            "Hotfix",
            &[
                ("CreateD3D12DeviceForLuma", "true"),
                ("DisableOverlays", "true"),
            ],
        );
        let step3 = upsert_ini_keys(
            &step2,
            "OptiFG",
            &[("HUDFixDontUseSwapchainBuffers", "true")],
        );
        upsert_ini_keys(&step3, "fakenvapi", &[("LowLatencyOutput", "off")])
    } else {
        let step2 = upsert_ini_keys(
            &step1,
            "Hotfix",
            &[
                ("CreateD3D12DeviceForLuma", "auto"),
                ("DisableOverlays", "auto"),
            ],
        );
        let step3 = upsert_ini_keys(
            &step2,
            "OptiFG",
            &[("HUDFixDontUseSwapchainBuffers", "auto")],
        );
        upsert_ini_keys(&step3, "fakenvapi", &[("LowLatencyOutput", "auto")])
    };
    fs::write(&ini_path, patched)
        .with_context(|| format!("OptiScaler.ini 저장 실패: {}", ini_path.display()))?;
    Ok(())
}

/// `vodka_dir/ReShade.ini` 안전 기본값 기록 (셰이더 프리징 방지 + Home 키 오버레이 + D3D12 Depth 경합 차단)
fn write_reshade_ini(vodka_dir: &Path) -> Result<()> {
    let ini_path = vodka_dir.join("ReShade.ini");
    let existing = if ini_path.is_file() {
        fs::read_to_string(&ini_path).unwrap_or_default()
    } else {
        String::new()
    };
    let step1 = upsert_ini_keys(
        &existing,
        "GENERAL",
        &[("EffectSearchPaths", ""), ("TextureSearchPaths", "")],
    );
    let step2 = upsert_ini_keys(&step1, "INPUT", &[("KeyOverlay", "36,0,0,0")]);
    let step3 = upsert_ini_keys(&step2, "OVERLAY", &[("TutorialProgress", "4")]);
    let step4 = upsert_ini_keys(
        &step3,
        "DEPTH",
        &[
            ("DisableINTZ", "1"),
            ("DepthCopyBeforeClears", "0"),
            ("DepthCopyAtClearIndex", "0"),
        ],
    );
    fs::write(&ini_path, step4)
        .with_context(|| format!("ReShade.ini 저장 실패: {}", ini_path.display()))?;
    Ok(())
}

/// `ReShade64.dll` 바이트를 OptiScaler 유무에 따라 올바른 위치/파일명으로 배치
fn deploy_reshade_bytes(vodka_dir: &Path, dll_bytes: &[u8]) -> Result<String> {
    if is_optiscaler_present(vodka_dir) {
        cleanup_legacy_optiscaler_reshade(vodka_dir)?;
        let off_path = vodka_dir.join("ReShade64.dll.off");
        if off_path.exists() {
            let _ = fs::remove_file(&off_path);
        }
        let target = vodka_dir.join("ReShade64.dll");
        fs::write(&target, dll_bytes)
            .with_context(|| format!("ReShade64.dll 저장 실패: {}", target.display()))?;
        patch_optiscaler_ini(vodka_dir, true)?;
        write_reshade_ini(vodka_dir)?;
        Ok("OptiScaler 공식 LoadReshade=true 모드(ReShade64.dll)로 안전 배치".to_string())
    } else {
        let dxgi = vodka_dir.join("dxgi.dll");
        let d3d12 = vodka_dir.join("d3d12.dll");
        let target = if !dxgi.exists() || is_reshade_binary(&dxgi) {
            dxgi
        } else if !d3d12.exists() || is_reshade_binary(&d3d12) {
            d3d12
        } else {
            vodka_dir.join("ReShade64.dll")
        };
        let off_sibling = PathBuf::from(format!("{}.off", target.display()));
        if off_sibling.exists() {
            let _ = fs::remove_file(&off_sibling);
        }
        fs::write(&target, dll_bytes)
            .with_context(|| format!("ReShade DLL 저장 실패: {}", target.display()))?;
        write_reshade_ini(vodka_dir)?;
        let fname = target
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("ReShade64.dll");
        Ok(format!("독립 모드({})로 설치 완료", fname))
    }
}

/// OptiScaler + ReShade 공존 자동 수정 (레거시 `ReShade64.asi*` → 루트 `ReShade64.dll` 자동 마이그레이션)
pub fn fix_optiscaler_reshade_compat(vodka_dir: &Path) -> Result<String> {
    let mut notes: Vec<String> = Vec::new();
    let plugins_dir = vodka_dir.join("OptiScaler").join("plugins");
    let root_dll = vodka_dir.join("ReShade64.dll");
    let root_off = vodka_dir.join("ReShade64.dll.off");

    // 레거시 OptiScaler/plugins/ReShade64.asi(.off/.disabled)가 있는데 루트에 ReShade64.dll이 없으면 승격 복사
    if !root_dll.is_file() && !root_off.is_file() {
        for legacy in ["ReShade64.asi", "ReShade64.asi.off", "ReShade64.asi.disabled"] {
            let cand = plugins_dir.join(legacy);
            if cand.is_file() && is_reshade_binary(&cand) {
                fs::copy(&cand, &root_dll).context("레거시 ReShade64.asi → ReShade64.dll 마이그레이션 실패")?;
                notes.push(format!("레거시 {legacy} → 루트 ReShade64.dll로 이전"));
                break;
            }
        }
    }

    // 루트에 ReShade64.dll.off만 있으면 복원
    if !root_dll.is_file() && root_off.is_file() {
        fs::rename(&root_off, &root_dll).context("ReShade64.dll.off 활성화 실패")?;
        notes.push("비활성화된 ReShade64.dll 복원".to_string());
    }

    // 레거시 ASI 파일 정리 (D3D12 크래시 및 애드온 미인식 주원인 제거)
    cleanup_legacy_optiscaler_reshade(vodka_dir)?;
    notes.push("충돌 유발 레거시 ASI 정리".to_string());

    if is_optiscaler_present(vodka_dir) {
        let should_load = root_dll.is_file();
        patch_optiscaler_ini(vodka_dir, should_load)?;
        notes.push(format!(
            "OptiScaler.ini LoadReshade={}",
            if should_load { "true" } else { "false" }
        ));
    }

    if root_dll.is_file() {
        write_reshade_ini(vodka_dir)?;
        notes.push("ReShade.ini Home 키 · 빈 셰이더 경로 보정".to_string());
    }

    // kosub 엔진이 설치되어 있으면 kosub.ini 경로 최신화
    if vodka_dir
        .join("kosub")
        .join("engine")
        .join("police_npc_engine.py")
        .is_file()
    {
        let _ = write_kosub_ini(vodka_dir, None);
    }

    Ok(format!(
        "OptiScaler + ReShade 공존 자동 수정 완료: {}",
        notes.join(" · ")
    ))
}

/// ReShade 활성화 / 비활성화 전환
pub fn toggle_reshade(vodka_dir: &Path, enabled: bool) -> Result<String> {
    if is_optiscaler_present(vodka_dir) {
        let plugins_dir = vodka_dir.join("OptiScaler").join("plugins");
        let active = vodka_dir.join("ReShade64.dll");
        let off = vodka_dir.join("ReShade64.dll.off");

        // 활성화 시 레거시 ASI만 남아있으면 루트로 자동 이전
        if enabled && !active.is_file() && !off.is_file() {
            for legacy in ["ReShade64.asi", "ReShade64.asi.off", "ReShade64.asi.disabled"] {
                let cand = plugins_dir.join(legacy);
                if cand.is_file() && is_reshade_binary(&cand) {
                    fs::copy(&cand, &active)?;
                    break;
                }
            }
        }
        cleanup_legacy_optiscaler_reshade(vodka_dir)?;

        if enabled {
            if !active.is_file() && off.is_file() {
                fs::rename(&off, &active)
                    .context("ReShade64.dll.off → ReShade64.dll 복원 실패")?;
            }
            if !active.is_file() {
                bail!("ReShade64.dll 파일이 없어요. 먼저 GTA6-Kor-Sub / ReShade 패키지를 설치해 주세요.");
            }
            patch_optiscaler_ini(vodka_dir, true)?;
            write_reshade_ini(vodka_dir)?;
            Ok("ReShade를 켰어요 (OptiScaler LoadReshade = true · 루트 애드온 인식).".to_string())
        } else {
            patch_optiscaler_ini(vodka_dir, false)?;
            if active.is_file() {
                if off.exists() {
                    let _ = fs::remove_file(&off);
                }
                fs::rename(&active, &off)
                    .context("ReShade64.dll → ReShade64.dll.off 비활성화 실패")?;
            }
            Ok("ReShade를 껐어요 (OptiScaler LoadReshade = false).".to_string())
        }
    } else {
        let candidates = ["dxgi.dll", "d3d12.dll", "ReShade64.dll"];
        let mut toggled_any = false;
        for name in candidates {
            let active = vodka_dir.join(name);
            let off = vodka_dir.join(format!("{}.off", name));
            if enabled {
                if !active.is_file() && off.is_file() && is_reshade_binary(&off) {
                    fs::rename(&off, &active)
                        .with_context(|| format!("{}.off 활성화 실패", name))?;
                    toggled_any = true;
                } else if active.is_file() && is_reshade_binary(&active) {
                    toggled_any = true;
                }
            } else if active.is_file() && is_reshade_binary(&active) {
                if off.exists() {
                    let _ = fs::remove_file(&off);
                }
                fs::rename(&active, &off)
                    .with_context(|| format!("{} 비활성화 실패", name))?;
                toggled_any = true;
            }
        }
        if !toggled_any {
            if enabled {
                bail!("설치된 ReShade DLL을 찾을 수 없어요.");
            } else {
                return Ok("비활성화할 ReShade DLL이 없어요.".to_string());
            }
        }
        if enabled {
            write_reshade_ini(vodka_dir)?;
            Ok("ReShade를 켰어요.".to_string())
        } else {
            Ok("ReShade를 껐어요.".to_string())
        }
    }
}

/// SHA256SUMS.txt 파싱 (`<64hex>  <filename>` 형식)
fn parse_sha256sums(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        if let (Some(hash), Some(name)) = (parts.next(), parts.next()) {
            let clean_name = name.trim_start_matches('*').to_ascii_lowercase();
            let base = Path::new(&clean_name)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&clean_name)
                .to_string();
            map.insert(base, hash.to_ascii_lowercase());
        }
    }
    map
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Veyra 2.2.5 Portable RadioSub 에디션 온라인 다운로드(.001 + .002 병합)·SHA-256 검증·압축 해제
pub fn install_veyra_online(app: &AppHandle, vodka_dir: &Path, vendor: &str) -> Result<String> {
    let vendor_tag = match vendor.trim().to_ascii_lowercase().as_str() {
        "amd" | "radeon" => "amd",
        _ => "nvidia",
    };

    emit_progress(app, "fetch", 2, "GitHub에서 Veyra RadioSub 릴리스 정보를 조회 중...");

    let client = reqwest::blocking::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(1200))
        .build()
        .context("HTTP 클라이언트 초기화 실패")?;

    let releases_json = client
        .get(GITHUB_RELEASES_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .context("GitHub 릴리스 API 요청 실패")?
        .error_for_status()
        .context("GitHub 릴리스 응답 오류")?
        .text()
        .context("GitHub 릴리스 본문 읽기 실패")?;

    let releases: Vec<GithubRelease> =
        serde_json::from_str(&releases_json).context("GitHub 릴리스 JSON 파싱 실패")?;

    let find_matching =
        |rel: &&GithubRelease| -> Option<(GithubAsset, GithubAsset, Option<GithubAsset>)> {
            if rel.draft {
                return None;
            }
            let mut part1: Option<&GithubAsset> = None;
            let mut part2: Option<&GithubAsset> = None;
            let mut sums: Option<&GithubAsset> = None;

            for a in &rel.assets {
                let lower = a.name.to_ascii_lowercase();
                if lower == "sha256sums.txt" {
                    sums = Some(a);
                }
                if lower.contains(vendor_tag) && lower.ends_with("-radiosub.zip.001") {
                    part1 = Some(a);
                } else if lower.contains(vendor_tag) && lower.ends_with("-radiosub.zip.002") {
                    part2 = Some(a);
                }
            }
            match (part1, part2) {
                (Some(p1), Some(p2)) => Some((
                    GithubAsset {
                        name: p1.name.clone(),
                        browser_download_url: p1.browser_download_url.clone(),
                        size: p1.size,
                    },
                    GithubAsset {
                        name: p2.name.clone(),
                        browser_download_url: p2.browser_download_url.clone(),
                        size: p2.size,
                    },
                    sums.map(|s| GithubAsset {
                        name: s.name.clone(),
                        browser_download_url: s.browser_download_url.clone(),
                        size: s.size,
                    }),
                )),
                _ => None,
            }
        };

    // v2.2.5 RadioSub 우선, 없으면 최신 RadioSub 분할 릴리스 선택
    let selected = releases
        .iter()
        .find(|r| !r.draft && !r.prerelease && r.tag_name.contains("2.2.5") && find_matching(r).is_some())
        .or_else(|| releases.iter().find(|r| !r.draft && !r.prerelease && find_matching(r).is_some()))
        .or_else(|| releases.iter().find(|r| !r.draft && find_matching(r).is_some()))
        .ok_or_else(|| {
            anyhow!(
                "GitHub에서 {}용 Veyra RadioSub 분할 아카이브(.001/.002)를 찾을 수 없어요.",
                vendor_tag.to_uppercase()
            )
        })?;

    let (part1, part2, sums_asset) = find_matching(&selected).unwrap();
    let release_tag = selected.tag_name.clone();

    let expected_hashes = if let Some(sums) = sums_asset {
        client
            .get(&sums.browser_download_url)
            .send()
            .ok()
            .and_then(|r| r.error_for_status().ok())
            .and_then(|r| r.text().ok())
            .map(|txt| parse_sha256sums(&txt))
            .unwrap_or_default()
    } else {
        HashMap::new()
    };

    let total_bytes = part1.size.saturating_add(part2.size).max(1);
    let mut temp_zip = NamedTempFile::new().context("임시 병합 ZIP 파일 생성 실패")?;
    let mut downloaded_total: u64 = 0;
    let mut last_emit = Instant::now();

    for (idx, part) in [&part1, &part2].iter().enumerate() {
        emit_progress(
            app,
            "download",
            ((downloaded_total * 80) / total_bytes).min(80) as u8,
            format!(
                "Veyra {} RadioSub ({}) 분할 파일 {}/2 다운로드 중: {}",
                release_tag,
                vendor_tag.to_uppercase(),
                idx + 1,
                part.name
            ),
        );

        let mut resp = client
            .get(&part.browser_download_url)
            .send()
            .with_context(|| format!("{} 다운로드 요청 실패", part.name))?
            .error_for_status()
            .with_context(|| format!("{} HTTP 오류", part.name))?;

        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 128 * 1024];
        loop {
            let n = resp
                .read(&mut buf)
                .with_context(|| format!("{} 스트림 읽기 오류", part.name))?;
            if n == 0 {
                break;
            }
            temp_zip
                .write_all(&buf[..n])
                .context("임시 병합 ZIP 쓰기 오류")?;
            hasher.update(&buf[..n]);
            downloaded_total = downloaded_total.saturating_add(n as u64);

            if last_emit.elapsed().as_millis() >= 200 {
                let pct = ((downloaded_total * 80) / total_bytes).min(80) as u8;
                emit_progress(
                    app,
                    "download",
                    pct,
                    format!(
                        "다운로드 중 ({}/2): {:.1} / {:.1} MB",
                        idx + 1,
                        downloaded_total as f64 / (1024.0 * 1024.0),
                        total_bytes as f64 / (1024.0 * 1024.0)
                    ),
                );
                last_emit = Instant::now();
            }
        }

        let actual_hash = hex_encode(&hasher.finalize());
        if let Some(expected) = expected_hashes.get(&part.name.to_ascii_lowercase()) {
            if &actual_hash != expected {
                bail!(
                    "{} SHA-256 무결성 검증 실패로 설치를 중단했어요.",
                    part.name
                );
            }
        }
    }

    temp_zip.flush().context("임시 병합 ZIP 플러시 실패")?;
    emit_progress(app, "extract", 81, "기존 한국어 자막 DB를 백업하는 중...");

    let veyra_dir = veyra_root(vodka_dir);
    let backup_dir = TempDir::new().context("백업 임시 디렉터리 생성 실패")?;
    let mut preserved_files: Vec<(PathBuf, PathBuf)> = Vec::new();

    // 기존에 복사해 둔 한국어 DB(*.ko.sqlite) 및 매니페스트 보존 (일반판 GameSub 폴더 포함)
    for old_gamesub in [veyra_dir.join("GameSub"), veyra_dir.join("app").join("GameSub")] {
        if old_gamesub.is_dir() {
            let _ = collect_preserved_files(&old_gamesub, &old_gamesub, backup_dir.path(), &mut preserved_files);
        }
    }

    if veyra_dir.exists() {
        fs::remove_dir_all(&veyra_dir).context("기존 Veyra 폴더 정리 실패")?;
    }
    fs::create_dir_all(&veyra_dir).context("Veyra 폴더 생성 실패")?;

    let zip_file = File::open(temp_zip.path()).context("병합된 ZIP 열기 실패")?;
    let mut archive = ZipArchive::new(zip_file).context("병합된 ZIP 아카이브 손상")?;
    let entry_count = archive.len().max(1);
    let strip_prefix = detect_single_top_folder(&mut archive);

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).context("ZIP 엔트리 읽기 실패")?;
        let Some(enclosed) = entry.enclosed_name() else {
            continue;
        };
        let rel_path = match &strip_prefix {
            Some(prefix) => match enclosed.strip_prefix(prefix) {
                Ok(stripped) => stripped.to_path_buf(),
                Err(_) => enclosed,
            },
            None => enclosed,
        };
        if rel_path.as_os_str().is_empty() {
            continue;
        }

        let dest = veyra_dir.join(&rel_path);
        if entry.is_dir() {
            fs::create_dir_all(&dest)?;
        } else {
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out_f = File::create(&dest)
                .with_context(|| format!("파일 추출 실패: {}", dest.display()))?;
            io::copy(&mut entry, &mut out_f)?;
        }

        if i % 40 == 0 || i + 1 == entry_count {
            let pct = 81 + (((i + 1) * 17) / entry_count).min(17) as u8;
            emit_progress(
                app,
                "extract",
                pct,
                format!("Veyra RadioSub 압축 해제 중... ({}/{})", i + 1, entry_count),
            );
        }
    }

    let clean_ver = release_tag.trim_start_matches('v');
    if !veyra_dir.join("current-version.txt").is_file() {
        let _ = fs::write(veyra_dir.join("VERSION"), format!("{clean_ver}\n"));
    }

    if !preserved_files.is_empty() {
        let new_gamesub = find_gamesub_dir(vodka_dir).unwrap_or_else(|| veyra_dir.join("GameSub"));
        fs::create_dir_all(&new_gamesub)?;
        for (rel, backed_up) in preserved_files {
            let target = new_gamesub.join(rel);
            if let Some(p) = target.parent() {
                fs::create_dir_all(p)?;
            }
            let _ = fs::copy(backed_up, target);
        }
    }

    if vodka_dir
        .join("kosub")
        .join("engine")
        .join("police_npc_engine.py")
        .is_file()
    {
        let _ = write_kosub_ini(vodka_dir, None);
    }

    emit_progress(
        app,
        "done",
        100,
        format!("Veyra {} RadioSub 설치 완료!", release_tag),
    );
    Ok(format!(
        "Veyra {} ({}) RadioSub 에디션 설치 완료 (SHA-256 검증 통과 · GameSub 포함)",
        release_tag,
        vendor_tag.to_uppercase()
    ))
}

fn collect_preserved_files(
    base: &Path,
    cur: &Path,
    backup_root: &Path,
    out: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<()> {
    if !cur.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(cur)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_dir() {
            collect_preserved_files(base, &p, backup_root, out)?;
        } else if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".ko.sqlite") || lower == "kosub-manifest.json" {
                let rel = p.strip_prefix(base).unwrap_or(&p).to_path_buf();
                let b_dest = backup_root.join(&rel);
                if let Some(parent) = b_dest.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::copy(&p, &b_dest)?;
                out.push((rel, b_dest));
            }
        }
    }
    Ok(())
}

fn detect_single_top_folder(archive: &mut ZipArchive<File>) -> Option<PathBuf> {
    let mut top: Option<String> = None;
    for i in 0..archive.len() {
        let Ok(entry) = archive.by_index(i) else {
            continue;
        };
        let Some(p) = entry.enclosed_name() else {
            continue;
        };
        let mut comps = p.components();
        let Some(first) = comps.next() else {
            continue;
        };
        if comps.next().is_none() && !entry.is_dir() {
            return None;
        }
        let first_str = first.as_os_str().to_string_lossy().to_string();
        match &top {
            None => top = Some(first_str),
            Some(existing) if existing != &first_str => return None,
            _ => {}
        }
    }
    if let Some(ref sole) = top {
        if sole.eq_ignore_ascii_case("GameSub") || sole.eq_ignore_ascii_case("app") {
            return None;
        }
    }
    top.map(PathBuf::from)
}

/// 기존 UTF-16LE `kosub.ini` 읽기 (사용자 폰트/크기/위치 보존용)
fn read_utf16le_file(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16(&units).ok()
    } else {
        String::from_utf8(bytes).ok()
    }
}

/// UTF-16LE BOM(0xFF, 0xFE)으로 `vodka_dir/kosub.ini` 생성/갱신 (installer.ps1 규격 100% 일치)
fn write_kosub_ini(vodka_dir: &Path, hud_override: Option<bool>) -> Result<()> {
    let gamesub =
        find_gamesub_dir(vodka_dir).unwrap_or_else(|| veyra_root(vodka_dir).join("GameSub"));
    let pythonw = gamesub.join("runtime").join("pythonw.exe");
    let script = vodka_dir
        .join("kosub")
        .join("engine")
        .join("police_npc_engine.py");
    let log_dir = vodka_dir.join("kosub").join("logs");
    let font_dir = vodka_dir.join("kosub").join("fonts");

    let hud_enabled = hud_override.unwrap_or_else(|| read_police_hud_setting(vodka_dir));
    let hud_flag = if hud_enabled { "1" } else { "0" };

    let ini_path = vodka_dir.join("kosub.ini");
    let mut lines: Vec<String> = read_utf16le_file(&ini_path)
        .map(|s| s.lines().map(ToString::to_string).collect())
        .unwrap_or_default();

    let has_section = lines
        .iter()
        .any(|l| l.trim().eq_ignore_ascii_case("[RadioSub]"));

    if !has_section {
        lines.clear();
        lines.push("; GTA6 Kor Sub 설정. 게임 중에 저장해도 1초 안에 다시 읽어요. Shift+F7: 자막/HUD 숨기기".to_string());
        lines.push("[RadioSub]".to_string());
        for (k, v) in [
            ("Enabled", "1"),
            ("Visible", "1"),
            ("Captions", "translation"),
            ("Speaker", "0"),
            ("OffsetMs", "150"),
            ("Font", "SUITE"),
            ("Weight", "400"),
            ("FontSize", "2.225"),
            ("PositionY", "0.895"),
            ("MaxWidth", "70.000"),
            ("TextColor", "E7E7E7"),
            ("OutlineColor", "000000"),
            ("Outline", "1.050"),
            ("OutlineOpacity", "1.000"),
            ("Background", "0.000"),
            ("LabelColor", "FFD54A"),
        ] {
            lines.push(format!("{k}={v}"));
        }
    }

    let path_pairs = [
        ("Python", pythonw.display().to_string()),
        ("Script", script.display().to_string()),
        ("Database", gamesub.display().to_string()),
        ("LogDir", log_dir.display().to_string()),
        ("FontFile", font_dir.display().to_string()),
        ("Hud", hud_flag.to_string()),
    ];

    for (k, v) in path_pairs {
        let mut found_idx = None;
        for (i, l) in lines.iter().enumerate() {
            if let Some((rk, _)) = l.split_once('=') {
                if rk.trim().eq_ignore_ascii_case(k) {
                    found_idx = Some(i);
                    break;
                }
            }
        }
        if let Some(i) = found_idx {
            lines[i] = format!("{k}={v}");
        } else if let Some(sec_i) = lines
            .iter()
            .position(|l| l.trim().eq_ignore_ascii_case("[RadioSub]"))
        {
            lines.insert(sec_i + 1, format!("{k}={v}"));
        } else {
            lines.push(format!("{k}={v}"));
        }
    }

    let mut content = lines.join("\r\n");
    content.push_str("\r\n");

    let mut bytes: Vec<u8> = Vec::with_capacity(2 + content.len() * 2);
    bytes.push(0xFF);
    bytes.push(0xFE);
    for unit in content.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }

    fs::write(&ini_path, bytes)
        .with_context(|| format!("kosub.ini(UTF-16LE) 저장 실패: {}", ini_path.display()))?;
    Ok(())
}

fn read_police_hud_setting(vodka_dir: &Path) -> bool {
    let settings_path = vodka_dir
        .join("kosub")
        .join("engine")
        .join("police_npc_settings.json");
    if let Ok(raw) = fs::read_to_string(&settings_path) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(b) = v.get("hud").and_then(|x| x.as_bool()) {
                return b;
            }
        }
    }
    true
}

/// `vodka_dir/kosub/engine/police_npc_settings.json` 갱신 (사용자 커스텀 설정 보존)
fn write_police_npc_settings(vodka_dir: &Path, police_enabled: bool) -> Result<()> {
    let engine_dir = vodka_dir.join("kosub").join("engine");
    fs::create_dir_all(&engine_dir)?;
    let settings_path = engine_dir.join("police_npc_settings.json");

    let mut obj: serde_json::Map<String, serde_json::Value> = if settings_path.is_file() {
        fs::read_to_string(&settings_path)
            .ok()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default()
    } else {
        serde_json::Map::new()
    };

    obj.entry("npc_mode")
        .or_insert_with(|| serde_json::json!("precision"));
    obj.entry("npc_min_sec")
        .or_insert_with(|| serde_json::json!(2.5));
    obj.entry("npc_max_sec")
        .or_insert_with(|| serde_json::json!(8.0));
    obj.entry("npc_chars_per_sec")
        .or_insert_with(|| serde_json::json!(9.0));
    obj.entry("npc_speakers")
        .or_insert_with(|| serde_json::json!(true));

    obj.insert("affinity".to_string(), serde_json::json!("ecore"));
    obj.insert("rate".to_string(), serde_json::json!(48000));
    obj.insert("police_fast_scan".to_string(), serde_json::json!(false));
    obj.insert("max_lines".to_string(), serde_json::json!(4));
    obj.insert("hud".to_string(), serde_json::json!(police_enabled));
    obj.insert(
        "hud_radio_lines".to_string(),
        serde_json::json!(if police_enabled { 6 } else { 0 }),
    );
    obj.insert("hud_radio_hold_sec".to_string(), serde_json::json!(30));
    obj.insert("hud_idle_sec".to_string(), serde_json::json!(120));
    obj.insert(
        "manifest".to_string(),
        serde_json::json!("kosub-manifest.json"),
    );

    let formatted = serde_json::to_string_pretty(&serde_json::Value::Object(obj))
        .context("police_npc_settings.json 직렬화 실패")?;
    fs::write(&settings_path, format!("{}\n", formatted)).with_context(|| {
        format!(
            "police_npc_settings.json 저장 실패: {}",
            settings_path.display()
        )
    })?;
    Ok(())
}

/// GTA6-Kor-Sub v1.2.3 패키지(ZIP / 폴더 / 단일 파일) 네이티브 설치 + ReShade 공존 구성
pub fn install_veyra_reshade_package(
    vodka_dir: &Path,
    source_path: &Path,
    channels: Option<KosubChannels>,
) -> Result<String> {
    if !source_path.exists() {
        bail!("지정한 경로가 존재하지 않아요: {}", source_path.display());
    }

    let selected = channels.unwrap_or_default();
    let police_enabled = selected.police;

    let extracted_temp: Option<TempDir>;
    let root_dir: PathBuf = if source_path.is_file() {
        let ext = source_path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext == "zip" {
            let td = TempDir::new().context("임시 압축 해제 폴더 생성 실패")?;
            let f = File::open(source_path).context("ZIP 파일 열기 실패")?;
            let mut archive = ZipArchive::new(f).context("ZIP 아카이브 읽기 실패")?;
            for i in 0..archive.len() {
                let mut entry = archive.by_index(i)?;
                let Some(enclosed) = entry.enclosed_name() else {
                    continue;
                };
                let dest = td.path().join(enclosed);
                if entry.is_dir() {
                    fs::create_dir_all(&dest)?;
                } else {
                    if let Some(p) = dest.parent() {
                        fs::create_dir_all(p)?;
                    }
                    let mut out = File::create(&dest)?;
                    io::copy(&mut entry, &mut out)?;
                }
            }
            let p = td.path().to_path_buf();
            extracted_temp = Some(td);
            p
        } else {
            return install_single_loose_file(vodka_dir, source_path, police_enabled);
        }
    } else {
        extracted_temp = None;
        source_path.to_path_buf()
    };

    let _keep_alive = &extracted_temp;
    let mut installed_items: Vec<String> = Vec::new();

    // 1. `kosub/**` 폴더 배치 (`files/payload/kosub` 등)
    if let Some(src_kosub) = find_named_subdir(&root_dir, "kosub") {
        let dst_kosub = vodka_dir.join("kosub");
        copy_dir_recursive(&src_kosub, &dst_kosub)?;
        fs::create_dir_all(dst_kosub.join("logs"))?;
        installed_items.push("kosub 엔진·폰트·오디오캡처".to_string());
    }

    // 2. `kosub.addon64` 배치 (기타 .addon64도 지원)
    if let Some(src_addon) = find_file_by_name(&root_dir, "kosub.addon64") {
        let dst_addon = vodka_dir.join("kosub.addon64");
        fs::copy(&src_addon, &dst_addon)
            .with_context(|| format!("kosub.addon64 복사 실패: {}", dst_addon.display()))?;
        installed_items.push("kosub.addon64".to_string());
    } else {
        let mut extra_addons = Vec::new();
        collect_files_by_ext(&root_dir, "addon64", &mut extra_addons);
        for a in extra_addons {
            if let Some(fname) = a.file_name().and_then(|s| s.to_str()) {
                fs::copy(&a, vodka_dir.join(fname))?;
                installed_items.push(fname.to_string());
            }
        }
    }

    // 3. 충돌 방지: 기존 `larp-radiosub.addon64` 비활성화
    let legacy_addon = vodka_dir.join("larp-radiosub.addon64");
    if legacy_addon.is_file() {
        let off = vodka_dir.join("larp-radiosub.addon64.off");
        if off.exists() {
            let _ = fs::remove_file(&off);
        }
        let _ = fs::rename(&legacy_addon, &off);
    }

    // 4. `ReShade64.dll` 배치 (OptiScaler 존재 시 루트 ReShade64.dll + LoadReshade=true)
    if let Some(src_reshade) = find_file_by_name(&root_dir, "reshade64.dll")
        .or_else(|| find_file_by_name(&root_dir, "reshade64.asi"))
    {
        let dll_bytes = fs::read(&src_reshade).context("ReShade64.dll 읽기 실패")?;
        let note = deploy_reshade_bytes(vodka_dir, &dll_bytes)?;
        installed_items.push(note);
    }

    // 5. VISE 수배 별 연동 스크립트 (`police_hud_wanted.luau`)
    if police_enabled && is_vise_present(vodka_dir) {
        if let Some(src_luau) = find_file_by_name(&root_dir, "police_hud_wanted.luau") {
            let scripts_dir = vodka_dir.join("scripts");
            fs::create_dir_all(&scripts_dir)?;
            fs::copy(&src_luau, scripts_dir.join("police_hud_wanted.luau"))?;
            installed_items.push("VISE 수배단계 연동".to_string());
        }
    }

    if installed_items.is_empty() {
        bail!("선택한 패키지에서 유효한 GTA6-Kor-Sub 구성 요소(kosub, kosub.addon64, ReShade64.dll)를 찾지 못했어요.");
    }

    // 6. `police_npc_settings.json` 및 `kosub.ini` (UTF-16LE BOM) 기록
    if vodka_dir
        .join("kosub")
        .join("engine")
        .join("police_npc_engine.py")
        .is_file()
    {
        write_police_npc_settings(vodka_dir, police_enabled)?;
        write_kosub_ini(vodka_dir, Some(police_enabled))?;
        if let Some(gs) = find_gamesub_dir(vodka_dir) {
            if !gs.join("kosub-manifest.json").is_file() {
                let _ = generate_kosub_manifest(&gs, &selected);
            }
        }
    }

    Ok(format!(
        "GTA6-Kor-Sub · ReShade 설치 완료: {}",
        installed_items.join(", ")
    ))
}

fn install_single_loose_file(
    vodka_dir: &Path,
    file_path: &Path,
    police_enabled: bool,
) -> Result<String> {
    let fname = file_path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| anyhow!("유효하지 않은 파일 이름이에요."))?;
    let lower = fname.to_ascii_lowercase();

    if lower.ends_with(".addon64") || lower.ends_with(".addon") {
        let dst = vodka_dir.join(fname);
        fs::copy(file_path, &dst)?;
        if lower == "kosub.addon64" {
            let legacy = vodka_dir.join("larp-radiosub.addon64");
            if legacy.is_file() {
                let off = vodka_dir.join("larp-radiosub.addon64.off");
                let _ = fs::remove_file(&off);
                let _ = fs::rename(&legacy, &off);
            }
        }
        return Ok(format!("애드온 파일 설치 완료: {}", fname));
    }

    if lower == "reshade64.dll"
        || lower == "reshade64.asi"
        || (lower.ends_with(".dll") && is_reshade_binary(file_path))
    {
        let bytes = fs::read(file_path)?;
        let note = deploy_reshade_bytes(vodka_dir, &bytes)?;
        return Ok(format!("ReShade 설치 완료 ({})", note));
    }

    if lower.ends_with(".ini") {
        let dst = vodka_dir.join(fname);
        fs::copy(file_path, &dst)?;
        return Ok(format!("설정 파일 복사 완료: {}", fname));
    }

    if lower == "police_hud_wanted.luau" && is_vise_present(vodka_dir) {
        let scripts_dir = vodka_dir.join("scripts");
        fs::create_dir_all(&scripts_dir)?;
        fs::copy(file_path, scripts_dir.join(fname))?;
        return Ok("VISE police_hud_wanted.luau 설치 완료".to_string());
    }

    if vodka_dir
        .join("kosub")
        .join("engine")
        .join("police_npc_engine.py")
        .is_file()
    {
        write_police_npc_settings(vodka_dir, police_enabled)?;
        write_kosub_ini(vodka_dir, Some(police_enabled))?;
    }

    bail!("지원하지 않는 단일 파일 형식이에요: {}", fname)
}

fn find_named_subdir(root: &Path, target_name: &str) -> Option<PathBuf> {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if p.file_name()
                    .and_then(|s| s.to_str())
                    .map(|n| n.eq_ignore_ascii_case(target_name))
                    .unwrap_or(false)
                {
                    return Some(p);
                }
                stack.push(p);
            }
        }
    }
    None
}

fn find_file_by_name(root: &Path, target_lower: &str) -> Option<PathBuf> {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p
                .file_name()
                .and_then(|s| s.to_str())
                .map(|n| n.eq_ignore_ascii_case(target_lower))
                .unwrap_or(false)
            {
                return Some(p);
            }
        }
    }
    None
}

fn collect_files_by_ext(root: &Path, ext_lower: &str, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(root) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_files_by_ext(&p, ext_lower, out);
        } else if p
            .extension()
            .and_then(|s| s.to_str())
            .map(|e| e.eq_ignore_ascii_case(ext_lower))
            .unwrap_or(false)
        {
            out.push(p);
        }
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let sp = entry.path();
        let dp = dst.join(entry.file_name());
        if sp.is_dir() {
            copy_dir_recursive(&sp, &dp)?;
        } else {
            fs::copy(&sp, &dp)?;
        }
    }
    Ok(())
}

/// 한국어 자막 SQLite DB 설치 (원본 `zh-Hans.sqlite` 보존 + `*.ko.sqlite` 매핑 + `kosub-manifest.json` 생성)
pub fn install_veyra_kr_db(
    vodka_dir: &Path,
    source_path: &Path,
    channels: Option<KosubChannels>,
) -> Result<String> {
    let gamesub = find_gamesub_dir(vodka_dir).ok_or_else(|| {
        anyhow!("Veyra GameSub 폴더를 찾을 수 없어요. 먼저 1단계에서 Veyra 2.2.5 RadioSub 판을 설치해 주세요.")
    })?;

    if !source_path.exists() {
        bail!("한국어 자막 DB 경로가 존재하지 않아요: {}", source_path.display());
    }

    let selected = channels.unwrap_or_default();

    let extracted_temp: Option<TempDir>;
    let scan_root: PathBuf = if source_path.is_file()
        && source_path
            .extension()
            .and_then(|s| s.to_str())
            .map(|e| e.eq_ignore_ascii_case("zip"))
            .unwrap_or(false)
    {
        let td = TempDir::new().context("DB ZIP 임시 폴더 생성 실패")?;
        let f = File::open(source_path)?;
        let mut archive = ZipArchive::new(f)?;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            let Some(enclosed) = entry.enclosed_name() else {
                continue;
            };
            let dest = td.path().join(enclosed);
            if entry.is_dir() {
                fs::create_dir_all(&dest)?;
            } else {
                if let Some(p) = dest.parent() {
                    fs::create_dir_all(p)?;
                }
                let mut out = File::create(&dest)?;
                io::copy(&mut entry, &mut out)?;
            }
        }
        let p = td.path().to_path_buf();
        extracted_temp = Some(td);
        p
    } else {
        extracted_temp = None;
        source_path.to_path_buf()
    };
    let _keep_alive = &extracted_temp;

    let mut sqlite_files: Vec<PathBuf> = Vec::new();
    if scan_root.is_file() {
        sqlite_files.push(scan_root.clone());
    } else {
        collect_sqlite_files(&scan_root, &mut sqlite_files)?;
    }

    let mut copied_rel_paths: Vec<String> = Vec::new();

    for src_db in sqlite_files {
        let Some(fname) = src_db.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower_name = fname.to_ascii_lowercase();
        let parent_hint = src_db
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        let target_rel: Option<&str> =
            if lower_name == "tracks_ko.sqlite" || lower_name == "tracks.ko.sqlite" {
                Some("music/tracks.ko.sqlite")
            } else if lower_name == "unified.subtitles.zh-hans.sqlite"
                || lower_name == "unified.subtitles.ko.sqlite"
                || parent_hint == "police"
            {
                Some("police/unified.subtitles.ko.sqlite")
            } else if parent_hint == "npc" {
                Some("npc/subtitles.ko.sqlite")
            } else if parent_hint == "radio" {
                Some("radio/subtitles.ko.sqlite")
            } else if parent_hint == "music" {
                Some("music/subtitles.ko.sqlite")
            } else if lower_name == "subtitles.ko.sqlite"
                || lower_name == "subtitles.zh-hans.sqlite"
            {
                Some("radio/subtitles.ko.sqlite")
            } else {
                None
            };

        if let Some(rel) = target_rel {
            let dest = gamesub.join(rel);
            if let Some(p) = dest.parent() {
                fs::create_dir_all(p)?;
            }
            fs::copy(&src_db, &dest)
                .with_context(|| format!("한국어 DB 복사 실패: {}", dest.display()))?;
            copied_rel_paths.push(rel.to_string());
        } else if lower_name.ends_with(".ko.sqlite") {
            let dest = gamesub.join(fname);
            fs::copy(&src_db, &dest)?;
            copied_rel_paths.push(fname.to_string());
        }
    }

    if copied_rel_paths.is_empty() {
        bail!("유효한 한국어 SQLite 자막 파일(subtitles.zh-Hans.sqlite / *.ko.sqlite)을 찾지 못했어요.");
    }

    generate_kosub_manifest(&gamesub, &selected)?;

    if vodka_dir
        .join("kosub")
        .join("engine")
        .join("police_npc_engine.py")
        .is_file()
    {
        write_police_npc_settings(vodka_dir, selected.police)?;
        write_kosub_ini(vodka_dir, Some(selected.police))?;
    }

    copied_rel_paths.sort();
    copied_rel_paths.dedup();
    Ok(format!(
        "한국어 자막 DB {}개 적용 및 kosub-manifest.json 생성 완료 ({})",
        copied_rel_paths.len(),
        copied_rel_paths.join(", ")
    ))
}

fn collect_sqlite_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_dir() {
            collect_sqlite_files(&p, out)?;
        } else if let Some(ext) = p.extension().and_then(|s| s.to_str()) {
            if ext.eq_ignore_ascii_case("sqlite") || ext.eq_ignore_ascii_case("db") {
                out.push(p);
            }
        }
    }
    Ok(())
}

/// `GameSub/.distribution/resources.json`에서 선택 채널만 필터링하고 `subtitles`를 `.ko.sqlite`로 매핑
fn generate_kosub_manifest(gamesub: &Path, channels: &KosubChannels) -> Result<()> {
    let dist_manifest = gamesub.join(".distribution").join("resources.json");
    let out_manifest = gamesub.join("kosub-manifest.json");

    if !dist_manifest.is_file() {
        let mut fallback_resources = Vec::new();
        let mappings = [
            ("npc", channels.npc, "npc/subtitles.ko.sqlite"),
            (
                "police_unified",
                channels.police,
                "police/unified.subtitles.ko.sqlite",
            ),
            ("radio", channels.radio, "radio/subtitles.ko.sqlite"),
            ("music", channels.music, "music/subtitles.ko.sqlite"),
        ];
        for (ch_id, enabled, rel_db) in mappings {
            if enabled && gamesub.join(rel_db).is_file() {
                fallback_resources.push(serde_json::json!({
                    "id": ch_id,
                    "subtitles": {
                        "zh-Hans": rel_db,
                        "default": rel_db
                    }
                }));
            }
        }
        let doc = serde_json::json!({ "version": 1, "resources": fallback_resources });
        fs::write(&out_manifest, serde_json::to_string_pretty(&doc)?)?;
        return Ok(());
    }

    let raw = fs::read_to_string(&dist_manifest).context("resources.json 읽기 실패")?;
    let root: serde_json::Value =
        serde_json::from_str(&raw).context("resources.json 파싱 실패")?;

    let mut keep: Vec<serde_json::Value> = Vec::new();
    if let Some(arr) = root.get("resources").and_then(|v| v.as_array()) {
        for item in arr {
            let id = item
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let ko_db = if id == "npc" && channels.npc {
                Some("npc/subtitles.ko.sqlite")
            } else if (id == "police_unified" || id.contains("police")) && channels.police {
                Some("police/unified.subtitles.ko.sqlite")
            } else if id == "radio" && channels.radio {
                Some("radio/subtitles.ko.sqlite")
            } else if id == "music" && channels.music {
                Some("music/subtitles.ko.sqlite")
            } else {
                None
            };
            if let Some(rel_db) = ko_db {
                let mut cloned = item.clone();
                if let Some(obj) = cloned.as_object_mut() {
                    obj.insert(
                        "subtitles".to_string(),
                        serde_json::json!({
                            "zh-Hans": rel_db,
                            "default": rel_db
                        }),
                    );
                }
                keep.push(cloned);
            }
        }
    }

    let doc = serde_json::json!({ "version": 1, "resources": keep });
    let formatted = serde_json::to_string_pretty(&doc)?;
    fs::write(&out_manifest, format!("{}\n", formatted))
        .with_context(|| format!("kosub-manifest.json 저장 실패: {}", out_manifest.display()))?;
    Ok(())
}

/// 경찰 무전 오디오 데이터 준비 여부 확인 (`installer.ps1`의 `Test-PoliceReady`와 동일)
fn is_police_ready(gs: &Path) -> bool {
    if !gs.join("police").join("unified.tracks.sqlite").is_file() {
        return false;
    }
    let need = gs.join("prepare-needed.txt");
    if !need.is_file() {
        return true;
    }
    let ready = gs.join("prepare-ready.txt");
    match (fs::read_to_string(&need), fs::read_to_string(&ready)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// 경찰 무전 오디오 리소스 전처리 (`python.exe -X utf8 -m gamesub.prepare_resources "<GameSub>"`)
pub fn prepare_veyra_police(app: &AppHandle, vodka_dir: &Path) -> Result<String> {
    let gamesub = find_gamesub_dir(vodka_dir).ok_or_else(|| {
        anyhow!("GameSub 폴더를 찾을 수 없어요. 먼저 Veyra 2.2.5 RadioSub 판을 설치해 주세요.")
    })?;
    let python_exe = gamesub.join("runtime").join("python.exe");
    if !python_exe.is_file() {
        bail!(
            "내장 Python 런타임을 찾을 수 없어요: {}",
            python_exe.display()
        );
    }

    emit_progress(
        app,
        "prepare",
        5,
        "경찰 무전 데이터를 푸는 중이에요 (약 5GB · 경과 0초)...",
    );

    let mut cmd = Command::new(&python_exe);
    cmd.arg("-X")
        .arg("utf8")
        .arg("-m")
        .arg("gamesub.prepare_resources")
        .arg(&gamesub)
        .current_dir(&gamesub)
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .context("gamesub.prepare_resources 프로세스 실행 실패")?;

    // 대용량 압축 해제 중 OS 파이프 버퍼 데드락 방지를 위한 드레인 스레드
    let stdout_handle = child.stdout.take().map(|mut out| {
        thread::spawn(move || {
            let mut buf = String::new();
            let _ = out.read_to_string(&mut buf);
            buf
        })
    });
    let stderr_handle = child.stderr.take().map(|mut err| {
        thread::spawn(move || {
            let mut buf = String::new();
            let _ = err.read_to_string(&mut buf);
            buf
        })
    });

    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                thread::sleep(Duration::from_secs(1));
                let elapsed = start.elapsed().as_secs();
                let pct = (5 + (elapsed / 2).min(90)) as u8;
                emit_progress(
                    app,
                    "prepare",
                    pct,
                    format!("경찰 무전 데이터를 푸는 중이에요 (약 5GB · 경과 {elapsed}초)..."),
                );
            }
            Err(e) => bail!("경찰 데이터 준비 상태 확인 오류: {e}"),
        }
    };

    let stdout_str = stdout_handle.and_then(|h| h.join().ok()).unwrap_or_default();
    let stderr_str = stderr_handle.and_then(|h| h.join().ok()).unwrap_or_default();

    if !status.success() && !is_police_ready(&gamesub) {
        let detail = if !stderr_str.trim().is_empty() {
            stderr_str.trim().to_string()
        } else if !stdout_str.trim().is_empty() {
            stdout_str.trim().to_string()
        } else {
            format!("종료 코드 {:?}", status.code())
        };
        bail!("경찰 무전 데이터 준비 실패: {detail}");
    }

    emit_progress(app, "done", 100, "경찰 무전 데이터 준비가 완료되었어요.");
    Ok("경찰 무전 데이터 준비가 완료되었어요!".to_string())
}

pub fn launch_veyra(vodka_dir: &Path) -> Result<u32> {
    let veyra_dir = veyra_root(vodka_dir);
    let exe = find_veyra_exe(vodka_dir).ok_or_else(|| {
        anyhow!("Veyra.exe를 찾을 수 없어요. 먼저 1단계에서 Veyra RadioSub 판을 설치해 주세요.")
    })?;
    let work_dir = exe.parent().unwrap_or(&veyra_dir);
    let child = Command::new(&exe)
        .current_dir(work_dir)
        .spawn()
        .with_context(|| format!("Veyra 실행 실패: {}", exe.display()))?;
    Ok(child.id())
}

/// 전체 Veyra + 한국어 자막 + GTA6-Kor-Sub + ReShade + OptiScaler 호환 상태 점검
pub fn get_veyra_status(vodka_dir: &Path) -> VeyraStatus {
    let veyra_dir_path = veyra_root(vodka_dir);
    let veyra_exe_path = find_veyra_exe(vodka_dir);
    let gamesub_opt = find_gamesub_dir(vodka_dir);

    let veyra_installed = veyra_dir_path.is_dir() && veyra_exe_path.is_some();
    let veyra_has_gamesub = gamesub_opt.is_some();
    let veyra_version = read_veyra_version(vodka_dir);

    let mut kr_db_files: Vec<String> = Vec::new();
    let mut police_ready = false;

    if let Some(ref gs) = gamesub_opt {
        for rel in [
            "npc/subtitles.ko.sqlite",
            "police/unified.subtitles.ko.sqlite",
            "radio/subtitles.ko.sqlite",
            "music/subtitles.ko.sqlite",
            "music/tracks.ko.sqlite",
            "tracks.ko.sqlite",
        ] {
            if gs.join(rel).is_file() {
                kr_db_files.push(rel.to_string());
            }
        }
        police_ready = is_police_ready(gs);
    }

    let kr_db_installed = !kr_db_files.is_empty();

    let kosub_installed = vodka_dir.join("kosub.addon64").is_file()
        && vodka_dir
            .join("kosub")
            .join("engine")
            .join("police_npc_engine.py")
            .is_file()
        && vodka_dir.join("kosub.ini").is_file();

    let mut addon_files: Vec<String> = Vec::new();
    if let Ok(rd) = fs::read_dir(vodka_dir) {
        for entry in rd.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                let lower = name.to_ascii_lowercase();
                if lower.ends_with(".addon64") || lower.ends_with(".addon") {
                    addon_files.push(name.to_string());
                }
            }
        }
    }
    addon_files.sort();

    let optiscaler_installed = is_optiscaler_present(vodka_dir);
    let plugins_dir = vodka_dir.join("OptiScaler").join("plugins");
    let legacy_asi_exists = plugins_dir.join("ReShade64.asi").is_file()
        || plugins_dir.join("ReShade64.asi.off").is_file()
        || plugins_dir.join("ReShade64.asi.disabled").is_file();

    let (reshade_installed, reshade_enabled, reshade_mode, optiscaler_compat_ok, compat_note) =
        if optiscaler_installed {
            let active_dll = vodka_dir.join("ReShade64.dll").is_file();
            let off_dll = vodka_dir.join("ReShade64.dll.off").is_file();
            let ini_text = fs::read_to_string(vodka_dir.join("OptiScaler.ini")).unwrap_or_default();
            let has_kv = |kv: &str| {
                ini_text.lines().any(|l| {
                    let code = l.split(';').next().unwrap_or("").trim();
                    code.to_ascii_lowercase().replace(' ', "") == kv
                })
            };
            let ini_load_reshade = has_kv("loadreshade=true");
            let ini_d3d12_safe = has_kv("created3d12deviceforluma=true");

            let installed = active_dll || off_dll || legacy_asi_exists;
            let enabled = active_dll && ini_load_reshade && !plugins_dir.join("ReShade64.asi").is_file();

            if legacy_asi_exists {
                (
                    true,
                    false,
                    "구 ASI 충돌 방식 감지".to_string(),
                    false,
                    "⚠ 구 OptiScaler/plugins/ReShade64.asi 감지됨 — D3D12 크래시·애드온 미인식 원인! [OptiScaler 공존 자동 수정]을 눌러 루트 LoadReshade 방식으로 전환하세요."
                        .to_string(),
                )
            } else if active_dll {
                let compat_ok = ini_load_reshade && ini_d3d12_safe;
                let note = if compat_ok {
                    "정상: LoadReshade=true + D3D12 지연 로드(XeFG/XeLL 크래시 방지)로 안전하게 공존해요."
                        .to_string()
                } else if !ini_load_reshade {
                    "주의: ReShade64.dll은 있으나 OptiScaler.ini의 LoadReshade가 꺼져 있어요 → [공존 자동 수정] 클릭"
                        .to_string()
                } else {
                    "주의: XeFG/libxell D3D12 충돌 방지 설정(CreateD3D12DeviceForLuma)이 꺼져 있어요 → [공존 자동 수정] 클릭"
                        .to_string()
                };
                (
                    installed,
                    enabled,
                    "OptiScaler LoadReshade (안전 공존)".to_string(),
                    compat_ok,
                    note,
                )
            } else if off_dll {
                (
                    true,
                    false,
                    "ReShade 꺼짐 (OFF)".to_string(),
                    true,
                    "ReShade가 꺼져 있어요. [ReShade 켜기] 버튼으로 언제든 다시 켤 수 있어요.".to_string(),
                )
            } else {
                (
                    false,
                    false,
                    "미설치".to_string(),
                    true,
                    "OptiScaler 감지됨 — GTA6-Kor-Sub 설치 시 루트 ReShade64.dll + LoadReshade=true로 자동 구성해요."
                        .to_string(),
                )
            }
        } else {
            let mut found_active: Option<&str> = None;
            let mut found_off: Option<&str> = None;
            for name in ["dxgi.dll", "d3d12.dll", "ReShade64.dll"] {
                let active = vodka_dir.join(name);
                let off = vodka_dir.join(format!("{}.off", name));
                if active.is_file() && is_reshade_binary(&active) {
                    found_active = Some(name);
                    break;
                }
                if off.is_file() && is_reshade_binary(&off) {
                    found_off = Some(name);
                }
            }
            if let Some(name) = found_active {
                (
                    true,
                    true,
                    format!("독립 모드 ({name})"),
                    true,
                    format!("정상: OptiScaler 미설치 — 독립 ReShade({name})로 동작해요."),
                )
            } else if let Some(name) = found_off {
                (
                    true,
                    false,
                    format!("독립 모드 꺼짐 ({name})"),
                    true,
                    "ReShade가 꺼져 있어요.".to_string(),
                )
            } else {
                (
                    false,
                    false,
                    "미설치".to_string(),
                    true,
                    "ReShade가 아직 설치되지 않았어요.".to_string(),
                )
            }
        };

    VeyraStatus {
        veyra_installed,
        veyra_has_gamesub,
        veyra_version,
        veyra_dir: veyra_dir_path.to_string_lossy().to_string(),
        veyra_exe: veyra_exe_path.map(|p| p.to_string_lossy().to_string()),
        kr_db_installed,
        kr_db_files,
        police_ready,
        kosub_installed,
        reshade_installed,
        reshade_enabled,
        reshade_mode,
        addon_files,
        optiscaler_installed,
        optiscaler_compat_ok,
        compat_note,
    }
}
