// src-tauri/src/vodka_runtimes.rs

use anyhow::{anyhow, bail, ensure, Context, Result};
use reqwest::blocking::Client;
use serde::Serialize;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path};
use std::time::Duration;
use tempfile::NamedTempFile;
use zip::ZipArchive;

const USER_AGENT: &str = "SkkaLauncherWithVodka/1.0.0";

#[derive(Debug, Clone, Serialize)]
pub struct RuntimeItem {
    pub id: String,
    pub name: String,
    pub description: String,
    pub installed: bool,
    pub file_count: usize,
    pub size_bytes: u64,
    pub install_url: String,
}

struct RuntimeSpec {
    id: &'static str,
    name: &'static str,
    description: &'static str,
    dir: &'static str,
    check: &'static str,
    url: &'static str,
}

const RUNTIMES: &[RuntimeSpec] = &[
    RuntimeSpec { id: "agility", name: "Direct3D 12 Agility SDK", description: "Microsoft D3D12 런타임 (D3D12Core.dll)", dir: "D3D12", check: "D3D12Core.dll", url: "https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.d3d12/1.620.2/microsoft.direct3d.d3d12.1.620.2.nupkg" },
    RuntimeSpec { id: "sdl", name: "SDL3", description: "컨트롤러·입력 처리 런타임 (SDL3.dll)", dir: ".", check: "SDL3.dll", url: "https://github.com/libsdl-org/SDL/releases/download/release-3.4.20/SDL3-3.4.20-win32-x64.zip" },
    RuntimeSpec { id: "dlss", name: "NVIDIA DLSS", description: "NVIDIA DLSS Super Resolution 런타임", dir: "dlss", check: "nvngx_dlss.dll", url: "https://github.com/NVIDIA/DLSS/raw/9981c6350dc58c0ce21f024fd65e31e851c31689/lib/Windows_x86_64/rel/nvngx_dlss.dll" },
    RuntimeSpec { id: "dlss-rr", name: "DLSS Ray Reconstruction", description: "레이 트레이싱 노이즈 제거 런타임", dir: "dlss", check: "nvngx_dlssd.dll", url: "https://github.com/NVIDIA/DLSS/raw/9981c6350dc58c0ce21f024fd65e31e851c31689/lib/Windows_x86_64/rel/nvngx_dlssd.dll" },
    RuntimeSpec { id: "dlss-int8", name: "DLSS INT8 (SM86)", description: "RTX 20/30 시리즈용 INT8 가속 런타임", dir: "dlss-int8", check: ".dll", url: "https://github.com/sdli1995/dlssg_for_sm86/releases/download/0.4.3-bugfix2/dlssg-release-0.4.3-bugfix2-x64.zip" },
    RuntimeSpec { id: "fsr", name: "AMD FidelityFX FSR", description: "AMD FidelityFX DX12 업스케일링 런타임", dir: "fsr", check: ".dll", url: "https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/raw/7539ae8b6568ad29ed78a753404351daf3b5cca7/Kits/FidelityFX/signedbin/amd_fidelityfx_dx12.dll" },
    RuntimeSpec { id: "xess", name: "Intel XeSS", description: "Intel XeSS SDK 3.0.2 런타임", dir: "xess", check: "libxess.dll", url: "https://github.com/intel/xess/releases/download/v3.0.2/XeSS_SDK_3.0.2.zip" },
    RuntimeSpec { id: "streamline", name: "NVIDIA Streamline", description: "NVIDIA Streamline SDK 2.14.16 플러그인", dir: "streamline", check: "sl.interposer.dll", url: "https://github.com/NVIDIA-RTX/Streamline/releases/download/v2.14.16/streamline-sdk-v2.14.16.zip" },
    RuntimeSpec { id: "mfg", name: "MFG Unlocker v1.7.3", description: "멀티 프레임 생성 언로커 런타임", dir: "mfg", check: "MFGUnlocker.dll", url: "https://github.com/dashdogy/MFG-Unlocker/releases/download/v1.7.3/MFGUnlocker-v1.7.3.zip" },
];

pub fn list_runtimes(vodka_dir: &Path) -> Vec<RuntimeItem> {
    RUNTIMES
        .iter()
        .map(|spec| {
            let (installed, file_count, size_bytes) = inspect_runtime(vodka_dir, spec);
            RuntimeItem {
                id: spec.id.to_string(),
                name: spec.name.to_string(),
                description: spec.description.to_string(),
                installed,
                file_count,
                size_bytes,
                install_url: spec.url.to_string(),
            }
        })
        .collect()
}

