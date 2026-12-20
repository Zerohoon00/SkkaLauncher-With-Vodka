// src-tauri/src/mfg_config.rs
// OptiScaler 없이 MFG-Unlocker 단독(XeMFG standalone) 배수 해제(2x~6x) 및
// XeSS / DLSS Dynamic MFG (Target FPS) 설정(RTXMFG-Universal.json) 관리

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

const CONFIG_FILENAME: &str = "RTXMFG-Universal.json";
const XESS_FG_DLL: &str = "libxess_fg.dll";
const XELL_DLL: &str = "libxell.dll";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MfgRuntimeConfig {
    // DLSS MFG / Dynamic MFG 키
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default = "default_true")]
    pub follow_game: bool,
    #[serde(default = "default_multiplier")]
    pub multiplier: u32,
    #[serde(default)]
    pub dynamic_target_frame_rate: u32,

    // XeMFG standalone 키 (OptiScaler 없이 2x~6x + Dynamic Target FPS)
    #[serde(default)]
    pub xemfg_standalone: bool,
    #[serde(default)]
    pub xemfg_streamline: u32,
    #[serde(default = "default_multiplier")]
    pub xemfg_frames: u32,
    #[serde(default)]
    pub xemfg_dynamic: bool,
    #[serde(default)]
    pub xemfg_target_fps: u32,
    #[serde(default = "default_rounding")]
    pub xemfg_rounding: u32,
    #[serde(default = "default_true")]
    pub xemfg_allow_1x: bool,
    #[serde(default)]
    pub xemfg_target_as_cap: bool,

    // UI 상태 표시용 read-only 메타데이터 (RTXMFG-Universal.json에는 저장하지 않음)
    #[serde(default)]
    pub mfg_dll_installed: bool,
    #[serde(default)]
    pub xemfg_runtime_ready: bool,
    #[serde(default)]
    pub optiscaler_present: bool,
}

fn default_mode() -> String {
    "follow".to_string()
}

fn default_true() -> bool {
    true
}

fn default_multiplier() -> u32 {
    2
}

fn default_rounding() -> u32 {
    1
}

impl Default for MfgRuntimeConfig {
    fn default() -> Self {
        Self {
            mode: default_mode(),
            follow_game: true,
            multiplier: 2,
            dynamic_target_frame_rate: 0,
            xemfg_standalone: false,
            xemfg_streamline: 0,
            xemfg_frames: 2,
            xemfg_dynamic: false,
            xemfg_target_fps: 0,
            xemfg_rounding: 1,
            xemfg_allow_1x: true,
            xemfg_target_as_cap: false,
            mfg_dll_installed: false,
            xemfg_runtime_ready: false,
            optiscaler_present: false,
        }
    }
}

pub fn config_path(vodka_dir: &Path) -> PathBuf {
    vodka_dir.join(CONFIG_FILENAME)
}

pub fn is_xemfg_standalone_enabled(vodka_dir: &Path) -> bool {
    let path = config_path(vodka_dir);
    let Ok(raw) = fs::read_to_string(path) else {
        return false;
    };
    let Ok(val) = serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')) else {
        return false;
    };
    match val.get("xemfgStandalone") {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(Value::String(s)) => matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on"),
        _ => false,
    }
}

pub fn has_mfg_unlocker_dll(vodka_dir: &Path) -> bool {
    let mfg_dir = vodka_dir.join("mfg");
    mfg_dir.join("MFGUnlocker.dll").is_file() || mfg_dir.join("RTX40MFG-Universal.dll").is_file()
}

fn find_xess_fg_source_dir(vodka_dir: &Path) -> Option<PathBuf> {
    let candidates = [
        vodka_dir.join("xess"),
        vodka_dir.to_path_buf(),
        vodka_dir.join("mfg").join("RTXMFG-XeSS"),
        vodka_dir.join("RTXMFG-XeSS"),
    ];
    candidates
        .into_iter()
        .find(|dir| dir.join(XESS_FG_DLL).is_file() && dir.join(XELL_DLL).is_file())
}

pub fn has_xemfg_runtime_dlls(vodka_dir: &Path) -> bool {
    let mfg_xess = vodka_dir.join("mfg").join("RTXMFG-XeSS");
    let root_xess = vodka_dir.join("RTXMFG-XeSS");
    let synced = (mfg_xess.join(XESS_FG_DLL).is_file() && mfg_xess.join(XELL_DLL).is_file())
        || (root_xess.join(XESS_FG_DLL).is_file() && root_xess.join(XELL_DLL).is_file());
    synced || find_xess_fg_source_dir(vodka_dir).is_some()
}

