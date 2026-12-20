// src-tauri/src/vodka_direct.rs
// VODKA v0.7.0 process.rs::prepare_command 패리티 (F9/F10/F7 및 런타임 환경변수 100% 일치)
use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::fs;
use std::io::{BufRead, BufReader, Read};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use tauri::Emitter;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MAX_LIVE_LOGS: usize = 500;
const LIVE_METRICS_TTL: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Default)]
struct LiveMetrics {
    fps: Option<f64>,
    frame_time_ms: Option<f64>,
    has_interval_total: bool,
    updated_at: Option<Instant>,
}

static PLAY_STATE: OnceLock<Mutex<Option<(u32, Instant)>>> = OnceLock::new();
static LIVE_LOGS: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();
static LIVE_METRICS: OnceLock<Mutex<LiveMetrics>> = OnceLock::new();
static SHADER_PID: OnceLock<Mutex<Option<u32>>> = OnceLock::new();

fn live_metrics_cell() -> &'static Mutex<LiveMetrics> {
    LIVE_METRICS.get_or_init(|| Mutex::new(LiveMetrics::default()))
}

pub fn reset_live_metrics() {
    let mut guard = live_metrics_cell().lock().unwrap_or_else(|e| e.into_inner());
    *guard = LiveMetrics::default();
}

fn parse_leading_number(s: &str) -> Option<(f64, &str)> {
    let trimmed = s.trim_start();
    let end = trimmed
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(trimmed.len());
    if end == 0 {
        return None;
    }
    let val = trimmed[..end].parse::<f64>().ok()?;
    if !val.is_finite() || val <= 0.0 {
        return None;
    }
    Some((val, &trimmed[end..]))
}

fn parse_trailing_number(s: &str) -> Option<f64> {
    let trimmed = s.trim_end();
    let start = trimmed
        .rfind(|c: char| !(c.is_ascii_digit() || c == '.'))
        .map(|idx| idx + 1)
        .unwrap_or(0);
    if start >= trimmed.len() {
        return None;
    }
    let val = trimmed[start..].parse::<f64>().ok()?;
    if !val.is_finite() || val <= 0.0 {
        return None;
    }
    Some(val)
}

fn has_word_boundary_after(rest: &str) -> bool {
    match rest.chars().next() {
        None => true,
        Some(c) => !c.is_ascii_alphanumeric() && c != '_',
    }
}

