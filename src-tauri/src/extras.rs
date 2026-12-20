use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, SystemTime};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LauncherPrefs {
    #[serde(default)]
    pub vodka_dir: Option<String>,
    #[serde(default)]
    pub save_dir_override: Option<String>,
    #[serde(default)]
    pub snapshot_dir: Option<String>,
    #[serde(default)]
    pub cache_dir_override: Option<String>,
    #[serde(default = "default_true")]
    pub auto_backup_on_exit: bool,
    /// "ask" | "tray" | "exit"
    #[serde(default = "default_ask")]
    pub close_behavior: String,
}

fn default_true() -> bool {
    true
}

fn default_ask() -> String {
    "ask".to_string()
}

impl Default for LauncherPrefs {
    fn default() -> Self {
        Self {
            vodka_dir: None,
            save_dir_override: None,
            snapshot_dir: None,
            cache_dir_override: None,
            auto_backup_on_exit: true,
            close_behavior: "ask".to_string(),
        }
    }
}

pub fn appdata_dir() -> Result<PathBuf> {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .context("APPDATA 환경 변수를 찾을 수 없습니다.")
}

pub fn prefs_path() -> Result<PathBuf> {
    Ok(appdata_dir()?.join("SkkaLauncher With Vodka").join("config.json"))
}

