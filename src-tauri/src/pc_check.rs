// src-tauri/src/pc_check.rs

use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Component, Path, Prefix};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const PS_TIMEOUT: Duration = Duration::from_secs(8);
const BYTES_PER_GIB: f64 = 1024.0 * 1024.0 * 1024.0;
const MIB_PER_GIB: f64 = 1024.0;
const SHADER_WALK_MAX_DEPTH: usize = 8;

#[derive(Debug, Clone, Serialize)]
pub struct PcCheckItem {
    pub id: String,
    pub label: String,
    pub status: String, // "ok" | "warn" | "error"
    pub detail: String,
    pub fix_id: Option<String>,
    pub fix_label: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct SystemProbe {
    gpu_name: Option<String>,
    vram_mb: Option<f64>,
    nvidia_driver: Option<String>,
    #[serde(default)]
    is_nvidia: bool,
    ram_bytes: Option<f64>,
    pagefile_auto: Option<bool>,
    #[serde(default)]
    pagefile_setting_count: u32,
    #[serde(default)]
    pagefile_initial_mb: u64,
    #[serde(default)]
    pagefile_max_mb: u64,
    #[serde(default)]
    pagefile_allocated_mb: u64,
    hags_mode: Option<i64>,
    disk_drive: Option<String>,
    disk_free_bytes: Option<f64>,
}

const PS_SYSTEM_PROBE_SCRIPT: &str = r#"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = 'SilentlyContinue'

$gpuName = $null
$vramMb = $null
$nvDriver = $null
$isNvidia = $false

$nvSmi = $null
$nvCmd = Get-Command nvidia-smi -ErrorAction SilentlyContinue
if ($nvCmd) {
    $nvSmi = $nvCmd.Source
} else {
    $fallbackSmi = Join-Path $env:ProgramFiles 'NVIDIA Corporation\NVSMI\nvidia-smi.exe'
    if (Test-Path -LiteralPath $fallbackSmi) {
        $nvSmi = $fallbackSmi
    }
}

if ($nvSmi) {
    $nvOut = & $nvSmi --query-gpu=name,memory.total,driver_version --format=csv,noheader,nounits 2>$null
    if ($nvOut) {
        $firstLine = ($nvOut | Select-Object -First 1) -as [string]
        if ($firstLine) {
            $parts = $firstLine.Split(',')
            if ($parts.Count -ge 3) {
                $gpuName = $parts[0].Trim()
                $parsedMem = 0.0
                if ([double]::TryParse(
                    $parts[1].Trim(),
                    [System.Globalization.NumberStyles]::Any,
                    [System.Globalization.CultureInfo]::InvariantCulture,
                    [ref]$parsedMem
                )) {
                    $vramMb = $parsedMem
                }
                $nvDriver = $parts[2].Trim()
                $isNvidia = $true
            }
        }
    }
}

if (-not $gpuName) {
    $gpus = @(Get-CimInstance Win32_VideoController | Where-Object { $_.Name -notmatch 'Microsoft Basic|Parsec|Virtual' })
    if ($gpus.Count -eq 0) {
        $gpus = @(Get-CimInstance Win32_VideoController)
    }
    $primary = $gpus | Sort-Object -Property AdapterRAM -Descending | Select-Object -First 1
    if ($primary) {
        $gpuName = $primary.Name
        if ($primary.AdapterRAM) {
            $vramMb = [math]::Round(([double]$primary.AdapterRAM / 1MB), 1)
        }
        if ($gpuName -match 'NVIDIA') {
            $isNvidia = $true
            $nvDriver = $primary.DriverVersion
        }
    }
    $regGpus = Get-ItemProperty 'HKLM:\SYSTEM\ControlSet001\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0*' -Name 'DriverDesc','HardwareInformation.qwMemorySize' 2>$null
    if ($regGpus -and $gpuName) {
        $match = $regGpus | Where-Object { $_.DriverDesc -eq $gpuName -and $_.'HardwareInformation.qwMemorySize' } | Select-Object -First 1
        if ($match) {
            $qw = [double]$match.'HardwareInformation.qwMemorySize'
            if ($qw -gt 0) {
                $vramMb = [math]::Round(($qw / 1MB), 1)
            }
        }
    }
}

$cs = Get-CimInstance Win32_ComputerSystem | Select-Object -First 1
$ramBytes = if ($cs -and $cs.TotalPhysicalMemory) { [double]$cs.TotalPhysicalMemory } else { $null }
$pageAuto = if ($cs -and $null -ne $cs.AutomaticManagedPagefile) { [bool]$cs.AutomaticManagedPagefile } else { $null }

$pfSettings = @(Get-CimInstance Win32_PageFileSetting)
$pfInitMb = 0L
$pfMaxMb = 0L
foreach ($pf in $pfSettings) {
    if ($pf.InitialSize) { $pfInitMb += [int64]$pf.InitialSize }
    if ($pf.MaximumSize) { $pfMaxMb += [int64]$pf.MaximumSize }
}

$pfUsage = @(Get-CimInstance Win32_PageFileUsage)
$pfAllocMb = 0L
foreach ($u in $pfUsage) {
    if ($u.AllocatedBaseSize) { $pfAllocMb += [int64]$u.AllocatedBaseSize }
}

$hagsVal = $null
$gd = Get-ItemProperty -Path 'HKLM:\SYSTEM\CurrentControlSet\Control\GraphicsDrivers' -Name 'HwSchMode' 2>$null
if ($gd -and $null -ne $gd.HwSchMode) {
    $hagsVal = [int64]$gd.HwSchMode
}

$driveLetter = $env:VODKA_CACHE_DRIVE
if (-not $driveLetter -or $driveLetter.Length -ne 1) { $driveLetter = 'C' }
$freeBytes = $null
try {
    $di = [System.IO.DriveInfo]::new($driveLetter)
    if ($di.IsReady) {
        $freeBytes = [double]$di.AvailableFreeSpace
    }
} catch {}

[PSCustomObject]@{
    gpu_name               = $gpuName
    vram_mb                = $vramMb
    nvidia_driver          = $nvDriver
    is_nvidia              = $isNvidia
    ram_bytes              = $ramBytes
    pagefile_auto          = $pageAuto
    pagefile_setting_count = $pfSettings.Count
    pagefile_initial_mb    = $pfInitMb
    pagefile_max_mb        = $pfMaxMb
    pagefile_allocated_mb  = $pfAllocMb
    hags_mode              = $hagsVal
    disk_drive             = $driveLetter
    disk_free_bytes        = $freeBytes
} | ConvertTo-Json -Compress
"#;

pub fn run_pc_check(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    cache_dir: &Path,
) -> Vec<PcCheckItem> {
    let drive_letter = extract_drive_letter(cache_dir);
    let probe = run_powershell_probe(&drive_letter).unwrap_or_default();

    let vram_gb = probe.vram_mb.filter(|&mb| mb > 0.0).map(|mb| mb / MIB_PER_GIB);

    let cpu_compat = crate::vodka_extras::check_cpu_compat(&vodka_dir.join("vodka.exe"));
    let cpu_item = item(
        "cpu_compat",
        "CPU 명령어 호환성 (x86-64-v3 / AVX2)",
        if !cpu_compat.compatible {
            "error"
        } else if !cpu_compat.missing.is_empty() {
            "warn"
        } else {
            "ok"
        },
        cpu_compat.message,
    );

    vec![
        cpu_item,
        build_gpu_item(&probe, vram_gb),
        build_nvidia_driver_item(&probe),
        build_vram_profile_item(vram_gb),
        build_pagefile_item(&probe),
        build_hags_item(&probe),
        build_game_files_item(game_dir),
        build_shader_replace_item(vodka_dir),
        build_memory_disk_item(&probe, &drive_letter),
    ]
}

fn run_powershell_probe(drive_letter: &str) -> Option<SystemProbe> {
    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-WindowStyle",
        "Hidden",
        "-Command",
        PS_SYSTEM_PROBE_SCRIPT,
    ])
    .env("VODKA_CACHE_DRIVE", drive_letter)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());

    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd.spawn().ok()?;
    let mut stdout = child.stdout.take()?;

    let reader = std::thread::spawn(move || {
        let mut buf = String::new();
        let _ = stdout.read_to_string(&mut buf);
        buf
    });

    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if start.elapsed() >= PS_TIMEOUT {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }

    let raw = reader.join().ok()?;
    let trimmed = raw.trim().trim_start_matches('\u{feff}');
    if trimmed.is_empty() {
        return None;
    }

    serde_json::from_str::<SystemProbe>(trimmed).ok()
}