/// 공식 Vodka v0.7.0 (`frameMetrics.ts`)과 동일한 stdout/stderr FPS·프레임타임 파서:
/// 1) `times between presents over <frames> frames:` ... `total interval <us> us`
/// 2) 구버전 런타임 fallback (`!has_interval_total`): `<fps> fps[, ] <ms> ms/frame`
fn parse_vodka_metrics_line(line: &str, has_interval_total: bool) -> Option<(f64, f64, bool)> {
    let lower = line.to_ascii_lowercase();

    const PRESENTS_PREFIX: &str = "times between presents over ";
    const INTERVAL_PREFIX: &str = "total interval ";

    if let Some(p_idx) = lower.find(PRESENTS_PREFIX) {
        let after_presents = &lower[p_idx + PRESENTS_PREFIX.len()..];
        if let Some((frames, after_frames)) = parse_leading_number(after_presents) {
            let after_frames_trimmed = after_frames.trim_start();
            if let Some(rest_after_frames_kw) = after_frames_trimmed.strip_prefix("frames") {
                if has_word_boundary_after(rest_after_frames_kw) {
                    if let Some(i_idx) = rest_after_frames_kw.find(INTERVAL_PREFIX) {
                        let after_interval =
                            &rest_after_frames_kw[i_idx + INTERVAL_PREFIX.len()..];
                        if let Some((us, after_us)) = parse_leading_number(after_interval) {
                            let after_us_trimmed = after_us.trim_start();
                            if let Some(rest_after_us_kw) = after_us_trimmed.strip_prefix("us") {
                                if has_word_boundary_after(rest_after_us_kw) {
                                    let fps = (frames * 1_000_000.0) / us;
                                    let frame_ms = us / (frames * 1000.0);
                                    if fps.is_finite() && frame_ms.is_finite() && fps < 10000.0 {
                                        return Some((fps, frame_ms, true));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if !has_interval_total {
        let mut search_offset = 0;
        while let Some(rel_fps_idx) = lower[search_offset..].find("fps") {
            let fps_idx = search_offset + rel_fps_idx;
            let before_fps = &lower[..fps_idx];
            let after_fps = &lower[fps_idx + 3..];

            if has_word_boundary_after(after_fps) {
                if let Some(fps) = parse_trailing_number(before_fps) {
                    let after_sep = after_fps
                        .trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
                    if let Some((ms, after_ms)) = parse_leading_number(after_sep) {
                        let after_ms_trimmed = after_ms.trim_start();
                        if let Some(rest_ms_unit) = after_ms_trimmed.strip_prefix("ms/frame") {
                            if has_word_boundary_after(rest_ms_unit) && fps < 10000.0 && ms < 10000.0 {
                                return Some((fps, ms, false));
                            }
                        }
                    }
                }
            }

            search_offset = fps_idx + 3;
        }
    }

    None
}

fn update_live_metrics_from_line(line: &str) {
    let has_interval_total = live_metrics_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .has_interval_total;

    if let Some((fps, frame_ms, is_interval_total)) =
        parse_vodka_metrics_line(line, has_interval_total)
    {
        let mut guard = live_metrics_cell().lock().unwrap_or_else(|e| e.into_inner());
        if is_interval_total || !guard.has_interval_total {
            guard.fps = Some(fps);
            guard.frame_time_ms = Some(frame_ms);
            if is_interval_total {
                guard.has_interval_total = true;
            }
            guard.updated_at = Some(Instant::now());
        }
    }
}

fn read_cached_live_metrics() -> Option<(f64, f64)> {
    let guard = live_metrics_cell().lock().unwrap_or_else(|e| e.into_inner());
    let updated_at = guard.updated_at?;
    if updated_at.elapsed() > LIVE_METRICS_TTL {
        return None;
    }
    let fps = guard.fps?;
    let frame_time_ms = guard.frame_time_ms.unwrap_or_else(|| 1000.0 / fps);
    Some((fps, frame_time_ms))
}

fn live_logs_store() -> &'static Mutex<VecDeque<String>> {
    LIVE_LOGS.get_or_init(|| Mutex::new(VecDeque::with_capacity(MAX_LIVE_LOGS)))
}

fn shader_pid_store() -> &'static Mutex<Option<u32>> {
    SHADER_PID.get_or_init(|| Mutex::new(None))
}

fn push_live_log(line: String) {
    let mut guard = live_logs_store().lock().unwrap_or_else(|e| e.into_inner());
    if guard.len() >= MAX_LIVE_LOGS {
        guard.pop_front();
    }
    guard.push_back(line);
}

pub fn get_live_logs() -> Vec<String> {
    live_logs_store()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .cloned()
        .collect()
}

pub fn clear_live_logs() {
    live_logs_store().lock().unwrap_or_else(|e| e.into_inner()).clear();
}

fn spawn_game_log_reader<R: Read + Send + 'static>(
    app: tauri::AppHandle,
    reader: R,
    stream_name: &'static str,
    prefix: &'static str,
) {
    thread::spawn(move || {
        let mut buf_reader = BufReader::new(reader);
        let mut raw = Vec::new();
        loop {
            raw.clear();
            match buf_reader.read_until(b'\n', &mut raw) {
                Ok(0) => break,
                Ok(_) => {
                    while matches!(raw.last(), Some(b'\n' | b'\r')) {
                        raw.pop();
                    }
                    let line = String::from_utf8_lossy(&raw).into_owned();
                    update_live_metrics_from_line(&line);
                    let formatted = format!("{prefix} {line}");
                    push_live_log(formatted.clone());
                    let _ = app.emit("vodka-log", json!({ "stream": stream_name, "line": formatted }));
                }
                Err(_) => break,
            }
        }
    });
}

fn parse_shader_progress(line: &str) -> Option<(u64, u64, u32)> {
    let bytes = line.as_bytes();
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'/' && idx > 0 && idx + 1 < bytes.len() {
            let mut left = idx;
            while left > 0 && bytes[left - 1].is_ascii_digit() {
                left -= 1;
            }
            let mut right = idx + 1;
            while right < bytes.len() && bytes[right].is_ascii_digit() {
                right += 1;
            }
            if left < idx && idx + 1 < right {
                let left_ok = left == 0 || !bytes[left - 1].is_ascii_alphabetic();
                let right_ok = right == bytes.len() || !bytes[right].is_ascii_alphabetic();
                if left_ok && right_ok {
                    if let (Ok(done), Ok(total)) = (
                        line[left..idx].parse::<u64>(),
                        line[idx + 1..right].parse::<u64>(),
                    ) {
                        if total > 0 && done <= total {
                            let pct = ((done as f64 / total as f64) * 100.0).round().clamp(0.0, 100.0) as u32;
                            return Some((done, total, pct));
                        }
                    }
                }
            }
        }
    }
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'%' && idx > 0 {
            let mut left = idx;
            let mut seen_dot = false;
            while left > 0 {
                let prev = bytes[left - 1];
                if prev.is_ascii_digit() {
                    left -= 1;
                } else if prev == b'.' && !seen_dot {
                    seen_dot = true;
                    left -= 1;
                } else {
                    break;
                }
            }
            if left < idx {
                if let Ok(pct_f) = line[left..idx].parse::<f64>() {
                    if (0.0..=100.0).contains(&pct_f) {
                        let pct = pct_f.round().clamp(0.0, 100.0) as u32;
                        return Some((pct as u64, 100, pct));
                    }
                }
            }
        }
    }
    None
}

fn spawn_shader_reader<R: Read + Send + 'static>(app: tauri::AppHandle, reader: R) {
    thread::spawn(move || {
        let mut buf_reader = BufReader::new(reader);
        let mut raw = Vec::new();
        loop {
            raw.clear();
            match buf_reader.read_until(b'\n', &mut raw) {
                Ok(0) => break,
                Ok(_) => {
                    while matches!(raw.last(), Some(b'\n' | b'\r')) {
                        raw.pop();
                    }
                    let line = String::from_utf8_lossy(&raw).into_owned();
                    let _ = app.emit("shader-log", json!({ "line": line }));
                    if let Some((done, total, percent)) = parse_shader_progress(&line) {
                        let _ = app.emit(
                            "shader-progress",
                            json!({
                                "running": true,
                                "done": done,
                                "total": total,
                                "percent": percent,
                                "line": line,
                            }),
                        );
                    }
                }
                Err(_) => break,
            }
        }
    });
}

const MANAGED_LARP_ENV_KEYS: &[&str] = &[
    "LARP_LOG",
    "LARP_GAME_DIR",
    "LARP_CACHE_DIR",
    "LARP_SHADER_REPLACE",
    "LARP_DATA_DIR",
    "LARP_DLSS_PATH",
    "LARP_FSR_PATH",
    "LARP_XESS_PATH",
    "LARP_STREAMLINE_DIR",
    "LARP_MNK",
    "LARP_MNK_BINDINGS",
    "LARP_MOUSE_RAW_THREAD",
    "LARP_OVERLAY_THEME",
    "LARP_XESS_FG",
    "LARP_MFG_UNLOCKER",
    "LARP_RESOLUTION",
    "LARP_DLSS_PRESET",
    "LARP_DLSS_INT8",
    "LARP_DLSS_INT8_DIR",
    "LARP_DLSS_INT8_FG",
    "LARP_FRAME_GENERATOR",
    "LARP_FRAME_GENERATION",
    "RTX_MFG_CONFIG_PATH",
    "RTX_MFG_STATUS_PATH",
    "LARP_OWNED",
    "LARP_RT",
    "LARP_SUBRENDER_WORKERS",
    "LARP_LAZY_PIPELINES",
    "LARP_PERF_OVERLAY",
    "LARP_HIDE_PIPELINE_BANNER",
    "LARP_GAME_LANGUAGE",
    "LARP_ULTRAWIDE",
    "LARP_MODS_DIR",
    "LARP_NO_MODS",
    "LARP_NO_TEARING",
    "LARP_VSYNC",
    "LARP_ASYNC_COMPUTE",
    "LARP_WEATHER_FIX",
    "LARP_RAIN_FIX",
    "LARP_DS_TRIGGERS",
    "LARP_DS_HAPTICS",
    "LARP_DS_TRIGGER_STRENGTH",
    "LARP_DS_LIGHTBAR",
    "LARP_DUALSENSE",
    "LARP_DS_SDL",
    "LARP_MIP_BIAS",
    "LARP_KEPT_MIPS_MB",
    "LARP_DSTORAGE_CACHE_GB",
    "LARP_D3D12_DRED",
    "LARP_DLSS_NR_PATH",
];

#[derive(Debug, Clone, Serialize)]
pub struct PlayTelemetry {
    pub running: bool,
    pub pid: Option<u32>,
    pub elapsed_secs: u64,
    pub session_label: String,
    pub fps: Option<f64>,
    pub frame_time_ms: Option<f64>,
}

fn state() -> &'static Mutex<Option<(u32, Instant)>> {
    PLAY_STATE.get_or_init(|| Mutex::new(None))
}

fn non_empty(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn cfg_str<'a>(config: &'a Value, section: &str, key: &str) -> Option<&'a str> {
    config.get(section).and_then(|s| s.get(key)).and_then(non_empty)
}

fn cfg_bool(config: &Value, section: &str, key: &str) -> Option<bool> {
    config.get(section).and_then(|s| s.get(key)).and_then(Value::as_bool)
}

fn cfg_num_str(config: &Value, section: &str, key: &str) -> Option<String> {
    let v = config.get(section)?.get(key)?;
    match v {
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        _ => None,
    }
}

fn vodka_appdata_root() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("app.skuza.vodka")
}

fn clear_managed_larp_envs(cmd: &mut Command) {
    for (k, _) in std::env::vars_os() {
        let upper = k.to_string_lossy().to_ascii_uppercase();
        if MANAGED_LARP_ENV_KEYS.contains(&upper.as_str()) {
            cmd.env_remove(k);
        }
    }
}