pub fn load_prefs() -> LauncherPrefs {
    prefs_path()
        .ok()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<LauncherPrefs>(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

pub fn save_prefs(prefs: &LauncherPrefs) -> Result<()> {
    let p = prefs_path()?;
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = serde_json::to_string_pretty(prefs)?;
    fs::write(p, body)?;
    Ok(())
}

pub fn skuza_config_path() -> Result<PathBuf> {
    Ok(appdata_dir()?
        .join("app.skuza.vodka")
        .join("launcher-config.json"))
}

pub fn read_skuza_config_value() -> Value {
    skuza_config_path()
        .ok()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| Value::Object(Map::new()))
}

pub fn load_vodka_launch_json() -> Result<Value> {
    let path = skuza_config_path()?;
    if !path.is_file() {
        return Ok(Value::Object(Map::new()));
    }
    let s = fs::read_to_string(&path).context("VODKA 설정 파일 읽기 실패")?;
    let v: Value = serde_json::from_str(s.trim_start_matches('\u{feff}'))
        .context("VODKA 설정 JSON 파싱 실패")?;
    Ok(v.get("launch").cloned().unwrap_or_else(|| Value::Object(Map::new())))
}

pub fn save_vodka_launch_json(launch: Value) -> Result<()> {
    let path = skuza_config_path()?;
    let mut root: Value = if path.is_file() {
        let s = fs::read_to_string(&path).unwrap_or_else(|_| "{}".to_string());
        serde_json::from_str(s.trim_start_matches('\u{feff}'))
            .unwrap_or_else(|_| Value::Object(Map::new()))
    } else {
        Value::Object(Map::new())
    };

    if let Some(obj) = root.as_object_mut() {
        obj.insert("launch".to_string(), launch);
    }

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    if path.is_file() {
        let _ = fs::copy(&path, path.with_extension("json.skka.bak"));
    }
    fs::write(&path, serde_json::to_string_pretty(&root)?).context("VODKA 설정 저장 실패")?;
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct DiagCheck {
    pub id: String,
    pub label: String,
    /// "ok" | "warn" | "error"
    pub status: String,
    pub detail: String,
}

#[derive(Debug, Serialize)]
pub struct DiagnosticsReport {
    pub summary: String,
    pub has_error: bool,
    pub has_warn: bool,
    pub checks: Vec<DiagCheck>,
    pub optiscaler_errors: Vec<String>,
    pub menyoo_errors: Vec<String>,
    pub log_dir: String,
}

fn read_log_highlights(path: &Path, max_lines: usize) -> Vec<String> {
    let Ok(content) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in content.lines() {
        let low = line.to_ascii_lowercase();
        if low.contains("[e]")
            || low.contains("[error]")
            || low.contains("error")
            || low.contains("failed")
            || low.contains("crash")
            || low.contains("conflict")
            || low.contains("fault")
        {
            out.push(line.trim().to_string());
        }
    }
    if out.len() > max_lines {
        out.drain(0..out.len() - max_lines);
    }
    out
}

pub fn run_diagnostics(vodka_dir: &str) -> DiagnosticsReport {
    let dir = Path::new(vodka_dir.trim());
    let mut checks = Vec::new();

    let dxgi_on = dir.join("dxgi.dll").is_file();
    let dxgi_off = dir.join("dxgi.dll.disabled").is_file();
    let d3d12_on = dir.join("d3d12.dll").is_file();
    let ini_path = dir.join("OptiScaler.ini");
    let ini_text = fs::read_to_string(&ini_path).unwrap_or_default();
    let ini_exists = ini_path.is_file();
    let mfg_on = dir.join("OptiScaler/plugins/MFGUnlocker.asi").is_file();
    let mfg_off = dir.join("OptiScaler/plugins/MFGUnlocker.asi.disabled").is_file();

    let ini_true = |key: &str| -> bool {
        let target = key.to_ascii_lowercase();
        ini_text.lines().any(|l| {
            let t = l.trim();
            if t.starts_with(';') || t.starts_with('#') || t.starts_with('[') {
                return false;
            }
            if let Some((k, v)) = t.split_once('=') {
                if k.trim().to_ascii_lowercase() == target {
                    let val = v.split([';', '#']).next().unwrap_or("").trim().to_ascii_lowercase();
                    return val == "true" || val == "1";
                }
            }
            false
        })
    };

    // 1. DLL Load order check
    let proxy_log_path = dir.join("menyooStuff/menyoo_proxy.log");
    let proxy_text = fs::read_to_string(&proxy_log_path).unwrap_or_default();
    let detected_opti_in_proxy = proxy_text.contains("Detected active OptiScaler module");
    if dxgi_on && d3d12_on {
        checks.push(DiagCheck {
            id: "dll_order".into(),
            label: "DLL 로딩 순서 (dxgi.dll ↔ d3d12.dll)".into(),
            status: "ok".into(),
            detail: if detected_opti_in_proxy {
                "Menyoo가 OptiScaler(d3d12.dll)를 정상 감지해 충돌 없이 함께 로드되었어요.".into()
            } else {
                "dxgi.dll과 d3d12.dll이 모두 존재해요. (게임 실행 후 menyoo_proxy.log에서 최종 확인)".into()
            },
        });
    } else if dxgi_off && d3d12_on {
        checks.push(DiagCheck {
            id: "dll_order".into(),
            label: "DLL 로딩 순서 (dxgi.dll ↔ d3d12.dll)".into(),
            status: "warn".into(),
            detail: "OptiScaler(d3d12.dll)는 켜져 있지만 Menyoo(dxgi.dll)가 꺼져 있어요.".into(),
        });
    } else if !dxgi_on && !d3d12_on {
        checks.push(DiagCheck {
            id: "dll_order".into(),
            label: "DLL 로딩 순서 (dxgi.dll ↔ d3d12.dll)".into(),
            status: "warn".into(),
            detail: "dxgi.dll과 d3d12.dll이 모두 보이지 않아요.".into(),
        });
    } else {
        checks.push(DiagCheck {
            id: "dll_order".into(),
            label: "DLL 로딩 순서 (dxgi.dll ↔ d3d12.dll)".into(),
            status: "ok".into(),
            detail: format!(
                "dxgi.dll: {}, d3d12.dll: {}",
                if dxgi_on { "활성" } else { "없음" },
                if d3d12_on { "활성" } else { "없음" }
            ),
        });
    }

    // 2. LoadAsiPlugins
    let load_asi = ini_exists && ini_true("LoadAsiPlugins");
    checks.push(DiagCheck {
        id: "load_asi".into(),
        label: "OptiScaler.ini → LoadAsiPlugins".into(),
        status: if load_asi {
            "ok".into()
        } else if ini_exists {
            "error".into()
        } else {
            "warn".into()
        },
        detail: if load_asi {
            "LoadAsiPlugins = true (MFG Unlocker 및 .asi 플러그인 로드 활성)".into()
        } else if ini_exists {
            "LoadAsiPlugins가 꺼져 있어요. 설치 탭 제어에서 ASI ON을 눌러 주세요.".into()
        } else {
            "OptiScaler.ini 파일이 아직 없어요.".into()
        },
    });

    // 3. MFG Unlocker plugin check
    checks.push(DiagCheck {
        id: "mfg_plugin".into(),
        label: "MFG Unlocker 플러그인 상태".into(),
        status: if mfg_on && load_asi {
            "ok".into()
        } else if mfg_on && !load_asi {
            "error".into()
        } else if mfg_off {
            "warn".into()
        } else {
            "warn".into()
        },
        detail: if mfg_on && load_asi {
            "MFGUnlocker.asi 활성 + LoadAsiPlugins=true로 정상 구성됨.".into()
        } else if mfg_on {
            "MFGUnlocker.asi는 있으나 LoadAsiPlugins가 꺼져 있어 로드되지 않아요.".into()
        } else if mfg_off {
            "MFGUnlocker.asi가 비활성(.disabled) 상태예요.".into()
        } else {
            "MFGUnlocker.asi 파일이 없어요.".into()
        },
    });

    // 4. Menyoo Korean check
    let ko_exists = dir.join("menyooStuff/languages/ko-KR.json").is_file();
    checks.push(DiagCheck {
        id: "menyoo_ko".into(),
        label: "Menyoo 한글 번역 파일 (ko-KR.json)".into(),
        status: if ko_exists { "ok".into() } else { "warn".into() },
        detail: if ko_exists {
            "한글 번역 파일이 정상 위치에 있어요.".into()
        } else {
            "ko-KR.json이 없어요. 한글 업데이트 탭에서 적용해 주세요.".into()
        },
    });

    let opti_errors = read_log_highlights(&dir.join("OptiScaler.log"), 15);
    let menyoo_errors = read_log_highlights(&proxy_log_path, 15);

    let has_error = checks.iter().any(|c| c.status == "error")
        || !opti_errors.is_empty()
        || !menyoo_errors.is_empty();
    let has_warn = checks.iter().any(|c| c.status == "warn");

    let summary = if has_error {
        "확인 필요한 오류나 설정 충돌이 발견되었어요.".into()
    } else if has_warn {
        "치명적 오류는 없지만 점검해 볼 항목이 있어요.".into()
    } else {
        "주요 DLL 로딩 순서와 플러그인 설정이 모두 정상이에요!".into()
    };

    DiagnosticsReport {
        summary,
        has_error,
        has_warn,
        checks,
        optiscaler_errors: opti_errors,
        menyoo_errors,
        log_dir: dir.to_string_lossy().to_string(),
    }
}

pub fn is_vodka_running() -> bool {
    !crate::vodka_direct::find_vodka_pids().is_empty()
}

pub fn spawn_save_watcher<F>(backup_fn: F)
where
    F: Fn(&Path, &Path) + Send + 'static,
{
    thread::spawn(move || {
        let mut was_running = is_vodka_running();
        loop {
            thread::sleep(Duration::from_secs(5));
            let running = is_vodka_running();
            if was_running && !running {
                let prefs = load_prefs();
                if prefs.auto_backup_on_exit {
                    let skuza_data = skuza_config_path()
                        .ok()
                        .and_then(|p| fs::read_to_string(p).ok())
                        .and_then(|r| serde_json::from_str::<Value>(r.trim_start_matches('\u{feff}')).ok())
                        .and_then(|v| {
                            v.get("paths")
                                .and_then(|p| p.get("dataDir"))
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(PathBuf::from)
                        });
                    let save_dir = prefs
                        .save_dir_override
                        .filter(|s| !s.trim().is_empty())
                        .map(PathBuf::from)
                        .or_else(|| skuza_data.map(|d| d.join("7952987A").join("saves")))
                        .or_else(|| {
                            appdata_dir()
                                .ok()
                                .map(|d| d.join("app.skuza.vodka/data/7952987A/saves"))
                        });
                    if let Some(sd) = save_dir {
                        if sd.is_dir() {
                            let snap_dir = prefs
                                .snapshot_dir
                                .filter(|s| !s.trim().is_empty())
                                .map(PathBuf::from)
                                .unwrap_or_else(|| {
                                    sd.parent()
                                        .map(|p| p.join("snapshots"))
                                        .unwrap_or_else(|| sd.clone())
                                });
                            backup_fn(&sd, &snap_dir);
                            prune_old_snapshots(&snap_dir, 10);
                        }
                    }
                }
            }
            was_running = running;
        }
    });
}

fn prune_old_snapshots(dir: &Path, keep: usize) {
    let meta: std::collections::BTreeMap<String, crate::slvk_tools::SnapshotMeta> =
        fs::read_to_string(dir.join("snapshots-meta.json"))
            .ok()
            .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
            .unwrap_or_default();
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut zips: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            let low = name.to_ascii_lowercase();
            let is_pinned = meta.get(&name).is_some_and(|m| m.pinned);
            if !is_pinned && p.is_file() && low.starts_with("auto-backup-") && low.ends_with(".zip")
            {
                let mod_t = e.metadata().ok()?.modified().ok()?;
                Some((mod_t, p))
            } else {
                None
            }
        })
        .collect();
    zips.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, old_path) in zips.into_iter().skip(keep) {
        let _ = fs::remove_file(old_path);
    }
}