fn copy_if_needed(src: &Path, dst: &Path) -> Result<(), String> {
    if src == dst {
        return Ok(());
    }
    if let (Ok(s_meta), Ok(d_meta)) = (fs::metadata(src), fs::metadata(dst)) {
        if s_meta.len() == d_meta.len() {
            if let (Ok(s_mod), Ok(d_mod)) = (s_meta.modified(), d_meta.modified()) {
                if s_mod == d_mod {
                    return Ok(());
                }
            }
        }
    }
    fs::copy(src, dst)
        .map(|_| ())
        .map_err(|e| format!("DLL 복사 실패 ({} -> {}): {e}", src.display(), dst.display()))
}

pub fn sync_xemfg_runtime_files(vodka_dir: &Path) -> Result<bool, String> {
    let Some(src_dir) = find_xess_fg_source_dir(vodka_dir) else {
        return Ok(false);
    };

    let src_fg = src_dir.join(XESS_FG_DLL);
    let src_ll = src_dir.join(XELL_DLL);

    let targets = [
        vodka_dir.join("mfg").join("RTXMFG-XeSS"),
        vodka_dir.join("RTXMFG-XeSS"),
    ];

    for target_dir in &targets {
        fs::create_dir_all(target_dir)
            .map_err(|e| format!("RTXMFG-XeSS 폴더 생성 실패 ({}): {e}", target_dir.display()))?;
        copy_if_needed(&src_fg, &target_dir.join(XESS_FG_DLL))?;
        copy_if_needed(&src_ll, &target_dir.join(XELL_DLL))?;
    }

    Ok(true)
}

fn normalize_config(mut cfg: MfgRuntimeConfig, vodka_dir: &Path) -> MfgRuntimeConfig {
    cfg.mode = match cfg.mode.as_str() {
        "follow" | "fixed" | "dynamic" => cfg.mode,
        _ => {
            if cfg.follow_game {
                "follow".to_string()
            } else {
                "fixed".to_string()
            }
        }
    };
    cfg.follow_game = cfg.mode == "follow";
    cfg.multiplier = cfg.multiplier.clamp(2, 6);
    cfg.dynamic_target_frame_rate = if cfg.dynamic_target_frame_rate == 0 {
        0
    } else {
        cfg.dynamic_target_frame_rate.clamp(45, 360)
    };

    cfg.xemfg_frames = cfg.xemfg_frames.clamp(2, 6);
    cfg.xemfg_target_fps = if cfg.xemfg_target_fps == 0 {
        0
    } else {
        cfg.xemfg_target_fps.clamp(45, 360)
    };
    cfg.xemfg_rounding = cfg.xemfg_rounding.min(2);
    // XeMFG 단독 모드에서는 고정(2x~6x)과 Dynamic 목표 FPS 간 실시간 전환을 위해 스왑체인 테이크오버(2) 유지
    cfg.xemfg_streamline = if cfg.xemfg_standalone { 2 } else { 0 };

    cfg.mfg_dll_installed = has_mfg_unlocker_dll(vodka_dir);
    cfg.xemfg_runtime_ready = has_xemfg_runtime_dlls(vodka_dir);
    cfg.optiscaler_present = vodka_dir.join("d3d12.dll").is_file() && vodka_dir.join("OptiScaler.ini").is_file();
    cfg
}

fn read_json_object(path: &Path) -> Map<String, Value> {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')).ok())
        .and_then(|val| match val {
            Value::Object(map) => Some(map),
            _ => None,
        })
        .unwrap_or_default()
}

pub fn get_config(vodka_dir: &Path) -> Result<MfgRuntimeConfig, String> {
    let path = config_path(vodka_dir);
    let parsed: MfgRuntimeConfig = if path.is_file() {
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("{} 읽기 실패: {e}", path.display()))?;
        serde_json::from_str(raw.trim_start_matches('\u{feff}')).unwrap_or_default()
    } else {
        MfgRuntimeConfig::default()
    };
    Ok(normalize_config(parsed, vodka_dir))
}