fn resolve_console(config: &Value) -> &'static str {
    match cfg_str(config, "launch", "console") {
        Some(c) if c.eq_ignore_ascii_case("series-x") => "series-x",
        _ => "series-s",
    }
}

fn primary_display() -> Option<(u32, u32)> {
    #[cfg(windows)]
    {
        use windows::Win32::Graphics::Gdi::{EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS};
        let mut mode = DEVMODEW {
            dmSize: std::mem::size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let ok = unsafe { EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut mode) };
        return (ok.as_bool() && mode.dmPelsWidth > 0 && mode.dmPelsHeight > 0)
            .then_some((mode.dmPelsWidth, mode.dmPelsHeight));
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Match VODKA v0.8.1 hardware.rs: valid display size range for Auto + Ultrawide native output.
fn ultrawide_display(ultrawide: bool, display: Option<(u32, u32)>) -> Option<(u32, u32)> {
    display.filter(|(w, h)| ultrawide && (640..=7680).contains(w) && (360..=4320).contains(h))
}

/// Match VODKA v0.8.1 hardware.rs::default_resolution (aspect-ratio-aware auto resolution).
fn default_resolution(console: &str, display: Option<(u32, u32)>) -> &'static str {
    const CHOICES: &[(u32, u32, &str)] = &[
        (3840, 2400, "3840x2400"),
        (3840, 2160, "3840x2160"),
        (3440, 1440, "3440x1440"),
        (2560, 1600, "2560x1600"),
        (2560, 1440, "2560x1440"),
        (1920, 1200, "1920x1200"),
        (1920, 1080, "1920x1080"),
        (1680, 1050, "1680x1050"),
        (1664, 936, "1664x936"),
        (1280, 800, "1280x800"),
        (1280, 720, "1280x720"),
    ];
    let is_x = console == "series-x";
    let Some((dw, dh)) = display else {
        return if is_x { "3840x2160" } else { "1920x1080" };
    };
    let cap = if is_x { 3840 * 2400 } else { 2560 * 1440 };
    CHOICES
        .iter()
        .filter(|&&(w, h, _)| w <= dw && h <= dh && w * h <= cap)
        .max_by_key(|&&(w, h, _)| {
            let same_aspect = u64::from(w) * u64::from(dh) == u64::from(h) * u64::from(dw);
            (same_aspect, w * h)
        })
        .map_or("1280x720", |&(_, _, label)| label)
}

fn resolve_auto_resolution(config: &Value, console: &str) -> Option<String> {
    if let Some(res) = cfg_str(config, "launch", "resolution")
        .filter(|s| !s.eq_ignore_ascii_case("default"))
    {
        return Some(res.to_string());
    }
    let ultrawide = cfg_bool(config, "launch", "ultrawide").unwrap_or(false);
    let display = primary_display();
    // VODKA v0.8.1: Auto + Ultrawide leaves LARP_RESOLUTION unset so native display size & uw-options.ini apply.
    if ultrawide_display(ultrawide, display).is_some() {
        return None;
    }
    let size = default_resolution(console, display);
    let fallback = default_resolution(console, None);
    (size != fallback).then(|| size.to_string())
}

fn overlay_theme_env(config: &Value) -> String {
    let preset = cfg_str(config, "theme", "preset").unwrap_or("ember");
    let mut parts = vec![preset.to_string()];
    if let Some(colors) = config
        .get("theme")
        .and_then(|t| t.get("colors"))
        .and_then(Value::as_object)
    {
        for (k, v) in colors {
            if let Some(val) = v.as_str().filter(|s| !s.trim().is_empty()) {
                parts.push(format!("{k}={}", val.trim()));
            }
        }
    }
    parts.join(";")
}

fn resolve_subrender_workers(config: &Value) -> Option<String> {
    let raw = cfg_num_str(config, "launch", "subrenderWorkers")?;
    let n = raw.parse::<u8>().ok()?;
    if n == 0 {
        None
    } else {
        Some(n.clamp(5, 8).to_string())
    }
}

fn different_loaders(game_dir: &Path) -> bool {
    let original = game_dir.join("amd_fidelityfx_loader_xbox_original.dll");
    let active = game_dir.join("amd_fidelityfx_loader_xbox.dll");
    let (Ok(a), Ok(b)) = (fs::metadata(&original), fs::metadata(&active)) else {
        return false;
    };
    if !a.is_file() || !b.is_file() || a.len() == 0 || b.len() == 0 {
        return false;
    }
    if a.len() != b.len() {
        return true;
    }
    let (Ok(mut fa), Ok(mut fb)) = (fs::File::open(original), fs::File::open(active)) else {
        return false;
    };
    let (mut ba, mut bb) = ([0u8; 8192], [0u8; 8192]);
    let mut rem = a.len();
    while rem > 0 {
        let n = rem.min(ba.len() as u64) as usize;
        if fa.read_exact(&mut ba[..n]).is_err() || fb.read_exact(&mut bb[..n]).is_err() {
            return false;
        }
        if ba[..n] != bb[..n] {
            return true;
        }
        rem -= n as u64;
    }
    false
}

/// VODKA v0.8.1 environment.rs: TrueKeys requires WM_INPUT on the game window
/// and VODKA's own MnK layer disabled (LARP_MNK=0).
fn is_truekeys_active(game_dir: &Path) -> bool {
    game_dir.join("truekeys.ini").is_file() && different_loaders(game_dir)
}

fn detect_nvidia_arch() -> Option<&'static str> {
    #[cfg(windows)]
    {
        use windows::Win32::Graphics::Dxgi::{
            CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1,
        };
        let factory = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }.ok()?;
        for idx in 0.. {
            let Ok(adapter) = (unsafe { factory.EnumAdapters1(idx) }) else {
                break;
            };
            let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
                continue;
            };
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            if desc.VendorId != 0x10de {
                continue;
            }
            let end = desc
                .Description
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(desc.Description.len());
            let lower = String::from_utf16_lossy(&desc.Description[..end]).to_ascii_lowercase();
            for word in lower.split_ascii_whitespace() {
                match word {
                    "blackwell" => return Some("blackwell"),
                    "ada" => return Some("ada"),
                    "quadro" => return Some("turing"),
                    _ => {}
                }
            }
            let compact = lower.replace(' ', "");
            for (model, arch) in [
                ("titanrtx", "turing"),
                ("rtxa", "ampere"),
                ("rtx2050", "ampere"),
                ("rtx20", "turing"),
                ("gtx16", "turing"),
                ("rtx30", "ampere"),
                ("rtx40", "ada"),
                ("rtx50", "blackwell"),
            ] {
                if compact.contains(model) {
                    return Some(arch);
                }
            }
            return None;
        }
    }
    None
}

