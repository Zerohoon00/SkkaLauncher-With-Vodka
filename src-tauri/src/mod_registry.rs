// src-tauri/src/mod_registry.rs
// Unified registry & conflict guard for 8 built-in SLVK mods + shared loaders
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuiltinModRecord {
    pub id: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
    pub source: String, // "github" | "zip" | "bundled"
    pub repo: Option<String>,
    pub updated_at: u64,
    pub owned_files: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ModRegistry {
    pub mods: BTreeMap<String, BuiltinModRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuiltinModStatus {
    pub id: String,
    pub name: String,
    pub category: String,
    pub installed: bool,
    pub enabled: bool,
    pub version: Option<String>,
    pub repo: Option<String>,
    pub detail: String,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModConflictItem {
    pub severity: String, // "error" | "warn" | "info"
    pub code: String,
    pub title: String,
    pub detail: String,
    pub auto_fixable: bool,
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn registry_path(vodka_dir: &Path) -> PathBuf {
    vodka_dir.join(".slvk_mod_registry.json")
}

pub fn load_registry(vodka_dir: &Path) -> ModRegistry {
    let path = registry_path(vodka_dir);
    let Ok(raw) = fs::read_to_string(&path) else {
        return ModRegistry::default();
    };
    serde_json::from_str(raw.trim_start_matches('\u{feff}')).unwrap_or_default()
}

pub fn save_registry(vodka_dir: &Path, reg: &ModRegistry) -> Result<()> {
    let path = registry_path(vodka_dir);
    let body = serde_json::to_string_pretty(reg)?;
    fs::write(&path, body).with_context(|| format!("레지스트리 저장 실패: {}", path.display()))
}

pub fn record_mod_install(
    vodka_dir: &Path,
    id: &str,
    name: &str,
    version: &str,
    source: &str,
    repo: Option<&str>,
    owned_files: Vec<String>,
) -> Result<()> {
    let mut reg = load_registry(vodka_dir);
    reg.mods.insert(
        id.to_string(),
        BuiltinModRecord {
            id: id.to_string(),
            name: name.to_string(),
            version: version.to_string(),
            enabled: true,
            source: source.to_string(),
            repo: repo.map(|s| s.to_string()),
            updated_at: now_unix(),
            owned_files,
        },
    );
    save_registry(vodka_dir, &reg)
}

/// Detect installed VODKA version from `vodka-version.txt`, `manifest.json`, or `vodka.exe` metadata.
pub fn detect_vodka_version(vodka_dir: &Path) -> Option<String> {
    for candidate in ["vodka-version.txt", "VERSION", "version.txt"] {
        let p = vodka_dir.join(candidate);
        if let Ok(txt) = fs::read_to_string(&p) {
            let trimmed = txt.trim().trim_start_matches('v');
            if !trimmed.is_empty() && trimmed.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                return Some(trimmed.to_string());
            }
        }
    }
    // Check updater history in %APPDATA%\vodka\config.json or version.json
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let ver_json = PathBuf::from(appdata).join("vodka").join("version.json");
        if let Ok(raw) = fs::read_to_string(&ver_json) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(raw.trim_start_matches('\u{feff}')) {
                if let Some(s) = v.get("version").and_then(|x| x.as_str()) {
                    let trimmed = s.trim().trim_start_matches('v');
                    if !trimmed.is_empty() {
                        return Some(trimmed.to_string());
                    }
                }
            }
        }
    }
    None
}

/// Read Kerosene version from `mods/Kerosene/version.txt` or `KEROSENE-VERSION:` signature in `Kerosene.asi`.
pub fn detect_kerosene_version(vodka_dir: &Path) -> Option<String> {
    let vfile = vodka_dir.join("mods").join("Kerosene").join("version.txt");
    if let Ok(txt) = fs::read_to_string(&vfile) {
        let t = txt.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    let asi = vodka_dir.join("mods").join("Kerosene.asi");
    if let Ok(bytes) = fs::read(&asi) {
        let needle = b"KEROSENE-VERSION:";
        if let Some(pos) = bytes.windows(needle.len()).position(|w| w == needle) {
            let tail = &bytes[pos + needle.len()..];
            if let Some(end) = tail.iter().position(|&b| b == b':' || b == 0) {
                if let Ok(s) = std::str::from_utf8(&tail[..end]) {
                    let t = s.trim();
                    if !t.is_empty() {
                        return Some(t.to_string());
                    }
                }
            }
        }
    }
    None
}

/// Quarantine duplicate ViceHook.dll / Kerosene.asi copies inside `mods/` (official Kerosene install.bat rule).
pub fn quarantine_duplicate_hook_copies(vodka_dir: &Path) -> Result<Vec<String>> {
    let mods_dir = vodka_dir.join("mods");
    if !mods_dir.is_dir() {
        return Ok(Vec::new());
    }
    let backup_dir = vodka_dir
        .join("Kerosene-backup")
        .join(format!("slvk-dedup-{}", now_unix()));
    let mut moved = Vec::new();

    // 1) Remove accidental nested `mods/mods/Kerosene.asi`
    let nested_mods = mods_dir.join("mods");
    if nested_mods.join("Kerosene.asi").is_file() {
        fs::create_dir_all(&backup_dir)?;
        let dst = backup_dir.join("nested_mods");
        let _ = fs::rename(&nested_mods, &dst);
        moved.push("mods/mods (중첩 폴더 격리)".into());
    }

    // 2) Quarantine duplicate ViceHook*.dll or ViceVI.asi
    if let Ok(entries) = fs::read_dir(&mods_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let lower = name.to_ascii_lowercase();
            let is_dup_vicehook = lower.contains("vicehook")
                && lower.ends_with(".dll")
                && lower != "vicehook.dll";
            let is_legacy_kerosene = lower == "vicevi.asi"
                || (lower.contains("kerosene")
                    && lower.ends_with(".asi")
                    && lower != "kerosene.asi");

            if is_dup_vicehook || is_legacy_kerosene {
                fs::create_dir_all(&backup_dir)?;
                let dst = backup_dir.join(name);
                fs::rename(&p, &dst).with_context(|| format!("중복 파일 격리 실패: {name}"))?;
                moved.push(format!("mods/{name}"));
            }
        }
    }
    Ok(moved)
}

fn read_config_json_path_field(config_path: &Path, field: &str) -> Option<String> {
    let raw = fs::read_to_string(config_path).ok()?;
    let val: serde_json::Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
    val.get("paths")?
        .get(field)?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Resolve the game root directory (`game_scarlett_master.exe` + `amd_fidelityfx_loader_xbox.dll`).
pub fn resolve_game_dir(vodka_dir: &Path, explicit_game_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = explicit_game_dir {
        if !p.as_os_str().is_empty() && p.is_dir() {
            return Some(p.to_path_buf());
        }
    }
    if let Ok(skuza_cfg) = crate::extras::skuza_config_path() {
        if let Some(s) = read_config_json_path_field(&skuza_cfg, "gameDir") {
            let p = PathBuf::from(s);
            if p.is_dir() {
                return Some(p);
            }
        }
    }
    let local_cfg = vodka_dir.join("launcher-config.json");
    if let Some(s) = read_config_json_path_field(&local_cfg, "gameDir") {
        let p = PathBuf::from(s);
        if p.is_dir() {
            return Some(p);
        }
    }
    None
}

/// Atomically update `paths.gameDir` in `%APPDATA%\app.skuza.vodka\launcher-config.json`
/// (and `vodka_dir/launcher-config.json` if it already exists).
pub fn update_launcher_game_dir(vodka_dir: &Path, new_game_dir: &Path) -> Result<()> {
    let write_cfg = |cfg_path: &Path| -> Result<()> {
        let mut val: serde_json::Value = if cfg_path.is_file() {
            let raw = fs::read_to_string(cfg_path).unwrap_or_default();
            serde_json::from_str(raw.trim_start_matches('\u{feff}'))
                .unwrap_or_else(|_| serde_json::json!({}))
        } else {
            serde_json::json!({})
        };
        if !val.is_object() {
            val = serde_json::json!({});
        }
        let root = val.as_object_mut().unwrap();
        let paths = root
            .entry("paths")
            .or_insert_with(|| serde_json::json!({}));
        if !paths.is_object() {
            *paths = serde_json::json!({});
        }
        paths.as_object_mut().unwrap().insert(
            "gameDir".to_string(),
            serde_json::Value::String(new_game_dir.to_string_lossy().to_string()),
        );
        if let Some(parent) = cfg_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let pretty = serde_json::to_string_pretty(&val)?;
        fs::write(cfg_path, pretty)
            .with_context(|| format!("launcher-config.json 저장 실패: {}", cfg_path.display()))?;
        Ok(())
    };

    if let Ok(skuza_cfg) = crate::extras::skuza_config_path() {
        write_cfg(&skuza_cfg)?;
    }
    let local_cfg = vodka_dir.join("launcher-config.json");
    if local_cfg.is_file() {
        let _ = write_cfg(&local_cfg);
    }
    Ok(())
}

/// Compare `amd_fidelityfx_loader_xbox_original.dll` and `amd_fidelityfx_loader_xbox.dll`.
pub fn are_fidelityfx_loaders_different(game_dir: &Path) -> bool {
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

/// TrueKeys actually loads from `game_dir` via a modified FidelityFX loader proxy DLL + icon SWF.
pub fn is_truekeys_hooked_in_game_dir(game_dir: &Path) -> bool {
    game_dir.join("amd_fidelityfx_loader_xbox_original.dll").is_file()
        && game_dir.join("amd_fidelityfx_loader_xbox.dll").is_file()
        && game_dir.join("input_icons_truekeys.gfx").is_file()
        && are_fidelityfx_loaders_different(game_dir)
}

/// True when partial/unmatched TrueKeys proxy remnants exist in `game_dir`.
pub fn has_broken_truekeys_proxy(game_dir: &Path) -> bool {
    let has_remnant = game_dir.join("amd_fidelityfx_loader_xbox_original.dll").is_file()
        || game_dir.join("input_icons_truekeys.gfx").is_file();
    has_remnant && !is_truekeys_hooked_in_game_dir(game_dir)
}

/// Ensure `[options]` in `truekeys.ini` contains `vodka = on`.
pub fn ensure_truekeys_vodka_on(raw: &str) -> String {
    let clean = raw.trim_start_matches('\u{feff}');
    let newline = if clean.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out: Vec<String> = Vec::new();
    let mut cur_sec = String::new();
    let mut options_idx: Option<usize> = None;
    let mut wrote_vodka = false;

    for line in clean.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            cur_sec = t[1..t.len() - 1].trim().to_string();
            if cur_sec.eq_ignore_ascii_case("options") && options_idx.is_none() {
                options_idx = Some(out.len());
            }
            out.push(line.to_string());
            continue;
        }
        if cur_sec.eq_ignore_ascii_case("options") && !t.is_empty() && !t.starts_with([';', '#']) {
            if let Some((k, _)) = t.split_once('=') {
                if k.trim().eq_ignore_ascii_case("vodka") {
                    if !wrote_vodka {
                        out.push("vodka = on".to_string());
                        wrote_vodka = true;
                    }
                    // Drop duplicate `vodka =` lines so Whitehorse Run.ps1 sees exactly 1
                    continue;
                }
            }
        }
        out.push(line.to_string());
    }

    if !wrote_vodka {
        if let Some(pos) = options_idx {
            out.insert(pos + 1, "vodka = on".to_string());
        } else {
            let mut head = vec!["[options]".to_string(), "vodka = on".to_string()];
            if !out.is_empty() {
                head.push(String::new());
            }
            head.extend(out);
            out = head;
        }
    }

    out.join(newline) + newline
}

pub fn truekeys_has_vodka_on(raw: &str) -> bool {
    let mut cur_sec = String::new();
    for line in raw.trim_start_matches('\u{feff}').lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with([';', '#']) {
            continue;
        }
        if t.starts_with('[') && t.ends_with(']') {
            cur_sec = t[1..t.len() - 1].trim().to_string();
            continue;
        }
        if cur_sec.eq_ignore_ascii_case("options") {
            if let Some((k, v)) = t.split_once('=') {
                if k.trim().eq_ignore_ascii_case("vodka") {
                    let val = v.split([';', '#']).next().unwrap_or("").trim().to_ascii_lowercase();
                    return matches!(val.as_str(), "on" | "1" | "true");
                }
            }
        }
    }
    false
}

