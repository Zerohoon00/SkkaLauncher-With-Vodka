// src-tauri/src/kbm.rs

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

const BINDINGS_FILENAME: &str = "bindings.ini";

const DEFAULT_KEYS: &[(&str, &[&str])] = &[
    ("MoveUp", &["W"]),
    ("MoveDown", &["S"]),
    ("MoveLeft", &["A"]),
    ("MoveRight", &["D"]),
    ("Sprint", &[]),
    ("RT", &["Mouse1"]),
    ("LT", &["Mouse2"]),
    ("A", &["Shift", "Enter"]),
    ("B", &["R", "Backspace"]),
    ("X", &["Space", "X"]),
    ("Y", &["F"]),
    ("LB", &["Tab"]),
    ("RB", &["Q", "Mouse5"]),
    ("LS", &["Ctrl"]),
    ("RS", &["C", "Mouse3"]),
    ("Menu", &["Esc"]),
    ("View", &["V"]),
    ("DpadUp", &["Up"]),
    ("DpadDown", &["Down"]),
    ("DpadLeft", &["Left"]),
    ("DpadRight", &["E", "Right"]),
    ("Headlights", &["H"]),
    ("QuickThrow", &["G"]),
    ("SwitchShoulder", &["X"]),
    ("Dive", &["Ctrl"]),
    ("VehicleAim", &["Mouse2"]),
    ("Horn", &["N"]),
    ("Handbrake", &["Space"]),
    ("AircraftYawLeft", &["Q"]),
    ("AircraftYawRight", &["E"]),
    ("AircraftPitchForward", &["Shift"]),
    ("AircraftPitchBack", &["Ctrl"]),
    ("AircraftGear", &["G"]),
    ("Focus", &["CapsLock", "Mouse4"]),
    ("RightStickMouse", &["Alt"]),
    ("LookUp", &["I"]),
    ("LookDown", &["K"]),
    ("LookLeft", &["J"]),
    ("LookRight", &["L"]),
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct KbmBindings {
    pub enabled: bool,
    pub sensitivity: f32,
    pub native_aim: bool,
    pub aim_sensitivity: f32,
    pub invert_y: bool,
    pub menu_mouse: bool,
    pub prompts: String,
    pub keyboard_driving: bool,
    pub vehicle_auto_center: String,
    pub native_actions: bool,
    pub wheel_weapon_switch: bool,
    pub sprint_mode: String,
    pub keys: BTreeMap<String, Vec<String>>,
}

impl Default for KbmBindings {
    fn default() -> Self {
        let mut keys = BTreeMap::new();
        for &(action, binds) in DEFAULT_KEYS {
            keys.insert(
                action.to_string(),
                binds.iter().map(|s| (*s).to_string()).collect(),
            );
        }

        Self {
            enabled: true,
            sensitivity: 0.135,
            native_aim: true,
            aim_sensitivity: 0.0015,
            invert_y: false,
            menu_mouse: true,
            prompts: "auto".to_string(),
            keyboard_driving: true,
            vehicle_auto_center: "auto".to_string(),
            native_actions: true,
            wheel_weapon_switch: true,
            sprint_mode: "tap".to_string(),
            keys,
        }
    }
}

pub fn resolve_bindings_path(
    bindings_override: Option<&str>,
    game_dir: Option<&str>,
    vodka_dir: &Path,
) -> PathBuf {
    if let Some(override_path) = bindings_override.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(override_path);
        let is_tk = p
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("truekeys.ini"));
        if !is_tk {
            return p;
        }
    }

    if let Some(dir) = game_dir.map(str::trim).filter(|s| !s.is_empty()) {
        return Path::new(dir).join(BINDINGS_FILENAME);
    }

    vodka_dir.join(BINDINGS_FILENAME)
}