/// VODKA v0.8.1 runtimes.rs: suppress MFG-Unlocker's first-launch overlay popup.
fn mark_mfg_menu_seen(vodka_dir: &Path) {
    let ini = vodka_dir.join("RTX40MFG-UI.ini");
    let text = match fs::read_to_string(&ini) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return,
    };
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut section = String::new();
    let mut overlay_end = None;
    for (i, line) in lines.iter_mut().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = trimmed.to_ascii_lowercase();
            continue;
        }
        if section == "[overlay]" {
            overlay_end = Some(i + 1);
            if let Some((k, v)) = trimmed.split_once('=') {
                if k.trim().eq_ignore_ascii_case("FirstLaunchMenuShown") {
                    if v.trim() == "1" {
                        return;
                    }
                    *line = "FirstLaunchMenuShown=1".to_owned();
                    let _ = fs::write(&ini, format!("{}\r\n", lines.join("\r\n")));
                    return;
                }
            }
        }
    }
    match overlay_end.or_else(|| {
        lines
            .iter()
            .position(|l| l.trim().eq_ignore_ascii_case("[overlay]"))
            .map(|i| i + 1)
    }) {
        Some(at) => lines.insert(at, "FirstLaunchMenuShown=1".to_owned()),
        None => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push("[Overlay]".to_owned());
            lines.push("FirstLaunchMenuShown=1".to_owned());
        }
    }
    let _ = fs::write(&ini, format!("{}\r\n", lines.join("\r\n")));
}

fn resolve_runtime_dir(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    folder: &str,
    marker_file: &str,
) -> Option<PathBuf> {
    let candidates = [
        Some(vodka_dir.join(folder)),
        game_dir.map(|g| g.join("bin").join(folder)),
        game_dir.map(|g| g.join(folder)),
    ];
    for c in candidates.into_iter().flatten() {
        if c.join(marker_file).is_file() {
            return Some(c);
        }
    }
    let fallback = vodka_dir.join(folder);
    if fallback.is_dir() {
        return Some(fallback);
    }
    game_dir
        .map(|g| g.join("bin").join(folder))
        .filter(|p| p.is_dir())
        .or_else(|| game_dir.map(|g| g.join(folder)).filter(|p| p.is_dir()))
}

struct SettingsFgState {
    xess_mult: Option<&'static str>,
    starts_dlss: bool,
    neural_rendering: bool,
}

fn read_settings_fg_state(data_dir: &Path) -> SettingsFgState {
    let title_ini = data_dir.join("7952987A").join("settings.ini");
    let text = fs::read_to_string(&title_ini)
        .or_else(|_| fs::read_to_string(data_dir.join("settings.ini")))
        .unwrap_or_default();
    let mut fg_gen = String::new();
    let mut fg_mult = String::new();
    let mut neural_rendering = false;
    for raw in text.trim_start_matches('\u{feff}').lines() {
        let line = raw
            .split('#')
            .next()
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().trim_matches('"').to_ascii_lowercase();
            if key == "frame_generator" || key == "frame_generation_provider" {
                fg_gen = val;
            } else if key == "frame_generation" {
                fg_mult = val;
            } else if key == "neural_rendering" {
                neural_rendering = val == "on";
            }
        }
    }
    let xess_mult = if fg_gen == "xess" {
        match fg_mult.as_str() {
            "2x" => Some("2"),
            "3x" => Some("3"),
            "4x" => Some("4"),
            _ => None,
        }
    } else {
        None
    };
    let starts_dlss = xess_mult.is_none()
        && matches!(fg_mult.as_str(), "2x" | "3x" | "4x")
        && (fg_gen.is_empty() || fg_gen == "default" || fg_gen == "dlss");
    SettingsFgState {
        xess_mult,
        starts_dlss,
        neural_rendering,
    }
}

fn resolve_mfg_unlocker(vodka_dir: &Path, game_dir: Option<&Path>, config: &Value, force_enable: bool) -> Option<PathBuf> {
    if !force_enable && cfg_bool(config, "launch", "useMfgUnlocker") == Some(false) {
        return None;
    }
    if let Some(custom) = cfg_str(config, "launch", "mfgUnlocker") {
        let p = PathBuf::from(custom);
        if p.is_file() {
            return Some(p);
        }
    }
    for base in [Some(vodka_dir), game_dir].into_iter().flatten() {
        for name in ["MFGUnlocker.dll", "RTX40MFG-Universal.dll"] {
            let dll = base.join("mfg").join(name);
            if dll.is_file() {
                return Some(dll);
            }
        }
    }
    None
}