/// Collect all candidate VODKA `bindings.ini` paths (deduplicated, never returning `truekeys.ini`).
pub fn collect_bindings_ini_paths(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    data_dir: Option<&Path>,
) -> Vec<PathBuf> {
    let mut raw_list = Vec::new();
    let cfg_candidates = [
        crate::extras::skuza_config_path().ok(),
        Some(vodka_dir.join("launcher-config.json")),
    ];
    for cfg in cfg_candidates.into_iter().flatten() {
        if let Some(custom) = read_config_json_path_field(&cfg, "bindings") {
            let cp = PathBuf::from(&custom);
            if cp.is_absolute() {
                raw_list.push(cp);
            } else {
                raw_list.push(vodka_dir.join(cp));
            }
        }
    }
    if let Some(gd) = game_dir {
        raw_list.push(gd.join("bindings.ini"));
    }
    raw_list.push(vodka_dir.join("bindings.ini"));
    if let Some(dd) = data_dir {
        raw_list.push(dd.join("bindings.ini"));
        raw_list.push(dd.join("larp").join("bindings.ini"));
    }
    if let Some(local_appdata) = std::env::var_os("LOCALAPPDATA") {
        raw_list.push(PathBuf::from(local_appdata).join("larp").join("bindings.ini"));
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        raw_list.push(PathBuf::from(appdata).join("vodka").join("bindings.ini"));
    }

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for p in raw_list {
        let is_tk = p
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("truekeys.ini"));
        if is_tk {
            continue;
        }
        let key = p
            .canonicalize()
            .unwrap_or_else(|_| p.clone())
            .to_string_lossy()
            .to_ascii_lowercase();
        if seen.insert(key) {
            out.push(p);
        }
    }
    out
}