fn build_gpu_item(probe: &SystemProbe, vram_gb: Option<f64>) -> PcCheckItem {
    let (status, detail) = match (&probe.gpu_name, vram_gb) {
        (Some(name), Some(gb)) => (
            if gb < 4.0 { "warn" } else { "ok" },
            format!("{name} ({gb:.1} GB VRAM)"),
        ),
        (Some(name), None) => ("warn", format!("{name} (VRAM 용량 확인 불가)")),
        (None, _) => ("error", "그래픽 카드를 감지하지 못했습니다".to_string()),
    };

    let mut res = item("gpu", "그래픽 카드", status, detail);
    res.fix_id = Some("gpupref".to_string());
    res.fix_label = Some("고성능 GPU 고정".to_string());
    res
}

fn build_nvidia_driver_item(probe: &SystemProbe) -> PcCheckItem {
    let (status, detail) = if probe.is_nvidia {
        match probe.nvidia_driver.as_deref().map(normalize_nvidia_version) {
            Some(ver) if !ver.is_empty() => {
                let major = ver
                    .split('.')
                    .next()
                    .and_then(|s| s.parse::<u32>().ok());
                match major {
                    Some(m) if m < 530 => (
                        "warn",
                        format!("v{ver} (최신 드라이버 업데이트 권장)"),
                    ),
                    _ => ("ok", format!("v{ver}")),
                }
            }
            _ => ("warn", "NVIDIA 드라이버 버전을 확인할 수 없습니다".to_string()),
        }
    } else if probe.gpu_name.is_some() {
        (
            "warn",
            "NVIDIA GPU 미감지 (비-NVIDIA 환경)".to_string(),
        )
    } else {
        ("warn", "드라이버 정보를 확인할 수 없습니다".to_string())
    };

    let mut res = item("nvidia_driver", "NVIDIA 드라이버", status, detail);
    if probe.is_nvidia {
        res.fix_id = Some("nvprofile".to_string());
        res.fix_label = Some("NVIDIA 프로필 적용".to_string());
    }
    res
}