pub fn save_config(vodka_dir: &Path, config: MfgRuntimeConfig) -> Result<MfgRuntimeConfig, String> {
    fs::create_dir_all(vodka_dir)
        .map_err(|e| format!("VODKA 폴더 접근 실패 ({}): {e}", vodka_dir.display()))?;

    let normalized = normalize_config(config, vodka_dir);
    let path = config_path(vodka_dir);

    // 기존 RTXMFG-Universal.json의 사용자 설정(단축키, DLSS5 등)은 100% 보존
    let mut map = read_json_object(&path);
    map.insert("mode".into(), Value::String(normalized.mode.clone()));
    map.insert("followGame".into(), Value::Bool(normalized.follow_game));
    map.insert("multiplier".into(), Value::from(normalized.multiplier));
    map.insert(
        "dynamicTargetFrameRate".into(),
        Value::from(normalized.dynamic_target_frame_rate),
    );
    map.insert("xemfgStandalone".into(), Value::Bool(normalized.xemfg_standalone));
    map.insert("xemfgStreamline".into(), Value::from(normalized.xemfg_streamline));
    map.insert("xemfgFrames".into(), Value::from(normalized.xemfg_frames));
    map.insert("xemfgDynamic".into(), Value::Bool(normalized.xemfg_dynamic));
    map.insert("xemfgTargetFps".into(), Value::from(normalized.xemfg_target_fps));
    map.insert("xemfgRounding".into(), Value::from(normalized.xemfg_rounding));
    map.insert("xemfgAllow1x".into(), Value::Bool(normalized.xemfg_allow_1x));
    map.insert("xemfgTargetAsCap".into(), Value::Bool(normalized.xemfg_target_as_cap));

    // MFGUnlocker.dll v1.7.3 라이브 리로드 파서가 요구하는 필수 필드 보장 (누락 시 'Ignored an invalid live control config update' 발생)
    map.entry("dlssgPreset".to_string()).or_insert_with(|| Value::from(0));
    map.entry("dlssgDefaults".to_string()).or_insert_with(|| Value::from(1));
    map.entry("vsyncMode".to_string()).or_insert_with(|| Value::from(0));
    map.entry("reflexFrameLimitFps".to_string()).or_insert_with(|| Value::from(0));
    map.entry("generatedOnlyDebug".to_string()).or_insert_with(|| Value::Bool(false));
    map.entry("intervalLogging".to_string()).or_insert_with(|| Value::Bool(false));
    map.entry("version".to_string()).or_insert_with(|| Value::from(13));

    // MFGUnlocker.dll 자체 직렬화 형식과 동일한 단일 줄 콤팩트 JSON으로 저장
    let serialized = serde_json::to_string(&Value::Object(map))
        .map_err(|e| format!("RTXMFG-Universal.json 직렬화 실패: {e}"))?;
    // 원자적 교체로 실행 중인 MFGUnlocker.dll 파일 감시가 반쪽짜리 JSON을 읽지 않도록 보장
    if let Ok(mut staged) = tempfile::NamedTempFile::new_in(vodka_dir) {
        use std::io::Write;
        staged
            .write_all(serialized.as_bytes())
            .and_then(|_| staged.flush())
            .map_err(|e| format!("{} 임시 저장 실패: {e}", path.display()))?;
        if staged.persist(&path).is_err() {
            fs::write(&path, &serialized)
                .map_err(|e| format!("{} 저장 실패: {e}", path.display()))?;
        }
    } else {
        fs::write(&path, &serialized)
            .map_err(|e| format!("{} 저장 실패: {e}", path.display()))?;
    }

    if normalized.xemfg_standalone {
        let _ = sync_xemfg_runtime_files(vodka_dir);
    }

    Ok(normalize_config(normalized, vodka_dir))
}

pub fn prepare_standalone(vodka_dir: &Path) -> Result<String, String> {
    fs::create_dir_all(vodka_dir)
        .map_err(|e| format!("VODKA 폴더 접근 실패 ({}): {e}", vodka_dir.display()))?;

    let mut installed_parts: Vec<&str> = Vec::new();

    if !has_mfg_unlocker_dll(vodka_dir) {
        crate::vodka_runtimes::install_runtime(vodka_dir, "mfg").map_err(|e| e.to_string())?;
        installed_parts.push("MFG Unlocker v1.7.3");
    }

    if find_xess_fg_source_dir(vodka_dir).is_none() {
        crate::vodka_runtimes::install_runtime(vodka_dir, "xess").map_err(|e| e.to_string())?;
        installed_parts.push("Intel XeSS SDK 3.0.2");
    }

    if !sync_xemfg_runtime_files(vodka_dir)? {
        return Err("XeSS FG 런타임 파일(libxess_fg.dll, libxell.dll)을 찾지 못했어요.".into());
    }

    if installed_parts.is_empty() {
        Ok("XeMFG 단독 런타임 준비 완료! (RTXMFG-XeSS DLL 동기화됨)".into())
    } else {
        Ok(format!(
            "{} 자동 설치 및 RTXMFG-XeSS 동기화를 완료했어요!",
            installed_parts.join(" + ")
        ))
    }
}