pub fn parse_bindings_enabled(raw: &str) -> Option<bool> {
    let mut last = None;
    for line in raw.trim_start_matches('\u{feff}').lines() {
        let t = line.trim();
        if t.starts_with([';', '#']) {
            continue;
        }
        if let Some((k, v)) = t.split_once('=') {
            if k.trim().eq_ignore_ascii_case("Enabled") {
                let val = v.split([';', '#']).next().unwrap_or("").trim().to_ascii_lowercase();
                if let Some(parsed) = match val.as_str() {
                    "1" | "true" | "on" | "yes" => Some(true),
                    "0" | "false" | "off" | "no" => Some(false),
                    _ => None,
                } {
                    // VODKA and TrueKeys both honor the LAST `Enabled =` line.
                    last = Some(parsed);
                }
            }
        }
    }
    last
}

/// Ensure `target` (`bindings.ini`) contains exactly one `Enabled = {desired}` line
/// and migrates legacy `[Settings]`/`[Keys]` snake_case keys to official flat PascalCase.
pub fn ensure_bindings_file_enabled(target: &Path, desired: &str) -> Result<()> {
    let existing = fs::read_to_string(target).unwrap_or_default();
    let newline = if existing.contains("\r\n") { "\r\n" } else { "\n" };

    let mut out = Vec::new();
    let mut found = false;
    for line in existing.trim_start_matches('\u{feff}').lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            let hdr = trimmed[1..trimmed.len() - 1].trim().to_ascii_lowercase();
            if matches!(hdr.as_str(), "settings" | "keys" | "bindings" | "general" | "options" | "mouse" | "kbm" | "controls") {
                continue;
            }
        }
        if !trimmed.starts_with([';', '#']) {
            if let Some((raw_k, raw_v)) = trimmed.split_once('=') {
                let k = raw_k.trim();
                let v = raw_v.trim();
                let kl = k.to_ascii_lowercase();
                if kl == "enabled" {
                    if !found {
                        out.push(format!("Enabled = {desired}"));
                        found = true;
                    }
                    continue;
                }
                let (mapped_k, is_bool) = match kl.as_str() {
                    "sensitivity" => ("Sensitivity", false),
                    "native_aim" => ("NativeAim", true),
                    "aim_sensitivity" => ("AimSensitivity", false),
                    "invert_y" => ("InvertY", true),
                    "menu_mouse" => ("MenuMouse", true),
                    "prompts" => ("Prompts", false),
                    "keyboard_driving" => ("KeyboardDriving", true),
                    "vehicleautocenter" | "vehicle_auto_center" => ("VehicleAutoCenter", false),
                    "native_actions" => ("NativeActions", true),
                    "wheel_weapon_switch" => ("WheelWeaponSwitch", true),
                    "sprint_mode" => ("SprintMode", false),
                    _ => ("", false),
                };
                if !mapped_k.is_empty() {
                    let new_v = if is_bool {
                        match v.to_ascii_lowercase().as_str() {
                            "true" | "1" | "on" | "yes" => "1",
                            "false" | "0" | "off" | "no" => "0",
                            _ => v,
                        }
                    } else {
                        v
                    };
                    out.push(format!("{mapped_k} = {new_v}"));
                    continue;
                }
                if kl == "sprint" && v.is_empty() {
                    out.push("Sprint = none".to_string());
                    continue;
                }
            }
        }
        out.push(line.to_string());
    }
    if !found {
        if out.is_empty() {
            out.push(format!("Enabled = {desired}"));
        } else {
            out.insert(0, format!("Enabled = {desired}"));
        }
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(target, out.join(newline) + newline)
        .with_context(|| format!("bindings.ini 업데이트 실패: {}", target.display()))?;
    Ok(())
}

fn write_bindings_enabled(target: &Path, desired: &str) -> Result<()> {
    ensure_bindings_file_enabled(target, desired)
}

/// Sync all existing VODKA `bindings.ini` files (`Enabled = 0|1`) when TrueKeys is enabled/disabled.
pub fn sync_vodka_bindings_for_truekeys(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    data_dir: Option<&Path>,
    truekeys_active: bool,
) -> Result<String> {
    let resolved_gd = resolve_game_dir(vodka_dir, game_dir);
    let desired = if truekeys_active { "0" } else { "1" };
    let candidates = collect_bindings_ini_paths(vodka_dir, resolved_gd.as_deref(), data_dir);
    let existing: Vec<PathBuf> = candidates.into_iter().filter(|p| p.is_file()).collect();

    if existing.is_empty() {
        let target = resolved_gd
            .as_ref()
            .map(|gd| gd.join("bindings.ini"))
            .unwrap_or_else(|| vodka_dir.join("bindings.ini"));
        write_bindings_enabled(&target, desired)?;
        return Ok(format!(
            "VODKA bindings.ini Enabled = {desired} 생성됨 ({})",
            target.display()
        ));
    }

    let mut updated = Vec::new();
    for p in existing {
        write_bindings_enabled(&p, desired)?;
        updated.push(p.display().to_string());
    }
    Ok(format!(
        "VODKA bindings.ini Enabled = {desired} 적용됨 ({}개: {})",
        updated.len(),
        updated.join(", ")
    ))
}