fn build_vram_profile_item(vram_gb: Option<f64>) -> PcCheckItem {
    let (status, detail) = match vram_gb {
        Some(gb) if gb <= 9.0 => (
            "ok",
            format!("Series S 권장 (VRAM {gb:.1} GB ≤ 9 GB)"),
        ),
        Some(gb) => (
            "ok",
            format!("Series X 권장 (VRAM {gb:.1} GB > 9 GB)"),
        ),
        None => (
            "warn",
            "VRAM 확인 불가 (기본값 Series S 권장)".to_string(),
        ),
    };

    item("vram_profile", "VRAM 권장 설정", status, detail)
}

fn build_pagefile_item(probe: &SystemProbe) -> PcCheckItem {
    let alloc_gb = probe.pagefile_allocated_mb as f64 / MIB_PER_GIB;

    let (status, detail) = match probe.pagefile_auto {
        Some(true) => {
            if probe.pagefile_allocated_mb > 0 {
                ("ok", format!("자동 관리 사용 중 (현재 {alloc_gb:.1} GB 할당)"))
            } else {
                ("ok", "자동 관리 사용 중".to_string())
            }
        }
        Some(false) => {
            if probe.pagefile_max_mb > 0 {
                let init_gb = probe.pagefile_initial_mb as f64 / MIB_PER_GIB;
                let max_gb = probe.pagefile_max_mb as f64 / MIB_PER_GIB;
                if max_gb < 16.0 {
                    (
                        "warn",
                        format!("수동 설정 ({init_gb:.1}~{max_gb:.1} GB, 16 GB 이상 또는 자동 권장)"),
                    )
                } else {
                    ("ok", format!("수동 설정 ({init_gb:.1}~{max_gb:.1} GB)"))
                }
            } else if probe.pagefile_setting_count > 0 || probe.pagefile_allocated_mb > 0 {
                ("ok", format!("시스템 관리 크기 (현재 {alloc_gb:.1} GB 할당)"))
            } else {
                (
                    "warn",
                    "페이징 파일이 비활성화되어 있습니다 (자동 관리 권장)".to_string(),
                )
            }
        }
        None => ("warn", "페이징 파일 설정을 확인할 수 없습니다".to_string()),
    };

    let mut res = item("pagefile", "Windows 페이징 파일", status, detail);
    if status != "ok" {
        res.fix_id = Some("pagefile".to_string());
        res.fix_label = Some("자동 관리로 수정".to_string());
    }
    res
}

