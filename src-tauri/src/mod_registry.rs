// src-tauri/src/mod_registry.rs
// Unified registry & conflict guard for 8 built-in SLVK mods + shared loaders
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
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
    serde_json::from_str(&raw).unwrap_or_default()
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
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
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

/// TrueKeys actually loads from `game_dir` via FidelityFX loader proxy DLL + icon SWF.
pub fn is_truekeys_hooked_in_game_dir(game_dir: &Path) -> bool {
    game_dir.join("amd_fidelityfx_loader_xbox_original.dll").is_file()
        && game_dir.join("input_icons_truekeys.gfx").is_file()
}

/// Ensure `[options]` in `truekeys.ini` contains `vodka = on`.
pub fn ensure_truekeys_vodka_on(raw: &str) -> String {
    let clean = raw.trim_start_matches('\u{feff}');
    let newline = if clean.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = clean.lines().map(|l| l.to_string()).collect();
    let mut cur_sec = String::new();
    let mut options_idx: Option<usize> = None;
    let mut replaced = false;

    for (i, line) in lines.iter_mut().enumerate() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            cur_sec = t[1..t.len() - 1].trim().to_string();
            if cur_sec.eq_ignore_ascii_case("options") {
                options_idx = Some(i);
            }
            continue;
        }
        if cur_sec.eq_ignore_ascii_case("options") && !t.is_empty() && !t.starts_with([';', '#']) {
            if let Some((k, _)) = t.split_once('=') {
                if k.trim().eq_ignore_ascii_case("vodka") {
                    *line = "vodka = on".to_string();
                    replaced = true;
                    break;
                }
            }
        }
    }

    if !replaced {
        if let Some(pos) = options_idx {
            lines.insert(pos + 1, "vodka = on".to_string());
        } else {
            let mut head = vec!["[options]".to_string(), "vodka = on".to_string()];
            if !lines.is_empty() {
                head.push(String::new());
            }
            head.extend(lines);
            lines = head;
        }
    }

    lines.join(newline) + newline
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
    for line in raw.trim_start_matches('\u{feff}').lines() {
        let t = line.trim();
        if t.starts_with([';', '#']) {
            continue;
        }
        if let Some((k, v)) = t.split_once('=') {
            if k.trim().eq_ignore_ascii_case("Enabled") {
                let val = v.split([';', '#']).next().unwrap_or("").trim().to_ascii_lowercase();
                return Some(val == "1" || val == "true" || val == "on");
            }
        }
    }
    None
}

fn write_bindings_enabled(target: &Path, desired: &str) -> Result<()> {
    let existing = fs::read_to_string(target).unwrap_or_default();
    let newline = if existing.contains("\r\n") { "\r\n" } else { "\n" };

    let mut out = Vec::new();
    let mut found = false;
    for line in existing.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with([';', '#']) {
            if let Some((k, _)) = trimmed.split_once('=') {
                if k.trim().eq_ignore_ascii_case("Enabled") {
                    out.push(format!("Enabled = {desired}"));
                    found = true;
                    continue;
                }
            }
        }
        out.push(line.to_string());
    }
    if !found {
        if out.is_empty() {
            out.push("[General]".into());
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

    // 2. OptiScaler
    let opti_active = vodka_dir.join("dxgi.dll").is_file() || vodka_dir.join("d3d12.dll").is_file();
    let opti_disabled =
        vodka_dir.join("dxgi.dll.disabled").is_file() || vodka_dir.join("d3d12.dll.disabled").is_file();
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
    let (tk_detail, tk_warn) = if tk_hooked {
        (
            "게임 폴더에 프록시(amd_fidelityfx_loader_xbox.dll) 적용됨 · 조작 탭에서 갤산/기본 프리셋 및 실시간 키 편집 가능".into(),
            None,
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

    // 8. Lucia 회춘모드 (내장 R30.8 + 인런처 원클릭 엔진)
    let active_lucia_combo = resolved_game_dir
        .as_deref()
        .filter(|gd| gd.join("R30-verified.txt").is_file())
        .and_then(|gd| gd.file_name().and_then(|n| n.to_str()).map(str::to_string));
    let lucia_detail = if let Some(ref combo) = active_lucia_combo {
        format!("적용 중: {combo} · '회춘모드 설정 · 설치'에서 조합 변경 또는 원본 복구 가능")
    } else {
        "런처 내장 완료 (외부 설치기 불필요) · '회춘모드 설정 · 설치'에서 미리보기 확인 후 원클릭 설치 가능".into()
    };
    list.push(BuiltinModStatus {
        id: "lucia".into(),
        name: "Lucia 회춘모드 (런처 내장)".into(),
        category: "외형".into(),
        installed: true,
        enabled: active_lucia_combo.is_some(),
        version: Some(
            reg.mods
                .get("lucia")
                .map(|r| r.version.clone())
                .unwrap_or_else(|| "v0.9 R30.8".into()),
        ),
        repo: None,
        detail: lucia_detail,
        warning: None,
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
                        && (lower.contains("lucia") || name.contains("회춘"))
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
    search_named(dir).or_else(|| search_fallback(dir))
}

/// Run comprehensive conflict check across all installed mods & loaders.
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

    // 2. TrueKeys hooked in game_dir while any bindings.ini has Enabled != 0 or truekeys.ini lacks vodka = on
    if let Some(gd) = resolved_gd.as_deref() {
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
        }
    }

    // 3. Vice-Kor-Sub installed without VISE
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

    // 4. Evail Speedometer version mismatch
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
    let resolved_gd = resolve_game_dir(vodka_dir, game_dir);
    if let Some(gd) = resolved_gd.as_deref() {
        if is_truekeys_hooked_in_game_dir(gd) {
            let msg = sync_vodka_bindings_for_truekeys(vodka_dir, Some(gd), data_dir, true)?;
            actions.push(msg);

            let tk_ini = gd.join("truekeys.ini");
            if tk_ini.is_file() {
                if let Ok(raw) = fs::read_to_string(&tk_ini) {
                    if !truekeys_has_vodka_on(&raw) {
                        let fixed = ensure_truekeys_vodka_on(&raw);
                        fs::write(&tk_ini, fixed)
                            .with_context(|| format!("truekeys.ini vodka = on 적용 실패: {}", tk_ini.display()))?;
                        let _ = fs::write(
                            vodka_dir.join("truekeys.ini.slvk_backup"),
                            fs::read(&tk_ini).unwrap_or_default(),
                        );
                        actions.push(format!("truekeys.ini vodka = on 자동 적용됨 ({})", tk_ini.display()));
                    }
                }
            }
        }
    }
    if actions.is_empty() {
        actions.push("자동 복구가 필요한 충돌이 없습니다.".into());
    }
    Ok(actions)
}