/// Scan all 8 built-in mods and return unified status list.
pub fn list_builtin_mods_status(vodka_dir: &Path, game_dir: Option<&Path>) -> Vec<BuiltinModStatus> {
    let reg = load_registry(vodka_dir);
    let resolved_game_dir = resolve_game_dir(vodka_dir, game_dir);
    let mut list = Vec::new();

    // 1. Menyoo DX12
    let menyoo_active = vodka_dir.join("mods").join("Menyoo.asi").is_file()
        || vodka_dir.join("Menyoo.asi").is_file();
    let menyoo_disabled = vodka_dir.join("mods").join("Menyoo.asi.disabled").is_file()
        || vodka_dir.join("Menyoo.asi.disabled").is_file();
    list.push(BuiltinModStatus {
        id: "menyoo".into(),
        name: "Menyoo DX12 (트레이너)".into(),
        category: "트레이너".into(),
        installed: menyoo_active || menyoo_disabled,
        enabled: menyoo_active,
        version: reg.mods.get("menyoo").map(|r| r.version.clone()),
        repo: Some("joeplenty/menyoo-dx12".into()),
        detail: "한국어(ko-KR.json) 보존 자동 설치·업데이트".into(),
        warning: None,
    });

    // 2. OptiScaler (distinguish from Menyoo dxgi.dll using OptiScaler.ini / OptiScaler/ / d3d12.dll)
    let has_opti_marker = vodka_dir.join("OptiScaler.ini").is_file() || vodka_dir.join("OptiScaler").is_dir();
    let opti_active = vodka_dir.join("d3d12.dll").is_file()
        || (has_opti_marker && vodka_dir.join("dxgi.dll").is_file());
    let opti_disabled = vodka_dir.join("d3d12.dll.disabled").is_file()
        || (has_opti_marker && vodka_dir.join("dxgi.dll.disabled").is_file());
    list.push(BuiltinModStatus {
        id: "optiscaler".into(),
        name: "OptiScaler (업스케일러/FG)".into(),
        category: "그래픽".into(),
        installed: opti_active || opti_disabled,
        enabled: opti_active,
        version: reg.mods.get("optiscaler").map(|r| r.version.clone()),
        repo: Some("optiscaler/OptiScaler-nightly".into()),
        detail: "OptiScaler.ini 설정 보존".into(),
        warning: None,
    });

    // 3. MFG Unlocker
    let mfg_path = vodka_dir.join("OptiScaler").join("plugins").join("MFGUnlocker.asi");
    let mfg_dis = vodka_dir.join("OptiScaler").join("plugins").join("MFGUnlocker.asi.disabled");
    list.push(BuiltinModStatus {
        id: "mfg".into(),
        name: "MFG Unlocker (멀티 프레임 생성)".into(),
        category: "그래픽".into(),
        installed: mfg_path.is_file() || mfg_dis.is_file(),
        enabled: mfg_path.is_file(),
        version: reg.mods.get("mfg").map(|r| r.version.clone()),
        repo: Some("dashdogy/MFG-Unlocker".into()),
        detail: "OptiScaler 플러그인 / XeMFG 단독 연동".into(),
        warning: None,
    });

    // 4. Kerosene
    let kero_asi = vodka_dir.join("mods").join("Kerosene.asi");
    let kero_dis = vodka_dir.join("mods").join("Kerosene.asi.disabled");
    let kero_ver = detect_kerosene_version(vodka_dir)
        .or_else(|| reg.mods.get("kerosene").map(|r| r.version.clone()));
    list.push(BuiltinModStatus {
        id: "kerosene".into(),
        name: "Kerosene (스토리 모드 메뉴)".into(),
        category: "트레이너".into(),
        installed: kero_asi.is_file() || kero_dis.is_file(),
        enabled: kero_asi.is_file(),
        version: kero_ver,
        repo: Some("ACDevkit/Kerosene".into()),
        detail: "공식 install.bat 규격 (xinput1_4.dll + 공유 ViceHook.dll)".into(),
        warning: if kero_asi.is_file() && !vodka_dir.join("mods").join("ViceHook.dll").is_file() {
            Some("mods/ViceHook.dll이 누락되었습니다.".into())
        } else {
            None
        },
    });

    // 5. TrueKeys (must be installed into game_dir via truekeys.exe --install <game_dir> --vodka)
    let has_tk_bin = vodka_dir.join("truekeys.exe").is_file()
        || vodka_dir.join("truekeys.dll").is_file()
        || vodka_dir.join("truekeys.dll.disabled").is_file();
    let tk_hooked = resolved_game_dir
        .as_deref()
        .is_some_and(is_truekeys_hooked_in_game_dir);
    let tk_amd_ok = resolved_game_dir
        .as_deref()
        .is_some_and(|gd| gd.join("amd_fidelityfx_loader_xbox.dll").is_file());
    let tk_broken = resolved_game_dir
        .as_deref()
        .is_some_and(has_broken_truekeys_proxy);
    let (tk_detail, tk_warn) = if tk_hooked {
        let warn = resolved_game_dir
            .as_deref()
            .and_then(read_truekeys_status_problems)
            .map(|(n, snippet)| {
                format!("truekeys.ini 파싱 오류 {n}건 감지 — 조작 탭에서 기본/갤산 프리셋 재적용을 권장합니다. ({snippet})")
            });
        (
            "게임 폴더에 프록시(amd_fidelityfx_loader_xbox.dll) 적용됨 · 조작 탭에서 갤산/기본 프리셋 및 실시간 키 편집 가능".into(),
            warn,
        )
    } else if tk_broken {
        (
            "프록시 DLL 손상/불일치 감지 · 재설치 필요".into(),
            Some("amd_fidelityfx_loader_xbox.dll 프록시가 원본과 같거나 필수 파일이 누락되었습니다. '자동 복구' 또는 '켜기'로 재설치해 주세요.".into()),
        )
    } else if has_tk_bin {
        if resolved_game_dir.is_none() {
            (
                "truekeys.exe 준비됨 (게임 원본 폴더 지정 필요)".into(),
                Some("게임 원본 폴더가 미지정 상태입니다. 런처 설정에서 게임 폴더(game_scarlett_master.exe 위치)를 지정한 뒤 '켜기'를 누르세요.".into()),
            )
        } else if !tk_amd_ok {
            (
                "게임 폴더 검증 필요".into(),
                Some("지정된 게임 폴더에 amd_fidelityfx_loader_xbox.dll이 없습니다. VODKA 폴더가 아닌 게임 원본 폴더를 지정해 주세요.".into()),
            )
        } else {
            (
                "바이너리 준비됨 · '켜기'를 누르면 게임 폴더에 자동 설치(vodka = on)됩니다.".into(),
                None,
            )
        }
    } else {
        (
            "미설치 · '온라인 설치' 또는 ZIP 업로드 후 게임 폴더에 자동 연결됩니다.".into(),
            None,
        )
    };
    list.push(BuiltinModStatus {
        id: "truekeys".into(),
        name: "TrueKeys (네이티브 키보드·마우스)".into(),
        category: "조작".into(),
        installed: has_tk_bin || tk_hooked,
        enabled: tk_hooked,
        version: reg.mods.get("truekeys").map(|r| r.version.clone()),
        repo: Some("FiveNine/truekeys".into()),
        detail: tk_detail,
        warning: tk_warn,
    });

    // 6. Vice-Kor-Sub 3.3.0 (+ VISE)
    let sub_asi = vodka_dir.join("plugins").join("ViceSubNative.asi");
    let sub_dis = vodka_dir.join("plugins").join("ViceSubNative.asi.disabled");
    let has_vise = vodka_dir.join("vise_core.dll").is_file();
    let sub_ver = fs::read_to_string(
        vodka_dir
            .join("plugins")
            .join("ViceSubNative")
            .join("korean-version.txt"),
    )
    .ok()
    .map(|s| s.trim().to_string())
    .filter(|s| !s.is_empty())
    .or_else(|| reg.mods.get("vice_kor_sub").map(|r| r.version.clone()));
    list.push(BuiltinModStatus {
        id: "vice_kor_sub".into(),
        name: "Vice-Kor-Sub (한국어 자막)".into(),
        category: "자막".into(),
        installed: sub_asi.is_file() || sub_dis.is_file(),
        enabled: sub_asi.is_file() && has_vise,
        version: sub_ver,
        repo: Some("letilav0/VISE".into()),
        detail: if has_vise {
            "VISE 런타임 확인됨 · 네이티브 한국어 자막".into()
        } else {
            "VISE 0.7.1+ 필요 (자막 탭에서 자동 설치)".into()
        },
        warning: if sub_asi.is_file() && !has_vise {
            Some("vise_core.dll이 없어 자막이 로드되지 않습니다.".into())
        } else {
            None
        },
    });

    // 7. Evail Speedometer
    let evail_bin = vodka_dir.join("evail.bin");
    let evail_dis = vodka_dir.join("evail.bin.disabled");
    let vodka_orig = vodka_dir.join("vodka.exe.original");
    let evail_installed = (evail_bin.is_file() || evail_dis.is_file()) && vodka_orig.is_file();
    let evail_enabled = evail_bin.is_file() && vodka_orig.is_file();
    let vodka_ver = detect_vodka_version(vodka_dir);
    let evail_ver = reg.mods.get("evail_speedometer").map(|r| r.version.clone());
    let evail_warn = match (&vodka_ver, &evail_ver) {
        (Some(vv), Some(ev)) if !ev.contains(vv.as_str()) => Some(format!(
            "VODKA v{vv}와 Evail 대상 버전({ev}) 불일치 위험 — 최신 릴리스 확인 필요"
        )),
        _ => None,
    };
    list.push(BuiltinModStatus {
        id: "evail_speedometer".into(),
        name: "Evail Speedometer (차량 속도계)".into(),
        category: "HUD".into(),
        installed: evail_installed,
        enabled: evail_enabled,
        version: evail_ver,
        repo: Some("evaildev/vodka-evail".into()),
        detail: "evail.bin + 패치 vodka.exe (F4 메뉴 / LARP_EVAIL=0 임시 해제)".into(),
        warning: evail_warn,
    });

    // 8. 루시아 외형모드 — WhiteHorse MOD STUDIO v1.1.0 (온디맨드 9파일)
    let orig_gd_for_lucia = crate::lucia::resolve_original_game_dir(vodka_dir, game_dir);
    let legacy_lucia_list: Vec<String> = orig_gd_for_lucia
        .as_deref()
        .map(crate::lucia::list_legacy_lucia_folders)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string))
        .collect();
    let studio_ready = crate::lucia::is_studio_ready(vodka_dir);
    let active_whitehorse = resolved_game_dir
        .as_deref()
        .is_some_and(crate::lucia::is_whitehorse_dir);
    let active_legacy_lucia = resolved_game_dir
        .as_deref()
        .and_then(|gd| gd.file_name().and_then(|n| n.to_str()))
        .is_some_and(crate::lucia::is_legacy_lucia_folder_name);
    let lucia_detail = if active_whitehorse && studio_ready {
        format!(
            "적용 중 · WhiteHorse MOD STUDIO {} (9/9 파일 준비 완료)",
            crate::lucia::WHITEHORSE_VERSION
        )
    } else if studio_ready {
        format!(
            "WhiteHorse MOD STUDIO {} (9/9 파일 준비 완료) · 외형모드 탭에서 실행해 커스터마이징하세요",
            crate::lucia::WHITEHORSE_VERSION
        )
    } else if active_whitehorse {
        format!(
            "기존 외형모드 적용 중 · {} 스튜디오 9개 파일을 받으면 자유롭게 커스터마이징할 수 있어요",
            crate::lucia::WHITEHORSE_VERSION
        )
    } else if active_legacy_lucia {
        "구버전 루시아 회춘모드 적용 중 · WhiteHorse 설치 전 먼저 삭제해 주세요.".into()
    } else {
        format!(
            "외형모드 탭에서 WhiteHorse MOD STUDIO {} (9파일, 약 171MB)를 자동으로 받을 수 있어요",
            crate::lucia::WHITEHORSE_VERSION
        )
    };
    let lucia_warn = if !legacy_lucia_list.is_empty() || active_legacy_lucia {
        Some("구버전 루시아 회춘모드가 남아 있어요. WhiteHorse와 호환되지 않으므로 먼저 삭제해 주세요.".into())
    } else {
        None
    };
    let lucia_ver = reg
        .mods
        .get("lucia")
        .map(|r| r.version.clone())
        .filter(|v| !v.contains("R30.8") && !v.contains("r30.8") && !v.contains("1.0.19"))
        .unwrap_or_else(|| crate::lucia::WHITEHORSE_VERSION.to_string());
    list.push(BuiltinModStatus {
        id: "lucia".into(),
        name: "루시아 외형모드 (WhiteHorse Studio)".into(),
        category: "외형".into(),
        installed: studio_ready || active_whitehorse,
        enabled: active_whitehorse,
        version: Some(lucia_ver),
        repo: None,
        detail: lucia_detail,
        warning: lucia_warn,
    });

    list
}