pub fn install_runtime(vodka_dir: &Path, id: &str) -> Result<String> {
    ensure!(vodka_dir.is_dir(), "VODKA 폴더가 존재하지 않아요: {}", vodka_dir.display());
    let spec = RUNTIMES
        .iter()
        .find(|r| r.id == id)
        .ok_or_else(|| anyhow!("알 수 없는 런타임 ID: {id}"))?;

    let target_dir = if spec.dir == "." { vodka_dir.to_path_buf() } else { vodka_dir.join(spec.dir) };
    fs::create_dir_all(&target_dir)
        .with_context(|| format!("런타임 폴더 생성 실패: {}", target_dir.display()))?;

    let client = Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(120))
        .build()
        .context("HTTP 클라이언트 초기화 실패")?;
    let mut resp = client
        .get(spec.url)
        .send()
        .with_context(|| format!("{} 다운로드 실패", spec.name))?;
    ensure!(resp.status().is_success(), "다운로드 HTTP 오류: {}", resp.status());

    let url_lower = spec.url.to_ascii_lowercase();
    if url_lower.ends_with(".dll") {
        let name = spec.url.rsplit('/').next().filter(|s| !s.is_empty()).ok_or_else(|| anyhow!("잘못된 DLL URL"))?;
        write_staged(&target_dir, OsStr::new(name), &mut resp)?;
        return Ok(format!("{} 설치 완료 ({name})", spec.name));
    }
    if url_lower.ends_with(".zip") || url_lower.ends_with(".nupkg") {
        let mut tmp = NamedTempFile::new().context("임시 파일 생성 실패")?;
        io::copy(&mut resp, tmp.as_file_mut()).context("다운로드 저장 실패")?;
        tmp.as_file_mut().flush()?;
        let mut archive = ZipArchive::new(tmp.reopen()?).context("ZIP/NUPKG 열기 실패")?;
        let count = extract_dlls(&mut archive, &target_dir)?;
        ensure!(count > 0, "{} 패키지에서 x64 DLL을 찾지 못했어요.", spec.name);
        return Ok(format!("{} 설치 완료 ({count}개 DLL)", spec.name));
    }
    bail!("지원하지 않는 패키지 형식: {}", spec.url)
}

fn inspect_runtime(vodka_dir: &Path, spec: &RuntimeSpec) -> (bool, usize, u64) {
    let dir = if spec.dir == "." { vodka_dir.to_path_buf() } else { vodka_dir.join(spec.dir) };
    let single_file = spec.check != ".dll" && (spec.dir == "." || spec.url.to_ascii_lowercase().ends_with(".dll"));
    if single_file {
        return match fs::metadata(dir.join(spec.check)) {
            Ok(m) if m.is_file() => (true, 1, m.len()),
            _ => (false, 0, 0),
        };
    }
    let Ok(entries) = fs::read_dir(&dir) else { return (false, 0, 0); };
    let (mut count, mut size, mut matched) = (0usize, 0u64, false);
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() || !is_dll(&path) { continue; }
        count += 1;
        size += entry.metadata().map(|m| m.len()).unwrap_or(0);
        if spec.check == ".dll" || path.file_name().and_then(OsStr::to_str).is_some_and(|n| n.eq_ignore_ascii_case(spec.check)) {
            matched = true;
        }
    }
    (matched, count, size)
}

fn extract_dlls<R: io::Read + io::Seek>(archive: &mut ZipArchive<R>, target_dir: &Path) -> Result<usize> {
    let mut extracted = 0usize;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let Some(enclosed) = entry.enclosed_name() else { continue; };
        if entry.is_dir() || !is_dll(&enclosed) || is_excluded_dir(&enclosed) { continue; }
        let Some(file_name) = enclosed.file_name() else { continue; };
        write_staged(target_dir, file_name, &mut entry)?;
        extracted += 1;
    }
    Ok(extracted)
}

fn is_dll(path: &Path) -> bool {
    path.extension().and_then(OsStr::to_str).is_some_and(|e| e.eq_ignore_ascii_case("dll"))
}

fn is_excluded_dir(path: &Path) -> bool {
    const SKIP: &[&str] = &["x86", "win32", "arm", "arm64", "arm64ec", "debug", "development"];
    path.parent().into_iter().flat_map(Path::components).any(|c| match c {
        Component::Normal(s) => s.to_str().is_some_and(|n| SKIP.contains(&n.to_ascii_lowercase().as_str())),
        _ => false,
    })
}

fn write_staged(dir: &Path, file_name: &OsStr, reader: &mut impl io::Read) -> Result<()> {
    let dest = dir.join(file_name);
    let mut staged = NamedTempFile::new_in(dir)
        .with_context(|| format!("임시 파일 생성 실패: {}", dir.display()))?;
    io::copy(reader, staged.as_file_mut())
        .with_context(|| format!("파일 쓰기 실패: {}", dest.display()))?;
    staged.as_file_mut().flush()?;
    staged.persist(&dest).map_err(|e| anyhow!("{} 교체 실패 (게임을 종료해 주세요): {}", dest.display(), e.error))?;
    Ok(())
}