fn resolve_bindings_file(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    data_dir: &Path,
    config: &Value,
) -> Option<PathBuf> {
    if let Some(custom) = cfg_str(config, "paths", "bindings") {
        let p = PathBuf::from(custom);
        let is_tk = p
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("truekeys.ini"));
        if !is_tk && p.is_file() {
            return Some(p);
        }
    }
    let larp_dir = data_dir.join("larp");
    let local_larp = std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("larp"));
    let roaming_vodka = std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("vodka"));
    for dir in [
        game_dir,
        Some(vodka_dir),
        Some(data_dir),
        Some(larp_dir.as_path()),
        local_larp.as_deref(),
        roaming_vodka.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        let p = dir.join("bindings.ini");
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn hidden_cmd(program: &str, args: &[&str]) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(args);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

pub fn launch_vodka_direct(app: &tauri::AppHandle, vodka_dir: &Path, config: &Value) -> Result<u32> {
    let exe = vodka_dir.join("vodka.exe");
    if !exe.is_file() {
        bail!("vodka.exe not found at {}", exe.display());
    }
    let compat = crate::vodka_extras::check_cpu_compat(&exe);
    if !compat.compatible {
        bail!("{}", compat.message);
    }

    clear_live_logs();
    reset_live_metrics();
    push_live_log(format!("[INFO] vodka.exe 실행 시작: {}", exe.display()));

    let mut cmd = Command::new(&exe);
    cmd.current_dir(vodka_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    clear_managed_larp_envs(&mut cmd);
    cmd.env("LARP_LOG", "info").env("NO_COLOR", "1");

    let game_dir = crate::mod_registry::resolve_game_dir(
        vodka_dir,
        cfg_str(config, "paths", "gameDir").map(Path::new),
    );
    let data_dir = cfg_str(config, "paths", "dataDir")
        .map(PathBuf::from)
        .unwrap_or_else(|| vodka_appdata_root().join("data"));
    let cache_dir = cfg_str(config, "paths", "cacheDir")
        .map(PathBuf::from)
        .unwrap_or_else(|| vodka_appdata_root().join("cache"));
    let shader_replace = cfg_str(config, "paths", "shaderReplace")
        .map(PathBuf::from)
        .unwrap_or_else(|| vodka_dir.join("shader-replace"));

    let _ = fs::create_dir_all(&data_dir);
    let _ = fs::create_dir_all(&cache_dir);

    if let Some(ref gd) = game_dir {
        cmd.env("LARP_GAME_DIR", gd);
    }
    cmd.env("LARP_DATA_DIR", &data_dir);
    cmd.env("LARP_CACHE_DIR", &cache_dir);
    if shader_replace.is_dir() {
        cmd.env("LARP_SHADER_REPLACE", &shader_replace);
    }

    // 업스케일러 & 스트림라인 런타임 경로 (VODKA process.rs 키 이름 일치)
    let dlss_dir = resolve_runtime_dir(vodka_dir, game_dir.as_deref(), "dlss", "nvngx_dlss.dll")
        .unwrap_or_else(|| vodka_dir.join("dlss"));
    let fsr_dir = resolve_runtime_dir(vodka_dir, game_dir.as_deref(), "fsr", "amd_fidelityfx_loader_dx12.dll")
        .unwrap_or_else(|| vodka_dir.join("fsr"));
    let xess_dir = resolve_runtime_dir(vodka_dir, game_dir.as_deref(), "xess", "libxess.dll")
        .or_else(|| resolve_runtime_dir(vodka_dir, game_dir.as_deref(), "xess", "libxess_fg.dll"))
        .unwrap_or_else(|| vodka_dir.join("xess"));
    cmd.env("LARP_DLSS_PATH", &dlss_dir)
        .env("LARP_FSR_PATH", fsr_dir)
        .env("LARP_XESS_PATH", xess_dir);
    let nr_compat_dir = vodka_dir.join("dlss-nr-compat");
    if !dlss_dir.join("nvngx_dlssnr.dll").is_file()
        && nr_compat_dir.join("nvngx_dlssnr.dll").is_file()
    {
        cmd.env("LARP_DLSS_NR_PATH", &nr_compat_dir);
    }
    if let Some(sl_dir) = resolve_runtime_dir(vodka_dir, game_dir.as_deref(), "streamline", "sl.interposer.dll") {
        cmd.env("LARP_STREAMLINE_DIR", sl_dir);
    }

    // 키보드/마우스 바인딩 및 F9/F10 오버레이 테마
    // 주의: truekeys.ini를 LARP_MNK_BINDINGS로 넘기면 VODKA가 파싱 오류로 크래시하므로 차단
    if let Some(bindings) = resolve_bindings_file(vodka_dir, game_dir.as_deref(), &data_dir, config) {
        let is_truekeys_ini = bindings
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.eq_ignore_ascii_case("truekeys.ini"))
            .unwrap_or(false);
        if !is_truekeys_ini {
            cmd.env("LARP_MNK_BINDINGS", bindings);
        }
    }
    cmd.env("LARP_OVERLAY_THEME", overlay_theme_env(config));

    let console = resolve_console(config);
    let fg_state = read_settings_fg_state(&data_dir);
    let dlss_int8_opt = cfg_str(config, "launch", "dlssInt8")
        .filter(|s| !s.eq_ignore_ascii_case("off"));
    let nv_arch = detect_nvidia_arch();

    // 프레임 생성 (XeMFG 단독 모드 우선 → 아니면 기본 XeSS FG → 아니면 DLSS INT8 / MFG Unlocker)
    let mfg_cfg_path = crate::mfg_config::config_path(vodka_dir);
    let mfg_status_path = vodka_dir.join("RTXMFG-Universal.status.json");
    let opti_plugin_mfg = vodka_dir.join("OptiScaler").join("plugins").join("MFGUnlocker.asi").is_file();
    let xemfg_standalone = crate::mfg_config::is_xemfg_standalone_enabled(vodka_dir)
        && !(opti_plugin_mfg && cfg_bool(config, "launch", "useMfgUnlocker") == Some(false));
    let mut loaded_mfg = false;
    if xemfg_standalone {
        let _ = crate::mfg_config::sync_xemfg_runtime_files(vodka_dir);
        cmd.env("LARP_FRAME_GENERATOR", "dlss")
            .env("RTX_MFG_CONFIG_PATH", &mfg_cfg_path)
            .env("RTX_MFG_STATUS_PATH", &mfg_status_path);
        if let Some(mfg) = resolve_mfg_unlocker(vodka_dir, game_dir.as_deref(), config, true) {
            cmd.env("LARP_MFG_UNLOCKER", mfg);
            mark_mfg_menu_seen(vodka_dir);
            loaded_mfg = true;
        }
        push_live_log("[INFO] XeMFG 단독 모드 활성: MFGUnlocker 로드 (NGX 충돌 방지를 위해 DLSS INT8 프록시 자동 우회)".into());
    } else if let Some(mult) = fg_state.xess_mult {
        cmd.env("LARP_XESS_FG", mult);
    } else {
        // VODKA v0.8.1 runtimes.rs: openNR pauses while MFGUnlocker runs on Turing/Ampere.
        let int8_active = dlss_int8_opt.is_some();
        let skip_mfg_for_opennr = matches!(nv_arch, Some("turing" | "ampere"))
            && fg_state.neural_rendering
            && !fg_state.starts_dlss;
        if !int8_active && !skip_mfg_for_opennr {
            if let Some(mfg) = resolve_mfg_unlocker(vodka_dir, game_dir.as_deref(), config, false) {
                cmd.env("LARP_MFG_UNLOCKER", mfg)
                    .env("RTX_MFG_CONFIG_PATH", &mfg_cfg_path)
                    .env("RTX_MFG_STATUS_PATH", &mfg_status_path);
                mark_mfg_menu_seen(vodka_dir);
                loaded_mfg = true;
            }
        }
    }

    // 해상도 (v0.8.1: Auto + Ultrawide 시 LARP_RESOLUTION 미지정으로 네이티브 울트라와이드 유지)
    if let Some(res) = resolve_auto_resolution(config, console) {
        cmd.env("LARP_RESOLUTION", res);
    }
    if let Some(preset) = cfg_str(config, "launch", "dlssPreset").filter(|s| !s.eq_ignore_ascii_case("default")) {
        cmd.env("LARP_DLSS_PRESET", preset);
    }
    if !xemfg_standalone && !loaded_mfg {
        if let Some(int8) = dlss_int8_opt {
            let int8_dir = resolve_runtime_dir(vodka_dir, game_dir.as_deref(), "dlss-int8", "dlssg_sm86.dll")
                .unwrap_or_else(|| vodka_dir.join("dlss-int8"));
            cmd.env("LARP_DLSS_INT8", int8)
                .env("LARP_DLSS_INT8_DIR", int8_dir);
            if matches!(nv_arch, Some("turing" | "ampere")) {
                cmd.env("LARP_DLSS_INT8_FG", "1");
            }
        }
    }

    // DLC 소유 플래그 (VODKA process.rs ID 일치)
    let mut owned = Vec::new();
    if cfg_bool(config, "launch", "ultimateEdition") == Some(true) {
        owned.push("9PN4LLBR8RCH");
    }
    if cfg_bool(config, "launch", "viceCityPack") == Some(true) {
        owned.push("9PLVSSH8849X");
    }
    if !owned.is_empty() {
        cmd.env("LARP_OWNED", owned.join(","));
    }

    // v0.8.1: LARP_RT는 항상 hardware로 고정
    let lazy_pipelines = cfg_bool(config, "launch", "lazyPipelines").unwrap_or(false);
    let perf_overlay = cfg_bool(config, "launch", "perfOverlay").unwrap_or(false);
    let ultrawide = cfg_bool(config, "launch", "ultrawide").unwrap_or(false);
    cmd.env("LARP_RT", "hardware")
        .env("LARP_LAZY_PIPELINES", if lazy_pipelines { "1" } else { "0" })
        .env("LARP_PERF_OVERLAY", if perf_overlay { "1" } else { "0" })
        .env("LARP_ULTRAWIDE", if ultrawide { "1" } else { "0" });

    match resolve_subrender_workers(config) {
        Some(workers) => {
            cmd.env("LARP_SUBRENDER_WORKERS", workers);
        }
        None => {
            cmd.env_remove("LARP_SUBRENDER_WORKERS");
        }
    }

    // 모드 제어
    if cfg_bool(config, "launch", "disableNativeMods") == Some(true)
        || cfg_bool(config, "launch", "noMods") == Some(true)
    {
        cmd.env("LARP_NO_MODS", "1");
    } else if let Some(mods_dir) = cfg_str(config, "paths", "modsDir") {
        cmd.env("LARP_MODS_DIR", mods_dir);
    }

    // v0.7.0 셰이더 컴파일 진행률 배너 숨기기 및 기타 런치 옵션
    if cfg_bool(config, "launch", "hidePipelineBanner") == Some(true) {
        cmd.env("LARP_HIDE_PIPELINE_BANNER", "1");
    }
    if let Some(lang) = cfg_str(config, "launch", "gameLanguage").filter(|s| !s.eq_ignore_ascii_case("auto")) {
        cmd.env("LARP_GAME_LANGUAGE", lang);
    }
    if cfg_bool(config, "launch", "allowTearing") == Some(false) {
        cmd.env("LARP_NO_TEARING", "1");
    }
    if cfg_bool(config, "launch", "vsync") == Some(true) {
        cmd.env("LARP_VSYNC", "1");
    }
    if cfg_bool(config, "launch", "asyncCompute") == Some(false) {
        cmd.env("LARP_ASYNC_COMPUTE", "0");
    }
    if cfg_bool(config, "launch", "weatherFix") == Some(true) {
        cmd.env("LARP_WEATHER_FIX", "1");
    }
    if cfg_bool(config, "launch", "rainFix") == Some(true) {
        cmd.env("LARP_RAIN_FIX", "1");
    } else {
        cmd.env_remove("LARP_RAIN_FIX");
    }
    let truekeys_active = game_dir.as_deref().is_some_and(is_truekeys_active);
    if truekeys_active {
        let _ = crate::mod_registry::sync_vodka_bindings_for_truekeys(
            vodka_dir,
            game_dir.as_deref(),
            Some(&data_dir),
            true,
        );
        cmd.env("LARP_MNK", "0")
            .env("LARP_MOUSE_RAW_THREAD", "0");
        push_live_log(
            "[INFO] TrueKeys 감지됨: LARP_MNK=0 · LARP_MOUSE_RAW_THREAD=0 자동 적용 (VODKA 키마 충돌 및 마우스 스레드 가로채기 방지)"
                .into(),
        );
    } else if cfg_bool(config, "launch", "rawMouseThread") == Some(true) {
        cmd.env("LARP_MOUSE_RAW_THREAD", "1");
    }
    if cfg_bool(config, "launch", "disableEvail") == Some(true) {
        cmd.env("LARP_EVAIL", "0");
    }
    if cfg_bool(config, "launch", "gpuCrashDiagnostics") == Some(true)
        || cfg_bool(config, "launch", "d3d12Dred") == Some(true)
    {
        cmd.env("LARP_D3D12_DRED", "1");
    }

    // DualSense 설정 (true일 때는 미설정 유지, false일 때만 "0")
    match cfg_str(config, "launch", "dsInput") {
        Some(v) if v.eq_ignore_ascii_case("native") => {
            cmd.env("LARP_DUALSENSE", "native").env("LARP_DS_SDL", "0");
        }
        Some(v) if v.eq_ignore_ascii_case("sdl") => {
            cmd.env("LARP_DUALSENSE", "auto").env("LARP_DS_SDL", "1");
        }
        _ => {}
    }
    if cfg_bool(config, "launch", "dsTriggers") == Some(false) {
        cmd.env("LARP_DS_TRIGGERS", "0");
    }
    if cfg_bool(config, "launch", "dsHaptics") == Some(false) {
        cmd.env("LARP_DS_HAPTICS", "0");
    }
    if let Some(strength) = cfg_str(config, "launch", "dsTriggerStrength") {
        if matches!(strength, "strong" | "medium" | "weak" | "off") {
            cmd.env("LARP_DS_TRIGGER_STRENGTH", strength);
        }
    }
    if let Some(lb) = cfg_str(config, "launch", "dsLightbar").filter(|s| !s.eq_ignore_ascii_case("dynamic")) {
        cmd.env("LARP_DS_LIGHTBAR", lb);
    }
    if let Some(bias) = cfg_num_str(config, "launch", "mipBias") {
        cmd.env("LARP_MIP_BIAS", bias);
    }
    if let Some(mb) = cfg_num_str(config, "launch", "keptMipsMb") {
        cmd.env("LARP_KEPT_MIPS_MB", mb);
    }
    if let Some(cap) = cfg_num_str(config, "launch", "dstorageCacheGb") {
        cmd.env("LARP_DSTORAGE_CACHE_GB", cap);
    }

    // Fail fast if game folder or game_scarlett_master.exe is missing (no empty vodka.exe spawn)
    let Some(ref gd) = game_dir else {
        bail!("게임 원본 폴더를 찾을 수 없어요. 먼저 '런처 설정'에서 game_scarlett_master.exe가 있는 폴더를 지정해 주세요.");
    };
    let game_exe = gd.join("game_scarlett_master.exe");
    if !game_exe.is_file() {
        bail!("게임 실행 파일(game_scarlett_master.exe)이 없어요: {}", game_exe.display());
    }
    cmd.arg("run")
        .arg(&game_exe)
        .arg("--execute")
        .args(["--console", console]);
    if let Some(sb) = cfg_num_str(config, "launch", "streamBudget") {
        cmd.args(["--stream-budget", &sb]);
    }
    if let Some(cb) = cfg_num_str(config, "launch", "cardBudget") {
        cmd.args(["--card-budget", &cb]);
    }
    cmd.arg("--");
    if cfg_bool(config, "launch", "skipIntro") == Some(true)
        || cfg_bool(config, "launch", "skipToIIS") == Some(true)
    {
        cmd.arg("-skipToIIS");
    }

    let mut child = cmd
        .spawn()
        .with_context(|| format!("Failed to spawn {}", exe.display()))?;
    let pid = child.id();
    if let Some(stdout) = child.stdout.take() {
        spawn_game_log_reader(app.clone(), stdout, "stdout", "[OUT]");
    }
    if let Some(stderr) = child.stderr.take() {
        spawn_game_log_reader(app.clone(), stderr, "stderr", "[ERR]");
    }
    let app_done = app.clone();
    thread::spawn(move || {
        let code = child.wait().ok().and_then(|s| s.code());
        let msg = format!(
            "[INFO] vodka.exe 종료됨 (코드: {})",
            code.map(|c| c.to_string()).unwrap_or_else(|| "알 수 없음".into())
        );
        push_live_log(msg.clone());
        let _ = app_done.emit("vodka-log", json!({ "stream": "info", "line": msg }));
    });
    *state().lock().unwrap_or_else(|e| e.into_inner()) = Some((pid, Instant::now()));
    Ok(pid)
}

pub(crate) fn find_vodka_pids() -> Vec<u32> {
    let shader_pid = *shader_pid_store().lock().unwrap_or_else(|e| e.into_inner());
    let Ok(out) = hidden_cmd("tasklist", &["/FI", "IMAGENAME eq vodka.exe", "/NH"]).output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut c = line.split_whitespace();
            c.next()?.eq_ignore_ascii_case("vodka.exe").then_some(())?;
            let pid: u32 = c.next()?.parse().ok()?;
            if shader_pid == Some(pid) {
                return None;
            }
            Some(pid)
        })
        .collect()
}