fn build_hags_item(probe: &SystemProbe) -> PcCheckItem {
    let (status, detail) = match probe.hags_mode {
        Some(2) => ("ok", "활성화됨 (HwSchMode = 2)".to_string()),
        Some(mode) => (
            "warn",
            format!("비활성화됨 (HwSchMode = {mode}, Windows 그래픽 설정에서 활성화 권장)"),
        ),
        None => (
            "warn",
            "미설정 또는 확인 불가 (Windows 그래픽 설정 확인 권장)".to_string(),
        ),
    };

    let mut res = item("hags", "하드웨어 가속 GPU 일정 예약", status, detail);
    if status != "ok" {
        res.fix_id = Some("hags".to_string());
        res.fix_label = Some("HAGS 켜기".to_string());
    }
    res
}

fn build_game_files_item(game_dir: Option<&Path>) -> PcCheckItem {
    let (status, detail) = match game_dir {
        Some(dir) => {
            let exe = dir.join("game_scarlett_master.exe");
            if exe.is_file() {
                ("ok", "game_scarlett_master.exe 확인됨".to_string())
            } else {
                (
                    "error",
                    format!("game_scarlett_master.exe를 찾을 수 없습니다 ({})", dir.display()),
                )
            }
        }
        None => ("error", "게임 폴더가 지정되지 않았습니다".to_string()),
    };

    item("game_files", "게임 파일", status, detail)
}

fn build_shader_replace_item(vodka_dir: &Path) -> PcCheckItem {
    let shader_dir = vodka_dir.join("shader-replace");
    let (status, detail) = if !shader_dir.is_dir() {
        ("warn", "shader-replace 폴더를 찾을 수 없습니다".to_string())
    } else {
        let count = count_files_bounded(&shader_dir, SHADER_WALK_MAX_DEPTH);
        if count > 0 {
            ("ok", format!("{count}개 파일 확인됨"))
        } else {
            ("warn", "shader-replace 폴더가 비어 있습니다 (0개)".to_string())
        }
    };

    let mut res = item("shader_replace", "셰이더 교체 파일", status, detail);
    if shader_dir.is_dir() {
        res.fix_id = Some("shaders".to_string());
        res.fix_label = Some("불필요 파일 정리".to_string());
    }
    res
}