pub fn find_lucia_exe(dir: &Path) -> Option<PathBuf> {
    fn search_named(cur: &Path) -> Option<PathBuf> {
        let entries = fs::read_dir(cur).ok()?;
        let mut subdirs = Vec::new();
        for e in entries.flatten() {
            let p = e.path();
            if p.is_file() {
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    let lower = name.to_ascii_lowercase();
                    if lower.ends_with(".exe")
                        && (lower.contains("whitehorse") || lower.contains("lucia") || name.contains("회춘"))
                    {
                        return Some(p);
                    }
                }
            } else if p.is_dir() {
                subdirs.push(p);
            }
        }
        for sd in subdirs {
            if let Some(found) = search_named(&sd) {
                return Some(found);
            }
        }
        None
    }

    fn has_delta_file(cur: &Path) -> bool {
        let Ok(entries) = fs::read_dir(cur) else {
            return false;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_file() {
                if p.extension()
                    .and_then(|x| x.to_str())
                    .is_some_and(|x| x.eq_ignore_ascii_case("delta"))
                {
                    return true;
                }
            } else if p.is_dir() && has_delta_file(&p) {
                return true;
            }
        }
        false
    }

    fn search_fallback(cur: &Path) -> Option<PathBuf> {
        let entries = fs::read_dir(cur).ok()?;
        let mut exes = Vec::new();
        let mut subdirs = Vec::new();
        for e in entries.flatten() {
            let p = e.path();
            if p.is_file() {
                if p.extension()
                    .and_then(|x| x.to_str())
                    .is_some_and(|x| x.eq_ignore_ascii_case("exe"))
                {
                    exes.push(p);
                }
            } else if p.is_dir() {
                subdirs.push(p);
            }
        }
        if !exes.is_empty() && (cur.join("files").join("Run.ps1").is_file() || has_delta_file(cur)) {
            return exes.into_iter().next();
        }
        for sd in subdirs {
            if let Some(found) = search_fallback(&sd) {
                return Some(found);
            }
        }
        None
    }

    if !dir.is_dir() {
        return None;
    }
    let studio_exe = dir.join(crate::lucia::STUDIO_EXE_NAME);
    if studio_exe.is_file() {
        return Some(studio_exe);
    }
    search_named(dir).or_else(|| search_fallback(dir))
}