pub fn load_kbm_bindings(path: &Path) -> KbmBindings {
    let mut bindings = KbmBindings::default();
    let Ok(raw) = fs::read_to_string(path) else {
        return bindings;
    };

    #[derive(Copy, Clone, PartialEq, Eq)]
    enum Section {
        Any,
        Settings,
        Keys,
    }

    let mut section = Section::Any;

    for (idx, raw_line) in raw.lines().enumerate() {
        let line = if idx == 0 {
            raw_line.trim_start_matches('\u{feff}').trim()
        } else {
            raw_line.trim()
        };

        if line.is_empty() || line.starts_with(';') || line.starts_with('#') || line.starts_with("//")
        {
            continue;
        }

        if line.starts_with('[') && line.ends_with(']') {
            let header = line[1..line.len() - 1].trim().to_ascii_lowercase();
            section = match header.as_str() {
                "settings" | "general" | "options" | "mouse" | "kbm" => Section::Settings,
                "keys" | "bindings" | "keybindings" | "controls" => Section::Keys,
                _ => Section::Any,
            };
            continue;
        }

        let Some((raw_key, raw_val)) = line.split_once('=') else {
            continue;
        };

        let key = raw_key.trim();
        let val = strip_inline_comment(raw_val).trim();
        if key.is_empty() {
            continue;
        }

        match section {
            Section::Settings => {
                apply_setting(&mut bindings, key, val);
            }
            Section::Keys => {
                apply_key_binding(&mut bindings, key, val);
            }
            Section::Any => {
                if !apply_setting(&mut bindings, key, val) {
                    apply_key_binding(&mut bindings, key, val);
                }
            }
        }
    }

    bindings
}

pub fn save_kbm_bindings(path: &Path, b: &KbmBindings) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create directory {}", parent.display()))?;
        }
    }

    if path.exists() {
        let mut bak = path.as_os_str().to_os_string();
        bak.push(".skka.bak");
        let bak_path = PathBuf::from(bak);
        if !bak_path.exists() {
            fs::copy(path, &bak_path).with_context(|| {
                format!(
                    "failed to back up {} to {}",
                    path.display(),
                    bak_path.display()
                )
            })?;
        }
    }

    let flag_num = |v: bool| if v { "1" } else { "0" };
    let mut out = String::with_capacity(1024);
    let _ = writeln!(out, "# VODKA bindings.ini (saved by SkkaLauncher With Vodka)\r");
    let _ = writeln!(out, "Enabled = {}\r", flag_num(b.enabled));
    let _ = writeln!(out, "Sensitivity = {}\r", b.sensitivity);
    let _ = writeln!(out, "NativeAim = {}\r", flag_num(b.native_aim));
    let _ = writeln!(out, "AimSensitivity = {}\r", b.aim_sensitivity);
    let _ = writeln!(out, "InvertY = {}\r", flag_num(b.invert_y));
    let _ = writeln!(out, "MenuMouse = {}\r", flag_num(b.menu_mouse));
    let _ = writeln!(out, "Prompts = {}\r", b.prompts.trim());
    let _ = writeln!(out, "KeyboardDriving = {}\r", flag_num(b.keyboard_driving));
    let _ = writeln!(
        out,
        "VehicleAutoCenter = {}\r",
        b.vehicle_auto_center.trim()
    );
    let _ = writeln!(out, "NativeActions = {}\r", flag_num(b.native_actions));
    let _ = writeln!(out, "WheelWeaponSwitch = {}\r", flag_num(b.wheel_weapon_switch));
    let _ = writeln!(out, "SprintMode = {}\r", b.sprint_mode.trim());
    let _ = writeln!(out, "\r");

    for &(action, _) in DEFAULT_KEYS {
        if let Some(binds) = b.keys.get(action) {
            let _ = writeln!(out, "{} = {}\r", action, format_key_list(binds));
        }
    }

    for (action, binds) in &b.keys {
        if !is_default_key(action) {
            let _ = writeln!(out, "{} = {}\r", action, format_key_list(binds));
        }
    }

    fs::write(path, out)
        .with_context(|| format!("failed to write KBM bindings to {}", path.display()))?;

    Ok(())
}