fn build_memory_disk_item(probe: &SystemProbe, fallback_drive: &str) -> PcCheckItem {
    let drive = probe.disk_drive.as_deref().unwrap_or(fallback_drive);
    let ram_gb = probe.ram_bytes.filter(|&b| b > 0.0).map(|b| b / BYTES_PER_GIB);
    let free_gb = probe
        .disk_free_bytes
        .filter(|&b| b >= 0.0)
        .map(|b| b / BYTES_PER_GIB);

    let ram_sev = match ram_gb {
        Some(gb) if gb >= 15.5 => 0u8,
        Some(gb) if gb >= 8.0 => 1u8,
        Some(_) => 2u8,
        None => 1u8,
    };

    let disk_sev = match free_gb {
        Some(gb) if gb >= 20.0 => 0u8,
        Some(gb) if gb >= 10.0 => 1u8,
        Some(_) => 2u8,
        None => 1u8,
    };

    let status = match ram_sev.max(disk_sev) {
        0 => "ok",
        1 => "warn",
        _ => "error",
    };

    let ram_text = match ram_gb {
        Some(gb) => format!("RAM {gb:.1} GB"),
        None => "RAM 확인 불가".to_string(),
    };
    let disk_text = match free_gb {
        Some(gb) => format!("{drive}: 여유 {gb:.1} GB"),
        None => format!("{drive}: 여유 공간 확인 불가"),
    };

    item(
        "memory_disk",
        "메모리 및 디스크",
        status,
        format!("{ram_text} / {disk_text}"),
    )
}

fn item(id: &str, label: &str, status: &str, detail: String) -> PcCheckItem {
    PcCheckItem {
        id: id.to_string(),
        label: label.to_string(),
        status: status.to_string(),
        detail,
        fix_id: None,
        fix_label: None,
    }
}

fn ps_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn run_ps_sync(script: &str) -> anyhow::Result<String> {
    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        script,
    ]);
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let output = cmd.output().map_err(|e| anyhow::anyhow!("PowerShell 실행 실패: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let msg = if !stderr.is_empty() { stderr } else { stdout };
        anyhow::bail!("PowerShell 오류: {msg}");
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn run_ps_elevated(inner_script: &str) -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let ps_file = tmp.path().join("slvk_pc_fix.ps1");
    let payload = format!("\u{feff}$ErrorActionPreference = 'Stop'\r\n{inner_script}\r\n");
    std::fs::write(&ps_file, payload.as_bytes())?;
    let wrapper = format!(
        "$p = Start-Process -FilePath 'powershell.exe' -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ArgumentList @('-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-File',{}); if ($null -eq $p -or $p.ExitCode -ne 0) {{ exit 1 }}",
        ps_single_quote(&ps_file.to_string_lossy())
    );
    run_ps_sync(&wrapper).map(|_| ())
}

fn is_temp_or_broken_shader_artifact(name_lower: &str) -> bool {
    name_lower.ends_with(".tmp")
        || name_lower.ends_with(".part")
        || name_lower.ends_with(".corrupt")
        || name_lower.ends_with(".crdownload")
}

fn clean_shader_replace_dir(vodka_dir: &Path) -> anyhow::Result<usize> {
    let shader_dir = vodka_dir.join("shader-replace");
    if !shader_dir.is_dir() {
        return Ok(0);
    }
    let mut removed = 0usize;
    let mut stack = vec![shader_dir];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)?.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else { continue; };
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
                // Preserve custom user shader files (.spv/.fx/.ini/.bak/.dxbc/.views/.cbvs/etc.) — delete only 0-byte or temp artifacts
                if meta.len() == 0 || is_temp_or_broken_shader_artifact(&lower) {
                    std::fs::remove_file(&path)?;
                    removed += 1;
                }
            }
        }
    }
    Ok(removed)
}

