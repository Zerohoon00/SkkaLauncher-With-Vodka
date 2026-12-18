// src-tauri/src/mod_keybinds.rs
// TrueKeys (truekeys.ini + Gall binding preset) & unified per-mod hotkey editor + conflict detector
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::mod_registry::sync_vodka_bindings_for_truekeys;

const GALL_TRUEKEYS_PRESET: &str = include_str!("../assets/truekeys_gall.ini");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrueKeysConfigPayload {
    pub installed: bool,
    pub enabled: bool,
    pub ini_exists: bool,
    pub ini_path: String,
    pub raw_text: String,
    pub sections: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModHotkeyEntry {
    pub mod_id: String,
    pub mod_name: String,
    pub action: String,
    pub key_name: String,
    pub config_path: String,
    pub editable: bool,
    pub conflict_with: Vec<String>,
}

fn parse_ini(raw: &str) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut map: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut sec = "General".to_string();
    for line in raw.trim_start_matches('\u{feff}').lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with([';', '#']) {
            continue;
        }
        if t.starts_with('[') && t.ends_with(']') {
            sec = t[1..t.len() - 1].trim().to_string();
            map.entry(sec.clone()).or_default();
        } else if let Some((k, v)) = t.split_once('=') {
            let val = v.split([';', '#']).next().unwrap_or("").trim();
            map.entry(sec.clone())
                .or_default()
                .insert(k.trim().to_string(), val.to_string());
        }
    }
    map
}

pub fn get_truekeys_config(vodka_dir: &Path) -> Result<TrueKeysConfigPayload> {
    let ini_path = vodka_dir.join("truekeys.ini");
    let installed = vodka_dir.join("truekeys.dll").is_file()
        || vodka_dir.join("truekeys.dll.disabled").is_file()
        || vodka_dir.join("truekeys.exe").is_file();
    let enabled = vodka_dir.join("truekeys.dll").is_file();
    let ini_exists = ini_path.is_file();
    let raw_text = if ini_exists {
        fs::read_to_string(&ini_path).unwrap_or_default()
    } else {
        GALL_TRUEKEYS_PRESET.to_string()
    };
    let sections = parse_ini(&raw_text);
    Ok(TrueKeysConfigPayload {
        installed,
        enabled,
        ini_exists,
        ini_path: ini_path.to_string_lossy().to_string(),
        raw_text,
        sections,
    })
}

pub fn save_truekeys_raw(vodka_dir: &Path, raw_text: &str) -> Result<String> {
    let ini_path = vodka_dir.join("truekeys.ini");
    if ini_path.is_file() {
        let _ = fs::copy(&ini_path, vodka_dir.join("truekeys.ini.skka.bak"));
    }
    fs::write(&ini_path, raw_text)
        .with_context(|| format!("truekeys.ini 저장 실패: {}", ini_path.display()))?;
    Ok("truekeys.ini 설정을 저장했습니다. (기존 파일은 .skka.bak으로 백업됨)".into())
}

pub fn apply_truekeys_gall_preset(vodka_dir: &Path, data_dir: Option<&Path>) -> Result<String> {
    save_truekeys_raw(vodka_dir, GALL_TRUEKEYS_PRESET)?;
    let sync = if vodka_dir.join("truekeys.dll").is_file() {
        format!(
            " · {}",
            sync_vodka_bindings_for_truekeys(vodka_dir, data_dir, true)?
        )
    } else {
        String::new()
    };
    Ok(format!("TrueKeys 갤산 바인딩 프리셋을 truekeys.ini에 적용했습니다.{sync}"))
}

pub fn import_truekeys_ini(vodka_dir: &Path, src_path: &Path) -> Result<String> {
    if !src_path.is_file() {
        bail!("선택한 truekeys.ini 파일이 존재하지 않습니다.");
    }
    let raw = fs::read_to_string(src_path)
        .with_context(|| format!("파일 읽기 실패: {}", src_path.display()))?;
    save_truekeys_raw(vodka_dir, &raw)?;
    Ok(format!(
        "외부 truekeys.ini 파일을 적용했습니다: {}",
        src_path.display()
    ))
}

pub fn toggle_truekeys(
    vodka_dir: &Path,
    data_dir: Option<&Path>,
    enable: bool,
) -> Result<String> {
    let active = vodka_dir.join("truekeys.dll");
    let disabled = vodka_dir.join("truekeys.dll.disabled");
    if enable {
        if disabled.is_file() {
            fs::rename(&disabled, &active)?;
        }
    } else if active.is_file() {
        fs::rename(&active, &disabled)?;
    }
    let sync = sync_vodka_bindings_for_truekeys(vodka_dir, data_dir, enable)?;
    Ok(format!(
        "TrueKeys {} 완료 · {sync}",
        if enable { "활성화" } else { "비활성화" }
    ))
}