/// Run comprehensive conflict check across all installed mods & loaders.
pub fn parse_truekeys_status_problems(raw: &str) -> u32 {
    for line in raw.trim_start_matches('\u{feff}').lines() {
        let t = line.trim().to_ascii_lowercase();
        let rest = if let Some(r) = t.strip_prefix("problems") {
            r.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ':' || c == '=')
        } else if let Some(idx) = t.find("problems") {
            t[idx + "problems".len()..].trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ':' || c == '=')
        } else {
            continue;
        };
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digits.parse::<u32>() {
            return n;
        }
    }
    0
}

pub fn read_truekeys_status_problems(game_dir: &Path) -> Option<(u32, String)> {
    let raw = fs::read_to_string(game_dir.join("truekeys-status.txt")).ok()?;
    let n = parse_truekeys_status_problems(&raw);
    if n > 0 {
        let snippet: String = raw.trim().replace(['\r', '\n'], " ").chars().take(240).collect();
        Some((n, snippet))
    } else {
        None
    }
}

fn find_active_vise_mnk_paths(vodka_dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for cand in [
        vodka_dir.join("plugins").join("vise-mnk.asi"),
        vodka_dir.join("mods").join("vise-mnk.asi"),
    ] {
        if cand.is_file() {
            found.push(cand);
        }
    }
    found
}

fn config_bindings_points_to_truekeys(vodka_dir: &Path) -> bool {
    let mut candidates = Vec::new();
    if let Ok(p) = crate::extras::skuza_config_path() {
        candidates.push(p);
    }
    candidates.push(vodka_dir.join("launcher-config.json"));
    for cfg in candidates {
        if let Some(b) = read_config_json_path_field(&cfg, "bindings") {
            if Path::new(&b)
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("truekeys.ini"))
            {
                return true;
            }
        }
    }
    false
}

fn config_has_raw_mouse_thread_true() -> bool {
    let Ok(cfg_path) = crate::extras::skuza_config_path() else {
        return false;
    };
    let Ok(raw) = fs::read_to_string(cfg_path) else {
        return false;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw.trim_start_matches('\u{feff}')) else {
        return false;
    };
    val.get("launch")
        .and_then(|l| l.get("rawMouseThread"))
        .and_then(serde_json::Value::as_bool)
        == Some(true)
}

fn clear_truekeys_bindings_path(vodka_dir: &Path) -> Result<bool> {
    let mut changed = false;
    let mut candidates = Vec::new();
    if let Ok(p) = crate::extras::skuza_config_path() {
        candidates.push(p);
    }
    let local_cfg = vodka_dir.join("launcher-config.json");
    if local_cfg.is_file() {
        candidates.push(local_cfg);
    }
    for cfg in candidates {
        if !cfg.is_file() {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&cfg) else {
            continue;
        };
        let Ok(mut val) = serde_json::from_str::<serde_json::Value>(raw.trim_start_matches('\u{feff}')) else {
            continue;
        };
        let points_tk = val
            .get("paths")
            .and_then(|p| p.get("bindings"))
            .and_then(|v| v.as_str())
            .is_some_and(|b| {
                Path::new(b.trim())
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case("truekeys.ini"))
            });
        if points_tk {
            if let Some(paths_obj) = val.get_mut("paths").and_then(|p| p.as_object_mut()) {
                paths_obj.remove("bindings");
                fs::write(&cfg, serde_json::to_string_pretty(&val)?)
                    .with_context(|| format!("launcher-config.json 수정 실패: {}", cfg.display()))?;
                changed = true;
            }
        }
    }
    Ok(changed)
}

fn disable_raw_mouse_thread_config() -> Result<bool> {
    let Ok(cfg_path) = crate::extras::skuza_config_path() else {
        return Ok(false);
    };
    if !cfg_path.is_file() {
        return Ok(false);
    }
    let raw = fs::read_to_string(&cfg_path)?;
    let mut val: serde_json::Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))?;
    let is_true = val
        .get("launch")
        .and_then(|l| l.get("rawMouseThread"))
        .and_then(serde_json::Value::as_bool)
        == Some(true);
    if !is_true {
        return Ok(false);
    }
    if let Some(launch_obj) = val.get_mut("launch").and_then(|l| l.as_object_mut()) {
        launch_obj.insert("rawMouseThread".to_string(), serde_json::Value::Bool(false));
        fs::write(&cfg_path, serde_json::to_string_pretty(&val)?)
            .with_context(|| format!("launcher-config.json 수정 실패: {}", cfg_path.display()))?;
        return Ok(true);
    }
    Ok(false)
}