pub fn pc_fix(id: &str, vodka_dir: &Path) -> anyhow::Result<String> {
    match id {
        "pagefile" => {
            let ps = r#"$cs = Get-CimInstance -ClassName Win32_ComputerSystem; Set-CimInstance -InputObject $cs -Property @{ AutomaticManagedPagefile = $true } | Out-Null"#;
            run_ps_elevated(ps)
                .map_err(|e| anyhow::anyhow!("페이징 파일 자동 관리 변경 실패 또는 취소됨: {e}"))?;
            Ok("Windows 페이징 파일을 시스템 자동 관리로 설정했어요. 재부팅 후 적용됩니다.".into())
        }
        "hags" => {
            let ps = r#"$ErrorActionPreference = 'Stop'; $reg = 'HKLM:\SYSTEM\CurrentControlSet\Control\GraphicsDrivers'; if (-not (Test-Path $reg)) { New-Item -Path $reg -Force | Out-Null }; New-ItemProperty -Path $reg -Name 'HwSchMode' -PropertyType DWord -Value 2 -Force | Out-Null"#;
            run_ps_elevated(ps)
                .map_err(|e| anyhow::anyhow!("HAGS 활성화 실패 또는 취소됨: {e}"))?;
            Ok("하드웨어 가속 GPU 일정 예약(HAGS)을 켰어요. 재부팅 후 적용됩니다.".into())
        }
        "nvprofile" => {
            let vodka_exe = vodka_dir.join("vodka.exe");
            if !vodka_exe.is_file() {
                anyhow::bail!("vodka.exe를 찾을 수 없습니다: {}", vodka_exe.display());
            }
            let mut cmd = Command::new(&vodka_exe);
            cmd.arg("nvprofile").current_dir(vodka_dir);
            #[cfg(target_os = "windows")]
            cmd.creation_flags(CREATE_NO_WINDOW);
            if cmd.status().map(|s| s.success()).unwrap_or(false) {
                return Ok("NVIDIA 드라이버 프로필을 적용했어요.".into());
            }
            let elevated = format!(
                "$p = Start-Process -FilePath {} -ArgumentList @('nvprofile') -WorkingDirectory {} -Verb RunAs -WindowStyle Hidden -Wait -PassThru; if ($null -eq $p -or $p.ExitCode -ne 0) {{ exit 1 }}",
                ps_single_quote(&vodka_exe.to_string_lossy()),
                ps_single_quote(&vodka_dir.to_string_lossy())
            );
            run_ps_sync(&elevated)
                .map_err(|e| anyhow::anyhow!("NVIDIA 프로필 적용 실패 또는 취소됨: {e}"))?;
            Ok("관리자 권한으로 NVIDIA 드라이버 프로필을 적용했어요.".into())
        }
        "gpupref" => {
            let vodka_exe = vodka_dir.join("vodka.exe");
            if !vodka_exe.is_file() {
                anyhow::bail!("vodka.exe를 찾을 수 없습니다: {}", vodka_exe.display());
            }
            let ps = format!(
                "$ErrorActionPreference = 'Stop'; $reg = 'HKCU:\\Software\\Microsoft\\DirectX\\UserGpuPreferences'; if (-not (Test-Path $reg)) {{ New-Item -Path $reg -Force | Out-Null }}; New-ItemProperty -Path $reg -Name {} -PropertyType String -Value 'GpuPreference=2;' -Force | Out-Null",
                ps_single_quote(&vodka_exe.to_string_lossy())
            );
            run_ps_sync(&ps)?;
            Ok("vodka.exe를 Windows 고성능 GPU 우선 실행으로 등록했어요.".into())
        }
        "shaders" => {
            let removed = clean_shader_replace_dir(vodka_dir)?;
            if removed == 0 {
                Ok("shader-replace 폴더가 이미 깨끗해요.".into())
            } else {
                Ok(format!("shader-replace 폴더에서 불필요/빈 파일 {removed}개를 정리했어요."))
            }
        }
        other => anyhow::bail!("지원하지 않는 PC 자동 수정 항목입니다: {other}"),
    }
}

fn extract_drive_letter(path: &Path) -> String {
    let from_path = drive_from_components(path);
    if let Some(ch) = from_path {
        return ch.to_ascii_uppercase().to_string();
    }

    if let Ok(cwd) = std::env::current_dir() {
        if let Some(ch) = drive_from_components(&cwd) {
            return ch.to_ascii_uppercase().to_string();
        }
    }

    "C".to_string()
}

fn drive_from_components(path: &Path) -> Option<char> {
    for comp in path.components() {
        if let Component::Prefix(prefix) = comp {
            match prefix.kind() {
                Prefix::Disk(b) | Prefix::VerbatimDisk(b) if b.is_ascii_alphabetic() => {
                    return Some(b as char);
                }
                _ => {}
            }
        }
    }
    None
}

