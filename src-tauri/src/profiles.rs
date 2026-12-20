// src-tauri/src/profiles.rs
// VODKA v0.8.1 shareable settings profiles (%APPDATA%\app.skuza.vodka\launcher-config.json)
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::settings_ini;

const LOCAL_LAUNCH_KEYS: &[&str] = &[
    "mfgUnlocker",
    "ultimateEdition",
    "viceCityPack",
    "gameLanguage",
    "disableNativeMods",
    "autoMinimize",
    "autoRuntimes",
    "gpuCrashDiagnostics",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfilesState {
    pub active_profile: String,
    pub profiles: Vec<String>,
}

/// Official VODKA v0.8.1 shareable profile schema: `{ name, launch, settings }` (no root `version`).
#[derive(Debug, Clone, Serialize)]
pub struct ExportedProfile {
    pub name: String,
    pub launch: Value,
    pub settings: BTreeMap<String, String>,
}

/// Import helper accepting both official VODKA profiles and legacy SLVK profiles (optional `version`).
#[derive(Debug, Clone, Deserialize)]
struct ImportedProfile {
    #[serde(default)]
    pub name: String,
    pub launch: Value,
    pub settings: BTreeMap<String, String>,
    #[serde(default)]
    #[allow(dead_code)]
    pub version: Option<u32>,
}

fn vodka_config_path() -> Result<PathBuf> {
    crate::extras::skuza_config_path()
}

fn load_vodka_config_json() -> Result<(PathBuf, Value)> {
    let path = vodka_config_path()?;
    if !path.is_file() {
        return Ok((path, json!({ "activeProfile": "Default", "profiles": {} })));
    }
    let raw = fs::read_to_string(&path)
        .with_context(|| format!("VODKA launcher-config.json 읽기 실패: {}", path.display()))?;
    let val: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .unwrap_or_else(|_| json!({ "activeProfile": "Default", "profiles": {} }));
    Ok((path, val))
}

fn save_vodka_config_json(path: &Path, val: &Value) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = serde_json::to_string_pretty(val)?;
    fs::write(path, format!("{body}\n"))
        .with_context(|| format!("VODKA launcher-config.json 저장 실패: {}", path.display()))
}

fn sanitize_profile_name(name: &str) -> Result<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 40 {
        bail!("프로파일 이름은 1~40자여야 해요.");
    }
    if trimmed.chars().any(char::is_control)
        || trimmed.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
    {
        bail!("프로파일 이름에 사용할 수 없는 문자가 포함되어 있어요.");
    }
    Ok(trimmed.to_string())
}

fn read_current_settings_map(data_dir: &Path) -> BTreeMap<String, String> {
    let ini = data_dir.join("7952987A").join("settings.ini");
    settings_ini::load_settings_ini(&ini)
        .unwrap_or_default()
        .into_iter()
        .map(|o| (o.key, o.value))
        .collect()
}

/// Strip machine- and user-local launch keys so shared profiles stay portable (VODKA v0.8.1 parity).
fn portable_launch(launch: &Value) -> Value {
    let mut out = launch.as_object().cloned().unwrap_or_else(Map::new);
    for key in LOCAL_LAUNCH_KEYS {
        out.remove(*key);
    }
    Value::Object(out)
}

/// Preserve all machine-local and DLC fields when switching/importing profiles (VODKA v0.8.1 parity).
fn merge_launch_preserving_local(current_launch: &Value, incoming_launch: &Value) -> Value {
    let mut out = portable_launch(incoming_launch)
        .as_object()
        .cloned()
        .unwrap_or_else(Map::new);
    if let Some(cur) = current_launch.as_object() {
        for key in LOCAL_LAUNCH_KEYS {
            if let Some(v) = cur.get(*key) {
                out.insert((*key).to_string(), v.clone());
            }
        }
    }
    Value::Object(out)
}

