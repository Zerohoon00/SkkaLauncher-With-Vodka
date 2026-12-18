// src-tauri/src/profiles.rs
// VODKA v0.7.7 shareable settings profiles (config.json activeProfile/profiles + settings.ini)
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::settings_ini;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileEntry {
    pub launch: Value,
    pub settings: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfilesState {
    pub active_profile: String,
    pub profiles: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportedProfile {
    pub version: u32,
    pub name: String,
    pub launch: Value,
    pub settings: BTreeMap<String, String>,
}

fn vodka_config_path() -> Result<PathBuf> {
    let appdata = std::env::var_os("APPDATA").context("APPDATA 환경변수를 찾을 수 없습니다.")?;
    Ok(PathBuf::from(appdata).join("vodka").join("config.json"))
}

fn load_vodka_config_json() -> Result<(PathBuf, Value)> {
    let path = vodka_config_path()?;
    if !path.is_file() {
        return Ok((path, json!({ "activeProfile": "Default", "profiles": {} })));
    }
    let raw = fs::read_to_string(&path)
        .with_context(|| format!("VODKA config.json 읽기 실패: {}", path.display()))?;
    let val: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .unwrap_or_else(|_| json!({ "activeProfile": "Default", "profiles": {} }));
    Ok((path, val))
}

fn save_vodka_config_json(path: &Path, val: &Value) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = serde_json::to_string_pretty(val)?;
    fs::write(path, body).with_context(|| format!("VODKA config.json 저장 실패: {}", path.display()))
}

fn sanitize_profile_name(name: &str) -> Result<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        bail!("프로파일 이름은 1~64자여야 합니다.");
    }
    if trimmed.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) {
        bail!("프로파일 이름에 사용할 수 없는 문자가 포함되어 있습니다.");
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

/// Preserve local DLC flags when switching/importing profiles (Vodka 0.7.7 behavior).
fn merge_launch_preserving_dlc(current_launch: &Value, incoming_launch: &Value) -> Value {
    let mut out = incoming_launch
        .as_object()
        .cloned()
        .unwrap_or_else(Map::new);
    if let Some(cur) = current_launch.as_object() {
        for key in ["ultimateEdition", "viceCityPack"] {
            if let Some(v) = cur.get(key) {
                out.insert(key.to_string(), v.clone());
            }
        }
    }
    Value::Object(out)
}

pub fn list_profiles() -> Result<ProfilesState> {
    let (_, cfg) = load_vodka_config_json()?;
    let active = cfg
        .get("activeProfile")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Default")
        .to_string();

    let mut names = vec!["Default".to_string()];
    if let Some(map) = cfg.get("profiles").and_then(|v| v.as_object()) {
        let mut extra: Vec<String> = map
            .keys()
            .filter(|k| k.as_str() != "Default")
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

pub fn save_current_as_profile(name: &str, data_dir: &Path) -> Result<ProfilesState> {
    let clean = sanitize_profile_name(name)?;
    let (path, mut cfg) = load_vodka_config_json()?;
    let launch = cfg.get("launch").cloned().unwrap_or_else(|| json!({}));
    let settings = read_current_settings_map(data_dir);

    let obj = cfg
        .as_object_mut()
        .context("VODKA config.json 루트가 객체가 아닙니다.")?;
    let profiles = obj
        .entry("profiles")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .context("profiles 필드가 객체가 아닙니다.")?;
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
        .and_then(|v| v.as_str())
        .unwrap_or("Default")
        .to_string();
    let current_launch = cfg.get("launch").cloned().unwrap_or_else(|| json!({}));
    let current_settings = read_current_settings_map(data_dir);

    let obj = cfg
        .as_object_mut()
        .context("VODKA config.json 루트가 객체가 아닙니다.")?;
    let profiles = obj
        .entry("profiles")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .context("profiles 필드가 객체가 아닙니다.")?;

    // Save current active profile snapshot before switching
    profiles.insert(
        current_active,
        json!({
            "launch": current_launch.clone(),
            "settings": current_settings,
        }),
    );

    if let Some(target) = profiles.get(&clean).cloned() {
        if let Some(target_launch) = target.get("launch") {
            let merged = merge_launch_preserving_dlc(&current_launch, target_launch);
            obj.insert("launch".into(), merged);
        }
        if let Some(target_settings) = target.get("settings").and_then(|v| v.as_object()) {
            let mut map = BTreeMap::new();
            for (k, v) in target_settings {
                if let Some(s) = v.as_str() {
                    map.insert(k.clone(), s.to_string());
                }
            }
            if !map.is_empty() {
                let ini = data_dir.join("7952987A").join("settings.ini");
                let _ = settings_ini::save_settings_ini(&ini, &map);
            }
        }
    }

    obj.insert("activeProfile".into(), Value::String(clean));
    save_vodka_config_json(&path, &cfg)?;
    list_profiles()
}

pub fn rename_profile(old_name: &str, new_name: &str) -> Result<ProfilesState> {
    let old_clean = sanitize_profile_name(old_name)?;
    let new_clean = sanitize_profile_name(new_name)?;
    if old_clean == "Default" {
        bail!("Default 프로파일의 이름은 변경할 수 없습니다.");
    }
    let (path, mut cfg) = load_vodka_config_json()?;
    let obj = cfg
        .as_object_mut()
        .context("VODKA config.json 루트가 객체가 아닙니다.")?;
    let profiles = obj
        .entry("profiles")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .context("profiles 필드가 객체가 아닙니다.")?;
    if profiles.contains_key(&new_clean) {
        bail!("이미 '{}' 프로파일이 존재합니다.", new_clean);
    }
    let entry = profiles
        .remove(&old_clean)
        .with_context(|| format!("'{}' 프로파일을 찾을 수 없습니다.", old_clean))?;
    profiles.insert(new_clean.clone(), entry);
    if obj.get("activeProfile").and_then(|v| v.as_str()) == Some(old_clean.as_str()) {
        obj.insert("activeProfile".into(), Value::String(new_clean));
    }
    save_vodka_config_json(&path, &cfg)?;
    list_profiles()
}

pub fn delete_profile(name: &str, data_dir: &Path) -> Result<ProfilesState> {
    let clean = sanitize_profile_name(name)?;
    if clean == "Default" {
        bail!("Default 프로파일은 삭제할 수 없습니다.");
    }
    let (path, mut cfg) = load_vodka_config_json()?;
    let was_active = cfg.get("activeProfile").and_then(|v| v.as_str()) == Some(clean.as_str());
    let obj = cfg
        .as_object_mut()
        .context("VODKA config.json 루트가 객체가 아닙니다.")?;
    if let Some(profiles) = obj.get_mut("profiles").and_then(|v| v.as_object_mut()) {
        profiles.remove(&clean);
    }
    if was_active {
        obj.insert("activeProfile".into(), Value::String("Default".into()));
    }
    save_vodka_config_json(&path, &cfg)?;
    if was_active {
        return switch_profile("Default", data_dir);
    }
    list_profiles()
}

pub fn export_profile(name: &str, dest_path: &Path, data_dir: &Path) -> Result<String> {
    let clean = sanitize_profile_name(name)?;
    let (_, cfg) = load_vodka_config_json()?;
    let active = cfg
        .get("activeProfile")
        .and_then(|v| v.as_str())
        .unwrap_or("Default");

    let (launch, settings) = if active == clean {
        (
            cfg.get("launch").cloned().unwrap_or_else(|| json!({})),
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
        (p.get("launch").cloned().unwrap_or_else(|| json!({})), s_map)
    } else {
        bail!("'{}' 프로파일을 찾을 수 없습니다.", clean);
    };

    let exported = ExportedProfile {
        version: 1,
        name: clean.clone(),
        launch,
        settings,
    };
    fs::write(dest_path, serde_json::to_string_pretty(&exported)?)
        .with_context(|| format!("프로파일 내보내기 실패: {}", dest_path.display()))?;
    Ok(format!("'{}' 프로파일을 내보냈습니다.", clean))
}

pub fn import_profile(src_path: &Path, data_dir: &Path) -> Result<ProfilesState> {
    let raw = fs::read_to_string(src_path)
        .with_context(|| format!("프로파일 파일 읽기 실패: {}", src_path.display()))?;
    let imported: ExportedProfile = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .context("유효한 SLVK/VODKA 프로파일 JSON 형식이 아닙니다.")?;
    let clean = sanitize_profile_name(&imported.name)?;
    let (path, mut cfg) = load_vodka_config_json()?;
    let obj = cfg
        .as_object_mut()
        .context("VODKA config.json 루트가 객체가 아닙니다.")?;
    let profiles = obj
        .entry("profiles")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .context("profiles 필드가 객체가 아닙니다.")?;
    profiles.insert(
        clean.clone(),
        json!({
            "launch": imported.launch,
            "settings": imported.settings,
        }),
    );
    save_vodka_config_json(&path, &cfg)?;
    switch_profile(&clean, data_dir)
}