fn normalize_nvidia_version(raw: &str) -> String {
    let trimmed = raw.trim();
    // Convert WMI format (e.g. "32.0.15.6636") to standard NVIDIA version ("566.36").
    let parts: Vec<&str> = trimmed.split('.').collect();
    if parts.len() == 4 && parts[3].len() == 4 {
        if let Some(last_digit) = parts[2].chars().last() {
            let digits = format!("{last_digit}{}", parts[3]);
            if digits.len() == 5 && digits.chars().all(|c| c.is_ascii_digit()) {
                return format!("{}.{}", &digits[..3], &digits[3..]);
            }
        }
    }
    trimmed.to_string()
}

fn count_files_bounded(dir: &Path, max_depth: usize) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut count = 0usize;
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_file() {
            count += 1;
        } else if ft.is_dir() && max_depth > 0 {
            count += count_files_bounded(&entry.path(), max_depth - 1);
        }
    }
    count
}

const UNKNOWN_SPEC: &str = "확인 불가";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PcSpecs {
    pub cpu: String,
    pub ram: String,
    pub gpu: String,
}

impl PcSpecs {
    pub fn unknown() -> Self {
        Self {
            cpu: UNKNOWN_SPEC.to_string(),
            ram: UNKNOWN_SPEC.to_string(),
            gpu: UNKNOWN_SPEC.to_string(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct RawSpecs {
    #[serde(default)]
    cpu: String,
    #[serde(default)]
    ram: String,
    #[serde(default)]
    gpu: String,
}

fn non_empty_or_unknown(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        UNKNOWN_SPEC.to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn get_pc_specs() -> PcSpecs {
    #[cfg(not(target_os = "windows"))]
    {
        return PcSpecs::unknown();
    }

    #[cfg(target_os = "windows")]
    {
        const PS_SCRIPT: &str = r#"
$ErrorActionPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8

$cpu = (Get-ItemProperty -Path 'HKLM:\HARDWARE\DESCRIPTION\System\CentralProcessor\0' -Name 'ProcessorNameString').ProcessorNameString
if ([string]::IsNullOrWhiteSpace($cpu)) {
  $cpu = (Get-CimInstance Win32_Processor | Select-Object -First 1 -ExpandProperty Name)
}
if ([string]::IsNullOrWhiteSpace($cpu)) {
  $cpu = ''
} else {
  $cpu = ($cpu -replace '\s+', ' ').Trim()
}

$ram = ''
$cs = Get-CimInstance Win32_ComputerSystem | Select-Object -First 1
if ($cs -and $cs.TotalPhysicalMemory) {
  $ramGb = [math]::Round([double]$cs.TotalPhysicalMemory / 1GB)
  if ($ramGb -gt 0) { $ram = "$ramGb GB" }
}

$gpu = ''
$nvSmi = $null
$nv = Get-Command 'nvidia-smi' -ErrorAction SilentlyContinue
if ($nv) {
  $nvSmi = $nv.Source
} else {
  $fallbackSmi = Join-Path $env:ProgramFiles 'NVIDIA Corporation\NVSMI\nvidia-smi.exe'
  if (Test-Path -LiteralPath $fallbackSmi) { $nvSmi = $fallbackSmi }
}
if ($nvSmi) {
  $nvOut = & $nvSmi --query-gpu=name,memory.total --format=csv,noheader,nounits 2>$null
  if ($nvOut) {
    $line = ($nvOut | Select-Object -First 1).ToString().Trim()
    $parts = $line -split ','
    if ($parts.Count -ge 1 -and -not [string]::IsNullOrWhiteSpace($parts[0])) {
      $nvName = $parts[0].Trim()
      $nvGb = 0
      if ($parts.Count -ge 2) {
        $mib = 0.0
        if ([double]::TryParse($parts[1].Trim(), [System.Globalization.NumberStyles]::Any, [System.Globalization.CultureInfo]::InvariantCulture, [ref]$mib) -and $mib -gt 0) {
          $nvGb = [math]::Round($mib / 1024.0)
        }
      }
      if ($nvGb -gt 0) { $gpu = "$nvName ($nvGb GB)" } else { $gpu = $nvName }
    }
  }
}

if ([string]::IsNullOrWhiteSpace($gpu)) {
  $regVram = @{}
  $keys = Get-ChildItem 'HKLM:\SYSTEM\ControlSet001\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}' -ErrorAction SilentlyContinue
  foreach ($k in $keys) {
    $p = Get-ItemProperty -Path $k.PSPath -ErrorAction SilentlyContinue
    if ($p -and $p.DriverDesc -and $p.'HardwareInformation.qwMemorySize') {
      $raw = $p.'HardwareInformation.qwMemorySize'
      $bytes = [uint64]0
      if ($raw -is [byte[]] -and $raw.Length -ge 8) {
        $bytes = [BitConverter]::ToUInt64($raw, 0)
      } else {
        try { $bytes = [uint64]$raw } catch { $bytes = [uint64]0 }
      }
      if ($bytes -gt 0) {
        $desc = $p.DriverDesc.ToString().Trim()
        if (-not $regVram.ContainsKey($desc) -or $bytes -gt $regVram[$desc]) {
          $regVram[$desc] = $bytes
        }
      }
    }
  }

  $vcs = @(Get-CimInstance Win32_VideoController | Where-Object { $_.Name -and $_.Name -notmatch 'Microsoft Basic|Parsec|Virtual|Indirect' })
  if ($vcs.Count -eq 0) {
    $vcs = @(Get-CimInstance Win32_VideoController | Where-Object { $_.Name })
  }

  $bestName = ''
  $bestBytes = [uint64]0
  foreach ($vc in $vcs) {
    $name = $vc.Name.ToString().Trim()
    $bytes = [uint64]0
    if ($regVram.ContainsKey($name)) {
      $bytes = $regVram[$name]
    } elseif ($vc.AdapterRAM) {
      try { $bytes = [uint64]$vc.AdapterRAM } catch { $bytes = [uint64]0 }
    }
    if ([string]::IsNullOrWhiteSpace($bestName) -or $bytes -gt $bestBytes) {
      $bestName = $name
      $bestBytes = $bytes
    }
  }

  if (-not [string]::IsNullOrWhiteSpace($bestName)) {
    if ($bestBytes -ge 536870912) {
      $vramGb = [math]::Round([double]$bestBytes / 1GB)
      $gpu = "$bestName ($vramGb GB)"
    } else {
      $gpu = $bestName
    }
  }
}

[PSCustomObject]@{ cpu = $cpu; ram = $ram; gpu = $gpu } | ConvertTo-Json -Compress
"#;

        let mut child = match Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                PS_SCRIPT,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(c) => c,
            Err(_) => return PcSpecs::unknown(),
        };

        let stdout_handle = child.stdout.take().map(|mut out| {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = out.read_to_end(&mut buf);
                buf
            })
        });

        let deadline = Instant::now() + PS_TIMEOUT;
        let exited = loop {
            match child.try_wait() {
                Ok(Some(_)) => break true,
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        break false;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break false;
                }
            }
        };

        let bytes = stdout_handle
            .and_then(|h| h.join().ok())
            .unwrap_or_default();

        if !exited || bytes.is_empty() {
            return PcSpecs::unknown();
        }

        let text = String::from_utf8_lossy(&bytes);
        let json_str = text.trim().trim_start_matches('\u{feff}');
        match serde_json::from_str::<RawSpecs>(json_str) {
            Ok(raw) => PcSpecs {
                cpu: non_empty_or_unknown(&raw.cpu),
                ram: non_empty_or_unknown(&raw.ram),
                gpu: non_empty_or_unknown(&raw.gpu),
            },
            Err(_) => PcSpecs::unknown(),
        }
    }
}