pub fn list_profiles() -> Result<ProfilesState> {
    let (_, cfg) = load_vodka_config_json()?;
    let active = cfg
        .get("activeProfile")
        .or_else(|| cfg.get("active_profile"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Default")
        .to_string();

    let mut names = vec!["Default".to_string()];
    if let Some(map) = cfg.get("profiles").and_then(|v| v.as_object()) {
        let mut extra: Vec<String> = map
            .keys()
            .filter(|k| !k.eq_ignore_ascii_case("Default"))
            .cloned()
            .collect();
        extra.sort();
        names.extend(extra);
    }
    if !names.contains(&active) {
        names.push(active.clone());
    }
    Ok(ProfilesState {
        active_profile: active,
        profiles: names,
    })
}

/// Invariant: ALL non-Default profiles remain stored inside `cfg.profiles` at all times.
pub fn save_current_as_profile(name: &str, data_dir: &Path) -> Result<ProfilesState> {
    let clean = sanitize_profile_name(name)?;
    if clean.eq_ignore_ascii_case("Default") {
        bail!("Default 이름은 예약되어 있어 새 프로파일로 저장할 수 없어요.");
    }
    let (path, mut cfg) = load_vodka_config_json()?;
    let current_active = cfg
        .get("activeProfile")
        .or_else(|| cfg.get("active_profile"))
        .and_then(|v| v.as_str())
        .unwrap_or("Default")
        .to_string();
    let launch = portable_launch(cfg.get("launch").unwrap_or(&json!({})));
    let settings = read_current_settings_map(data_dir);

    let obj = cfg
        .as_object_mut()
        .context("VODKA launcher-config.json 루트가 객체가 아닙니다.")?;
    let profiles = obj
        .entry("profiles")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .context("profiles 필드가 객체가 아닙니다.")?;
    profiles.remove("Default");

    // Preserve previous active non-Default profile before switching activeProfile to `clean`
    if !current_active.eq_ignore_ascii_case("Default") && !current_active.eq_ignore_ascii_case(&clean) {
        profiles.insert(
            current_active,
            json!({
                "launch": launch.clone(),
                "settings": settings.clone(),
            }),
        );
    }

    profiles.insert(
        clean.clone(),
        json!({
            "launch": launch,
            "settings": settings,
        }),
    );
    obj.insert("activeProfile".into(), Value::String(clean));
    save_vodka_config_json(&path, &cfg)?;
    list_profiles()
}

pub fn switch_profile(name: &str, data_dir: &Path) -> Result<ProfilesState> {
    let clean = sanitize_profile_name(name)?;
    let (path, mut cfg) = load_vodka_config_json()?;

    let current_active = cfg
        .get("activeProfile")
        .or_else(|| cfg.get("active_profile"))
        .and_then(|v| v.as_str())
        .unwrap_or("Default")
        .to_string();
    let current_launch = cfg.get("launch").cloned().unwrap_or_else(|| json!({}));
    let current_settings = read_current_settings_map(data_dir);

    let obj = cfg
        .as_object_mut()
        .context("VODKA launcher-config.json 루트가 객체가 아닙니다.")?;
    let profiles = obj
        .entry("profiles")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .context("profiles 필드가 객체가 아닙니다.")?;
    profiles.remove("Default");

    // Save current active non-Default profile snapshot before switching to a different profile
    if !current_active.eq_ignore_ascii_case("Default") && current_active != clean {
        profiles.insert(
            current_active,
            json!({
                "launch": portable_launch(&current_launch),
                "settings": current_settings,
            }),
        );
    }

    let ini = data_dir.join("7952987A").join("settings.ini");
    if clean.eq_ignore_ascii_case("Default") {
        let merged = merge_launch_preserving_local(&current_launch, &json!({}));
        obj.insert("launch".into(), merged);
        obj.insert("activeProfile".into(), Value::String("Default".into()));
        if ini.is_file() {
            settings_ini::apply_profile_settings(&ini, &BTreeMap::new())?;
        }
    } else if let Some(target) = profiles.get(&clean).cloned() {
        // Keep target in `profiles` (non-destructive switch!)
        let merged = merge_launch_preserving_local(
            &current_launch,
            target.get("launch").unwrap_or(&json!({})),
        );
        obj.insert("launch".into(), merged);
        let mut map = BTreeMap::new();
        if let Some(target_settings) = target.get("settings").and_then(|v| v.as_object()) {
            for (k, v) in target_settings {
                if let Some(s) = v.as_str() {
                    map.insert(k.clone(), s.to_string());
                }
            }
        }
        if ini.is_file() || !map.is_empty() {
            settings_ini::apply_profile_settings(&ini, &map)?;
        }
        obj.insert("activeProfile".into(), Value::String(clean));
    } else {
        bail!("'{}' 프로파일을 찾을 수 없어요.", clean);
    }

    save_vodka_config_json(&path, &cfg)?;
    list_profiles()
}

pub fn rename_profile(old_name: &str, new_name: &str) -> Result<ProfilesState> {
    let old_clean = sanitize_profile_name(old_name)?;
    let new_clean = sanitize_profile_name(new_name)?;
    if old_clean.eq_ignore_ascii_case("Default") {
        bail!("Default 프로파일의 이름은 변경할 수 없어요.");
    }
    if new_clean.eq_ignore_ascii_case("Default") {
        bail!("Default 이름은 사용할 수 없어요.");
    }
    let (path, mut cfg) = load_vodka_config_json()?;
    let active = cfg
        .get("activeProfile")
        .or_else(|| cfg.get("active_profile"))
        .and_then(|v| v.as_str())
        .unwrap_or("Default")
        .to_string();
    let current_launch = cfg.get("launch").cloned().unwrap_or_else(|| json!({}));
    let obj = cfg
        .as_object_mut()
        .context("VODKA launcher-config.json 루트가 객체가 아닙니다.")?;
    let profiles = obj
        .entry("profiles")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .context("profiles 필드가 객체가 아닙니다.")?;
    if !old_clean.eq_ignore_ascii_case(&new_clean)
        && (profiles.keys().any(|k| k.eq_ignore_ascii_case(&new_clean))
            || active.eq_ignore_ascii_case(&new_clean))
    {
        bail!("이미 '{}' 프로파일이 존재해요.", new_clean);
    }
    if active == old_clean {
        // Remove old key from map as well so no ghost duplicate remains
        let entry = profiles
            .remove(&old_clean)
            .unwrap_or_else(|| json!({ "launch": portable_launch(&current_launch), "settings": {} }));
        profiles.insert(new_clean.clone(), entry);
        obj.insert("activeProfile".into(), Value::String(new_clean));
    } else {
        let entry = profiles
            .remove(&old_clean)
            .with_context(|| format!("'{}' 프로파일을 찾을 수 없어요.", old_clean))?;
        profiles.insert(new_clean, entry);
    }
    save_vodka_config_json(&path, &cfg)?;
    list_profiles()
}

pub fn delete_profile(name: &str, data_dir: &Path) -> Result<ProfilesState> {
    let clean = sanitize_profile_name(name)?;
    if clean.eq_ignore_ascii_case("Default") {
        bail!("Default 프로파일은 삭제할 수 없어요.");
    }
    let (path, mut cfg) = load_vodka_config_json()?;
    let was_active = cfg
        .get("activeProfile")
        .or_else(|| cfg.get("active_profile"))
        .and_then(|v| v.as_str())
        == Some(clean.as_str());
    let current_launch = cfg.get("launch").cloned().unwrap_or_else(|| json!({}));
    let obj = cfg
        .as_object_mut()
        .context("VODKA launcher-config.json 루트가 객체가 아닙니다.")?;
    if let Some(profiles) = obj.get_mut("profiles").and_then(|v| v.as_object_mut()) {
        profiles.remove(&clean);
    }
    if was_active {
        obj.insert("activeProfile".into(), Value::String("Default".into()));
        obj.insert(
            "launch".into(),
            merge_launch_preserving_local(&current_launch, &json!({})),
        );
        let ini = data_dir.join("7952987A").join("settings.ini");
        if ini.is_file() {
            settings_ini::apply_profile_settings(&ini, &BTreeMap::new())?;
        }
    }
    save_vodka_config_json(&path, &cfg)?;
    list_profiles()
}

pub fn export_profile(name: &str, dest_path: &Path, data_dir: &Path) -> Result<String> {
    let clean = sanitize_profile_name(name)?;
    if dest_path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("launcher-config.json"))
    {
        bail!("launcher-config.json과 다른 파일 이름을 지정해 주세요.");
    }
    let (_, cfg) = load_vodka_config_json()?;
    let active = cfg
        .get("activeProfile")
        .or_else(|| cfg.get("active_profile"))
        .and_then(|v| v.as_str())
        .unwrap_or("Default");

    let (launch, settings) = if clean.eq_ignore_ascii_case("Default") || active == clean {
        (
            portable_launch(cfg.get("launch").unwrap_or(&json!({}))),
            read_current_settings_map(data_dir),
        )
    } else if let Some(p) = cfg
        .get("profiles")
        .and_then(|v| v.as_object())
        .and_then(|m| m.get(&clean))
    {
        let mut s_map = BTreeMap::new();
        if let Some(obj) = p.get("settings").and_then(|v| v.as_object()) {
            for (k, v) in obj {
                if let Some(sv) = v.as_str() {
                    s_map.insert(k.clone(), sv.to_string());
                }
            }
        }
        (
            portable_launch(p.get("launch").unwrap_or(&json!({}))),
            s_map,
        )
    } else {
        bail!("'{}' 프로파일을 찾을 수 없어요.", clean);
    };

    let exported = ExportedProfile {
        name: clean.clone(),
        launch,
        settings,
    };
    fs::write(dest_path, format!("{}\n", serde_json::to_string_pretty(&exported)?))
        .with_context(|| format!("프로파일 내보내기 실패: {}", dest_path.display()))?;
    Ok(format!("'{}' 프로파일을 내보냈어요.", clean))
}

pub fn import_profile(src_path: &Path, data_dir: &Path) -> Result<ProfilesState> {
    let raw = fs::read_to_string(src_path)
        .with_context(|| format!("프로파일 파일 읽기 실패: {}", src_path.display()))?;
    let imported: ImportedProfile = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .context("유효한 SLVK/VODKA 프로파일 JSON 형식이 아닙니다.")?;
    let fallback_name = src_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Imported");
    let raw_name = if imported.name.trim().is_empty() {
        fallback_name
    } else {
        imported.name.trim()
    };
    let clean = sanitize_profile_name(raw_name)?;
    let target_name = if clean.eq_ignore_ascii_case("Default") {
        format!("{clean} (Imported)")
    } else {
        clean
    };
    let (path, mut cfg) = load_vodka_config_json()?;
    let current_active = cfg
        .get("activeProfile")
        .or_else(|| cfg.get("active_profile"))
        .and_then(|v| v.as_str())
        .unwrap_or("Default")
        .to_string();
    let current_launch = cfg.get("launch").cloned().unwrap_or_else(|| json!({}));

    let obj = cfg
        .as_object_mut()
        .context("VODKA launcher-config.json 루트가 객체가 아닙니다.")?;
    let profiles = obj
        .entry("profiles")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .context("profiles 필드가 객체가 아닙니다.")?;

    // Preserve previous active profile only if importing under a different name
    if !current_active.eq_ignore_ascii_case("Default") && current_active != target_name {
        profiles.insert(
            current_active,
            json!({
                "launch": portable_launch(&current_launch),
                "settings": read_current_settings_map(data_dir),
            }),
        );
    }

    let imported_launch = portable_launch(&imported.launch);
    profiles.insert(
        target_name.clone(),
        json!({
            "launch": imported_launch.clone(),
            "settings": imported.settings.clone(),
        }),
    );

    // Apply imported snapshot directly so re-importing the active profile never gets clobbered
    let merged = merge_launch_preserving_local(&current_launch, &imported_launch);
    obj.insert("launch".into(), merged);
    obj.insert("activeProfile".into(), Value::String(target_name));
    let ini = data_dir.join("7952987A").join("settings.ini");
    if ini.is_file() || !imported.settings.is_empty() {
        settings_ini::apply_profile_settings(&ini, &imported.settings)?;
    }

    save_vodka_config_json(&path, &cfg)?;
    list_profiles()
}