/// Convert Windows Virtual-Key decimal code (used by OptiScaler/ReShade/Menyoo) to human-readable key name.
fn vk_to_name(vk: &str) -> String {
    let trimmed = vk.trim();
    if let Ok(code) = trimmed.parse::<u32>() {
        return match code {
            0x2D => "Insert".into(),
            0x24 => "Home".into(),
            0x23 => "End".into(),
            0x21 => "PageUp".into(),
            0x22 => "PageDown".into(),
            0x70 => "F1".into(),
            0x71 => "F2".into(),
            0x72 => "F3".into(),
            0x73 => "F4".into(),
            0x74 => "F5".into(),
            0x75 => "F6".into(),
            0x76 => "F7".into(),
            0x77 => "F8".into(),
            0x78 => "F9".into(),
            0x79 => "F10".into(),
            0x7A => "F11".into(),
            0x7B => "F12".into(),
            _ => format!("VK_{code}"),
        };
    }
    trimmed.to_string()
}

fn name_to_vk(name: &str) -> Option<u32> {
    match name.trim().to_ascii_uppercase().as_str() {
        "INSERT" | "INS" => Some(0x2D),
        "HOME" => Some(0x24),
        "END" => Some(0x23),
        "PAGEUP" | "PGUP" => Some(0x21),
        "PAGEDOWN" | "PGDN" => Some(0x22),
        "F1" => Some(0x70),
        "F2" => Some(0x71),
        "F3" => Some(0x72),
        "F4" => Some(0x73),
        "F5" => Some(0x74),
        "F6" => Some(0x75),
        "F7" => Some(0x76),
        "F8" => Some(0x77),
        "F9" => Some(0x78),
        "F10" => Some(0x79),
        "F11" => Some(0x7A),
        "F12" => Some(0x7B),
        other => other
            .strip_prefix("VK_")
            .and_then(|n| n.parse::<u32>().ok())
            .or_else(|| other.parse::<u32>().ok()),
    }
}

fn read_ini_key(path: &Path, key: &str) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    for line in raw.lines() {
        let t = line.trim();
        if t.starts_with([';', '#']) {
            continue;
        }
        if let Some((k, v)) = t.split_once('=') {
            if k.trim().eq_ignore_ascii_case(key) {
                return Some(v.split([';', '#']).next().unwrap_or("").trim().to_string());
            }
        }
    }
    None
}

fn write_ini_key(path: &Path, section_if_missing: &str, key: &str, new_val: &str) -> Result<()> {
    let existing = fs::read_to_string(path).unwrap_or_default();
    let newline = if existing.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines = Vec::new();
    let mut replaced = false;
    for line in existing.lines() {
        let t = line.trim();
        if !t.starts_with([';', '#']) {
            if let Some((k, _)) = t.split_once('=') {
                if k.trim().eq_ignore_ascii_case(key) {
                    lines.push(format!("{}={}", k.trim(), new_val));
                    replaced = true;
                    continue;
                }
            }
        }
        lines.push(line.to_string());
    }
    if !replaced {
        if !section_if_missing.is_empty() && !existing.contains(&format!("[{section_if_missing}]")) {
            lines.push(format!("[{section_if_missing}]"));
        }
        lines.push(format!("{key}={new_val}"));
    }
    if let Some(p) = path.parent() {
        fs::create_dir_all(p)?;
    }
    fs::write(path, lines.join(newline) + newline)?;
    Ok(())
}