pub fn check_mod_conflicts(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    data_dir: Option<&Path>,
) -> Vec<ModConflictItem> {
    let mut issues = Vec::new();
    let mods_dir = vodka_dir.join("mods");
    let resolved_gd = resolve_game_dir(vodka_dir, game_dir);

    // 1. Duplicate ViceHook / Kerosene copies
    if mods_dir.is_dir() {
        let mut dup_found = Vec::new();
        if mods_dir.join("mods").join("Kerosene.asi").is_file() {
            dup_found.push("mods/mods/Kerosene.asi".to_string());
        }
        if let Ok(entries) = fs::read_dir(&mods_dir) {
            for e in entries.flatten() {
                if let Some(name) = e.file_name().to_str() {
                    let l = name.to_ascii_lowercase();
                    if (l.contains("vicehook") && l.ends_with(".dll") && l != "vicehook.dll")
                        || l == "vicevi.asi"
                    {
                        dup_found.push(format!("mods/{name}"));
                    }
                }
            }
        }
        if !dup_found.is_empty() {
            issues.push(ModConflictItem {
                severity: "error".into(),
                code: "DUPLICATE_HOOK".into(),
                title: "중복 ViceHook / Kerosene 파일 감지".into(),
                detail: format!(
                    "플러그인이 이중 로드되어 크래시할 수 있습니다: {}",
                    dup_found.join(", ")
                ),
                auto_fixable: true,
            });
        }
    }

    // 2. TrueKeys diagnostics (proxy integrity, bindings path, vise-mnk, rawMouseThread, status errors)
    if config_bindings_points_to_truekeys(vodka_dir) {
        issues.push(ModConflictItem {
            severity: "error".into(),
            code: "TRUEKEYS_BINDINGS_PATH_CONFLICT".into(),
            title: "launcher-config.json이 truekeys.ini를 bindings로 오지정".into(),
            detail: "paths.bindings가 truekeys.ini를 가리키면 VODKA가 파싱 오류로 충돌하거나 키마가 망가집니다. 자동 복구로 경로를 초기화하세요.".into(),
            auto_fixable: true,
        });
    }

    if let Some(gd) = resolved_gd.as_deref() {
        if has_broken_truekeys_proxy(gd) {
            issues.push(ModConflictItem {
                severity: "error".into(),
                code: "TRUEKEYS_PROXY_BROKEN".into(),
                title: "TrueKeys 프록시 DLL 손상 또는 누락".into(),
                detail: "amd_fidelityfx_loader_xbox.dll이 원본과 동일하거나 필수 프록시/아이콘 파일이 빠져 TrueKeys가 로드되지 않습니다.".into(),
                auto_fixable: true,
            });
        }

        if is_truekeys_hooked_in_game_dir(gd) {
            let mut enabled_files = Vec::new();
            for p in collect_bindings_ini_paths(vodka_dir, Some(gd), data_dir) {
                if let Ok(txt) = fs::read_to_string(&p) {
                    if let Some(true) = parse_bindings_enabled(&txt) {
                        enabled_files.push(p.to_string_lossy().to_string());
                    }
                }
            }
            if !enabled_files.is_empty() {
                issues.push(ModConflictItem {
                    severity: "warn".into(),
                    code: "TRUEKEYS_VODKA_KBM_CONFLICT".into(),
                    title: "TrueKeys ↔ VODKA 기본 키마 충돌".into(),
                    detail: format!(
                        "TrueKeys 사용 시 VODKA bindings.ini의 Enabled = 0 설정이 필요합니다: {}",
                        enabled_files.join(", ")
                    ),
                    auto_fixable: true,
                });
            }

            let tk_ini = gd.join("truekeys.ini");
            let vodka_on = tk_ini
                .is_file()
                .then(|| fs::read_to_string(&tk_ini).ok())
                .flatten()
                .is_some_and(|raw| truekeys_has_vodka_on(&raw));
            if !vodka_on {
                issues.push(ModConflictItem {
                    severity: "warn".into(),
                    code: "TRUEKEYS_VODKA_FLAG_OFF".into(),
                    title: "truekeys.ini의 vodka = on 옵션 꺼짐".into(),
                    detail: "VODKA 환경에서 TrueKeys가 입력을 정상 제어하고 충돌을 자동 해제하려면 게임 폴더 truekeys.ini [options]에 vodka = on이 필요합니다.".into(),
                    auto_fixable: true,
                });
            }

            let vise_mnk = find_active_vise_mnk_paths(vodka_dir);
            if !vise_mnk.is_empty() {
                let names: Vec<String> = vise_mnk
                    .iter()
                    .map(|p| p.to_string_lossy().to_string())
                    .collect();
                issues.push(ModConflictItem {
                    severity: "error".into(),
                    code: "TRUEKEYS_VISE_MNK_CONFLICT".into(),
                    title: "TrueKeys ↔ vise-mnk.asi 키마 충돌".into(),
                    detail: format!(
                        "VISE 내장 키마 플러그인(vise-mnk.asi)이 켜져 있어 TrueKeys 입력과 충돌합니다: {}",
                        names.join(", ")
                    ),
                    auto_fixable: true,
                });
            }

            if config_has_raw_mouse_thread_true() {
                issues.push(ModConflictItem {
                    severity: "warn".into(),
                    code: "TRUEKEYS_RAW_MOUSE_THREAD_CONFLICT".into(),
                    title: "rawMouseThread 옵션과 TrueKeys 충돌".into(),
                    detail: "launch.rawMouseThread가 켜져 있으면 VODKA 전용 스레드가 WM_INPUT을 가로채 TrueKeys 마우스가 멈출 수 있습니다.".into(),
                    auto_fixable: true,
                });
            }

            if let Some((n, snippet)) = read_truekeys_status_problems(gd) {
                issues.push(ModConflictItem {
                    severity: "warn".into(),
                    code: "TRUEKEYS_STATUS_PROBLEMS".into(),
                    title: format!("truekeys.ini 파싱 오류 {n}건 감지"),
                    detail: format!(
                        "게임 폴더 truekeys-status.txt에 문제가 기록되었습니다. 조작 탭에서 기본/갤산 프리셋을 다시 적용하세요. ({snippet})"
                    ),
                    auto_fixable: false,
                });
            }
        }
    }

    // 3. Legacy Lucia 회춘모드 vs Whitehorse incompatibility
    if let Some(orig_gd) = crate::lucia::resolve_original_game_dir(vodka_dir, game_dir) {
        let legacy = crate::lucia::list_legacy_lucia_folders(&orig_gd);
        if !legacy.is_empty() {
            let st = crate::lucia::get_lucia_status(vodka_dir, game_dir);
            let names: Vec<String> = legacy
                .iter()
                .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string))
                .collect();
            let can_autofix = st.whitehorse_installed || st.whitehorse_active;
            issues.push(ModConflictItem {
                severity: "warn".into(),
                code: "WHITEHORSE_LEGACY_LUCIA_CONFLICT".into(),
                title: "구버전 루시아 회춘모드 감지 (Whitehorse 비호환)".into(),
                detail: format!(
                    "WhiteHorse MOD STUDIO {ver}는 구버전 루시아 회춘모드와 호환되지 않습니다: {}. 외형모드 탭에서 먼저 회춘모드를 삭제해 주세요.",
                    names.join(", "),
                    ver = crate::lucia::WHITEHORSE_VERSION
                ),
                auto_fixable: can_autofix,
            });
        }
    }

    // 4. Vice-Kor-Sub installed without VISE
    if vodka_dir
        .join("plugins")
        .join("ViceSubNative.asi")
        .is_file()
        && !vodka_dir.join("vise_core.dll").is_file()
    {
        issues.push(ModConflictItem {
            severity: "error".into(),
            code: "VICE_SUB_MISSING_VISE".into(),
            title: "Vice-Kor-Sub 실행에 VISE 런타임 필요".into(),
            detail: "vise_core.dll이 없습니다. 한국어 자막 탭에서 VISE 0.7.1+ 자동 설치를 실행해 주세요."
                .into(),
            auto_fixable: false,
        });
    }

    // 5. Evail Speedometer version mismatch
    if vodka_dir.join("evail.bin").is_file() && vodka_dir.join("vodka.exe.original").is_file() {
        let reg = load_registry(vodka_dir);
        if let (Some(vv), Some(rec)) = (
            detect_vodka_version(vodka_dir),
            reg.mods.get("evail_speedometer"),
        ) {
            if !rec.version.contains(vv.as_str()) {
                issues.push(ModConflictItem {
                    severity: "error".into(),
                    code: "EVAIL_VODKA_VERSION_MISMATCH".into(),
                    title: "Evail Speedometer ↔ VODKA 버전 불일치".into(),
                    detail: format!(
                        "현재 VODKA v{vv}와 Evail({})의 대상 버전이 다릅니다. 원본 vodka.exe 복원 또는 최신 Evail 업데이트가 필요합니다.",
                        rec.version
                    ),
                    auto_fixable: false,
                });
            }
        }
    }

    issues
}