fn strip_inline_comment(value: &str) -> &str {
    for (idx, ch) in value.char_indices() {
        if (ch == ';' || ch == '#')
            && (idx == 0 || value[..idx].chars().next_back().is_some_and(char::is_whitespace))
        {
            return &value[..idx];
        }
    }
    value
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn normalize_setting_key(key: &str) -> String {
    key.chars()
        .filter(|c| *c != '_' && *c != '-')
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn apply_setting(b: &mut KbmBindings, key: &str, val: &str) -> bool {
    match normalize_setting_key(key).as_str() {
        "enabled" => {
            if let Some(v) = parse_bool(val) {
                b.enabled = v;
            }
            true
        }
        "sensitivity" => {
            if let Ok(v) = val.parse::<f32>() {
                if v.is_finite() {
                    b.sensitivity = v;
                }
            }
            true
        }
        "nativeaim" => {
            if let Some(v) = parse_bool(val) {
                b.native_aim = v;
            }
            true
        }
        "aimsensitivity" => {
            if let Ok(v) = val.parse::<f32>() {
                if v.is_finite() {
                    b.aim_sensitivity = v;
                }
            }
            true
        }
        "inverty" => {
            if let Some(v) = parse_bool(val) {
                b.invert_y = v;
            }
            true
        }
        "menumouse" => {
            if let Some(v) = parse_bool(val) {
                b.menu_mouse = v;
            }
            true
        }
        "prompts" => {
            if !val.is_empty() {
                b.prompts = val.to_string();
            }
            true
        }
        "keyboarddriving" => {
            if let Some(v) = parse_bool(val) {
                b.keyboard_driving = v;
            }
            true
        }
        "vehicleautocenter" => {
            if !val.is_empty() {
                b.vehicle_auto_center = val.to_string();
            }
            true
        }
        "nativeactions" => {
            if let Some(v) = parse_bool(val) {
                b.native_actions = v;
            }
            true
        }
        "wheelweaponswitch" => {
            if let Some(v) = parse_bool(val) {
                b.wheel_weapon_switch = v;
            }
            true
        }
        "sprintmode" => {
            if !val.is_empty() {
                b.sprint_mode = val.to_string();
            }
            true
        }
        _ => false,
    }
}

fn canonical_key_name(key: &str) -> String {
    DEFAULT_KEYS
        .iter()
        .find(|&&(k, _)| k.eq_ignore_ascii_case(key))
        .map(|&(k, _)| k.to_string())
        .unwrap_or_else(|| key.to_string())
}

fn is_default_key(key: &str) -> bool {
    DEFAULT_KEYS.iter().any(|&(k, _)| k == key)
}

fn apply_key_binding(b: &mut KbmBindings, key: &str, val: &str) {
    let binds: Vec<String> = val
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
        .map(ToString::to_string)
        .collect();
    b.keys.insert(canonical_key_name(key), binds);
}

fn format_key_list(binds: &[String]) -> String {
    let cleaned: Vec<&str> = binds
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
        .collect();
    if cleaned.is_empty() {
        "none".to_string()
    } else {
        cleaned.join(",")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_ini_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("skka_kbm_test_{}_{}.ini", std::process::id(), name))
    }

    #[test]
    fn resolves_path_with_precedence() {
        let vodka = Path::new("C:/vodka");
        assert_eq!(
            resolve_bindings_path(Some("D:/custom.ini"), Some("C:/game"), vodka),
            PathBuf::from("D:/custom.ini")
        );
        assert_eq!(
            resolve_bindings_path(Some("   "), Some("C:/game"), vodka),
            PathBuf::from("C:/game").join("bindings.ini")
        );
        assert_eq!(
            resolve_bindings_path(None, None, vodka),
            PathBuf::from("C:/vodka").join("bindings.ini")
        );
    }

    #[test]
    fn round_trip_and_backup() {
        let path = temp_ini_path("roundtrip");
        let mut bak = path.as_os_str().to_os_string();
        bak.push(".skka.bak");
        let bak_path = PathBuf::from(bak);
        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(&bak_path);

        fs::write(&path, "enabled=false\nMoveUp=Up\n").unwrap();
        let initial = load_kbm_bindings(&path);
        assert!(!initial.enabled);
        assert_eq!(initial.keys.get("MoveUp").unwrap(), &vec!["Up".to_string()]);
        assert_eq!(initial.keys.get("Sprint").unwrap(), &Vec::<String>::new());

        let mut updated = KbmBindings::default();
        updated.invert_y = true;
        updated.sensitivity = 0.25;
        updated.sprint_mode = "hold".to_string();
        updated
            .keys
            .insert("Sprint".to_string(), vec!["LShift".to_string()]);
        updated.keys.insert("Horn".to_string(), vec![]);

        save_kbm_bindings(&path, &updated).unwrap();
        assert!(bak_path.exists());
        assert_eq!(
            fs::read_to_string(&bak_path).unwrap(),
            "enabled=false\nMoveUp=Up\n"
        );

        let reloaded = load_kbm_bindings(&path);
        assert_eq!(reloaded, updated);

        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(&bak_path);
    }
}