pub fn prepare_shaders(
    app: &tauri::AppHandle,
    vodka_dir: &Path,
    config: &Value,
    mode: Option<&str>,
) -> Result<u32> {
    if let Some(existing) = *shader_pid_store().lock().unwrap_or_else(|e| e.into_inner()) {
        bail!("이미 셰이더 준비가 진행 중이에요 (PID {existing}).");
    }
    let exe = vodka_dir.join("vodka.exe");
    if !exe.is_file() {
        bail!("vodka.exe not found at {}", exe.display());
    }
    let compat = crate::vodka_extras::check_cpu_compat(&exe);
    if !compat.compatible {
        bail!("{}", compat.message);
    }

    let mut cmd = Command::new(&exe);
    cmd.current_dir(vodka_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    clear_managed_larp_envs(&mut cmd);
    cmd.env("LARP_LOG", "info").env("NO_COLOR", "1");

    let resolved_gd_prep = crate::mod_registry::resolve_game_dir(
        vodka_dir,
        cfg_str(config, "paths", "gameDir").map(Path::new),
    );
    if let Some(ref gd) = resolved_gd_prep {
        cmd.env("LARP_GAME_DIR", gd);
    }
    let cache_dir = cfg_str(config, "paths", "cacheDir")
        .map(PathBuf::from)
        .unwrap_or_else(|| vodka_appdata_root().join("cache"));
    let _ = fs::create_dir_all(&cache_dir);
    cmd.env("LARP_CACHE_DIR", &cache_dir);

    let shader_replace = cfg_str(config, "paths", "shaderReplace")
        .map(PathBuf::from)
        .unwrap_or_else(|| vodka_dir.join("shader-replace"));
    if shader_replace.is_dir() {
        cmd.env("LARP_SHADER_REPLACE", &shader_replace);
    }

    let data_dir = cfg_str(config, "paths", "dataDir")
        .map(PathBuf::from)
        .unwrap_or_else(|| vodka_appdata_root().join("data"));
    if data_dir.is_absolute() {
        cmd.env("LARP_DATA_DIR", &data_dir);
    }

    let prep_mode = mode.unwrap_or("full");
    let console = resolve_console(config);
    // VODKA v0.8.1: balanced looks up Play's warm manifest, which hashes these env values.
    if prep_mode == "balanced" {
        let game_dir = cfg_str(config, "paths", "gameDir").map(PathBuf::from);
        let dlss_dir = resolve_runtime_dir(vodka_dir, game_dir.as_deref(), "dlss", "nvngx_dlss.dll")
            .unwrap_or_else(|| vodka_dir.join("dlss"));
        let fsr_dir = resolve_runtime_dir(vodka_dir, game_dir.as_deref(), "fsr", "amd_fidelityfx_loader_dx12.dll")
            .unwrap_or_else(|| vodka_dir.join("fsr"));
        let xess_dir = resolve_runtime_dir(vodka_dir, game_dir.as_deref(), "xess", "libxess.dll")
            .or_else(|| resolve_runtime_dir(vodka_dir, game_dir.as_deref(), "xess", "libxess_fg.dll"))
            .unwrap_or_else(|| vodka_dir.join("xess"));
        cmd.env("LARP_DLSS_PATH", dlss_dir)
            .env("LARP_FSR_PATH", fsr_dir)
            .env("LARP_XESS_PATH", xess_dir);
        if let Some(sl_dir) = resolve_runtime_dir(vodka_dir, game_dir.as_deref(), "streamline", "sl.interposer.dll") {
            cmd.env("LARP_STREAMLINE_DIR", sl_dir);
        }
        if let Some(res) = resolve_auto_resolution(config, console) {
            cmd.env("LARP_RESOLUTION", res);
        }
        if let Some(preset) = cfg_str(config, "launch", "dlssPreset").filter(|s| !s.eq_ignore_ascii_case("default")) {
            cmd.env("LARP_DLSS_PRESET", preset);
        }
        let opti_plugin_mfg = vodka_dir.join("OptiScaler").join("plugins").join("MFGUnlocker.asi").is_file();
        let xemfg_active = crate::mfg_config::is_xemfg_standalone_enabled(vodka_dir)
            && !(opti_plugin_mfg && cfg_bool(config, "launch", "useMfgUnlocker") == Some(false));
        if !xemfg_active {
        if let Some(int8) = cfg_str(config, "launch", "dlssInt8").filter(|s| !s.eq_ignore_ascii_case("off")) {
            let int8_dir = resolve_runtime_dir(vodka_dir, game_dir.as_deref(), "dlss-int8", "dlssg_sm86.dll")
                .unwrap_or_else(|| vodka_dir.join("dlss-int8"));
            cmd.env("LARP_DLSS_INT8", int8).env("LARP_DLSS_INT8_DIR", int8_dir);
            if matches!(detect_nvidia_arch(), Some("turing" | "ampere")) {
                cmd.env("LARP_DLSS_INT8_FG", "1");
            }
        }
        }
        let mut owned = Vec::new();
        if cfg_bool(config, "launch", "ultimateEdition") == Some(true) {
            owned.push("9PN4LLBR8RCH");
        }
        if cfg_bool(config, "launch", "viceCityPack") == Some(true) {
            owned.push("9PLVSSH8849X");
        }
        if !owned.is_empty() {
            cmd.env("LARP_OWNED", owned.join(","));
        }
        let lazy_pipelines = cfg_bool(config, "launch", "lazyPipelines").unwrap_or(false);
        let perf_overlay = cfg_bool(config, "launch", "perfOverlay").unwrap_or(false);
        let ultrawide = cfg_bool(config, "launch", "ultrawide").unwrap_or(false);
        cmd.env("LARP_RT", "hardware")
            .env("LARP_LAZY_PIPELINES", if lazy_pipelines { "1" } else { "0" })
            .env("LARP_PERF_OVERLAY", if perf_overlay { "1" } else { "0" })
            .env("LARP_ULTRAWIDE", if ultrawide { "1" } else { "0" });
        if let Some(workers) = resolve_subrender_workers(config) {
            cmd.env("LARP_SUBRENDER_WORKERS", workers);
        }
        if cfg_bool(config, "launch", "hidePipelineBanner") == Some(true) {
            cmd.env("LARP_HIDE_PIPELINE_BANNER", "1");
        }
        if let Some(lang) = cfg_str(config, "launch", "gameLanguage").filter(|s| !s.eq_ignore_ascii_case("auto")) {
            cmd.env("LARP_GAME_LANGUAGE", lang);
        }
        if cfg_bool(config, "launch", "allowTearing") == Some(false) {
            cmd.env("LARP_NO_TEARING", "1");
        }
        if cfg_bool(config, "launch", "vsync") == Some(true) {
            cmd.env("LARP_VSYNC", "1");
        }
        if cfg_bool(config, "launch", "asyncCompute") == Some(false) {
            cmd.env("LARP_ASYNC_COMPUTE", "0");
        }
        if cfg_bool(config, "launch", "weatherFix") == Some(true) {
            cmd.env("LARP_WEATHER_FIX", "1");
        }
        if let Some(bias) = cfg_num_str(config, "launch", "mipBias") {
            cmd.env("LARP_MIP_BIAS", bias);
        }
        if let Some(mb) = cfg_num_str(config, "launch", "keptMipsMb") {
            cmd.env("LARP_KEPT_MIPS_MB", mb);
        }
        if let Some(cap) = cfg_num_str(config, "launch", "dstorageCacheGb") {
            cmd.env("LARP_DSTORAGE_CACHE_GB", cap);
        }
    }

    cmd.arg("prepare-shaders").args(["--console", console]);
    match prep_mode {
        "fast" => {}
        "balanced" => {
            cmd.args(["--prepare-mode", "balanced"]);
        }
        _ => {
            cmd.arg("--pipelines");
        }
    }
    let mut child = cmd.spawn().with_context(|| "셰이더 준비 실행 실패")?;
    let pid = child.id();
    *shader_pid_store().lock().unwrap_or_else(|e| e.into_inner()) = Some(pid);

    let _ = app.emit(
        "shader-progress",
        json!({ "running": true, "done": 0, "total": 0, "percent": 0, "line": "셰이더 준비를 시작하는 중..." }),
    );
    if let Some(stdout) = child.stdout.take() {
        spawn_shader_reader(app.clone(), stdout);
    }
    if let Some(stderr) = child.stderr.take() {
        spawn_shader_reader(app.clone(), stderr);
    }
    let app_wait = app.clone();
    thread::spawn(move || {
        let res = child.wait();
        {
            let mut g = shader_pid_store().lock().unwrap_or_else(|e| e.into_inner());
            if *g == Some(pid) {
                *g = None;
            }
        }
        let (success, code, message) = match res {
            Ok(status) => {
                let ok = status.success();
                let c = status.code();
                let msg = if ok {
                    "셰이더 준비가 완료되었어요!".to_string()
                } else {
                    format!(
                        "셰이더 준비가 중단되었거나 오류로 종료되었어요 (코드: {}).",
                        c.map(|v| v.to_string()).unwrap_or_else(|| "중단됨".into())
                    )
                };
                (ok, c, msg)
            }
            Err(e) => (false, None, format!("셰이더 준비 대기 오류: {e}")),
        };
        let _ = app_wait.emit("shader-done", json!({ "success": success, "code": code, "message": message }));
    });
    Ok(pid)
}

pub fn stop_prepare_shaders() -> Result<()> {
    let pid = shader_pid_store().lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(p) = pid {
        let _ = hidden_cmd("taskkill", &["/PID", &p.to_string(), "/F", "/T"]).output();
    }
    Ok(())
}

pub fn apply_nvidia_profile(vodka_dir: &Path) -> Result<()> {
    let exe = vodka_dir.join("vodka.exe");
    if !exe.is_file() {
        bail!("vodka.exe not found at {}", exe.display());
    }
    let mut cmd = Command::new(&exe);
    cmd.current_dir(vodka_dir).arg("nvprofile").stdin(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd.output().context("vodka.exe nvprofile 실행 실패")?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        bail!("NVIDIA 프로필 적용 실패: {}", if detail.is_empty() { "종료 코드 오류".into() } else { detail });
    }
    Ok(())
}

pub fn open_vodka_subdir(config: &Value, folder: &str) -> Result<()> {
    let target = match folder {
        "cache" => cfg_str(config, "paths", "cacheDir")
            .map(PathBuf::from)
            .unwrap_or_else(|| vodka_appdata_root().join("cache")),
        "logs" | "log" => vodka_appdata_root().join("logs"),
        other => bail!("지원하지 않는 폴더 대상입니다: {other}"),
    };
    if !target.exists() {
        fs::create_dir_all(&target)
            .with_context(|| format!("폴더 생성 실패: {}", target.display()))?;
    }
    #[cfg(windows)]
    {
        Command::new("explorer")
            .arg(&target)
            .spawn()
            .context("탐색기 실행 실패")?;
    }
    Ok(())
}

fn read_live_fps(vodka_dir: Option<&Path>, pid: u32) -> Option<(f64, f64)> {
    let status_file = vodka_dir?.join("RTXMFG-Universal.status.json");
    let text = fs::read_to_string(status_file).ok()?;
    let v = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')).ok()?;

    if v.get("pid").and_then(Value::as_u64) != Some(pid as u64) {
        return None;
    }

    const MILLI_KEYS: [&str; 4] = [
        "xemfgOutputFpsMilli",
        "dlssFpsMilli",
        "realFpsMilli",
        "xemfgBaseFpsMilli",
    ];
    for key in MILLI_KEYS {
        if let Some(milli) = v.get(key).and_then(Value::as_f64) {
            if milli.is_finite() && milli > 0.0 {
                let fps = milli / 1000.0;
                if fps < 10000.0 {
                    return Some((fps, 1000.0 / fps));
                }
            }
        }
    }

    const LEGACY_KEYS: [&str; 3] = ["fps", "frameRate", "outputFps"];
    for key in LEGACY_KEYS {
        if let Some(fps) = v.get(key).and_then(Value::as_f64) {
            if fps.is_finite() && fps > 0.0 && fps < 10000.0 {
                let ft = v
                    .get("frameTimeMs")
                    .or_else(|| v.get("frame_time_ms"))
                    .and_then(Value::as_f64)
                    .filter(|n| n.is_finite() && *n > 0.0 && *n < 10000.0)
                    .unwrap_or_else(|| 1000.0 / fps);
                return Some((fps, ft));
            }
        }
    }

    None
}

pub fn read_vram_observed(data_dir: &Path) -> Option<Value> {
    let p = data_dir.join("7952987A").join("vram-observed.json");
    let raw = fs::read_to_string(p).ok()?;
    serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')).ok()
}

pub fn get_play_telemetry_in(vodka_dir: Option<&Path>) -> PlayTelemetry {
    let pids = find_vodka_pids();
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    if pids.is_empty() {
        *guard = None;
        reset_live_metrics();
        return PlayTelemetry {
            running: false,
            pid: None,
            elapsed_secs: 0,
            session_label: "Idle".into(),
            fps: None,
            frame_time_ms: None,
        };
    }
    let (pid, started) = match *guard {
        Some((p, t)) if pids.contains(&p) => (p, t),
        _ => *guard.insert((pids[0], Instant::now())),
    };
    let s = started.elapsed().as_secs();
    let session_label = if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    };
    let (fps, frame_time_ms) = match pids
        .iter()
        .find_map(|&p| read_live_fps(vodka_dir, p))
        .or_else(read_cached_live_metrics)
    {
        Some((f, ms)) => (Some(f), Some(ms)),
        None => (None, None),
    };
    PlayTelemetry {
        running: true,
        pid: Some(pid),
        elapsed_secs: s,
        session_label,
        fps,
        frame_time_ms,
    }
}

pub fn stop_vodka() -> Result<()> {
    let out = hidden_cmd("taskkill", &["/IM", "vodka.exe", "/F"])
        .output()
        .context("Failed to execute taskkill")?;
    *state().lock().unwrap_or_else(|e| e.into_inner()) = None;
    if !out.status.success() && !find_vodka_pids().is_empty() {
        bail!("taskkill failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}