/// Detects the installed VODKA version from PE metadata (`vodka-launcher.exe`,
/// falling back to `vodka.exe`), then falls back to parsing `vX.Y.Z` from the folder name.
pub fn detect_vodka_version(vodka_dir: &Path) -> Option<String> {
    for exe_name in ["vodka-launcher.exe", "vodka.exe"] {
        let exe_path = vodka_dir.join(exe_name);
        if exe_path.is_file() {
            if let Some(version) = read_pe_version(&exe_path) {
                return Some(version);
            }
        }
    }
    vodka_dir
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(parse_version_from_dir_name)
}

#[cfg(windows)]
fn read_pe_version(exe_path: &Path) -> Option<String> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let script = "$vi = (Get-Item -LiteralPath $env:VODKA_EXE_PATH).VersionInfo; \
                  if (-not [string]::IsNullOrWhiteSpace($vi.ProductVersion)) { $vi.ProductVersion } \
                  else { $vi.FileVersion }";
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("VODKA_EXE_PATH", exe_path)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let cleaned = stdout
        .trim()
        .trim_matches('\0')
        .trim()
        .trim_start_matches(['v', 'V'])
        .trim();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned.to_string())
    }
}

#[cfg(not(windows))]
fn read_pe_version(_exe_path: &Path) -> Option<String> {
    None
}

fn parse_version_from_dir_name(dir_name: &str) -> Option<String> {
    let bytes = dir_name.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if (b == b'v' || b == b'V') && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) {
            let candidate: String = dir_name[i + 1..]
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            let candidate = candidate.trim_end_matches('.');
            let parts: Vec<&str> = candidate.split('.').collect();
            if parts.len() >= 3 && parts.iter().all(|p| !p.is_empty()) {
                return Some(candidate.to_string());
            }
        }
    }
    None
}

/// Backs up `ini_path` to `<ini_path>.skka.bak` and resets it to empty `[picture]` / `[untested]`.
pub fn reset_graphics_settings(ini_path: &Path) -> Result<()> {
    if ini_path.exists() {
        let mut backup_os = ini_path.as_os_str().to_os_string();
        backup_os.push(".skka.bak");
        fs::copy(ini_path, PathBuf::from(backup_os))
            .context("settings.ini 백업 실패")?;
    } else if let Some(parent) = ini_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    fs::write(ini_path, "[picture]\r\n[untested]\r\n")
        .context("settings.ini 초기화 실패")?;
    Ok(())
}