/// Collect menu/overlay hotkeys across all installed mods and mark duplicates.
pub fn get_all_mod_hotkeys(vodka_dir: &Path) -> Vec<ModHotkeyEntry> {
    let mut entries = Vec::new();

    // 1. Menyoo
    let menyoo_cfg = vodka_dir.join("menyooStuff").join("menyooConfig.ini");
    if menyoo_cfg.is_file() || vodka_dir.join("mods").join("Menyoo.asi").is_file() {
        let raw_key = read_ini_key(&menyoo_cfg, "open_key")
            .or_else(|| read_ini_key(&menyoo_cfg, "OpenKey"))
            .unwrap_or_else(|| "119".into()); // VK_F8 = 119
        entries.push(ModHotkeyEntry {
            mod_id: "menyoo".into(),
            mod_name: "Menyoo DX12".into(),
            action: "트레이너 메뉴 열기".into(),
            key_name: vk_to_name(&raw_key),
            config_path: menyoo_cfg.to_string_lossy().to_string(),
            editable: true,
            conflict_with: Vec::new(),
        });
    }

    // 2. Kerosene
    let kero_cfg = vodka_dir.join("mods").join("Kerosene").join("config.ini");
    if vodka_dir.join("mods").join("Kerosene.asi").is_file() || kero_cfg.is_file() {
        let raw_key = read_ini_key(&kero_cfg, "menu_key")
            .or_else(|| read_ini_key(&kero_cfg, "MenuKey"))
            .unwrap_or_else(|| "F8".into());
        entries.push(ModHotkeyEntry {
            mod_id: "kerosene".into(),
            mod_name: "Kerosene".into(),
            action: "모드 메뉴 열기".into(),
            key_name: vk_to_name(&raw_key),
            config_path: kero_cfg.to_string_lossy().to_string(),
            editable: true,
            conflict_with: Vec::new(),
        });
    }

    // 3. OptiScaler
    let opti_cfg = vodka_dir.join("OptiScaler.ini");
    if opti_cfg.is_file() {
        let raw_key = read_ini_key(&opti_cfg, "ShortcutKey").unwrap_or_else(|| "45".into()); // Insert=45
        entries.push(ModHotkeyEntry {
            mod_id: "optiscaler".into(),
            mod_name: "OptiScaler".into(),
            action: "오버레이 메뉴 열기".into(),
            key_name: vk_to_name(&raw_key),
            config_path: opti_cfg.to_string_lossy().to_string(),
            editable: true,
            conflict_with: Vec::new(),
        });
    }

    // 4. ReShade
    let reshade_cfg = vodka_dir.join("ReShade.ini");
    if reshade_cfg.is_file() || vodka_dir.join("ReShade64.dll").is_file() {
        let raw_key = read_ini_key(&reshade_cfg, "KeyOverlay")
            .and_then(|v| v.split(',').next().map(|s| s.trim().to_string()))
            .unwrap_or_else(|| "36".into()); // Home=36
        entries.push(ModHotkeyEntry {
            mod_id: "reshade".into(),
            mod_name: "ReShade".into(),
            action: "오버레이 열기".into(),
            key_name: vk_to_name(&raw_key),
            config_path: reshade_cfg.to_string_lossy().to_string(),
            editable: true,
            conflict_with: Vec::new(),
        });
    }

    // 5. Evail Speedometer (fixed F4 by default)
    if vodka_dir.join("evail.bin").is_file() {
        entries.push(ModHotkeyEntry {
            mod_id: "evail_speedometer".into(),
            mod_name: "Evail Speedometer".into(),
            action: "속도계 메뉴 열기".into(),
            key_name: "F4".into(),
            config_path: vodka_dir.join("evail.bin").to_string_lossy().to_string(),
            editable: false,
            conflict_with: Vec::new(),
        });
    }

    // Detect duplicate keys across all entries
    let snapshot: Vec<(String, String)> = entries
        .iter()
        .map(|e| (e.mod_name.clone(), e.key_name.to_ascii_uppercase()))
        .collect();
    for (idx, entry) in entries.iter_mut().enumerate() {
        let my_key = entry.key_name.to_ascii_uppercase();
        for (j, (other_name, other_key)) in snapshot.iter().enumerate() {
            if idx != j && !my_key.is_empty() && my_key == *other_key {
                entry.conflict_with.push(other_name.clone());
            }
        }
    }

    entries
}

/// Save an updated hotkey for a specific mod.
pub fn save_mod_hotkey(vodka_dir: &Path, mod_id: &str, key_name: &str) -> Result<String> {
    let clean = key_name.trim();
    if clean.is_empty() {
        bail!("단축키가 비어 있습니다.");
    }
    match mod_id {
        "menyoo" => {
            let vk = name_to_vk(clean).context("지원되는 키 이름(F1~F12, Insert, Home 등)을 입력해 주세요.")?;
            let path = vodka_dir.join("menyooStuff").join("menyooConfig.ini");
            write_ini_key(&path, "settings", "open_key", &vk.to_string())?;
        }
        "kerosene" => {
            let path = vodka_dir.join("mods").join("Kerosene").join("config.ini");
            write_ini_key(&path, "General", "menu_key", clean)?;
        }
        "optiscaler" => {
            let vk = name_to_vk(clean).context("지원되는 키 이름(Insert, Home, F1~F12 등)을 입력해 주세요.")?;
            let path = vodka_dir.join("OptiScaler.ini");
            write_ini_key(&path, "Menu", "ShortcutKey", &vk.to_string())?;
        }
        "reshade" => {
            let vk = name_to_vk(clean).context("지원되는 키 이름(Home, Insert, F1~F12 등)을 입력해 주세요.")?;
            let path = vodka_dir.join("ReShade.ini");
            write_ini_key(&path, "INPUT", "KeyOverlay", &format!("{vk},0,0,0"))?;
        }
        _ => bail!("이 모드의 단축키는 런처에서 직접 변경할 수 없습니다: {mod_id}"),
    }
    Ok(format!("{mod_id} 단축키를 {clean}(으)로 변경했습니다."))
}