/// Auto-fix all auto-fixable conflicts detected by `check_mod_conflicts`.
pub fn auto_fix_mod_conflicts(
    vodka_dir: &Path,
    game_dir: Option<&Path>,
    data_dir: Option<&Path>,
) -> Result<Vec<String>> {
    let mut actions = Vec::new();
    let moved = quarantine_duplicate_hook_copies(vodka_dir)?;
    if !moved.is_empty() {
        actions.push(format!("중복 파일 격리 완료: {}", moved.join(", ")));
    }

    if clear_truekeys_bindings_path(vodka_dir)? {
        actions.push("launcher-config.json의 paths.bindings(truekeys.ini 오지정) 초기화 완료".into());
    }

    let resolved_gd = resolve_game_dir(vodka_dir, game_dir);
    if let Some(gd) = resolved_gd.as_deref() {
        if has_broken_truekeys_proxy(gd) {
            let has_bin = vodka_dir.join("truekeys.exe").is_file()
                && (vodka_dir.join("truekeys.dll").is_file()
                    || vodka_dir.join("truekeys.dll.disabled").is_file());
            if has_bin && !crate::mod_updater::is_game_or_vodka_running() {
                let msg = crate::mod_keybinds::run_truekeys_cli_install(vodka_dir, gd, data_dir)?;
                actions.push(format!("손상된 TrueKeys 프록시 자동 재설치: {msg}"));
            }
        }

        if is_truekeys_hooked_in_game_dir(gd) {
            if disable_raw_mouse_thread_config()? {
                actions.push("launch.rawMouseThread를 꺼서 TrueKeys WM_INPUT 수신을 복구했습니다.".into());
            }

            let vise_mnk = find_active_vise_mnk_paths(vodka_dir);
            if !vise_mnk.is_empty() {
                let disabled_dir = vodka_dir.join("plugins").join(".disabled");
                fs::create_dir_all(&disabled_dir)?;
                for p in vise_mnk {
                    let fname = p
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| "vise-mnk.asi".into());
                    let dst = disabled_dir.join(&fname);
                    if dst.is_file() {
                        let _ = fs::remove_file(&dst);
                    }
                    fs::rename(&p, &dst)
                        .with_context(|| format!("{} 비활성화 실패", p.display()))?;
                    actions.push(format!("충돌 플러그인 비활성화: {fname} → plugins/.disabled/"));
                }
            }

            let msg = sync_vodka_bindings_for_truekeys(vodka_dir, Some(gd), data_dir, true)?;
            actions.push(msg);

            let tk_ini = gd.join("truekeys.ini");
            if tk_ini.is_file() {
                if let Ok(raw) = fs::read_to_string(&tk_ini) {
                    if !truekeys_has_vodka_on(&raw) {
                        let fixed = ensure_truekeys_vodka_on(&raw);
                        fs::write(&tk_ini, &fixed)
                            .with_context(|| format!("truekeys.ini vodka = on 적용 실패: {}", tk_ini.display()))?;
                        let _ = fs::write(vodka_dir.join("truekeys.ini.slvk_backup"), &fixed);
                        actions.push(format!("truekeys.ini vodka = on 자동 적용됨 ({})", tk_ini.display()));
                    }
                }
            }
        }
    }

    if let Some(orig_gd) = crate::lucia::resolve_original_game_dir(vodka_dir, game_dir) {
        let legacy = crate::lucia::list_legacy_lucia_folders(&orig_gd);
        if !legacy.is_empty() {
            let st = crate::lucia::get_lucia_status(vodka_dir, game_dir);
            if (st.whitehorse_installed || st.whitehorse_active)
                && !crate::mod_updater::is_game_or_vodka_running()
            {
                let msg = crate::lucia::remove_legacy_lucia_mods(vodka_dir, game_dir)?;
                actions.push(msg);
            }
        }
    }

    if actions.is_empty() {
        actions.push("자동 복구가 필요한 충돌이 없습니다.".into());
    }
    Ok(actions)
}
